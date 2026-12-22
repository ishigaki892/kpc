//! 文（字句・構文 6.4、7.7、8.3、8.4）。

use super::*;

impl<'a> Parser<'a> {
    /// 文 1 つ（最上位では項目 1 つ）。
    pub(super) fn stmt_or_item(&mut self, top: bool, decls_ok: &mut bool) -> Entry {
        let t = self.peek_tok();
        let is_decl = matches!(t.kind, TokenKind::Kw(Keyword::Nonlocal | Keyword::Global));
        if !is_decl {
            *decls_ok = false;
        }
        match t.kind {
            TokenKind::Kw(Keyword::Let) => Entry::Stmt(self.let_stmt()),
            TokenKind::Kw(Keyword::Nonlocal | Keyword::Global) => {
                if !*decls_ok {
                    let kw = if t.kind == TokenKind::Kw(Keyword::Nonlocal) {
                        "nonlocal"
                    } else {
                        "global"
                    };
                    let d = self
                        .diag(
                            15,
                            t.span,
                            format!(
                                "`{kw}` は関数・クロージャ・testcases の本体の先頭にだけ書ける"
                            ),
                        )
                        .help("本体の先頭（ほかの文より前）へ移す");
                    self.error(d);
                }
                Entry::Stmt(self.decl_stmt())
            }
            TokenKind::Kw(Keyword::Read) => Entry::Stmt(self.read_stmt()),
            TokenKind::Kw(Keyword::Fn | Keyword::Memo) => {
                let f = self.fn_decl(false);
                if top {
                    Entry::Item(ItemKind::Fn(f))
                } else {
                    Entry::Stmt(StmtKind::Fn(f))
                }
            }
            TokenKind::Kw(
                Keyword::Const
                | Keyword::Struct
                | Keyword::Enum
                | Keyword::Impl
                | Keyword::Testcases,
            ) => {
                self.top_only(top, t.span);
                Entry::Item(self.top_item())
            }
            TokenKind::Punct(Punct::At) => self.setting_entry(top),
            TokenKind::Ident(s) if s == self.names.mod_ && self.mod_is_setting() => {
                self.setting_entry(top)
            }
            TokenKind::Ident(s)
                if s == self.names.sample
                    && matches!(self.toks[self.peek_index() + 1].kind, TokenKind::Str(_)) =>
            {
                self.top_only(top, t.span);
                Entry::Item(self.sample_item())
            }
            TokenKind::Ident(s)
                if (s == self.names.gen_ || s == self.names.brute) && self.next_is_brace() =>
            {
                self.top_only(top, t.span);
                self.bump();
                self.skip_nl();
                let body = self.block(false);
                Entry::Item(if s == self.names.gen_ {
                    ItemKind::Gen(body)
                } else {
                    ItemKind::Brute(body)
                })
            }
            // `watch x`：同じ行の次が識別子のときだけ（`watch = 1`・`watch(x)` は普通の名前）
            TokenKind::Ident(s)
                if s == self.names.watch
                    && matches!(self.toks[self.peek_index() + 1].kind, TokenKind::Ident(_)) =>
            {
                Entry::Stmt(self.watch_stmt())
            }
            TokenKind::Ident(_) if self.peek_n(1) == TokenKind::Punct(Punct::Colon) => {
                Entry::Stmt(self.annot_assign())
            }
            _ => Entry::Stmt(self.expr_or_assign(top)),
        }
    }

    /// 最上位にしか書けない項目をブロックの中に書いた（P0016）。
    fn top_only(&mut self, top: bool, span: Span) {
        if !top {
            let d = self
                .diag(16, span, "この項目は最上位にしか書けない")
                .help("関数の外（ファイルの最上位）へ移す。`const` なら `let` か普通の変数にする");
            self.error(d);
        }
    }

    /// `mod` の直後が同じ行の `INT` か `IDENT`（6.2）。
    fn mod_is_setting(&self) -> bool {
        matches!(
            self.toks[self.peek_index() + 1].kind,
            TokenKind::Int(_) | TokenKind::Ident(_)
        )
    }

