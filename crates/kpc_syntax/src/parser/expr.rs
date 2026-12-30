//! 式（字句・構文 6.5〜6.7、7 章、8.5）。

use super::*;

/// 中置の演算子。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Infix {
    Bin(BinOp),
    Range { inclusive: bool },
}

/// 中置の演算子と優先順位の数（7.1）。`next` は演算子の次のトークン（`not in` の判定用）。
fn infix_op(k: TokenKind, next: TokenKind) -> Option<(Infix, u8)> {
    use Punct::*;
    let bin = |op, lv| Some((Infix::Bin(op), lv));
    match k {
        TokenKind::Punct(PipePipe) => bin(BinOp::Or, 1),
        TokenKind::Punct(AmpAmp) => bin(BinOp::And, 2),
        TokenKind::Punct(EqEq) => bin(BinOp::Eq, 3),
        TokenKind::Punct(Ne) => bin(BinOp::Ne, 3),
        TokenKind::Punct(Lt) => bin(BinOp::Lt, 3),
        TokenKind::Punct(Le) => bin(BinOp::Le, 3),
        TokenKind::Punct(Gt) => bin(BinOp::Gt, 3),
        TokenKind::Punct(Ge) => bin(BinOp::Ge, 3),
        TokenKind::Kw(Keyword::In) => bin(BinOp::In, 3),
        TokenKind::Kw(Keyword::Not) if next == TokenKind::Kw(Keyword::In) => bin(BinOp::NotIn, 3),
        TokenKind::Punct(DotDot) => Some((Infix::Range { inclusive: false }, 4)),
        TokenKind::Punct(DotDotEq) => Some((Infix::Range { inclusive: true }, 4)),
        TokenKind::Punct(Pipe) => bin(BinOp::BitOr, 5),
        TokenKind::Punct(Caret) => bin(BinOp::BitXor, 6),
        TokenKind::Punct(Amp) => bin(BinOp::BitAnd, 7),
        TokenKind::Punct(Shl) => bin(BinOp::Shl, 8),
        TokenKind::Punct(Shr) => bin(BinOp::Shr, 8),
        TokenKind::Punct(Plus) => bin(BinOp::Add, 9),
        TokenKind::Punct(Minus) => bin(BinOp::Sub, 9),
        TokenKind::Punct(Star) => bin(BinOp::Mul, 10),
        TokenKind::Punct(Slash) => bin(BinOp::Div, 10),
        TokenKind::Punct(SlashCaret) => bin(BinOp::CeilDiv, 10),
        TokenKind::Punct(Percent) => bin(BinOp::Rem, 10),
        _ => None,
    }
}

/// 式を始められない二項演算子（行頭なら P0013）。
fn is_binary_only(k: TokenKind) -> bool {
    use Punct::*;
    matches!(
        k,
        TokenKind::Punct(
            Star | Slash
                | SlashCaret
                | Percent
                | StarStar
                | AmpAmp
                | EqEq
                | Ne
                | Lt
                | Le
                | Gt
                | Ge
                | Amp
                | Shl
                | Shr
        ) | TokenKind::Kw(Keyword::In)
    )
}

/// 二項演算子か `.`（7.2 の P0010 の (b)、パターンの後の P0026）。
pub(super) fn is_binop_or_dot(k: TokenKind) -> bool {
    infix_op(k, TokenKind::Kw(Keyword::In)).is_some()
        || matches!(
            k,
            TokenKind::Punct(Punct::Dot | Punct::StarStar) | TokenKind::Kw(Keyword::Not)
        )
}

fn scalar_type_kw(k: Keyword) -> Option<TypeKw> {
    Some(match k {
        Keyword::Int => TypeKw::Int,
        Keyword::I128 => TypeKw::I128,
        Keyword::Float => TypeKw::Float,
        Keyword::F80 => TypeKw::F80,
        Keyword::Bool => TypeKw::Bool,
        Keyword::Char => TypeKw::Char,
        Keyword::Str => TypeKw::Str,
        Keyword::Range => TypeKw::Range,
        _ => return None,
    })
}

pub(super) fn coll_kw(k: Keyword) -> Option<CollKw> {
    Some(match k {
        Keyword::Deque => CollKw::Deque,
        Keyword::Set => CollKw::Set,
        Keyword::Multiset => CollKw::Multiset,
        Keyword::Ordset => CollKw::Ordset,
        Keyword::Ordmultiset => CollKw::Ordmultiset,
        Keyword::Map => CollKw::Map,
        Keyword::Hashmap => CollKw::Hashmap,
        Keyword::Hashset => CollKw::Hashset,
        Keyword::Minheap => CollKw::Minheap,
        Keyword::Maxheap => CollKw::Maxheap,
        _ => return None,
    })
}

impl<'a> Parser<'a> {
    pub(super) fn expr(&mut self) -> Expr {
        self.expr_bp(1)
    }

    fn expr_bp(&mut self, min: u8) -> Expr {
        let lhs = self.unary();
        self.infix_from(lhs, min, 10)
    }

