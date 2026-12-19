//! パターンと `for` の変数（字句・構文 6.8、8.6）。

use super::*;

/// パターンの範囲の端か、単独のリテラル。
enum PatLit {
    Int(i128),
    Char(u8),
}

impl<'a> Parser<'a> {
    /// `pat_one { '|' pat_one }`。
    pub(super) fn pattern(&mut self) -> Pat {
        let lo = self.lo();
        let first = self.pat_one();
        if !self.is(Punct::Pipe) {
            return first;
        }
        let mut alts = vec![first];
        while self.is(Punct::Pipe) {
            self.bump_op();
            alts.push(self.pat_one());
        }
        let id = self.new_id(self.span_from(lo));
        Pat {
            id,
            kind: PatKind::Or(alts),
        }
    }

    fn mk_pat(&mut self, lo: u32, kind: PatKind) -> Pat {
        let id = self.new_id(self.span_from(lo));
        Pat { id, kind }
    }

    fn pat_error(&mut self, lo: u32) -> Pat {
        self.mk_pat(lo, PatKind::Error)
    }

    fn pat_one(&mut self) -> Pat {
        if !self.enter() {
            self.leave();
            let lo = self.lo();
            return self.pat_error(lo);
        }
        let p = self.pat_one_inner();
        self.leave();
        p
    }