    /// 次のトークンの後（改行を 1 つ飛ばして）が `{` か。
    fn next_is_brace(&self) -> bool {
        let mut i = self.peek_index() + 1;
        if self.toks[i].kind == TokenKind::Newline {
            i += 1;
        }
        self.toks[i].kind == TokenKind::Punct(Punct::LBrace)
    }

    fn setting_entry(&mut self, top: bool) -> Entry {
        let t = self.peek_tok();
        if !top {
            self.top_only(false, t.span);
        } else if self.seen_top_item {
            let d = self
                .diag(17, t.span, "設定はファイルの先頭にだけ書ける")
                .help("ファイルの先頭（ほかの項目より前）へ移す");
            self.error(d);
        }
        Entry::Item(ItemKind::Setting(self.setting()))
    }

    fn setting(&mut self) -> Setting {
        if self.eat(Punct::At) {
            let name = match self.peek_tok() {
                Token {
                    kind: TokenKind::Ident(s),
                    span,
                } => {
                    self.bump();
                    self.ident_from(s, span)
                }
                Token {
                    kind: TokenKind::Kw(k),
                    span,
                } => {
                    self.bump();
                    self.ident_from(k.sym(), span)
                }
                _ => {
                    self.unexpected("設定の名前");
                    self.error_ident()
                }
            };
            let value = match self.raw_peek() {
                TokenKind::Int(v) => {
                    self.bump();
                    Some(Lit::Int(v))
                }
                TokenKind::Float(s) => {
                    self.bump();
                    Some(Lit::Float(s))
                }
                TokenKind::Str(s) => {
                    self.bump();
                    Some(Lit::Str(s))
                }
                _ => None,
            };
            Setting::Attr { name, value }
        } else {
            self.bump(); // mod
            Setting::Mod(self.expr())
        }
    }

    fn let_stmt(&mut self) -> StmtKind {
        self.bump(); // let
        let many = match self.peek() {
            TokenKind::Punct(Punct::LParen) | TokenKind::Underscore => true,
            TokenKind::Ident(_) => self.peek_n(1) == TokenKind::Punct(Punct::Comma),
            _ => false,
        };
        if many {
            return self.let_many();
        }
        let name = self.expect_ident("変数名");
        let ty = if self.is(Punct::Colon) {
            self.bump_op();
            Some(self.ty())
        } else {
            None
        };
        let value = if self.is(Punct::Eq) {
            self.bump_op();
            self.expr()
        } else {
            self.unexpected("`=`");
            self.error_expr_here()
        };
        StmtKind::Let { name, ty, value }
    }

    /// `let (a, b) = v`・`let a, b = 1, 2`（`let` は読んだ後）。
    fn let_many(&mut self) -> StmtKind {
        let mut exprs = vec![self.expr()];
        while self.is(Punct::Comma) {
            self.bump_op();
            exprs.push(self.expr());
        }
        let ty = self.is(Punct::Colon).then(|| {
            self.bump_op();
            self.ty()
        });
        let rhs = if self.is(Punct::Eq) {
            self.bump_op();
            self.assign_rhs(&exprs)
        } else {
            self.unexpected("`=`");
            vec![self.error_expr_here()]
        };
        let lhs: Vec<Place> = exprs
            .into_iter()
            .map(|e| self.expr_to_place(e, false))
            .collect();
        for p in &lhs {
            self.let_place(p);
        }
        StmtKind::LetMany { lhs, ty, rhs }
    }

    /// `let` の左辺は新しい変数の名前と `_`、それらのタプルだけ（P0034）。
    fn let_place(&mut self, p: &Place) {
        match &p.kind {
            PlaceKind::Name(_) | PlaceKind::Wild | PlaceKind::Error => {}
            PlaceKind::Tuple(ps) => ps.iter().for_each(|q| self.let_place(q)),
            PlaceKind::Index { .. } | PlaceKind::Field { .. } | PlaceKind::TupleIndex { .. } => {
                let d = self
                    .diag(
                        34,
                        self.spans[p.id.index()],
                        "`let` の左辺には新しい変数の名前だけを書く",
                    )
                    .help("要素やフィールドに代入するなら `let` を外す");
                self.error(d);
            }
        }
    }

