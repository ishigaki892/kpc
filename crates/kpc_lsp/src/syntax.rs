//! 構文だけで答える機能（LSP 6.4・7.6・7.7・7.8 の字句の部分）。
//!
//! どれも回復した AST とトークン列から作るので、構文エラーのある版でも今の版で答える。

use crate::analysis::Snapshot;
use crate::line_index::LineIndex;
use kpc_base::Span;
use kpc_syntax::ast::*;
use kpc_syntax::visit::{self, Visitor};
use kpc_syntax::{Keyword, Punct, TokenKind};
use lsp_types as lt;

// ---------------------------------------------------------------------------
// 定義の木（6.4）とアウトライン（7.6）

/// 定義の木の節。子の範囲は必ず親の範囲に収める。
#[derive(Clone, Debug)]
pub struct DefNode {
    pub name: String,
    pub kind: lt::SymbolKind,
    pub detail: Option<String>,
    /// 定義全体の範囲。
    pub span: Span,
    /// 名前の範囲（名前の無いものは定義の頭）。
    pub name_span: Span,
    pub children: Vec<DefNode>,
}

/// 書かれたままの綴り（空白の並びは 1 つにまとめる）。
fn text_of(src: &[u8], s: Span) -> String {
    let t = String::from_utf8_lossy(&src[s.lo as usize..s.hi as usize]).into_owned();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct Defs<'a> {
    ast: &'a Ast,
    src: &'a [u8],
    interner: &'a kpc_base::Interner,
}

impl Defs<'_> {
    fn span(&self, id: NodeId) -> Span {
        self.ast.span(id)
    }

    fn name(&self, i: &Ident) -> String {
        self.interner.resolve(i.sym).to_string()
    }

    /// 関数の節。`detail` は名前の後ろから本体の前までの綴り（`(x, ref a: [int]) -> int`）。
    fn func(&self, f: &FnDecl, method: bool) -> DefNode {
        let span = self.span(f.id);
        let (name, name_span) = match f.name {
            FnName::Ident(i) => (self.name(&i), self.span(i.id)),
            FnName::Op(op) => (op.as_str().to_string(), Span::new(span.lo, span.lo)),
        };
        let body = self.span(f.body.id);
        let sig_lo = if name_span.hi > span.lo {
            name_span.hi
        } else {
            span.lo
        };
        let mut detail = text_of(self.src, Span::new(sig_lo, body.lo.max(sig_lo)));
        if matches!(f.name, FnName::Op(_)) {
            // `fn +(self, o)` の `fn +` を除く。
            if let Some(p) = detail.find('(') {
                detail = detail[p..].to_string();
            }
        }
        if f.memo.is_some() {
            detail = format!("memo {detail}");
        }
        DefNode {
            name,
            kind: if matches!(f.name, FnName::Op(_)) {
                lt::SymbolKind::OPERATOR
            } else if method {
                lt::SymbolKind::METHOD
            } else {
                lt::SymbolKind::FUNCTION
            },
            detail: Some(detail),
            span,
            name_span,
            children: self.nested_fns(&f.body),
        }
    }

    /// ブロックの中のネストした関数（入れ子のブロックの中も）。
    fn nested_fns(&self, b: &Block) -> Vec<DefNode> {
        struct Collect<'b, 'a> {
            d: &'b Defs<'a>,
            out: Vec<DefNode>,
        }
        impl Visitor for Collect<'_, '_> {
            fn visit_fn(&mut self, f: &FnDecl) {
                // 中のネストした関数は、見つけた関数の子にする。
                self.out.push(self.d.func(f, false));
            }
        }
        let mut c = Collect {
            d: self,
            out: Vec::new(),
        };
        visit::walk_block(&mut c, b);
        c.out
    }

    fn item(&self, it: &Item, samples: &mut u32) -> Option<DefNode> {
        let span = self.span(it.id);
        let head = Span::new(span.lo, span.lo);
        let node = |name: String, kind, detail, name_span, children| DefNode {
            name,
            kind,
            detail,
            span,
            name_span,
            children,
        };
        Some(match &it.kind {
            ItemKind::Fn(f) => self.func(f, false),
            ItemKind::Struct { name, fields, .. } => node(
                self.name(name),
                lt::SymbolKind::STRUCT,
                None,
                self.span(name.id),
                fields
                    .iter()
                    .map(|f| DefNode {
                        name: self.name(&f.name),
                        kind: lt::SymbolKind::FIELD,
                        detail: Some(text_of(self.src, self.span(f.ty.id))),
                        span: self.span(f.id),
                        name_span: self.span(f.name.id),
                        children: Vec::new(),
                    })
                    .collect(),
            ),
            ItemKind::Enum { name, variants } => node(
                self.name(name),
                lt::SymbolKind::ENUM,
                None,
                self.span(name.id),
                variants
                    .iter()
                    .map(|v| DefNode {
                        name: self.name(v),
                        kind: lt::SymbolKind::ENUM_MEMBER,
                        detail: None,
                        span: self.span(v.id),
                        name_span: self.span(v.id),
                        children: Vec::new(),
                    })
                    .collect(),
            ),
            ItemKind::Impl {
                target, methods, ..
            } => node(
                format!("impl {}", self.name(target)),
                lt::SymbolKind::NAMESPACE,
                None,
                self.span(target.id),
                methods.iter().map(|m| self.func(m, true)).collect(),
            ),
            ItemKind::Const { name, ty, .. } => node(
                self.name(name),
                lt::SymbolKind::CONSTANT,
                ty.as_ref().map(|t| text_of(self.src, self.span(t.id))),
                self.span(name.id),
                Vec::new(),
            ),
            ItemKind::Testcases { body, .. } => node(
                "testcases".into(),
                lt::SymbolKind::MODULE,
                None,
                head,
                self.nested_fns(body),
            ),
            ItemKind::Gen(b) => node(
                "gen".into(),
                lt::SymbolKind::MODULE,
                None,
                head,
                self.nested_fns(b),
            ),
            ItemKind::Brute(b) => node(
                "brute".into(),
                lt::SymbolKind::MODULE,
                None,
                head,
                self.nested_fns(b),
            ),
            ItemKind::Sample { .. } => {
                *samples += 1;
                node(
                    format!("sample {samples}"),
                    lt::SymbolKind::OBJECT,
                    None,
                    head,
                    Vec::new(),
                )
            }
            ItemKind::Setting(_) | ItemKind::Stmt(_) => return None,
        })
    }
}