    fn pat_one_inner(&mut self) -> Pat {
        let t = self.peek_tok();
        let lo = t.span.lo;
        match t.kind {
            TokenKind::Punct(Punct::Minus) | TokenKind::Int(_) | TokenKind::Char(_) => {
                let Some(first) = self.pat_lit() else {
                    return self.pat_error(lo);
                };
                if self.is(Punct::DotDot) || self.is(Punct::DotDotEq) {
                    let inclusive = self.bump_op().kind == TokenKind::Punct(Punct::DotDotEq);
                    let elo = self.lo();
                    if !matches!(
                        self.peek(),
                        TokenKind::Punct(Punct::Minus) | TokenKind::Int(_) | TokenKind::Char(_)
                    ) {
                        self.not_a_pattern(elo, "範囲パターンの端は整数か文字のリテラルだけ");
                        return self.pat_error(lo);
                    }
                    let Some(second) = self.pat_lit() else {
                        return self.pat_error(lo);
                    };
                    let (lo_lit, hi_lit) = match (first, second) {
                        (PatLit::Int(a), PatLit::Int(b)) => (RangeLit::Int(a), RangeLit::Int(b)),
                        (PatLit::Char(a), PatLit::Char(b)) => {
                            (RangeLit::Char(a), RangeLit::Char(b))
                        }
                        _ => {
                            let sp = self.span_from(lo);
                            let d = self.diag(26, sp, "範囲パターンの両端の種類がそろっていない");
                            self.error(d);
                            return self.pat_error(lo);
                        }
                    };
                    return self.mk_pat(
                        lo,
                        PatKind::Range {
                            lo: lo_lit,
                            hi: hi_lit,
                            inclusive,
                        },
                    );
                }
                let kind = match first {
                    PatLit::Int(v) => PatKind::Int(v),
                    PatLit::Char(c) => PatKind::Char(c),
                };
                self.mk_pat(lo, kind)
            }
            TokenKind::Float(_) => {
                self.bump();
                self.not_a_pattern(lo, "浮動小数点のリテラルはパターンに書けない");
                self.pat_error(lo)
            }
            TokenKind::Str(s) => {
                self.bump();
                if self.is(Punct::DotDot) || self.is(Punct::DotDotEq) {
                    self.not_a_pattern(lo, "範囲パターンの端は整数か文字のリテラルだけ");
                    self.bump_op();
                    if !matches!(
                        self.peek(),
                        TokenKind::Punct(Punct::FatArrow | Punct::Comma)
                    ) {
                        self.bump();
                    }
                    return self.pat_error(lo);
                }
                self.mk_pat(lo, PatKind::Str(s))
            }
            TokenKind::Kw(Keyword::True | Keyword::False) => {
                self.bump();
                if self.is(Punct::DotDot) || self.is(Punct::DotDotEq) {
                    self.not_a_pattern(lo, "範囲パターンの端は整数か文字のリテラルだけ");
                    return self.pat_error(lo);
                }
                self.mk_pat(lo, PatKind::Bool(t.kind == TokenKind::Kw(Keyword::True)))
            }
            TokenKind::Punct(Punct::LParen) => {
                let open = self.bump().span;
                self.push_frame(FrameKind::Paren);
                let saved = self.save_cond();
                let mut trailing_one = false;
                let mut ps = Vec::new();
                if self.is(Punct::RParen) {
                    let d = self.diag(18, open.to(self.peek_tok().span), "`()` は書けない");
                    self.error(d);
                } else {
                    ps.push(self.pattern());
                    while self.is(Punct::Comma) {
                        self.bump_op();
                        if self.is(Punct::RParen) {
                            trailing_one = ps.len() == 1;
                            break;
                        }
                        ps.push(self.pattern());
                    }
                }
                self.expect_close(Closer::Paren, open);
                self.restore_cond(saved);
                self.pop_frame();
                if trailing_one {
                    let d = self.diag(18, self.span_from(lo), "1 要素のタプルは書けない");
                    self.error(d);
                    return self.pat_error(lo);
                }
                if ps.len() == 1 {
                    let d = self
                        .diag(
                            1,
                            self.span_from(lo),
                            "パターンのタプルには要素が 2 つ以上必要",
                        )
                        .help("括弧を外す");
                    self.error(d);
                    return self.pat_error(lo);
                }
                if ps.is_empty() {
                    return self.pat_error(lo);
                }
                self.mk_pat(lo, PatKind::Tuple(ps))
            }
            TokenKind::Ident(s) => {
                self.bump();
                let name = self.ident_from(s, t.span);
                if self.is(Punct::ColonColon) {
                    self.bump();
                    let vt = self.peek_tok();
                    let TokenKind::Ident(vs) = vt.kind else {
                        self.unexpected("列挙子の名前");
                        return self.pat_error(lo);
                    };
                    self.bump();
                    let variant = self.ident_from(vs, vt.span);
                    if self.is(Punct::ColonColon) {
                        self.not_a_pattern(lo, "パターンのパスは `列挙型::列挙子` だけ");
                        return self.pat_error(lo);
                    }
                    return self.mk_pat(
                        lo,
                        PatKind::Variant {
                            enum_name: name,
                            variant,
                        },
                    );
                }
                self.mk_pat(lo, PatKind::Name(name))
            }
            TokenKind::Underscore => {
                self.bump();
                self.mk_pat(lo, PatKind::Wild)
            }
            TokenKind::Kw(k) if k.is_type_name() => {
                self.bump();
                self.not_a_pattern(lo, "パターンのパスは `列挙型::列挙子` だけ");
                self.pat_error(lo)
            }
            TokenKind::Error => {
                self.bump();
                self.pat_error(lo)
            }
            _ => {
                self.unexpected("パターン");
                self.pat_error(lo)
            }
        }
    }

    fn not_a_pattern(&mut self, lo: u32, msg: &str) {
        let sp = self.span_from(lo);
        let d = self
            .diag(26, sp, msg)
            .help("式と比べるならガードを使う（`x if x == n + 1 =>`）");
        self.error(d);
    }