    /// 次のトークンが式を始められるか。`{` は条件の位置では数えない。
    fn can_start_expr(&self, k: TokenKind) -> bool {
        match k {
            TokenKind::Int(_)
            | TokenKind::Float(_)
            | TokenKind::Char(_)
            | TokenKind::Str(_)
            | TokenKind::FStrStart
            | TokenKind::Ident(_)
            | TokenKind::Label(_)
            | TokenKind::Underscore
            | TokenKind::Error => true,
            TokenKind::Kw(k) => {
                k.is_type_name()
                    || matches!(
                        k,
                        Keyword::True
                            | Keyword::False
                            | Keyword::SelfKw
                            | Keyword::If
                            | Keyword::Match
                            | Keyword::Loop
                            | Keyword::While
                            | Keyword::For
                            | Keyword::Break
                            | Keyword::Continue
                            | Keyword::Return
                            | Keyword::Not
                    )
            }
            TokenKind::Punct(Punct::LBrace) => !self.no_struct,
            TokenKind::Punct(
                Punct::Minus
                | Punct::Bang
                | Punct::Tilde
                | Punct::LParen
                | Punct::LBracket
                | Punct::Pipe
                | Punct::PipePipe
                | Punct::Caret,
            ) => true,
            _ => false,
        }
    }

    /// 読み終えた左辺から、優先順位 `min` 以上 `max` 以下の中置の演算子を読み続ける（6.6）。
    pub(super) fn infix_from(&mut self, mut lhs: Expr, min: u8, max: u8) -> Expr {
        let lo = self.spans[lhs.id.index()].lo;
        let mut n = 0;
        loop {
            let k = self.peek();
            if k == TokenKind::Kw(Keyword::Not)
                && self.peek_n(1) != TokenKind::Kw(Keyword::In)
                && min <= 3
                && 3 <= max
            {
                let sp = self.bump_op().span;
                let d = self
                    .diag(11, sp, "`in` の無い `not`")
                    .help("否定は `!` と書く。`not in` は `x not in s` の形");
                self.error(d);
                let _ = self.expr_bp(4);
                lhs = self.mk_expr(lo, ExprKind::Error);
                continue;
            }
            let Some((op, level)) = infix_op(k, self.peek_n(1)) else {
                break;
            };
            if level < min || level > max {
                break;
            }
            match op {
                Infix::Bin(_) if level == 3 => {
                    let mut terms = vec![lhs];
                    let mut ops = Vec::new();
                    while let Some((Infix::Bin(op), 3)) = infix_op(self.peek(), self.peek_n(1)) {
                        if op == BinOp::NotIn {
                            self.bump(); // not
                        }
                        self.bump_op();
                        ops.push(op.as_cmp().expect("比較の演算子"));
                        terms.push(self.expr_bp(4));
                    }
                    lhs = if ops.len() == 1 {
                        let rhs = terms.pop().expect("項が 2 つ");
                        let l = terms.pop().expect("項が 2 つ");
                        self.mk_expr(
                            lo,
                            ExprKind::Binary {
                                op: ops[0].as_binop(),
                                lhs: Box::new(l),
                                rhs: Box::new(rhs),
                            },
                        )
                    } else {
                        self.mk_expr(lo, ExprKind::ChainCompare { terms, ops })
                    };
                }
                Infix::Bin(op) => {
                    self.bump_op();
                    let rhs = self.expr_bp(level + 1);
                    lhs = self.mk_expr(
                        lo,
                        ExprKind::Binary {
                            op,
                            lhs: Box::new(lhs),
                            rhs: Box::new(rhs),
                        },
                    );
                }
                Infix::Range { inclusive } => {
                    let op_span = self.bump_op().span;
                    let hi = if self.can_start_expr(self.peek()) {
                        self.expr_bp(5)
                    } else {
                        let d = self
                            .diag(9, op_span, "範囲の終端が必要")
                            .note("端を省いた範囲は添字の中（`a[l..]`）だけで書ける");
                        self.error(d);
                        self.error_expr_here()
                    };
                    lhs = self.mk_expr(
                        lo,
                        ExprKind::Range {
                            lo: Box::new(lhs),
                            hi: Box::new(hi),
                            inclusive,
                        },
                    );
                    if self.is(Punct::DotDot) || self.is(Punct::DotDotEq) {
                        let sp = self.bump_op().span;
                        let d = self.diag(7, sp, "範囲は連鎖できない");
                        self.error(d);
                        let _ = self.expr_bp(5);
                    }
                }
            }
            lhs = self.chain(&mut n, lhs);
        }
        lhs
    }

    fn unary(&mut self) -> Expr {
        if !self.enter() {
            self.leave();
            return self.error_expr_here();
        }
        let e = self.unary_inner();
        self.leave();
        e
    }

    fn unary_inner(&mut self) -> Expr {
        let lo = self.lo();
        let op = match self.peek() {
            TokenKind::Punct(Punct::Minus) => UnOp::Neg,
            TokenKind::Punct(Punct::Bang) => UnOp::Not,
            TokenKind::Punct(Punct::Tilde) => UnOp::BitNot,
            TokenKind::Kw(Keyword::Not) => {
                let sp = self.peek_tok().span;
                let d = self
                    .diag(11, sp, "`in` の無い `not`")
                    .help("否定は `!` と書く");
                self.error(d);
                UnOp::Not
            }
            _ => return self.power(),
        };
        self.bump_op();
        let e = self.unary();
        self.mk_expr(
            lo,
            ExprKind::Unary {
                op,
                expr: Box::new(e),
            },
        )
    }

