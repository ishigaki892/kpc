//! 型と read の型（字句・構文 6.9・6.10、8.6）。

use super::expr::coll_kw;
use super::*;

impl<'a> Parser<'a> {
    pub(super) fn ty(&mut self) -> TypeExpr {
        if !self.enter() {
            self.leave();
            let id = self.new_id(self.peek_tok().span.shrink_to_lo());
            return TypeExpr {
                id,
                kind: TypeExprKind::Error,
            };
        }
        let t = self.ty_inner();
        self.leave();
        t
    }

    fn ty_inner(&mut self) -> TypeExpr {
        let t = self.peek_tok();
        let lo = t.span.lo;
        let kind = match t.kind {
            TokenKind::Kw(k) => match k {
                Keyword::Int
                | Keyword::I128
                | Keyword::Float
                | Keyword::F80
                | Keyword::Bool
                | Keyword::Char
                | Keyword::Str
                | Keyword::Range => {
                    self.bump();
                    let prim = match k {
                        Keyword::Int => PrimTy::Int,
                        Keyword::I128 => PrimTy::I128,
                        Keyword::Float => PrimTy::Float,
                        Keyword::F80 => PrimTy::F80,
                        Keyword::Bool => PrimTy::Bool,
                        Keyword::Char => PrimTy::Char,
                        Keyword::Str => PrimTy::Str,
                        _ => PrimTy::Range,
                    };
                    if self.is(Punct::Lt) {
                        let sp = self.peek_tok().span;
                        let d = self.diag(24, sp, format!("`{}` は型引数を取らない", k.as_str()));
                        self.error(d);
                        let _ = self.type_args();
                    }
                    TypeExprKind::Prim(prim)
                }
                Keyword::Mint | Keyword::Dmint => {
                    self.bump();
                    let arg = if self.is(Punct::Lt) {
                        self.modint_arg()
                    } else {
                        None
                    };
                    if k == Keyword::Mint {
                        TypeExprKind::Mint(arg)
                    } else {
                        TypeExprKind::Dmint(arg)
                    }
                }
                _ => match coll_kw(k) {
                    Some(kind) => {
                        self.bump();
                        if self.is(Punct::Lt) {
                            let lt = self.peek_tok().span;
                            let args = self.type_args();
                            if args.len() != kind.arity() {
                                let d = self.diag(
                                    24,
                                    lt.to(self.span_from(lt.lo)),
                                    format!("`{}` の型引数は {} つ", kind.as_str(), kind.arity()),
                                );
                                self.error(d);
                            }
                            TypeExprKind::Coll { kind, args }
                        } else {
                            let d = self
                                .diag(24, t.span, format!("`{}` には型引数が必要", kind.as_str()))
                                .help(if kind.is_map() {
                                    "`map<int, int>` のように書く"
                                } else {
                                    "`set<int>` のように書く"
                                });
                            self.error(d);
                            TypeExprKind::Error
                        }
                    }
                    None => {
                        self.unexpected("型");
                        TypeExprKind::Error
                    }
                },
            },
            TokenKind::Punct(Punct::LBracket) => {
                let open = self.bump().span;
                self.push_frame(FrameKind::Bracket);
                let saved = self.save_cond();
                let inner = self.ty();
                let mut bad_len = false;
                if self.is(Punct::Semi) {
                    let sp = self.peek_tok().span;
                    let d = self
                        .diag(24, sp, "長さ付きの `[T; n]` は read の型だけで書ける")
                        .help("型注釈では `[int]` と書く");
                    self.error(d);
                    self.skip_to_closer();
                    bad_len = true;
                }
                self.expect_close(Closer::Bracket, open);
                self.restore_cond(saved);
                self.pop_frame();
                if bad_len {
                    TypeExprKind::Error
                } else {
                    TypeExprKind::Vec(Box::new(inner))
                }
            }
            TokenKind::Punct(Punct::LParen) => {
                let open = self.bump().span;
                self.push_frame(FrameKind::Paren);
                let saved = self.save_cond();
                let ts = self.delimited(Closer::Paren, |p| p.ty());
                self.expect_close(Closer::Paren, open);
                self.restore_cond(saved);
                self.pop_frame();
                if ts.len() < 2 {
                    let d = self.diag(18, self.span_from(lo), "1 要素のタプルと `()` は書けない");
                    self.error(d);
                    TypeExprKind::Error
                } else {
                    TypeExprKind::Tuple(ts)
                }
            }
            TokenKind::Ident(s) => {
                self.bump();
                if s == self.names.int1 || s == self.names.line {
                    let d = self
                        .diag(24, t.span, "この型は read の型だけで書ける")
                        .help("型注釈では `int`・`str` を使う");
                    self.error(d);
                    TypeExprKind::Error
                } else {
                    let name = self.ident_from(s, t.span);
                    if self.is(Punct::Lt) {
                        let args = self.type_args();
                        TypeExprKind::App { name, args }
                    } else {
                        TypeExprKind::Named(name)
                    }
                }
            }
            TokenKind::Error => {
                self.bump();
                TypeExprKind::Error
            }
            _ => {
                self.unexpected("型");
                TypeExprKind::Error
            }
        };
        let id = self.new_id(self.span_from(lo));
        TypeExpr { id, kind }
    }