    /// `=` の後の右辺。左辺の数と合わなければ P0028（7.7）。
    fn assign_rhs(&mut self, lhs: &[Expr]) -> Vec<Expr> {
        let mut rhs = vec![self.expr()];
        while self.is(Punct::Comma) {
            self.bump_op();
            rhs.push(self.expr());
        }
        let (n, m) = (lhs.len(), rhs.len());
        if m >= 2 && n != m {
            let sp = rhs[0].id;
            let span = self.spans[sp.index()].to(self.spans[rhs[m - 1].id.index()]);
            let d = if n == 1 {
                self.diag(28, span, "左辺が 1 つで右辺が複数ある")
                    .help("タプルを入れるなら右辺を括弧で囲む（`x = (1, 2)`）")
            } else {
                self.diag(28, span, format!("左辺が {n} つで右辺が {m} つある"))
            };
            self.error(d);
        }
        rhs
    }

    pub(super) fn expect_ident(&mut self, what: &str) -> Ident {
        match self.peek_tok() {
            Token {
                kind: TokenKind::Ident(s),
                span,
            } => {
                self.bump();
                self.ident_from(s, span)
            }
            _ => {
                self.unexpected(what);
                self.error_ident()
            }
        }
    }

    fn decl_stmt(&mut self) -> StmtKind {
        let global = self.bump().kind == TokenKind::Kw(Keyword::Global);
        let mut names = vec![self.expect_ident("変数名")];
        while self.is(Punct::Comma) {
            self.bump_op();
            names.push(self.expect_ident("変数名"));
        }
        if global {
            StmtKind::Global(names)
        } else {
            StmtKind::Nonlocal(names)
        }
    }

    fn watch_stmt(&mut self) -> StmtKind {
        self.bump(); // watch
        let mut items = Vec::new();
        loop {
            let lo = self.lo();
            let name = self.expect_ident("変数名");
            let var = Expr {
                id: self.new_id(self.span_from(lo)),
                kind: ExprKind::Name(name),
            };
            let next = self.toks[self.peek_index()];
            if let TokenKind::Punct(Punct::LBracket | Punct::LParen | Punct::Dot) = next.kind {
                self.error(
                    Diagnostic::new(code(38), next.span, "`watch` に書けるのは変数の名前だけ")
                        .help("変数の全体を `watch` するか、見たい値を変数に入れる"),
                );
            }
            let view = (self.peek() == TokenKind::Ident(self.names.as_)).then(|| {
                self.bump();
                self.expect_ident("見せ方の名前（`list`・`grid`・`graph`・`tree`・`heap`）")
            });
            let id = self.new_id(self.span_from(lo));
            items.push(WatchItem { id, var, view });
            if !self.is(Punct::Comma) {
                return StmtKind::Watch(items);
            }
            self.bump_op();
        }
    }

    fn read_stmt(&mut self) -> StmtKind {
        self.bump(); // read
        let mut items = Vec::new();
        loop {
            let lo = self.lo();
            let name = self.expect_ident("読み込む変数の名前");
            let ty = if self.is(Punct::Colon) {
                self.bump_op();
                self.read_type()
            } else {
                self.unexpected("`:` と型");
                let id = self.new_id(self.peek_tok().span.shrink_to_lo());
                ReadType {
                    id,
                    kind: ReadTypeKind::Error,
                }
            };
            let id = self.new_id(self.span_from(lo));
            items.push(ReadItem { id, name, ty });
            if self.is(Punct::Comma) {
                self.bump_op();
            } else {
                break;
            }
        }
        StmtKind::Read(items)
    }

    fn annot_assign(&mut self) -> StmtKind {
        let t = self.bump();
        let TokenKind::Ident(sym) = t.kind else {
            unreachable!("annot_assign は IDENT で始まる")
        };
        let name = self.ident_from(sym, t.span);
        self.bump_op(); // :
        let ty = self.ty();
        let value = if self.is(Punct::Eq) {
            self.bump_op();
            self.expr()
        } else {
            let sp = self.peek_tok().span;
            let d = self
                .diag(1, sp, "型注釈の後に `=` が必要")
                .help("型注釈だけの宣言は書けない。`x: int = 0` のように初期値を書く");
            self.error(d);
            self.error_expr_here()
        };
        StmtKind::AnnotAssign { name, ty, value }
    }