    /// 後置式と、その後の `**`（右辺は単項式。7.1）。
    fn power(&mut self) -> Expr {
        let lo = self.lo();
        let base = self.postfix();
        if self.is(Punct::StarStar) {
            self.bump_op();
            let rhs = self.unary();
            return self.mk_expr(
                lo,
                ExprKind::Binary {
                    op: BinOp::Pow,
                    lhs: Box::new(base),
                    rhs: Box::new(rhs),
                },
            );
        }
        base
    }

    fn postfix(&mut self) -> Expr {
        let lo = self.lo();
        let mut e = self.primary();
        let mut n = 0;
        loop {
            match self.peek() {
                TokenKind::Punct(Punct::LParen) => {
                    let args = self.call_args();
                    e = self.mk_expr(
                        lo,
                        ExprKind::Call {
                            callee: Box::new(e),
                            args,
                        },
                    );
                }
                TokenKind::Punct(Punct::LBracket) => {
                    e = self.index_suffix(e, lo);
                }
                TokenKind::Punct(Punct::Dot) => {
                    self.bump();
                    let t = self.peek_tok();
                    match t.kind {
                        TokenKind::Ident(_) | TokenKind::Kw(_) => {
                            self.bump();
                            let sym = match t.kind {
                                TokenKind::Ident(s) => s,
                                TokenKind::Kw(k) => k.sym(),
                                _ => unreachable!(),
                            };
                            let name = self.ident_from(sym, t.span);
                            if self.is(Punct::LParen) {
                                let args = self.call_args();
                                e = self.mk_expr(
                                    lo,
                                    ExprKind::MethodCall {
                                        recv: Box::new(e),
                                        name,
                                        args,
                                    },
                                );
                            } else {
                                e = self.mk_expr(
                                    lo,
                                    ExprKind::Field {
                                        base: Box::new(e),
                                        name,
                                    },
                                );
                            }
                        }
                        TokenKind::Int(v) => {
                            self.bump();
                            let index = u32::try_from(v).unwrap_or(u32::MAX);
                            e = self.mk_expr(
                                lo,
                                ExprKind::TupleIndex {
                                    base: Box::new(e),
                                    index,
                                },
                            );
                        }
                        _ => {
                            self.unexpected("メンバーの名前か番号");
                            return self.mk_expr(lo, ExprKind::Error);
                        }
                    }
                }
                _ => break,
            }
            e = self.chain(&mut n, e);
        }
        e
    }

    fn call_args(&mut self) -> Vec<Arg> {
        let open = self.bump().span;
        self.push_frame(FrameKind::Paren);
        let saved = self.save_cond();
        let mut seen_named = false;
        let args = self.delimited(Closer::Paren, |p| {
            let lo = p.lo();
            let name = match p.peek_tok() {
                Token {
                    kind: TokenKind::Ident(s),
                    span,
                } if p.peek_n(1) == TokenKind::Punct(Punct::Eq) => {
                    p.bump();
                    p.bump_op();
                    Some(p.ident_from(s, span))
                }
                _ => None,
            };
            let vlo = p.lo();
            let mut value = p.expr();
            if p.is_kw(Keyword::For) {
                let clauses = p.comp_clauses();
                let elem = Box::new(value);
                let bare = true;
                value = p.mk_expr(
                    vlo,
                    ExprKind::Comprehension {
                        elem,
                        clauses,
                        bare,
                    },
                );
            }
            if name.is_some() {
                seen_named = true;
            } else if seen_named {
                let d = p
                    .diag(
                        19,
                        p.spans[value.id.index()],
                        "名前付き引数の後に位置引数は書けない",
                    )
                    .help("位置引数を名前付き引数より前に書く");
                p.error(d);
            }
            let id = p.new_id(p.span_from(lo));
            Arg { id, name, value }
        });
        self.expect_close(Closer::Paren, open);
        self.restore_cond(saved);
        self.pop_frame();
        args
    }

    /// 添字とスライス（6.6 の 1〜4）。
    fn index_suffix(&mut self, base: Expr, lo: u32) -> Expr {
        let open = self.bump().span;
        self.push_frame(FrameKind::Bracket);
        let saved = self.save_cond();
        let kind = if self.is(Punct::DotDot) || self.is(Punct::DotDotEq) {
            self.slice_rest(base, None)
        } else if self.is(Punct::Caret) {
            let fe = self.parse_from_end();
            if self.is(Punct::DotDot) || self.is(Punct::DotDotEq) {
                self.slice_rest(base, Some(fe))
            } else {
                if !self.is(Punct::RBracket) {
                    self.unexpected("`]` か `..`");
                }
                ExprKind::Index {
                    base: Box::new(base),
                    index: Box::new(fe),
                }
            }
        } else {
            let u = self.unary();
            let first = self.infix_from(u, 5, 10);
            if self.is(Punct::DotDot) || self.is(Punct::DotDotEq) {
                self.slice_rest(base, Some(first))
            } else {
                let e = self.infix_from(first, 1, 3);
                ExprKind::Index {
                    base: Box::new(base),
                    index: Box::new(e),
                }
            }
        };
        self.expect_close(Closer::Bracket, open);
        self.restore_cond(saved);
        self.pop_frame();
        self.mk_expr(lo, kind)
    }