/// 子の範囲を親の範囲に収める（LSP 3.17 の `DocumentSymbol` の決まり）。
fn clamp(n: &mut DefNode, outer: Span) {
    n.span = Span::new(
        n.span.lo.clamp(outer.lo, outer.hi),
        n.span.hi.clamp(outer.lo, outer.hi),
    );
    n.name_span = Span::new(
        n.name_span.lo.clamp(n.span.lo, n.span.hi),
        n.name_span.hi.clamp(n.span.lo, n.span.hi),
    );
    let s = n.span;
    for c in &mut n.children {
        clamp(c, s);
    }
}

/// 定義の木（6.4）。AST から作り、HIR があれば最上位の変数を足す。
pub fn def_tree(snap: &Snapshot) -> Vec<DefNode> {
    let d = Defs {
        ast: &snap.front.ast,
        src: snap.index.text(),
        interner: &snap.interner,
    };
    let all = Span::new(0, snap.index.text().len() as u32);
    let mut samples = 0;
    let mut out: Vec<DefNode> = snap
        .front
        .ast
        .items
        .iter()
        .filter_map(|it| d.item(it, &mut samples))
        .collect();
    out.extend(top_vars(snap));
    out.sort_by_key(|n| n.span.lo);
    for n in &mut out {
        clamp(n, all);
    }
    out
}

/// 最上位の変数（代入が宣言かどうかは名前解決で決まるので、HIR があるときだけ。6.4）。
/// 範囲は宣言した文、`detail` は型（型推論まで届いた版だけ）。
fn top_vars(snap: &Snapshot) -> Vec<DefNode> {
    use kpc_sema::hir::{HirStmtKind, SymbolKind};
    let Some(hir) = snap.front.hir.as_ref() else {
        return Vec::new();
    };
    let typed = snap.front.typed.as_ref();
    let mut out = Vec::new();
    for (i, sym) in hir.symbols.iter().enumerate() {
        if !matches!(sym.kind, SymbolKind::TopVar { .. }) {
            continue;
        }
        let stmt = hir
            .top
            .iter()
            .filter(|s| matches!(s.kind, HirStmtKind::Assign { .. } | HirStmtKind::Read(_)))
            .map(|s| hir.span(s.id))
            .find(|sp| sp.lo <= sym.decl.lo && sym.decl.hi <= sp.hi)
            .unwrap_or(sym.decl);
        let detail = typed
            .and_then(|t| t.global_types.get(&kpc_sema::hir::SymbolId(i as u32)))
            .map(|t| t.show(hir, &snap.interner).to_string());
        out.push(DefNode {
            name: snap.interner.resolve(sym.name).to_string(),
            kind: lt::SymbolKind::VARIABLE,
            detail,
            span: stmt,
            name_span: sym.decl,
            children: Vec::new(),
        });
    }
    out
}