    /// 代入か式文（7.7 の 2）。
    fn expr_or_assign(&mut self, top: bool) -> StmtKind {
        let first_tok = self.peek_tok();
        let line_start = self.at_line_start();
        let lo = first_tok.span.lo;
        let mut exprs = vec![self.expr()];
        while self.is(Punct::Comma) {
            self.bump_op();
            exprs.push(self.expr());
        }
        let k = self.peek();
        if k == TokenKind::Punct(Punct::Eq) {
            self.bump_op();
            let rhs = self.assign_rhs(&exprs);
            let lhs = exprs
                .into_iter()
                .map(|e| self.expr_to_place(e, false))
                .collect();
            return StmtKind::Assign { lhs, rhs };
        }
        if let Some(op) = compound_op(k) {
            let op_span = self.bump_op().span;
            let rhs = self.expr();
            if exprs.len() > 1 {
                let d = self
                    .diag(29, op_span, "複合代入の左辺は 1 つだけ")
                    .help("1 つずつ書く（`a += 1; b += 1`）");
                self.error(d);
            }
            let first = exprs.into_iter().next().expect("式が 1 つ以上");
            let lhs = self.expr_to_place(first, true);
            return StmtKind::Compound { op, lhs, rhs };
        }
        // 式文
        if exprs.len() > 1 {
            let span = self.span_from(lo);
            let d = self
                .diag(1, span, "`,` で区切った式だけの文は書けない")
                .help("代入なら `=` を書く。タプルなら括弧で囲む");
            self.error(d);
        }
        let expr = exprs.into_iter().next().expect("式が 1 つ以上");
        let semi = self.raw_peek() == TokenKind::Punct(Punct::Semi);
        let is_tail = !top && !semi && self.at_block_end();
        if !is_tail {
            if matches!(expr.kind, ExprKind::Closure { .. }) {
                let mut d = self.diag(
                    31,
                    self.spans[expr.id.index()],
                    "値を使わないクロージャの文は書けない",
                );
                if line_start && first_tok.kind == TokenKind::Punct(Punct::PipePipe) {
                    d = d.help("前の行に続けるなら行末に `||` を置く");
                }
                self.error(d);
            }
            if !semi && line_start && first_tok.kind == TokenKind::Punct(Punct::Minus) {
                let d = self
                    .diag(
                        1001,
                        first_tok.span,
                        "行頭の `-` で始まる文の値が使われない",
                    )
                    .help("前の行に続けるなら行末に `-` を置く");
                self.warn(d);
            }
        }
        StmtKind::Expr { expr, semi }
    }

    /// 今の位置がブロックの終わり（同じ行か次の行の `}`）か。
    fn at_block_end(&self) -> bool {
        let mut i = self.pos;
        if self.toks[i].kind == TokenKind::Newline {
            i += 1;
        }
        self.toks[i].kind == TokenKind::Punct(Punct::RBrace)
    }

    /// 読んだ式を左辺に作り直す（8.4）。番号は元の式のものを使う。
    pub(super) fn expr_to_place(&mut self, e: Expr, compound: bool) -> Place {
        let id = e.id;
        let kind = match e.kind {
            ExprKind::Name(n) => PlaceKind::Name(n),
            ExprKind::Index { base, index } => PlaceKind::Index { base, index },
            ExprKind::Field { base, name } => PlaceKind::Field { base, name },
            ExprKind::TupleIndex { base, index } => PlaceKind::TupleIndex { base, index },
            ExprKind::Paren(inner) => return self.expr_to_place(*inner, compound),
            ExprKind::Tuple(es) => {
                if compound {
                    self.compound_lhs_error(id);
                    return Place {
                        id,
                        kind: PlaceKind::Error,
                    };
                }
                let ps = es
                    .into_iter()
                    .map(|e| self.expr_to_place(e, false))
                    .collect();
                PlaceKind::Tuple(ps)
            }
            ExprKind::Underscore => {
                if compound {
                    self.compound_lhs_error(id);
                    PlaceKind::Error
                } else {
                    PlaceKind::Wild
                }
            }
            ExprKind::Slice { .. } => {
                let d = self
                    .diag(30, self.spans[id.index()], "スライスには代入できない")
                    .note("スライスはコピーなので、書き換えても元の配列は変わらない");
                self.error(d);
                PlaceKind::Error
            }
            ExprKind::Error => PlaceKind::Error,
            _ => {
                let d = self.diag(5, self.spans[id.index()], "代入の左辺にできない式");
                self.error(d);
                PlaceKind::Error
            }
        };
        Place { id, kind }
    }