    /// `^` と、その後ろの優先順位 5 以上の式（7.4）。
    fn parse_from_end(&mut self) -> Expr {
        let lo = self.lo();
        self.bump(); // ^
        let inner = self.expr_bp(5);
        self.mk_expr(lo, ExprKind::FromEnd(Box::new(inner)))
    }

    fn slice_rest(&mut self, base: Expr, lo: Option<Expr>) -> ExprKind {
        let op = self.bump_op();
        let inclusive = op.kind == TokenKind::Punct(Punct::DotDotEq);
        let hi = if self.is(Punct::RBracket) {
            if inclusive {
                let d = self
                    .diag(9, op.span, "`..=` の終端は省略できない")
                    .help("終端まで取るなら `a[l..]` と書く");
                self.error(d);
            }
            None
        } else if self.is(Punct::Caret) {
            Some(Box::new(self.parse_from_end()))
        } else {
            Some(Box::new(self.expr_bp(5)))
        };
        ExprKind::Slice {
            base: Box::new(base),
            lo: lo.map(Box::new),
            hi,
            inclusive,
        }
    }

    // ================================================================
    // 一次式（6.7）
    // ================================================================

    fn primary(&mut self) -> Expr {
        let t = self.peek_tok();
        let lo = t.span.lo;
        let lit = |p: &mut Self, kind| {
            p.bump();
            p.mk_expr(lo, kind)
        };
        match t.kind {
            TokenKind::Int(v) => lit(self, ExprKind::Int(v)),
            TokenKind::Float(s) => lit(self, ExprKind::Float(s)),
            TokenKind::Char(c) => lit(self, ExprKind::Char(c)),
            TokenKind::Str(s) => lit(self, ExprKind::Str(s)),
            TokenKind::Kw(Keyword::True) => lit(self, ExprKind::Bool(true)),
            TokenKind::Kw(Keyword::False) => lit(self, ExprKind::Bool(false)),
            TokenKind::Kw(Keyword::SelfKw) => lit(self, ExprKind::SelfValue),
            TokenKind::Underscore => lit(self, ExprKind::Underscore),
            TokenKind::Error => lit(self, ExprKind::Error),
            TokenKind::FStrStart => self.fstring(),
            TokenKind::Ident(s) => self.ident_primary(s, t.span),
            TokenKind::Kw(k) if k.is_type_name() => self.type_primary(k),
            TokenKind::Punct(Punct::LParen) => self.paren(),
            TokenKind::Punct(Punct::LBracket) => self.array(),
            TokenKind::Punct(Punct::Pipe | Punct::PipePipe) => self.closure(),
            TokenKind::Kw(Keyword::If) => self.if_expr(),
            TokenKind::Kw(Keyword::Match) => self.match_expr(),
            TokenKind::Punct(Punct::LBrace) => {
                let b = self.block(false);
                self.mk_expr(lo, ExprKind::Block(b))
            }
            TokenKind::Kw(Keyword::Loop | Keyword::While | Keyword::For) => {
                self.loop_expr(lo, None)
            }
            TokenKind::Label(s) => {
                self.bump();
                let label = self.ident_from(s, t.span);
                if self.is(Punct::Colon) {
                    self.bump_op();
                } else {
                    self.unexpected("ラベルの後の `:`");
                    return self.mk_expr(lo, ExprKind::Error);
                }
                if matches!(
                    self.peek(),
                    TokenKind::Kw(Keyword::Loop | Keyword::While | Keyword::For)
                ) {
                    self.loop_expr(lo, Some(label))
                } else {
                    let d = self
                        .diag(36, self.span_from(lo), "ラベルの後にループが無い")
                        .note("ラベルを付けられるのは `for`・`while`・`loop` だけ");
                    self.error(d);
                    self.mk_expr(lo, ExprKind::Error)
                }
            }
            TokenKind::Kw(Keyword::Break) => {
                self.bump();
                let label = self.same_line_label();
                let value =
                    if self.raw_peek() != TokenKind::Newline && self.can_start_expr(self.peek()) {
                        Some(Box::new(self.expr()))
                    } else {
                        None
                    };
                self.mk_expr(lo, ExprKind::Break { label, value })
            }
            TokenKind::Kw(Keyword::Continue) => {
                self.bump();
                let label = self.same_line_label();
                self.mk_expr(lo, ExprKind::Continue { label })
            }
            TokenKind::Kw(Keyword::Return) => {
                self.bump();
                let value =
                    if self.raw_peek() != TokenKind::Newline && self.can_start_expr(self.peek()) {
                        Some(Box::new(self.expr()))
                    } else {
                        None
                    };
                self.mk_expr(lo, ExprKind::Return(value))
            }
            TokenKind::Punct(Punct::Caret) => {
                let d = self
                    .diag(8, t.span, "`^` は添字の中だけで書ける")
                    .help("末尾からの添字は `a[^1]` のように書く");
                self.error(d);
                self.parse_from_end()
            }
            TokenKind::Punct(Punct::DotDot | Punct::DotDotEq) => {
                let d = self
                    .diag(9, t.span, "始端を省いた範囲は添字の中だけで書ける")
                    .help("`0..n` のように始端を書く");
                self.error(d);
                self.bump_op();
                if self.can_start_expr(self.peek()) {
                    let _ = self.expr_bp(5);
                }
                self.mk_expr(lo, ExprKind::Error)
            }
            TokenKind::Punct(Punct::Plus) => {
                let mut d = self.diag(12, t.span, "単項の `+` は無い");
                if self.at_line_start() {
                    d = d.help("前の行に続けるなら行末に `+` を置く");
                }
                self.error(d);
                self.bump_op();
                self.unary()
            }
            k if is_binary_only(k) => {
                if self.at_line_start() {
                    let text = self.tok_text(t);
                    let d = self
                        .diag(13, t.span, format!("行頭の {text} は前の行に続かない"))
                        .help(format!("前の行の末尾に {text} を置く"));
                    self.error(d);
                } else {
                    self.unexpected("式");
                }
                self.error_expr_here()
            }
            _ => {
                // 文の先頭など、式を 1 つも読んでいない所の `=` は「式が必要」にする。
                self.unexpected_inner("式", false);
                self.error_expr_here()
            }
        }
    }