#[allow(deprecated)] // DocumentSymbol::deprecated は使わないが構造体の初期化に要る
fn to_symbol(n: &DefNode, ix: &LineIndex) -> lt::DocumentSymbol {
    lt::DocumentSymbol {
        name: n.name.clone(),
        detail: n.detail.clone(),
        kind: n.kind,
        tags: None,
        deprecated: None,
        range: ix.range(n.span),
        selection_range: ix.range(n.name_span),
        children: if n.children.is_empty() {
            None
        } else {
            Some(n.children.iter().map(|c| to_symbol(c, ix)).collect())
        },
    }
}

/// `textDocument/documentSymbol`。
pub fn document_symbols(snap: &Snapshot) -> Vec<lt::DocumentSymbol> {
    def_tree(snap)
        .iter()
        .map(|n| to_symbol(n, &snap.index))
        .collect()
}

// ---------------------------------------------------------------------------
// 折り畳み（7.7）

/// `textDocument/foldingRange`。閉じ括弧が行頭にあれば、その行は畳まずに残す。
pub fn folding_ranges(snap: &Snapshot) -> Vec<lt::FoldingRange> {
    let ix = &snap.index;
    let src = ix.text();
    let mut spans: Vec<(Span, Option<lt::FoldingRangeKind>, bool)> = Vec::new();
    // ブロック・struct/enum/impl・match の { }
    struct Braces {
        out: Vec<Span>,
        ast_spans: Vec<Span>,
    }
    impl Visitor for Braces {
        fn visit_block(&mut self, b: &Block) {
            self.out.push(self.ast_spans[b.id.index()]);
            visit::walk_block(self, b);
        }
        fn visit_expr(&mut self, e: &Expr) {
            if let ExprKind::Match { .. } = e.kind {
                self.out.push(self.ast_spans[e.id.index()]);
            }
            visit::walk_expr(self, e);
        }
    }
    let mut b = Braces {
        out: Vec::new(),
        ast_spans: snap.front.ast.spans.clone(),
    };
    for it in &snap.front.ast.items {
        match &it.kind {
            ItemKind::Struct { .. } | ItemKind::Enum { .. } | ItemKind::Impl { .. } => {
                spans.push((snap.front.ast.span(it.id), None, true));
            }
            ItemKind::Sample { .. } => {
                spans.push((
                    snap.front.ast.span(it.id),
                    Some(lt::FoldingRangeKind::Region),
                    false,
                ));
            }
            _ => {}
        }
        visit::walk_item(&mut b, it);
    }
    spans.extend(b.out.into_iter().map(|s| (s, None, true)));
    // `"""` の文字列
    for t in &snap.front.tokens {
        if let TokenKind::Str(_) = t.kind
            && src[t.span.lo as usize..].starts_with(b"\"\"\"")
        {
            spans.push((t.span, None, false));
        }
    }
    // 続いた `//` の行と、複数行の `/* */`
    let mut i = 0;
    let cs = &snap.front.comments;
    while i < cs.len() {
        let c = cs[i];
        if src[c.lo as usize..].starts_with(b"//") {
            let mut j = i;
            while j + 1 < cs.len()
                && src[cs[j + 1].lo as usize..].starts_with(b"//")
                && ix.position(cs[j + 1].lo).line == ix.position(cs[j].lo).line + 1
                && line_is_only_comment(src, ix, cs[j + 1])
                && line_is_only_comment(src, ix, c)
            {
                j += 1;
            }
            if j > i {
                spans.push((
                    Span::new(c.lo, cs[j].hi),
                    Some(lt::FoldingRangeKind::Comment),
                    false,
                ));
            }
            i = j + 1;
        } else {
            spans.push((c, Some(lt::FoldingRangeKind::Comment), false));
            i += 1;
        }
    }
    let mut out: Vec<lt::FoldingRange> = Vec::new();
    for (s, kind, brace) in spans {
        let start = ix.position(s.lo).line;
        let mut end = ix.position(s.hi).line;
        if brace && s.hi > s.lo {
            // 閉じ括弧が行頭（空白の後）なら、その行は残す。
            let close = ix.position(s.hi - 1);
            let line_start = ix.offset(lt::Position::new(close.line, 0));
            let before = &src[line_start as usize..(s.hi - 1) as usize];
            if before.iter().all(|c| *c == b' ' || *c == b'\t') {
                end = end.saturating_sub(1);
            }
        }
        if end > start {
            out.push(lt::FoldingRange {
                start_line: start,
                start_character: None,
                end_line: end,
                end_character: None,
                kind,
                collapsed_text: None,
            });
        }
    }
    out.sort_by_key(|r| (r.start_line, std::cmp::Reverse(r.end_line)));
    out.dedup_by(|a, b| a.start_line == b.start_line && a.end_line == b.end_line);
    out
}