    /// `< type { , type } >`。今のトークンは `<`。
    pub(super) fn type_args(&mut self) -> Vec<TypeExpr> {
        self.bump(); // <
        self.push_frame(FrameKind::Angle);
        let mut args = Vec::new();
        loop {
            if self.at_gt() || self.peek() == TokenKind::Eof {
                break;
            }
            let start = self.pos;
            args.push(self.ty());
            if self.is(Punct::Comma) {
                self.bump_op();
            } else {
                break;
            }
            if self.pos == start {
                break;
            }
        }
        self.expect_gt();
        self.pop_frame();
        args
    }

    /// 定義の型引数の名前 `< IDENT { , IDENT } >`。無ければ空（6.3）。
    pub(super) fn type_params(&mut self) -> Vec<Ident> {
        if !self.is(Punct::Lt) {
            return Vec::new();
        }
        self.bump(); // <
        self.push_frame(FrameKind::Angle);
        let mut ps = vec![self.expect_ident("型引数の名前")];
        while self.is(Punct::Comma) {
            self.bump_op();
            if self.at_gt() {
                break;
            }
            ps.push(self.expect_ident("型引数の名前"));
        }
        self.expect_gt();
        self.pop_frame();
        ps
    }

    fn at_gt(&self) -> bool {
        matches!(
            self.peek(),
            TokenKind::Punct(Punct::Gt | Punct::Shr | Punct::Ge | Punct::ShrEq)
        )
    }

    /// 型引数を閉じる `>` を読む。`>>`・`>=`・`>>=` は先頭の `>` だけを使い、残りを
    /// 1 バイト後ろから始まるトークンとして置き直す（6.9）。
    fn expect_gt(&mut self) {
        let i = self.peek_index();
        let t = self.toks[i];
        let rest = match t.kind {
            TokenKind::Punct(Punct::Gt) => {
                self.bump();
                return;
            }
            TokenKind::Punct(Punct::Shr) => Punct::Gt,
            TokenKind::Punct(Punct::Ge) => Punct::Eq,
            TokenKind::Punct(Punct::ShrEq) => Punct::Ge,
            _ => {
                self.unexpected("型引数を閉じる `>`");
                return;
            }
        };
        self.toks[i] = Token {
            kind: TokenKind::Punct(rest),
            span: Span::new(t.span.lo + 1, t.span.hi),
        };
        self.pos = i;
        self.prev_end = t.span.lo + 1;
    }