    fn compound_lhs_error(&mut self, id: NodeId) {
        let d = self.diag(
            29,
            self.spans[id.index()],
            "複合代入の左辺にタプルや `_` は書けない",
        );
        self.error(d);
    }

    // ================================================================
    // 7.2 の 2〜4：条件の後のブロックの先頭が `IDENT :` のとき
    // ================================================================

    /// ブロックの最初の文が `IDENT : 型 = 式` として読めないなら P0010 を出して true。
    /// 3（型の直後で文が終わる）は普通に読んで P0001 にするので false を返す。
    pub(super) fn struct_lit_in_cond_block(&mut self, name: Span) -> bool {
        if !(matches!(self.peek(), TokenKind::Ident(_))
            && self.peek_n(1) == TokenKind::Punct(Punct::Colon))
        {
            return false;
        }
        let colon = self.sig(self.peek_index() + 1);
        let after = self.scan_type(colon + 1);
        let bare_named = match after {
            Some(r) if r.next == ScanNext::Eq => return false,
            Some(r) if r.next == ScanNext::End && !r.bare_named => return false,
            Some(r) => r.bare_named,
            None => false,
        };
        let end = self.matching_brace_end(name);
        let mut d = self
            .diag(
                10,
                name.to(end),
                "条件の中に構造体リテラルはそのまま書けない",
            )
            .help("構造体リテラルなら括弧で囲む（`(P { x: 1 })`）");
        if bare_named {
            d = d.note("型注釈のつもりなら `=` が必要");
        }
        self.error(d);
        true
    }

    /// `name` の直後の `{` に対応する `}` の終わり（無ければ今の位置）。
    fn matching_brace_end(&self, name: Span) -> Span {
        let Some(start) = self.toks.iter().position(|t| t.span.lo >= name.hi) else {
            return name;
        };
        let mut depth = 0i32;
        for t in &self.toks[start..] {
            if opener_of(t.kind).is_some() {
                depth += 1;
            } else if closer_of(t.kind).is_some() {
                depth -= 1;
                if depth <= 0 {
                    return t.span;
                }
            } else if t.kind == TokenKind::Eof {
                return t.span;
            }
        }
        name
    }