    /// `[ '-' ] INT | CHAR`。整数は符号を畳み込み、i128 に収まらなければ P0032。
    fn pat_lit(&mut self) -> Option<PatLit> {
        let lo = self.lo();
        let neg = self.eat(Punct::Minus);
        let t = self.peek_tok();
        match t.kind {
            TokenKind::Int(v) => {
                self.bump();
                let max_pos = i128::MAX as u128;
                let value = if neg {
                    if v <= max_pos + 1 {
                        Some((v as i128).wrapping_neg())
                    } else {
                        None
                    }
                } else if v <= max_pos {
                    Some(v as i128)
                } else {
                    None
                };
                match value {
                    Some(v) => Some(PatLit::Int(v)),
                    None => {
                        let d = self.diag(
                            32,
                            self.span_from(lo),
                            "パターンの整数が i128 の範囲に収まらない",
                        );
                        self.error(d);
                        None
                    }
                }
            }
            TokenKind::Char(c) if !neg => {
                self.bump();
                Some(PatLit::Char(c))
            }
            TokenKind::Float(_) => {
                self.bump();
                self.not_a_pattern(lo, "浮動小数点のリテラルはパターンに書けない");
                None
            }
            _ => {
                if neg {
                    self.not_a_pattern(lo, "`-` の後には整数のリテラルだけ書ける");
                } else {
                    self.unexpected("パターン");
                }
                None
            }
        }
    }

    /// `for` の変数。`top` なら全体に `mut` を付けられる。
    pub(super) fn for_pat(&mut self, top: bool) -> ForPat {
        if !self.enter() {
            self.leave();
            let sp = self.peek_tok().span.shrink_to_lo();
            return ForPat::Error(self.new_id(sp));
        }
        let p = self.for_pat_inner(top);
        self.leave();
        p
    }

    fn for_pat_inner(&mut self, top: bool) -> ForPat {
        let t = self.peek_tok();
        let lo = t.span.lo;
        match t.kind {
            TokenKind::Kw(Keyword::Mut) => {
                self.bump();
                if !top {
                    let d = self.diag(1, t.span, "タプルの中の要素に `mut` は付けられない");
                    self.error(d);
                }
                let nt = self.peek_tok();
                match nt.kind {
                    TokenKind::Ident(s) => {
                        self.bump();
                        let name = self.ident_from(s, nt.span);
                        ForPat::Name {
                            name,
                            mutable: true,
                        }
                    }
                    _ => {
                        let d = self
                            .diag(1, nt.span, "`for mut` の後には変数 1 つだけ書ける")
                            .note("`for mut (a, b) in v` は書けない");
                        self.error(d);
                        let id = self.new_id(self.span_from(lo));
                        ForPat::Error(id)
                    }
                }
            }
            TokenKind::Ident(s) => {
                self.bump();
                let name = self.ident_from(s, t.span);
                ForPat::Name {
                    name,
                    mutable: false,
                }
            }
            TokenKind::Underscore => {
                self.bump();
                ForPat::Wild(self.new_id(t.span))
            }
            TokenKind::Punct(Punct::LParen) => {
                let open = self.bump().span;
                self.push_frame(FrameKind::Paren);
                let saved = self.save_cond();
                let mut ps = Vec::new();
                let mut trailing_one = false;
                if !self.is(Punct::RParen) {
                    ps.push(self.for_pat(false));
                    while self.is(Punct::Comma) {
                        self.bump_op();
                        if self.is(Punct::RParen) {
                            trailing_one = ps.len() == 1;
                            break;
                        }
                        ps.push(self.for_pat(false));
                    }
                }
                self.expect_close(Closer::Paren, open);
                self.restore_cond(saved);
                self.pop_frame();
                let sp = self.span_from(lo);
                if ps.len() < 2 {
                    let d = if trailing_one || ps.is_empty() {
                        self.diag(18, sp, "1 要素のタプルと `()` は書けない")
                    } else {
                        self.diag(1, sp, "タプルには要素が 2 つ以上必要")
                    };
                    self.error(d);
                    return ForPat::Error(self.new_id(sp));
                }
                ForPat::Tuple(self.new_id(sp), ps)
            }
            _ => {
                self.unexpected("ループの変数");
                ForPat::Error(self.new_id(t.span.shrink_to_lo()))
            }
        }
    }
}