    /// `mint`・`dmint` の型引数 `< INT | IDENT >`。式なら P0025（6.9）。今のトークンは `<`。
    pub(super) fn modint_arg(&mut self) -> Option<ConstArg> {
        self.bump(); // <
        self.push_frame(FrameKind::Angle);
        let t = self.peek_tok();
        let mut arg = match t.kind {
            TokenKind::Int(v) => {
                self.bump();
                Some(ConstArg::Int(v))
            }
            TokenKind::Ident(s) => {
                self.bump();
                Some(ConstArg::Name(self.ident_from(s, t.span)))
            }
            _ => None,
        };
        if arg.is_none() || !self.at_gt() {
            if arg.is_none() && matches!(t.kind, TokenKind::Kw(_)) {
                let d = self.diag(24, t.span, "`mint`・`dmint` の型引数は整数か定数の名前");
                self.error(d);
            } else {
                let d = self
                    .diag(25, t.span, "`mint`・`dmint` の型引数に式は書けない")
                    .help("`const MOD = 10**9 + 7` と名前を付けて `mint<MOD>` と書く");
                self.error(d);
            }
            arg = None;
            // 対応する `>` まで読み飛ばす（括弧の中の `>` は数えない）。
            let mut depth = 0u32;
            loop {
                let k = self.peek();
                if k == TokenKind::Eof || k == TokenKind::Newline {
                    break;
                }
                if depth == 0 && self.at_gt() {
                    break;
                }
                if opener_of(k).is_some() {
                    depth += 1;
                } else if closer_of(k).is_some() {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                self.bump();
            }
        }
        self.expect_gt();
        self.pop_frame();
        arg
    }

    pub(super) fn read_type(&mut self) -> ReadType {
        if !self.enter() {
            self.leave();
            let id = self.new_id(self.peek_tok().span.shrink_to_lo());
            return ReadType {
                id,
                kind: ReadTypeKind::Error,
            };
        }
        let t = self.read_type_inner();
        self.leave();
        t
    }

    fn read_type_inner(&mut self) -> ReadType {
        let t = self.peek_tok();
        let lo = t.span.lo;
        let prim = |p: &mut Self, rp| {
            p.bump();
            ReadTypeKind::Prim(rp)
        };
        let kind = match t.kind {
            TokenKind::Kw(Keyword::Int) => prim(self, ReadPrim::Int),
            TokenKind::Kw(Keyword::I128) => prim(self, ReadPrim::I128),
            TokenKind::Kw(Keyword::Float) => prim(self, ReadPrim::Float),
            TokenKind::Kw(Keyword::F80) => prim(self, ReadPrim::F80),
            TokenKind::Kw(Keyword::Str) => prim(self, ReadPrim::Str),
            TokenKind::Kw(Keyword::Char) => prim(self, ReadPrim::Char),
            TokenKind::Ident(s) if s == self.names.int1 => prim(self, ReadPrim::Int1),
            TokenKind::Ident(s) if s == self.names.line => prim(self, ReadPrim::Line),
            TokenKind::Kw(Keyword::Mint | Keyword::Dmint) => {
                self.bump();
                let arg = if self.is(Punct::Lt) {
                    self.modint_arg()
                } else {
                    None
                };
                if t.kind == TokenKind::Kw(Keyword::Mint) {
                    ReadTypeKind::Mint(arg)
                } else {
                    ReadTypeKind::Dmint(arg)
                }
            }
            TokenKind::Punct(Punct::LParen) => {
                let open = self.bump().span;
                self.push_frame(FrameKind::Paren);
                let saved = self.save_cond();
                let ts = self.delimited(Closer::Paren, |p| p.read_type());
                self.expect_close(Closer::Paren, open);
                self.restore_cond(saved);
                self.pop_frame();
                if ts.len() < 2 {
                    let d = self.diag(18, self.span_from(lo), "1 要素のタプルと `()` は書けない");
                    self.error(d);
                    ReadTypeKind::Error
                } else {
                    ReadTypeKind::Tuple(ts)
                }
            }
            TokenKind::Punct(Punct::LBracket) => {
                let open = self.bump().span;
                self.push_frame(FrameKind::Bracket);
                let saved = self.save_cond();
                let elem = self.read_type();
                let len = if self.is(Punct::Semi) {
                    self.bump_op();
                    if self.is(Punct::Star) && self.peek_n(1) == TokenKind::Punct(Punct::RBracket) {
                        self.bump();
                        ReadLen::ToEof
                    } else {
                        ReadLen::Expr(self.expr())
                    }
                } else {
                    ReadLen::Prefixed
                };
                self.expect_close(Closer::Bracket, open);
                self.restore_cond(saved);
                self.pop_frame();
                ReadTypeKind::Array {
                    elem: Box::new(elem),
                    len,
                }
            }
            TokenKind::Kw(_) | TokenKind::Ident(_) => {
                let d = self.diag(23, t.span, "read で読めない型").note(
                    "読めるのは int int1 i128 float f80 str char line mint dmint、そのタプルと配列",
                );
                self.error(d);
                let _ = self.ty();
                ReadTypeKind::Error
            }
            TokenKind::Error => {
                self.bump();
                ReadTypeKind::Error
            }
            _ => {
                self.unexpected("読み込む型");
                ReadTypeKind::Error
            }
        };
        let id = self.new_id(self.span_from(lo));
        ReadType { id, kind }
    }
}