/// コメントの前に空白しか無いか（行の途中から始まる `//` は畳む列に入れない）。
fn line_is_only_comment(src: &[u8], ix: &LineIndex, c: Span) -> bool {
    let p = ix.position(c.lo);
    let ls = ix.offset(lt::Position::new(p.line, 0));
    src[ls as usize..c.lo as usize]
        .iter()
        .all(|b| *b == b' ' || *b == b'\t')
}

// ---------------------------------------------------------------------------
// 選択範囲（7.7）

/// ノードの位置の表（6.2）：AST のすべてのノードを `(Span.lo, 逆順の Span.hi)` で並べたもの。
pub fn node_spans(ast: &Ast) -> Vec<Span> {
    let mut v: Vec<Span> = ast.spans.iter().copied().filter(|s| s.hi > s.lo).collect();
    v.sort_by_key(|s| (s.lo, std::cmp::Reverse(s.hi)));
    v.dedup();
    v
}

/// 位置 `pos` を含むノードの範囲を内側から外側へ（同じ範囲は 1 つ）。
pub fn enclosing(spans: &[Span], pos: u32) -> Vec<Span> {
    let mut v: Vec<Span> = spans
        .iter()
        .copied()
        .take_while(|s| s.lo <= pos)
        .filter(|s| pos <= s.hi)
        .collect();
    v.sort_by_key(|s| (s.hi - s.lo, s.lo));
    // 入れ子にならない範囲（演算子の名前の位置など）は落とし、外へ広がる列にする。
    let mut out: Vec<Span> = Vec::new();
    for s in v {
        if out
            .last()
            .is_none_or(|l: &Span| s.lo <= l.lo && l.hi <= s.hi && *l != s)
        {
            out.push(s);
        }
    }
    out
}

