//! 定義（字句・構文 6.2・6.3、8.2）。

use super::*;

impl<'a> Parser<'a> {
    /// `fn`・`memo fn`。`in_impl` なら `impl` の中のメソッド。
    pub(super) fn fn_decl(&mut self, in_impl: bool) -> FnDecl {
        let lo = self.lo();
        let mut memo = None;
        if self.is_kw(Keyword::Memo) {
            let memo_span = self.bump().span;
            let mut m = Memo::Hash;
            if self.is(Punct::LBracket) {
                let open = self.bump().span;
                self.push_frame(FrameKind::Bracket);
                let saved = self.save_cond();
                let es = self.delimited(Closer::Bracket, |p| p.expr());
                if es.is_empty() {
                    let d = self
                        .diag(37, open.to(self.peek_tok().span), "`memo[]` の中が空")
                        .help("配列版なら `memo[N, M]` のように大きさを書く。ハッシュ版なら `memo fn`");
                    self.error(d);
                }
                self.expect_close(Closer::Bracket, open);
                self.restore_cond(saved);
                self.pop_frame();
                m = Memo::Array(es);
            }
            if in_impl {
                let d = self
                    .diag(22, memo_span, "`impl` の中の関数に `memo` は付けられない")
                    .help("メモ化するなら `impl` の外の関数にする");
                self.error(d);
            } else {
                memo = Some(m);
            }
        }
        if !self.eat_kw(Keyword::Fn) {
            self.unexpected("`fn`");
        }
        let name = self.fn_name(in_impl);
        let mut params = Vec::new();
        if self.is(Punct::LParen) {
            let open = self.bump().span;
            self.push_frame(FrameKind::Paren);
            let saved = self.save_cond();
            let mut index = 0usize;
            params = self.delimited(Closer::Paren, |p| {
                let r = p.param(in_impl, index);
                index += 1;
                r
            });
            self.expect_close(Closer::Paren, open);
            self.restore_cond(saved);
            self.pop_frame();
        } else {
            self.unexpected("`(`");
        }
        let ret = if self.is(Punct::Arrow) {
            self.bump_op();
            Some(self.ty())
        } else {
            None
        };
        self.skip_nl();
        let body = self.block(true);
        let id = self.new_id(self.span_from(lo));
        FnDecl {
            id,
            name,
            memo,
            params,
            ret,
            body,
        }
    }

    fn fn_name(&mut self, in_impl: bool) -> FnName {
        let t = self.peek_tok();
        match t.kind {
            TokenKind::Ident(s) => {
                self.bump();
                FnName::Ident(self.ident_from(s, t.span))
            }
            TokenKind::Punct(p) => {
                let op = match p {
                    Punct::Plus => Some(OverloadOp::Add),
                    Punct::Minus => Some(OverloadOp::Sub),
                    Punct::Star => Some(OverloadOp::Mul),
                    Punct::Slash => Some(OverloadOp::Div),
                    Punct::Percent => Some(OverloadOp::Rem),
                    Punct::EqEq => Some(OverloadOp::Eq),
                    Punct::Lt => Some(OverloadOp::Lt),
                    _ => None,
                };
                let is_operator = op.is_some()
                    || !matches!(
                        p,
                        Punct::LParen
                            | Punct::RParen
                            | Punct::LBracket
                            | Punct::RBracket
                            | Punct::LBrace
                            | Punct::RBrace
                            | Punct::Comma
                            | Punct::Semi
                            | Punct::Colon
                            | Punct::ColonColon
                            | Punct::Dot
                            | Punct::At
                    );
                if !is_operator {
                    self.unexpected("関数名");
                    return FnName::Ident(self.error_ident());
                }
                self.bump();
                match op {
                    Some(op) if in_impl => FnName::Op(op),
                    _ => {
                        let msg = if op.is_some() {
                            "演算子の定義は `impl` の中にだけ書ける"
                        } else {
                            "この演算子は定義できない"
                        };
                        let d = self
                            .diag(20, t.span, msg)
                            .note("定義できる演算子は + - * / % == < で、impl の中に書く");
                        self.error(d);
                        FnName::Op(op.unwrap_or(OverloadOp::Add))
                    }
                }
            }
            _ => {
                self.unexpected("関数名");
                FnName::Ident(self.error_ident())
            }
        }
    }