    /// 生のトークン列の `i` から型として読めるかを、読まずに調べる（7.2 の 3・4 の判定）。
    pub(super) fn scan_type(&self, i: usize) -> Option<ScanResult> {
        // `>>`・`>=`・`>>=` を割ってから調べる。
        let mut syms = Vec::new();
        let mut depth = 0i32;
        let mut j = i;
        loop {
            let k = self.toks[j].kind;
            match k {
                TokenKind::Newline if depth == 0 => {
                    syms.push(ScanSym::End);
                    break;
                }
                TokenKind::Newline => {}
                TokenKind::Eof | TokenKind::Punct(Punct::Semi) => {
                    syms.push(ScanSym::End);
                    break;
                }
                TokenKind::Punct(Punct::RBrace) if depth == 0 => {
                    syms.push(ScanSym::End);
                    break;
                }
                TokenKind::Punct(Punct::Shr) => syms.extend([ScanSym::Gt, ScanSym::Gt]),
                TokenKind::Punct(Punct::Ge) => syms.extend([ScanSym::Gt, ScanSym::Eq]),
                TokenKind::Punct(Punct::ShrEq) => {
                    syms.extend([ScanSym::Gt, ScanSym::Gt, ScanSym::Eq])
                }
                TokenKind::Punct(p) => {
                    let s = match p {
                        Punct::Lt => ScanSym::Lt,
                        Punct::Gt => ScanSym::Gt,
                        Punct::LBracket => {
                            depth += 1;
                            ScanSym::LBracket
                        }
                        Punct::RBracket => {
                            depth -= 1;
                            ScanSym::RBracket
                        }
                        Punct::LParen => {
                            depth += 1;
                            ScanSym::LParen
                        }
                        Punct::RParen => {
                            depth -= 1;
                            ScanSym::RParen
                        }
                        Punct::Comma => ScanSym::Comma,
                        Punct::Eq => ScanSym::Eq,
                        _ => ScanSym::Other,
                    };
                    syms.push(s);
                }
                TokenKind::Kw(kw) => syms.push(ScanSym::Kw(kw)),
                TokenKind::Ident(_) => syms.push(ScanSym::Ident),
                TokenKind::Int(_) => syms.push(ScanSym::Int),
                _ => syms.push(ScanSym::Other),
            }
            j += 1;
            if syms.len() > 512 {
                return None;
            }
        }
        let mut sc = Scanner { syms: &syms, i: 0 };
        let bare_named = matches!(syms.first(), Some(ScanSym::Ident));
        sc.ty()?;
        let next = match syms.get(sc.i) {
            Some(ScanSym::Eq) => ScanNext::Eq,
            Some(ScanSym::End) => ScanNext::End,
            _ => ScanNext::Other,
        };
        Some(ScanResult { next, bare_named })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ScanNext {
    Eq,
    End,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ScanResult {
    pub next: ScanNext,
    /// 型が構造体名（IDENT）だけか。
    pub bare_named: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ScanSym {
    Kw(Keyword),
    Ident,
    Int,
    Lt,
    Gt,
    LBracket,
    RBracket,
    LParen,
    RParen,
    Comma,
    Eq,
    End,
    Other,
}

struct Scanner<'s> {
    syms: &'s [ScanSym],
    i: usize,
}

impl Scanner<'_> {
    fn peek(&self) -> ScanSym {
        self.syms.get(self.i).copied().unwrap_or(ScanSym::End)
    }

    fn expect(&mut self, s: ScanSym) -> Option<()> {
        if self.peek() == s {
            self.i += 1;
            Some(())
        } else {
            None
        }
    }

    fn ty(&mut self) -> Option<()> {
        match self.peek() {
            ScanSym::Kw(
                Keyword::Int
                | Keyword::I128
                | Keyword::Float
                | Keyword::F80
                | Keyword::Bool
                | Keyword::Char
                | Keyword::Str
                | Keyword::Range,
            ) => {
                self.i += 1;
            }
            ScanSym::Kw(Keyword::Mint | Keyword::Dmint) => {
                self.i += 1;
                if self.peek() == ScanSym::Lt {
                    self.i += 1;
                    match self.peek() {
                        ScanSym::Int | ScanSym::Ident => self.i += 1,
                        _ => return None,
                    }
                    self.expect(ScanSym::Gt)?;
                }
            }
            ScanSym::Kw(k) if k.is_type_name() => {
                // コレクション
                self.i += 1;
                self.expect(ScanSym::Lt)?;
                self.ty()?;
                if self.peek() == ScanSym::Comma {
                    self.i += 1;
                    self.ty()?;
                }
                self.expect(ScanSym::Gt)?;
            }
            ScanSym::LBracket => {
                self.i += 1;
                self.ty()?;
                self.expect(ScanSym::RBracket)?;
            }
            ScanSym::LParen => {
                self.i += 1;
                self.ty()?;
                self.expect(ScanSym::Comma)?;
                self.ty()?;
                while self.peek() == ScanSym::Comma {
                    self.i += 1;
                    if self.peek() == ScanSym::RParen {
                        break;
                    }
                    self.ty()?;
                }
                self.expect(ScanSym::RParen)?;
            }
            ScanSym::Ident => self.i += 1,
            _ => return None,
        }
        Some(())
    }
}