/// `textDocument/selectionRange`。
pub fn selection_ranges(snap: &Snapshot, positions: &[lt::Position]) -> Vec<lt::SelectionRange> {
    let ix = &snap.index;
    let spans = node_spans(&snap.front.ast);
    let all = Span::new(0, ix.text().len() as u32);
    positions
        .iter()
        .map(|p| {
            let pos = ix.offset(*p);
            let mut chain = enclosing(&spans, pos);
            if chain.last() != Some(&all) {
                chain.push(all);
            }
            // LSP の範囲にして同じになったもの（改行で終わる範囲の寄せ）は 1 つにまとめる。
            let mut ranges: Vec<lt::Range> = chain.iter().map(|s| ix.range(*s)).collect();
            ranges.dedup();
            let mut sel: Option<lt::SelectionRange> = None;
            for r in ranges.iter().rev() {
                sel = Some(lt::SelectionRange {
                    range: *r,
                    parent: sel.map(Box::new),
                });
            }
            sel.unwrap_or(lt::SelectionRange {
                range: lt::Range::new(*p, *p),
                parent: None,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// セマンティックトークン（7.8）

/// 凡例の種類（並びが番号）。`label` は LSP 3.17 の標準に無い。
pub const TOKEN_TYPES: &[&str] = &[
    "keyword",
    "type",
    "number",
    "string",
    "operator",
    "label",
    "function",
    "method",
    "variable",
    "parameter",
    "property",
    "struct",
    "enum",
    "enumMember",
];
/// 凡例の修飾（ビットの位置が番号）。`mutable`・`global` は LSP 3.17 の標準に無い。
pub const TOKEN_MODIFIERS: &[&str] = &[
    "declaration",
    "readonly",
    "mutable",
    "global",
    "defaultLibrary",
];

pub fn legend() -> lt::SemanticTokensLegend {
    lt::SemanticTokensLegend {
        token_types: TOKEN_TYPES
            .iter()
            .map(|s| lt::SemanticTokenType::new(s))
            .collect(),
        token_modifiers: TOKEN_MODIFIERS
            .iter()
            .map(|s| lt::SemanticTokenModifier::new(s))
            .collect(),
    }
}

fn ty(name: &str) -> u32 {
    token_type(name)
}

/// 種類の番号（凡例の並び）。
pub fn token_type(name: &str) -> u32 {
    TOKEN_TYPES.iter().position(|t| *t == name).unwrap() as u32
}

/// 修飾のビット。
pub fn modifier(name: &str) -> u32 {
    1 << TOKEN_MODIFIERS.iter().position(|t| *t == name).unwrap()
}

/// 色を付けるトークン 1 つ（範囲・種類・修飾のビット）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Colored {
    pub span: Span,
    pub ty: u32,
    pub mods: u32,
}

/// 文脈キーワード（`gen`・`brute`・`sample`・`mod`・`watch`・`line`・`int1`）が、回復した AST で
/// キーワードとして読まれた位置。
fn context_keywords(snap: &Snapshot) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    let ast = &snap.front.ast;
    let toks = &snap.front.tokens;
    let first_ident_at = |lo: u32| -> Option<Span> {
        toks.iter()
            .find(|t| t.span.lo >= lo)
            .filter(|t| matches!(t.kind, TokenKind::Ident(_)))
            .map(|t| t.span)
    };
    for it in &ast.items {
        let s = ast.span(it.id);
        match &it.kind {
            ItemKind::Gen(_) | ItemKind::Brute(_) | ItemKind::Sample { .. } => {
                if let Some(t) = first_ident_at(s.lo) {
                    out.push((t.lo, ty("keyword")));
                }
            }
            ItemKind::Setting(Setting::Mod(_)) => {
                // 項目の中の最初の `mod`（項目の位置が値の式から始まることもあるので、
                // 項目より前の同じ行も見る）
                let line_start = snap
                    .index
                    .offset(lt::Position::new(snap.index.position(s.lo).line, 0));
                if let Some(t) = toks.iter().find(|t| {
                    t.span.lo >= line_start
                        && t.span.lo <= s.hi
                        && matches!(t.kind, TokenKind::Ident(x) if snap.interner.resolve(x) == "mod")
                }) {
                    out.push((t.span.lo, ty("keyword")));
                }
            }
            _ => {}
        }
    }
    struct ReadPrims {
        out: Vec<Span>,
        spans: Vec<Span>,
        /// `watch` の文の先頭と、見せ方の名前の位置
        watch: Vec<u32>,
        views: Vec<u32>,
    }
    impl Visitor for ReadPrims {
        fn visit_read_type(&mut self, t: &ReadType) {
            if let ReadTypeKind::Prim(ReadPrim::Int1 | ReadPrim::Line) = t.kind {
                self.out.push(self.spans[t.id.index()]);
            }
            visit::walk_read_type(self, t);
        }

        fn visit_stmt(&mut self, s: &Stmt) {
            if let StmtKind::Watch(items) = &s.kind {
                self.watch.push(self.spans[s.id.index()].lo);
                let views = items.iter().filter_map(|it| it.view);
                self.views
                    .extend(views.map(|n| self.spans[n.id.index()].lo));
            }
            visit::walk_stmt(self, s);
        }
    }
    let mut rp = ReadPrims {
        out: Vec::new(),
        spans: ast.spans.clone(),
        watch: Vec::new(),
        views: Vec::new(),
    };
    visit::walk_ast(&mut rp, ast);
    out.extend(rp.watch.into_iter().map(|lo| (lo, ty("keyword"))));
    for lo in rp.views {
        // 見せ方の名前と、その前の `as`
        let i = toks.partition_point(|t| t.span.lo < lo);
        out.extend(
            toks[i.saturating_sub(1)..=i]
                .iter()
                .map(|t| (t.span.lo, ty("keyword"))),
        );
    }
    out.extend(rp.out.into_iter().map(|s| (s.lo, ty("type"))));
    out.sort();
    out
}

fn is_operator(p: Punct) -> bool {
    !matches!(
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
    )
}

/// 字句だけで決まる色。名前（`Ident`）は `names` に任せる（`None` なら色を付けない）。
pub fn colored_tokens(snap: &Snapshot, names: &dyn Fn(Span) -> Option<(u32, u32)>) -> Vec<Colored> {
    let ctx = context_keywords(snap);
    let mut out = Vec::new();
    for t in &snap.front.tokens {
        let c = match t.kind {
            TokenKind::Kw(k) if k.is_type_name() => Some((ty("type"), 0)),
            TokenKind::Kw(Keyword::SelfKw) => Some((ty("keyword"), 0)),
            TokenKind::Kw(_) => Some((ty("keyword"), 0)),
            TokenKind::Int(_) | TokenKind::Float(_) => Some((ty("number"), 0)),
            TokenKind::Char(_)
            | TokenKind::Str(_)
            | TokenKind::FStrStart
            | TokenKind::FStrText(_)
            | TokenKind::FStrSpec(_)
            | TokenKind::FStrEnd => Some((ty("string"), 0)),
            TokenKind::Label(_) => Some((ty("label"), 0)),
            TokenKind::Punct(p) if is_operator(p) => Some((ty("operator"), 0)),
            TokenKind::Ident(_) => match ctx.binary_search_by_key(&t.span.lo, |c| c.0) {
                Ok(i) => Some((ctx[i].1, 0)),
                Err(_) => names(t.span),
            },
            _ => None,
        };
        if let Some((ty, mods)) = c
            && t.span.hi > t.span.lo
        {
            out.push(Colored {
                span: t.span,
                ty,
                mods,
            });
        }
    }
    out
}

/// 色の列を LSP の相対位置の列にする。行をまたぐトークンは、クライアントが
/// `multilineTokenSupport` を申告していなければ行ごとに切る。
pub fn encode(ix: &LineIndex, toks: &[Colored], multiline: bool) -> Vec<lt::SemanticToken> {
    let mut out = Vec::new();
    let (mut pl, mut pc) = (0u32, 0u32);
    let mut push = |line: u32, col: u32, len: u32, c: &Colored| {
        if len == 0 {
            return;
        }
        let dl = line - pl;
        let ds = if dl == 0 { col - pc } else { col };
        out.push(lt::SemanticToken {
            delta_line: dl,
            delta_start: ds,
            length: len,
            token_type: c.ty,
            token_modifiers_bitset: c.mods,
        });
        pl = line;
        pc = col;
    };
    for c in toks {
        let a = ix.position(c.span.lo);
        let b = ix.position(c.span.hi);
        if a.line == b.line {
            push(a.line, a.character, b.character - a.character, c);
        } else if multiline {
            // 長さは本文のコード単位の数（行をまたいでそのまま数える）
            let len = units_between(ix, c.span);
            push(a.line, a.character, len, c);
        } else {
            for line in a.line..=b.line {
                let s = if line == a.line { a.character } else { 0 };
                let e = if line == b.line {
                    b.character
                } else {
                    ix.line_len(line)
                };
                if e > s {
                    push(line, s, e - s, c);
                }
            }
        }
    }
    out
}

fn units_between(ix: &LineIndex, s: Span) -> u32 {
    let t = &ix.text()[s.lo as usize..s.hi as usize];
    match ix.encoding() {
        crate::line_index::Encoding::Utf8 => t.len() as u32,
        crate::line_index::Encoding::Utf16 => {
            String::from_utf8_lossy(t).encode_utf16().count() as u32
        }
    }
}

/// `textDocument/semanticTokens/full`（字句の部分だけ。名前は索引ができたら足す）。
pub fn semantic_tokens(
    snap: &Snapshot,
    multiline: bool,
    names: &dyn Fn(Span) -> Option<(u32, u32)>,
) -> lt::SemanticTokens {
    let toks = colored_tokens(snap, names);
    lt::SemanticTokens {
        result_id: None,
        data: encode(&snap.index, &toks, multiline),
    }
}