    fn param(&mut self, in_impl: bool, index: usize) -> Param {
        let lo = self.lo();
        // self と ref self
        let is_self = self.is_kw(Keyword::SelfKw)
            || (self.is_kw(Keyword::Ref) && self.peek_n(1) == TokenKind::Kw(Keyword::SelfKw));
        if is_self {
            let by_ref = self.eat_kw(Keyword::Ref);
            self.bump(); // self
            if !in_impl || index != 0 {
                let d = self.diag(
                    21,
                    self.span_from(lo),
                    "`self` は impl の中の関数の最初の仮引数にだけ書ける",
                );
                self.error(d);
            }
            let id = self.new_id(self.span_from(lo));
            return Param {
                id,
                kind: ParamKind::SelfParam { by_ref },
            };
        }
        let mode = if self.eat_kw(Keyword::Mut) {
            PassMode::Mut
        } else if self.eat_kw(Keyword::Ref) {
            PassMode::Ref
        } else {
            PassMode::Plain
        };
        let name = self.expect_ident("仮引数の名前");
        let ty = if self.is(Punct::Colon) {
            self.bump_op();
            Some(self.ty())
        } else {
            None
        };
        let default = if self.is(Punct::Eq) {
            self.bump_op();
            Some(self.expr())
        } else {
            None
        };
        let id = self.new_id(self.span_from(lo));
        Param {
            id,
            kind: ParamKind::Named {
                mode,
                name,
                ty,
                default,
            },
        }
    }

    /// `const`・`struct`・`enum`・`impl`・`testcases`。
    pub(super) fn top_item(&mut self) -> ItemKind {
        match self.bump().kind {
            TokenKind::Kw(Keyword::Const) => {
                let name = self.expect_ident("定数の名前");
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
                ItemKind::Const { name, ty, value }
            }
            TokenKind::Kw(Keyword::Struct) => {
                let name = self.expect_ident("構造体の名前");
                let params = self.type_params();
                self.skip_nl();
                let fields = self.braced_comma_list(|p| {
                    let lo = p.lo();
                    let name = p.expect_ident("フィールドの名前");
                    let ty = if p.is(Punct::Colon) {
                        p.bump_op();
                        p.ty()
                    } else {
                        let sp = p.peek_tok().span;
                        let d = p
                            .diag(1, sp, "フィールドの型が必要")
                            .help("`x: int` のように書く");
                        p.error(d);
                        let id = p.new_id(sp.shrink_to_lo());
                        TypeExpr {
                            id,
                            kind: TypeExprKind::Error,
                        }
                    };
                    let id = p.new_id(p.span_from(lo));
                    Field { id, name, ty }
                });
                ItemKind::Struct {
                    name,
                    params,
                    fields,
                }
            }
            TokenKind::Kw(Keyword::Enum) => {
                let name = self.expect_ident("列挙型の名前");
                self.skip_nl();
                let variants = self.braced_comma_list(|p| p.expect_ident("列挙子の名前"));
                ItemKind::Enum { name, variants }
            }
            TokenKind::Kw(Keyword::Impl) => {
                let target = self.expect_ident("構造体の名前");
                let params = self.type_params();
                self.skip_nl();
                let methods = self.impl_body();
                ItemKind::Impl {
                    target,
                    params,
                    methods,
                }
            }
            TokenKind::Kw(Keyword::Testcases) => {
                let mut count = None;
                if self.is(Punct::LParen) {
                    let open = self.bump().span;
                    self.push_frame(FrameKind::Paren);
                    let saved = self.save_cond();
                    count = Some(self.expr());
                    self.expect_close(Closer::Paren, open);
                    self.restore_cond(saved);
                    self.pop_frame();
                }
                self.skip_nl();
                let body = self.block(true);
                ItemKind::Testcases { count, body }
            }
            _ => unreachable!("top_item は定義のキーワードで始まる"),
        }
    }

    pub(super) fn sample_item(&mut self) -> ItemKind {
        self.bump(); // sample
        let input = match self.bump().kind {
            TokenKind::Str(s) => s,
            _ => unreachable!("sample の直後は STR"),
        };
        let mut output = input;
        if self.is(Punct::Arrow) {
            self.bump_op();
            match self.peek() {
                TokenKind::Str(s) => {
                    self.bump();
                    output = s;
                }
                _ => self.unexpected("期待する出力の文字列"),
            }
        } else {
            self.unexpected("`->` と期待する出力");
        }
        ItemKind::Sample { input, output }
    }

    /// `{ comma_list(X) }`（6.1）。`struct`・`enum` の定義の中。
    fn braced_comma_list<T>(&mut self, f: impl FnMut(&mut Self) -> T) -> Vec<T> {
        if !self.is(Punct::LBrace) {
            self.unexpected("`{`");
            return Vec::new();
        }
        let open = self.bump().span;
        self.push_frame(FrameKind::Body);
        let saved = self.save_cond();
        let items = self.comma_list(f);
        self.expect_close(Closer::Brace, open);
        self.restore_cond(saved);
        self.pop_frame();
        items
    }