    fn same_line_label(&mut self) -> Option<Ident> {
        if let TokenKind::Label(s) = self.raw_peek() {
            let t = self.bump();
            Some(self.ident_from(s, t.span))
        } else {
            None
        }
    }

    fn fstring(&mut self) -> Expr {
        let lo = self.lo();
        self.bump(); // FStrStart
        let mut parts = Vec::new();
        loop {
            match self.peek() {
                TokenKind::FStrText(id) => {
                    self.bump();
                    parts.push(FStrPart::Text(id));
                }
                TokenKind::FStrExprOpen => {
                    let open = self.bump().span;
                    self.push_frame(FrameKind::FStr);
                    let saved = self.save_cond();
                    let e = self.expr();
                    let mut spec = None;
                    if let TokenKind::FStrSpec(s) = self.peek() {
                        self.bump();
                        spec = Some(s);
                    }
                    self.expect_close(Closer::FStrExpr, open);
                    self.restore_cond(saved);
                    self.pop_frame();
                    parts.push(FStrPart::Expr(e, spec));
                }
                TokenKind::FStrEnd => {
                    self.bump();
                    break;
                }
                _ => {
                    // 字句解析が対を保証するので、ここには来ない（打ち切り後の Eof を除く）。
                    break;
                }
            }
        }
        self.mk_expr(lo, ExprKind::FStr(parts))
    }

    fn ident_primary(&mut self, sym: Sym, span: Span) -> Expr {
        let lo = span.lo;
        self.bump();
        let ident = self.ident_from(sym, span);
        if self.is(Punct::ColonColon) {
            let segs = self.path_segs();
            return self.mk_expr(
                lo,
                ExprKind::Path {
                    head: PathHead::Name(ident),
                    segs,
                },
            );
        }
        if !self.no_struct {
            if self.is(Punct::LBrace) {
                return self.struct_lit(lo, ident);
            }
            return self.mk_expr(lo, ExprKind::Name(ident));
        }
        // 条件の位置（7.2）
        let mut b = self.pos;
        if self.toks[b].kind == TokenKind::Newline {
            b += 1;
        }
        if !self.aborted && self.toks[b].kind == TokenKind::Punct(Punct::LBrace) {
            let mut f = b + 1;
            if self.toks[f].kind == TokenKind::Newline {
                f += 1;
            }
            let field_like = matches!(self.toks[f].kind, TokenKind::Ident(_))
                && self.toks[f + 1].kind == TokenKind::Punct(Punct::Colon);
            if field_like {
                if self.cond_match || self.struct_lit_lookahead(b) {
                    let end = self.brace_end(b);
                    let d = self
                        .diag(
                            10,
                            span.to(end),
                            "条件の中に構造体リテラルはそのまま書けない",
                        )
                        .help("括弧で囲む（`(P { x: 1 })`）か、`P(…)` と書く");
                    self.error(d);
                    self.pos = b;
                    return self.struct_lit(lo, ident);
                }
                self.block_hint = Some(span);
            }
        }
        self.mk_expr(lo, ExprKind::Name(ident))
    }

    /// `b` の `{` から対応する `}` までに深さ 0 の `=` が無く、`}` の次が「改行を飛ばして `{`」か
    /// 「同じ行の二項演算子か `.`」なら true（7.2 の 1）。
    fn struct_lit_lookahead(&self, b: usize) -> bool {
        let mut depth = 0i32;
        let mut j = b;
        loop {
            let k = self.toks[j].kind;
            if k == TokenKind::Eof {
                return false;
            }
            if opener_of(k).is_some() {
                depth += 1;
            } else if closer_of(k).is_some() {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            } else if k == TokenKind::Punct(Punct::Eq) && depth == 1 {
                return false;
            }
            j += 1;
        }
        let n1 = self.toks[j + 1].kind;
        let a = if n1 == TokenKind::Newline {
            j + 2
        } else {
            j + 1
        };
        if self.toks[a.min(self.toks.len() - 1)].kind == TokenKind::Punct(Punct::LBrace) {
            return true;
        }
        is_binop_or_dot(n1)
    }