    /// `comma_list(X)`：`,` か改行で区切る並び。先頭の `,` と連続する `,` は P0001、
    /// 末尾の `,` は 1 つだけ書ける（6.1）。区切りのモードの中で、開き括弧の後に呼ぶ。
    pub(super) fn comma_list<T>(&mut self, mut f: impl FnMut(&mut Self) -> T) -> Vec<T> {
        let mut items = Vec::new();
        loop {
            while self.peek() == TokenKind::Newline {
                self.bump();
            }
            let k = self.peek();
            if k == TokenKind::Eof || closer_of(k).is_some() {
                break;
            }
            if k == TokenKind::Punct(Punct::Comma) {
                let sp = self.peek_tok().span;
                let msg = if items.is_empty() {
                    "先頭に `,` は書けない"
                } else {
                    "`,` が続いている"
                };
                let d = self.diag(1, sp, msg);
                self.error(d);
                self.bump();
                continue;
            }
            let start = self.pos;
            items.push(f(self));
            match self.peek() {
                TokenKind::Punct(Punct::Comma) => {
                    self.bump();
                }
                TokenKind::Newline => {}
                k if k == TokenKind::Eof || closer_of(k).is_some() => break,
                _ => {
                    self.unexpected("`,` か改行");
                    self.skip(true);
                    if self.is(Punct::Comma) {
                        self.bump();
                    }
                }
            }
            if self.pos == start && !self.aborted {
                self.bump();
            }
        }
        items
    }

    /// `impl` の中：`fn` の並び（区切りのモード）。各メソッドを 1 つの文として扱う。
    fn impl_body(&mut self) -> Vec<FnDecl> {
        if !self.is(Punct::LBrace) {
            self.unexpected("`{`");
            return Vec::new();
        }
        let open = self.bump().span;
        self.push_frame(FrameKind::Body);
        let saved = self.save_cond();
        let mut methods = Vec::new();
        loop {
            while matches!(
                self.peek(),
                TokenKind::Newline | TokenKind::Punct(Punct::Semi)
            ) {
                self.bump();
            }
            let k = self.peek();
            if k == TokenKind::Eof || closer_of(k).is_some() {
                break;
            }
            let start = self.pos;
            self.begin_stmt(false);
            if matches!(k, TokenKind::Kw(Keyword::Fn | Keyword::Memo)) {
                methods.push(self.fn_decl(true));
            } else {
                self.unexpected("`impl` の中には `fn`");
            }
            if self.stmt_errored() {
                self.skip(false);
            } else if !matches!(
                self.peek(),
                TokenKind::Newline | TokenKind::Punct(Punct::Semi) | TokenKind::Eof
            ) && closer_of(self.peek()).is_none()
            {
                let sp = self.peek_tok().span;
                let d = self
                    .diag(4, sp, "文の区切りが無い")
                    .help("改行か `;` で区切る");
                self.error(d);
            }
            self.end_stmt();
            if self.pos == start && !self.aborted {
                self.bump();
            }
        }
        self.expect_close(Closer::Brace, open);
        self.restore_cond(saved);
        self.pop_frame();
        methods
    }

    /// `( )`・`[ ]` の中の `,` 区切りの並び。開き括弧を読んで枠を積んだ後に呼び、
    /// 閉じ括弧の前で止まる（閉じ括弧は呼ぶ側が読む）。末尾の `,` は書ける。
    pub(super) fn delimited<T>(
        &mut self,
        closer: Closer,
        mut f: impl FnMut(&mut Self) -> T,
    ) -> Vec<T> {
        let mut items = Vec::new();
        loop {
            let k = self.peek();
            if k == TokenKind::Eof || closer_of(k).is_some() {
                break;
            }
            let start = self.pos;
            items.push(f(self));
            let k = self.peek();
            if k == TokenKind::Punct(Punct::Comma) {
                self.bump_op();
            } else if k == TokenKind::Eof || closer_of(k).is_some() {
                break;
            } else {
                self.unexpected(&format!("`,` か `{}`", closer.as_str()));
                self.skip(true);
                if self.is(Punct::Comma) {
                    self.bump_op();
                } else {
                    break;
                }
            }
            if self.pos == start && !self.aborted {
                self.bump();
            }
        }
        items
    }
}