    fn brace_end(&self, b: usize) -> Span {
        let mut depth = 0i32;
        for t in &self.toks[b..] {
            if opener_of(t.kind).is_some() {
                depth += 1;
            } else if closer_of(t.kind).is_some() {
                depth -= 1;
                if depth == 0 {
                    return t.span;
                }
            } else if t.kind == TokenKind::Eof {
                return t.span;
            }
        }
        self.toks[b].span
    }

    fn struct_lit(&mut self, lo: u32, name: Ident) -> Expr {
        let open = self.bump().span;
        self.push_frame(FrameKind::StructLit);
        let saved = self.save_cond();
        let fields = self.delimited(Closer::Brace, |p| {
            let n = p.expect_ident("フィールドの名前");
            if p.is(Punct::Colon) {
                p.bump_op();
            } else {
                p.unexpected("`:`");
            }
            let v = p.expr();
            (n, v)
        });
        self.expect_close(Closer::Brace, open);
        self.restore_cond(saved);
        self.pop_frame();
        self.mk_expr(lo, ExprKind::StructLit { name, fields })
    }

    fn path_segs(&mut self) -> Vec<Ident> {
        let mut segs = Vec::new();
        while self.is(Punct::ColonColon) {
            self.bump();
            let t = self.peek_tok();
            let sym = match t.kind {
                TokenKind::Ident(s) => s,
                TokenKind::Kw(k) => k.sym(),
                _ => {
                    self.unexpected("`::` の後の名前");
                    segs.push(self.error_ident());
                    break;
                }
            };
            self.bump();
            segs.push(self.ident_from(sym, t.span));
        }
        segs
    }

    /// 型名で始まる一次式：`int(x)`、`mint<P>(3)`、`dmint<1>::set_mod`、`deque[...]`。
    fn type_primary(&mut self, k: Keyword) -> Expr {
        let t = self.bump();
        let lo = t.span.lo;
        if let Some(name) = scalar_type_kw(k) {
            if self.is(Punct::Lt) {
                let lt = self.peek_tok().span;
                let d = self.diag(24, lt, format!("`{}` は型引数を取らない", k.as_str()));
                self.error(d);
                let _ = self.type_args();
            }
            let e = self.mk_expr(lo, ExprKind::TypeName { name, arg: None });
            self.require_call_after_type_name();
            return e;
        }
        if matches!(k, Keyword::Mint | Keyword::Dmint) {
            let name = if k == Keyword::Mint {
                TypeKw::Mint
            } else {
                TypeKw::Dmint
            };
            let arg = if self.is(Punct::Lt) {
                self.modint_arg()
            } else {
                None
            };
            if self.is(Punct::ColonColon) {
                let segs = self.path_segs();
                return self.mk_expr(
                    lo,
                    ExprKind::Path {
                        head: PathHead::Modint { name, arg },
                        segs,
                    },
                );
            }
            let e = self.mk_expr(lo, ExprKind::TypeName { name, arg });
            self.require_call_after_type_name();
            return e;
        }
        let kind = coll_kw(k).expect("型名はスカラー・modint・コレクションのどれか");
        let args = if self.is(Punct::Lt) {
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
            args
        } else {
            Vec::new()
        };
        if self.is(Punct::LBracket) {
            return self.collection_lit(lo, kind, args);
        }
        self.unexpected(&format!("`{}` の後の `[`", kind.as_str()));
        self.mk_expr(lo, ExprKind::Error)
    }

    fn require_call_after_type_name(&mut self) {
        if !self.is(Punct::LParen) {
            let sp = self.peek_tok().span;
            let d = self
                .diag(1, sp, "型名の後には `(` が必要")
                .note("式の中の型名は `int(x)` のように呼び出しにだけ書ける");
            self.error(d);
        }
    }

    fn paren(&mut self) -> Expr {
        let lo = self.lo();
        let open = self.bump().span;
        self.push_frame(FrameKind::Paren);
        let saved = self.save_cond();
        let kind = if self.is(Punct::RParen) {
            let d = self
                .diag(18, open.to(self.peek_tok().span), "`()` は書けない")
                .note("値の無い式は無い。空のタプルも無い");
            self.error(d);
            ExprKind::Error
        } else {
            let first = self.expr();
            if self.is(Punct::Comma) {
                let mut es = vec![first];
                while self.is(Punct::Comma) {
                    let comma = self.bump_op().span;
                    if self.is(Punct::RParen) {
                        if es.len() == 1 {
                            let d = self
                                .diag(18, comma, "1 要素のタプルは書けない")
                                .help("括弧と `,` を外して値そのものを書く");
                            self.error(d);
                        }
                        break;
                    }
                    es.push(self.expr());
                }
                ExprKind::Tuple(es)
            } else {
                ExprKind::Paren(Box::new(first))
            }
        };
        self.expect_close(Closer::Paren, open);
        self.restore_cond(saved);
        self.pop_frame();
        self.mk_expr(lo, kind)
    }

    fn array(&mut self) -> Expr {
        let lo = self.lo();
        let open = self.bump().span;
        self.push_frame(FrameKind::Bracket);
        let saved = self.save_cond();
        let kind = if self.is(Punct::RBracket) {
            ExprKind::Array(Vec::new())
        } else {
            let first = self.expr();
            match self.peek() {
                TokenKind::Punct(Punct::Semi) => {
                    self.bump_op();
                    let count = self.expr();
                    ExprKind::Repeat {
                        elem: Box::new(first),
                        count: Box::new(count),
                    }
                }
                TokenKind::Kw(Keyword::For) => {
                    let clauses = self.comp_clauses();
                    ExprKind::Comprehension {
                        elem: Box::new(first),
                        clauses,
                        bare: false,
                    }
                }
                TokenKind::Punct(Punct::Comma) => {
                    self.bump_op();
                    let mut es = vec![first];
                    es.extend(self.delimited(Closer::Bracket, |p| p.expr()));
                    ExprKind::Array(es)
                }
                _ => ExprKind::Array(vec![first]),
            }
        };
        self.expect_close(Closer::Bracket, open);
        self.restore_cond(saved);
        self.pop_frame();
        self.mk_expr(lo, kind)
    }

    fn comp_clauses(&mut self) -> Vec<CompClause> {
        let mut clauses = Vec::new();
        while self.is_kw(Keyword::For) {
            let lo = self.lo();
            self.bump();
            let pat = self.for_pat(true);
            if self.is_kw(Keyword::In) {
                self.bump_op();
            } else {
                self.unexpected("`in`");
            }
            let iter = self.expr();
            let mut conds = Vec::new();
            while self.eat_kw(Keyword::If) {
                conds.push(self.expr());
            }
            let id = self.new_id(self.span_from(lo));
            clauses.push(CompClause {
                id,
                pat,
                iter,
                conds,
            });
        }
        clauses
    }

    fn collection_lit(&mut self, lo: u32, kind: CollKw, args: Vec<TypeExpr>) -> Expr {
        let open = self.bump().span;
        self.push_frame(FrameKind::Bracket);
        let saved = self.save_cond();
        let e = if self.is(Punct::RBracket) {
            if kind.is_map() {
                ExprKind::MapLit {
                    kind,
                    args,
                    entries: Vec::new(),
                }
            } else {
                ExprKind::Collection {
                    kind,
                    args,
                    elems: Vec::new(),
                }
            }
        } else {
            let first = self.expr();
            if self.is(Punct::Colon) {
                let colon = self.bump_op().span;
                let v = self.expr();
                let mut entries = vec![(first, v)];
                while self.is(Punct::Comma) {
                    self.bump_op();
                    if self.is(Punct::RBracket) {
                        break;
                    }
                    let k = self.expr();
                    if self.is(Punct::Colon) {
                        self.bump_op();
                    } else {
                        self.unexpected("`:`");
                    }
                    let v = self.expr();
                    entries.push((k, v));
                }
                if !kind.is_map() {
                    let d = self.diag(
                        1,
                        colon,
                        format!("`{}` のリテラルに `キー: 値` は書けない", kind.as_str()),
                    );
                    self.error(d);
                }
                ExprKind::MapLit {
                    kind,
                    args,
                    entries,
                }
            } else if self.is_kw(Keyword::For) {
                let sp = self.peek_tok().span;
                let d = self
                    .diag(27, sp, "内包表記は `[ ]` だけで書ける")
                    .help(format!(
                        "配列の内包表記を作ってから `{}` に入れる",
                        kind.as_str()
                    ));
                self.error(d);
                self.skip_to_closer();
                ExprKind::Collection {
                    kind,
                    args,
                    elems: vec![first],
                }
            } else {
                let mut elems = vec![first];
                if self.is(Punct::Comma) {
                    self.bump_op();
                    elems.extend(self.delimited(Closer::Bracket, |p| p.expr()));
                }
                if kind.is_map() {
                    let sp = self.spans[elems[0].id.index()];
                    let d = self.diag(
                        1,
                        sp,
                        format!("`{}` のリテラルは `キー: 値` の並び", kind.as_str()),
                    );
                    self.error(d);
                }
                ExprKind::Collection { kind, args, elems }
            }
        };
        self.expect_close(Closer::Bracket, open);
        self.restore_cond(saved);
        self.pop_frame();
        self.mk_expr(lo, e)
    }

    fn closure(&mut self) -> Expr {
        let lo = self.lo();
        let mut params = Vec::new();
        if self.is(Punct::PipePipe) {
            self.bump_op();
        } else {
            self.bump(); // |
            while !self.is(Punct::Pipe) {
                let plo = self.lo();
                let pat = match self.peek() {
                    TokenKind::Punct(Punct::LParen) | TokenKind::Underscore => self.for_pat(false),
                    _ => ForPat::Name {
                        name: self.expect_ident("クロージャの仮引数の名前"),
                        mutable: false,
                    },
                };
                let ty = if self.is(Punct::Colon) {
                    self.bump_op();
                    Some(self.ty())
                } else {
                    None
                };
                let id = self.new_id(self.span_from(plo));
                params.push(ClosureParam { id, pat, ty });
                if self.is(Punct::Comma) {
                    self.bump_op();
                } else {
                    break;
                }
            }
            if self.is(Punct::Pipe) {
                self.bump_op();
            } else {
                self.unexpected("`|`");
            }
        }
        if self.is(Punct::LBrace) {
            self.next_block_decls = true;
        }
        let body = self.expr();
        self.next_block_decls = false;
        self.mk_expr(
            lo,
            ExprKind::Closure {
                params,
                body: Box::new(body),
            },
        )
    }

    /// 条件の位置の式（7.2）。
    fn cond_expr(&mut self, is_match: bool) -> Expr {
        let saved = (self.no_struct, self.cond_match);
        self.no_struct = true;
        self.cond_match = is_match;
        self.block_hint = None;
        let e = self.expr();
        self.no_struct = saved.0;
        self.cond_match = saved.1;
        e
    }

    /// 条件の後のブロック（改行を飛ばして `{`。4.5）。
    fn cond_block(&mut self) -> Block {
        self.skip_nl();
        let hint = self.block_hint.take();
        self.block_with_hint(false, hint)
    }

    fn if_expr(&mut self) -> Expr {
        let lo = self.lo();
        self.bump(); // if
        let cond = self.cond_expr(false);
        let then = self.cond_block();
        let els = if self.is_kw(Keyword::Else) {
            self.bump();
            if self.raw_peek() == TokenKind::Kw(Keyword::If) {
                // else if の連鎖も入れ子として数える（再帰が unary を通らないため）。
                if !self.enter() {
                    self.leave();
                    None
                } else {
                    let e = self.if_expr();
                    self.leave();
                    Some(Box::new(e))
                }
            } else {
                self.skip_nl();
                let blo = self.lo();
                let b = self.block(false);
                Some(Box::new(self.mk_expr(blo, ExprKind::Block(b))))
            }
        } else {
            None
        };
        self.mk_expr(
            lo,
            ExprKind::If {
                cond: Box::new(cond),
                then,
                els,
            },
        )
    }

    fn match_expr(&mut self) -> Expr {
        let lo = self.lo();
        self.bump(); // match
        let scrut = self.cond_expr(true);
        self.block_hint = None;
        self.skip_nl();
        let mut arms = Vec::new();
        if self.is(Punct::LBrace) {
            let open = self.bump().span;
            self.push_frame(FrameKind::Arms);
            let saved = self.save_cond();
            arms = self.comma_list(|p| p.arm());
            self.expect_close(Closer::Brace, open);
            self.restore_cond(saved);
            self.pop_frame();
        } else {
            self.unexpected("`{`");
        }
        self.mk_expr(
            lo,
            ExprKind::Match {
                scrut: Box::new(scrut),
                arms,
            },
        )
    }

    fn arm(&mut self) -> Arm {
        let lo = self.lo();
        let pat = self.pattern();
        let guard = if self.eat_kw(Keyword::If) {
            Some(self.expr())
        } else {
            None
        };
        let body = if self.is(Punct::FatArrow) {
            self.bump_op();
            let e = self.expr();
            let k = self.peek();
            if k == TokenKind::Punct(Punct::Eq) {
                self.bump_op();
                let rhs = self.expr();
                let lhs = self.expr_to_place(e, false);
                ArmBody::Assign { lhs, rhs }
            } else if let Some(op) = compound_op(k) {
                self.bump_op();
                let rhs = self.expr();
                let lhs = self.expr_to_place(e, true);
                ArmBody::Compound { op, lhs, rhs }
            } else {
                ArmBody::Expr(e)
            }
        } else {
            let t = self.peek_tok();
            if t.kind == TokenKind::Punct(Punct::Eq) {
                let d = self
                    .diag(1, t.span, "`=>` が必要（`=` がある）")
                    .help("分岐の中で複数代入をするなら `{ }` で囲む（`0 => { a, b = b, a }`）");
                self.error(d);
            } else if is_binop_or_dot(t.kind)
                || matches!(
                    t.kind,
                    TokenKind::Punct(Punct::LParen | Punct::LBracket | Punct::StarStar)
                )
            {
                let d = self
                    .diag(26, t.span, "パターンに書けないもの")
                    .help("式と比べるならガードを使う（`x if x == n + 1 =>`）");
                self.error(d);
            } else {
                self.unexpected("`=>`");
            }
            ArmBody::Expr(self.error_expr_here())
        };
        let id = self.new_id(self.span_from(lo));
        Arm {
            id,
            pat,
            guard,
            body,
        }
    }

    fn loop_expr(&mut self, lo: u32, label: Option<Ident>) -> Expr {
        let kw = self.bump().kind;
        match kw {
            TokenKind::Kw(Keyword::Loop) => {
                self.skip_nl();
                let body = self.block(false);
                self.mk_expr(lo, ExprKind::Loop { label, body })
            }
            TokenKind::Kw(Keyword::While) => {
                let cond = self.cond_expr(false);
                let body = self.cond_block();
                self.mk_expr(
                    lo,
                    ExprKind::While {
                        label,
                        cond: Box::new(cond),
                        body,
                    },
                )
            }
            _ => {
                let pat = self.for_pat(true);
                if self.is_kw(Keyword::In) {
                    self.bump_op();
                } else {
                    self.unexpected("`in`");
                }
                let iter = self.cond_expr(false);
                let body = self.cond_block();
                self.mk_expr(
                    lo,
                    ExprKind::For {
                        label,
                        pat,
                        iter: Box::new(iter),
                        body,
                    },
                )
            }
        }
    }
}
