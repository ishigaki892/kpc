//! 補完（LSP 7.9）。カーソルの前のトークンで文脈を決め、式の位置と `式.` の後では、カーソルの位置に
//! 仮の識別子を差し込んだ本文をもう 1 回解析して候補を作る。

use crate::analysis::{self, Snapshot};
use crate::builtin_docs;
use crate::nav;
use crate::requests::Views;
use crate::shift::View;
use kpc_base::{DiagnosticSink, Span, StrTable};
use kpc_sema::Ty;
use kpc_sema::hir::*;
use kpc_sema::resolve::{Visible, VisibleKind};
use kpc_syntax::ast;
use kpc_syntax::visit::{self as av, Visitor};
use kpc_syntax::{Keyword, Punct, Token, TokenKind};
use lsp_types as lt;
use std::collections::BTreeSet;

/// 差し込む仮の識別子。
const PROBE: &str = "kp_complete";

/// 候補の組（並びの順。7.9）。
const G_INNER: u8 = 0;
const G_TOP: u8 = 2;
const G_BUILTIN: u8 = 3;
const G_KEYWORD: u8 = 4;

#[derive(Clone, Debug, PartialEq)]
enum Ctx {
    /// `式.` の後。`recv` は受け手が名前 1 つならその位置。
    Member {
        recv: Option<Span>,
    },
    /// `列挙型::` の後（列挙型の名前）。
    Variant(String),
    /// `dmint::`・`dmint<K>::` の後。
    Dmint,
    Type,
    ReadType,
    Setting,
    Expr,
}

struct Item {
    label: String,
    kind: lt::CompletionItemKind,
    detail: Option<String>,
    doc: Option<String>,
    group: u8,
    /// 呼び出す名前なら、引数があるか。
    call: Option<bool>,
}

impl Item {
    fn new(label: impl Into<String>, kind: lt::CompletionItemKind, group: u8) -> Item {
        Item {
            label: label.into(),
            kind,
            detail: None,
            doc: None,
            group,
            call: None,
        }
    }

    fn call(mut self, has_args: Option<bool>) -> Item {
        self.call = has_args;
        self
    }

    fn detail(mut self, d: Option<String>) -> Item {
        self.detail = d;
        self
    }

    fn doc(mut self, d: &str) -> Item {
        self.doc = Some(d.to_string());
        self
    }
}

/// `textDocument/completion`。
/// `snippets` はクライアントがスニペットを受け取れるか。
pub fn complete(
    views: &Views,
    pos: lt::Position,
    snippets: bool,
) -> Option<lt::CompletionResponse> {
    let cur = views.cur;
    let text = cur.index.text();
    let off = cur.index.offset(pos);
    if in_string_or_comment(cur, off) {
        return None;
    }
    let toks = &cur.front.tokens;
    // 打ちかけの名前（カーソルがその中か直後）
    let word = toks
        .iter()
        .find(|t| {
            t.span.lo < off
                && off <= t.span.hi
                && matches!(t.kind, TokenKind::Ident(_) | TokenKind::Kw(_))
        })
        .map(|t| t.span)
        .unwrap_or(Span::new(off, off));
    let prev = toks
        .iter()
        .rposition(|t| t.span.hi <= word.lo && t.kind != TokenKind::Eof);
    let ctx = context(cur, prev);
    let items = match &ctx {
        Ctx::Setting => settings(),
        Ctx::ReadType => read_types(),
        Ctx::Type => types(&cur.front.ast, &cur.interner),
        Ctx::Dmint => vec![
            Item::new("set_mod", lt::CompletionItemKind::FUNCTION, G_INNER)
                .detail(Some("dmint<K>::set_mod(m: int)".into()))
                .doc("動的 modint の法を決める")
                .call(Some(true)),
        ],
        Ctx::Variant(e) => variants(&cur.front.ast, &cur.interner, e),
        Ctx::Member { recv } => member(views, text, word, *recv),
        Ctx::Expr => {
            if is_type_position(text, word) {
                types(&cur.front.ast, &cur.interner)
            } else {
                let mut v = names(views, text, word, off);
                v.extend(keywords());
                v
            }
        }
    };
    if items.is_empty() {
        return None;
    }
    // すぐ後ろに `(` があれば括弧は足さない（名前だけを打ち直しているとき）
    let parens = snippets && text.get(word.hi as usize) != Some(&b'(');
    let mut seen = BTreeSet::new();
    let mut out: Vec<lt::CompletionItem> = Vec::new();
    for it in items {
        if !seen.insert(it.label.clone()) {
            continue;
        }
        // 引数があればカーソルを括弧の中、無ければ括弧の後ろに置く
        let insert = it.call.filter(|_| parens).map(|has_args| {
            if has_args {
                format!("{}($0)", it.label)
            } else {
                format!("{}()$0", it.label)
            }
        });
        out.push(lt::CompletionItem {
            insert_text_format: insert.as_ref().map(|_| lt::InsertTextFormat::SNIPPET),
            insert_text: insert,
            sort_text: Some(format!("{}{}", it.group, it.label)),
            label: it.label,
            kind: Some(it.kind),
            detail: it.detail,
            documentation: it.doc.map(lt::Documentation::String),
            ..Default::default()
        });
    }
    out.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
    Some(lt::CompletionResponse::List(lt::CompletionList {
        is_incomplete: false,
        items: out,
    }))
}

/// 文字列・コメントの中か（8 章）。
fn in_string_or_comment(snap: &Snapshot, off: u32) -> bool {
    let text = snap.index.text();
    let in_tok = snap.front.tokens.iter().any(|t| {
        matches!(
            t.kind,
            TokenKind::Str(_) | TokenKind::Char(_) | TokenKind::FStrText(_)
        ) && t.span.lo < off
            && off < t.span.hi
    });
    let in_comment = snap.front.comments.iter().any(|c| {
        let line = text.get(c.lo as usize..c.lo as usize + 2) == Some(b"//");
        c.lo < off && (off < c.hi || (line && off == c.hi))
    });
    in_tok || in_comment
}

fn punct(t: Option<&Token>) -> Option<Punct> {
    match t?.kind {
        TokenKind::Punct(p) => Some(p),
        _ => None,
    }
}

/// 前のトークンで文脈を決める。
fn context(snap: &Snapshot, prev: Option<usize>) -> Ctx {
    let toks = &snap.front.tokens;
    let Some(pi) = prev else {
        return Ctx::Expr;
    };
    let before = |k: usize| pi.checked_sub(k).map(|i| &toks[i]);
    match punct(Some(&toks[pi])) {
        Some(Punct::Dot) => {
            let recv = before(1)
                .filter(|t| matches!(t.kind, TokenKind::Ident(_)))
                .map(|t| t.span);
            return Ctx::Member { recv };
        }
        Some(Punct::ColonColon) => {
            return match before(1).map(|t| t.kind) {
                Some(TokenKind::Kw(Keyword::Dmint)) | Some(TokenKind::Punct(Punct::Gt)) => {
                    Ctx::Dmint
                }
                Some(TokenKind::Ident(s)) => Ctx::Variant(snap.interner.resolve(s).to_string()),
                _ => Ctx::Expr,
            };
        }
        Some(Punct::At) => return Ctx::Setting,
        Some(Punct::Arrow) => return Ctx::Type,
        _ => {}
    }
    if in_read_type(toks, pi) {
        return Ctx::ReadType;
    }
    Ctx::Expr
}

/// `read` 文の型の位置か（7.9）。文の頭から前のトークンまでを読み、`:` の後から深さ 0 の `,` までを
/// 型の文脈とする。型の文脈で開いた括弧の中は、同じ深さに `;` が出るまで（配列の長さの式）型の文脈。
fn in_read_type(toks: &[Token], prev: usize) -> bool {
    let mut start = prev;
    let mut depth = 0i32;
    loop {
        match toks[start].kind {
            TokenKind::Punct(Punct::RParen | Punct::RBracket | Punct::RBrace) => depth += 1,
            TokenKind::Punct(Punct::LParen | Punct::LBracket | Punct::LBrace) => {
                if depth == 0 && matches!(toks[start].kind, TokenKind::Punct(Punct::LBrace)) {
                    start += 1;
                    break;
                }
                depth -= 1;
            }
            TokenKind::Newline | TokenKind::Punct(Punct::Semi) if depth <= 0 => {
                start += 1;
                break;
            }
            _ => {}
        }
        if start == 0 {
            break;
        }
        start -= 1;
    }
    if start > prev || toks[start].kind != TokenKind::Kw(Keyword::Read) {
        return false;
    }
    // (型の文脈か) の積み重ね。先頭は文の最上位。
    let mut stack: Vec<bool> = vec![false];
    for t in &toks[start + 1..=prev] {
        let top = *stack.last().unwrap();
        match t.kind {
            TokenKind::Punct(Punct::Colon) if stack.len() == 1 => *stack.last_mut().unwrap() = true,
            TokenKind::Punct(Punct::Comma) if stack.len() == 1 => {
                *stack.last_mut().unwrap() = false
            }
            TokenKind::Punct(Punct::LParen | Punct::LBracket) => stack.push(top),
            TokenKind::Punct(Punct::RParen | Punct::RBracket) if stack.len() > 1 => {
                stack.pop();
            }
            TokenKind::Punct(Punct::Semi) => *stack.last_mut().unwrap() = false,
            _ => {}
        }
    }
    let last = toks[prev].kind;
    *stack.last().unwrap()
        && matches!(
            last,
            TokenKind::Punct(Punct::Colon | Punct::LParen | Punct::LBracket | Punct::Comma)
        )
}

/// 本文に使われていない仮の識別子（7.9）。
fn probe_name(text: &[u8]) -> String {
    let has = |s: &str| text.windows(s.len()).any(|w| w == s.as_bytes());
    if !has(PROBE) {
        return PROBE.to_string();
    }
    (1..)
        .map(|i| format!("{PROBE}{i}"))
        .find(|s| !has(s))
        .unwrap()
}

/// 差し込んだ本文と、仮の識別子の位置。`word` の範囲を置き換える。
struct Inserted {
    text: Vec<u8>,
    ins: Span,
    /// 置き換えた元の範囲。
    word: Span,
    /// 仮の識別子の後ろに補った閉じ括弧の長さ。
    extra: u32,
}

impl Inserted {
    fn new(text: &[u8], word: Span) -> Inserted {
        let name = probe_name(text);
        let mut t = text[..word.lo as usize].to_vec();
        t.extend_from_slice(name.as_bytes());
        t.extend_from_slice(&text[word.hi as usize..]);
        Inserted {
            text: t,
            ins: Span::new(word.lo, word.lo + name.len() as u32),
            word,
            extra: 0,
        }
    }

    /// 足りない閉じ括弧を仮の識別子の後ろへ補った本文（7.9）。足りなければ None。
    fn with_closers(&self, toks: &[Token]) -> Option<Inserted> {
        let c = missing_closers(toks, self.ins.hi);
        if c.is_empty() {
            return None;
        }
        let at = self.ins.hi as usize;
        let mut t = self.text[..at].to_vec();
        t.extend_from_slice(c.as_bytes());
        t.extend_from_slice(&self.text[at..]);
        Some(Inserted {
            text: t,
            ins: self.ins,
            word: self.word,
            extra: c.len() as u32,
        })
    }

    /// 差し込んだ本文の範囲 → 今の本文の範囲。仮の識別子と補った括弧に掛かれば None。
    fn to_cur(&self, s: Span) -> Option<Span> {
        let added = self.ins.hi + self.extra;
        let delta = added as i64 - self.word.hi as i64;
        let map = |p: u32| -> Option<u32> {
            if p <= self.word.lo {
                Some(p)
            } else if p >= added {
                Some((p as i64 - delta) as u32)
            } else {
                None
            }
        };
        Some(Span::new(map(s.lo)?, map(s.hi)?))
    }
}

/// 足りない閉じ括弧（7.9 の 2 つのスタック）。内側から順に並べた閉じ括弧の綴り。
pub fn missing_closers(toks: &[Token], cursor: u32) -> String {
    let close = |p: Punct| match p {
        Punct::LParen => ')',
        Punct::LBracket => ']',
        _ => '}',
    };
    let mut front: Vec<Punct> = Vec::new();
    let mut back: Vec<Punct> = Vec::new();
    let mut missing: Vec<Punct> = Vec::new();
    for t in toks {
        let TokenKind::Punct(p) = t.kind else {
            continue;
        };
        let opener = match p {
            Punct::RParen => Punct::LParen,
            Punct::RBracket => Punct::LBracket,
            Punct::RBrace => Punct::LBrace,
            Punct::LParen | Punct::LBracket | Punct::LBrace => {
                if t.span.lo < cursor {
                    front.push(p);
                } else {
                    back.push(p);
                }
                continue;
            }
            _ => continue,
        };
        if t.span.lo < cursor {
            if front.last() == Some(&opener) {
                front.pop();
            }
            continue;
        }
        if let Some(&b) = back.last() {
            if b == opener {
                back.pop();
            }
            continue;
        }
        if let Some(i) = front.iter().rposition(|o| *o == opener) {
            // その上に積まれていた開き括弧が足りない分
            missing.extend(front.drain(i + 1..).rev());
            front.pop();
        }
    }
    missing.extend(front.into_iter().rev());
    missing.into_iter().map(close).collect()
}

/// 差し込んだ本文を構文解析し、仮の識別子が型の名前として読まれたか（7.9）。
fn is_type_position(text: &[u8], word: Span) -> bool {
    let ins = Inserted::new(text, word);
    let mut interner = kpc_syntax::new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let toks = kpc_syntax::lex(&ins.text, &mut interner, &mut strs, &mut sink);
    let parsed = kpc_syntax::parse(&ins.text, toks, &mut interner, &mut sink);
    struct Find<'a> {
        spans: &'a [Span],
        target: Span,
        found: bool,
    }
    impl Visitor for Find<'_> {
        fn visit_type(&mut self, t: &ast::TypeExpr) {
            if let ast::TypeExprKind::Named(i) | ast::TypeExprKind::App { name: i, .. } = &t.kind
                && self.spans[i.id.index()] == self.target
            {
                self.found = true;
            }
            av::walk_type(self, t);
        }
    }
    let mut f = Find {
        spans: &parsed.ast.spans,
        target: ins.ins,
        found: false,
    };
    av::walk_ast(&mut f, &parsed.ast);
    f.found
}

// ---------------------------------------------------------------------------
// 固定の表

fn settings() -> Vec<Item> {
    [
        ("precision", "@precision 15", "浮動小数点の出力桁数"),
        ("yes", "@yes \"YES\"", "`yesno` が真のときに返す文字列"),
        ("no", "@no \"NO\"", "`yesno` が偽のときに返す文字列"),
        (
            "interactive",
            "@interactive",
            "出力のたびに自動で flush する",
        ),
        ("stack", "@stack 512", "再帰用に確保するスタック（MiB）"),
        ("seed", "@seed 42", "乱数のシードを固定する"),
        ("eps", "@eps 1e-6", "サンプル照合での浮動小数点の許容誤差"),
    ]
    .into_iter()
    .map(|(n, d, doc)| {
        Item::new(n, lt::CompletionItemKind::PROPERTY, G_INNER)
            .detail(Some(d.into()))
            .doc(doc)
    })
    .collect()
}

fn read_types() -> Vec<Item> {
    [
        ("int", "整数"),
        ("int1", "1 始まりの入力を 0 始まりに直す整数"),
        ("i128", "128bit 整数"),
        ("float", "浮動小数点"),
        ("f80", "80bit 浮動小数点"),
        ("mint", "modint（法は `mod`）"),
        ("dmint", "動的 modint"),
        ("str", "空白区切りの文字列"),
        ("char", "1 文字"),
        ("line", "1 行全体の文字列"),
    ]
    .into_iter()
    .map(|(n, doc)| Item::new(n, lt::CompletionItemKind::KEYWORD, G_INNER).doc(doc))
    .collect()
}

const TYPE_NAMES: &[&str] = &[
    "int",
    "i128",
    "float",
    "f80",
    "bool",
    "char",
    "str",
    "range",
    "mint",
    "dmint",
    "deque",
    "set",
    "multiset",
    "ordset",
    "ordmultiset",
    "map",
    "hashmap",
    "hashset",
    "minheap",
    "maxheap",
];

/// 型の位置：型名と、回復した AST の構造体・列挙型。
fn types(ast: &ast::Ast, interner: &kpc_base::Interner) -> Vec<Item> {
    let mut v: Vec<Item> = TYPE_NAMES
        .iter()
        .map(|n| Item::new(*n, lt::CompletionItemKind::KEYWORD, G_BUILTIN))
        .collect();
    for it in &ast.items {
        match &it.kind {
            ast::ItemKind::Struct { name, .. } => {
                v.push(Item::new(
                    interner.resolve(name.sym),
                    lt::CompletionItemKind::STRUCT,
                    G_TOP,
                ));
            }
            ast::ItemKind::Enum { name, .. } => {
                v.push(Item::new(
                    interner.resolve(name.sym),
                    lt::CompletionItemKind::ENUM,
                    G_TOP,
                ));
            }
            _ => {}
        }
    }
    v
}

/// `列挙型::` の後：回復した AST の `enum` 定義から列挙子。
fn variants(ast: &ast::Ast, interner: &kpc_base::Interner, e: &str) -> Vec<Item> {
    for it in &ast.items {
        if let ast::ItemKind::Enum { name, variants } = &it.kind
            && interner.resolve(name.sym) == e
        {
            return variants
                .iter()
                .map(|v| {
                    let n = interner.resolve(v.sym);
                    Item::new(n, lt::CompletionItemKind::ENUM_MEMBER, G_INNER)
                        .detail(Some(format!("{e}::{n}")))
                })
                .collect();
        }
    }
    Vec::new()
}

fn keywords() -> Vec<Item> {
    Keyword::ALL
        .iter()
        .filter(|k| !matches!(k, Keyword::SelfKw))
        .map(|k| Item::new(k.as_str(), lt::CompletionItemKind::KEYWORD, G_KEYWORD))
        .chain(
            ["directed", "undirected", "watch"]
                .into_iter()
                .map(|k| Item::new(k, lt::CompletionItemKind::KEYWORD, G_KEYWORD)),
        )
        .collect()
}

// ---------------------------------------------------------------------------
// 名前（名前解決の探り。8 章）

fn names(views: &Views, text: &[u8], word: Span, off: u32) -> Vec<Item> {
    let enc = views.cur.index.encoding();
    let ins = Inserted::new(text, word);
    let (snap, vis) = analysis::analyze_probe(&ins.text, 0, enc, Some(ins.ins.lo));
    let (snap, vis, ins) = match vis {
        Some(v) => (snap, v, ins),
        None => {
            let retry = ins.with_closers(&snap.front.tokens).map(|i2| {
                (
                    analysis::analyze_probe(&i2.text, 0, enc, Some(i2.ins.lo)),
                    i2,
                )
            });
            match retry {
                Some(((s2, Some(v2)), i2)) => (s2, v2, i2),
                _ => return old_names(views, off),
            }
        }
    };
    vis.iter()
        .map(|v| visible_item(views, &snap, &ins, v))
        .collect()
}

fn visible_item(views: &Views, snap: &Snapshot, ins: &Inserted, v: &Visible) -> Item {
    use lt::CompletionItemKind as K;
    let hir = snap.front.hir.as_ref();
    let sym = |s: SymbolId| -> Option<String> {
        // 型は型推論まで届いた版から引く：差し込んだ本文の定義の位置を今の本文に戻して引く
        let def = snap
            .names
            .as_ref()?
            .defs
            .get(&crate::index::Target::Sym(s))
            .copied()?;
        let cur = ins.to_cur(def)?;
        views
            .typed
            .as_ref()
            .and_then(|tv| nav::detail_at(tv, cur))
            .or_else(|| nav::sym_detail(snap, s))
    };
    match v.what {
        VisibleKind::Var(s) => {
            let kind = match hir.map(|h| &h.sym(s).kind) {
                Some(SymbolKind::Fn(_)) => K::FUNCTION,
                _ => K::VARIABLE,
            };
            let call = hir.and_then(|h| match h.sym(s).kind {
                SymbolKind::Fn(f) => Some(fn_has_args(h, f)),
                _ => None,
            });
            Item::new(&v.name, kind, v.group).detail(sym(s)).call(call)
        }
        VisibleKind::Fn(f) => {
            let d = hir.and_then(|h| sym(h.func(f).sym));
            let call = hir.map(|h| fn_has_args(h, f));
            Item::new(&v.name, K::FUNCTION, v.group)
                .detail(d)
                .call(call)
        }
        VisibleKind::Struct(_) => {
            Item::new(&v.name, K::STRUCT, v.group).detail(Some(format!("struct {}", v.name)))
        }
        VisibleKind::Enum(_) => {
            Item::new(&v.name, K::ENUM, v.group).detail(Some(format!("enum {}", v.name)))
        }
        VisibleKind::Const(c) => {
            let d = hir.and_then(|h| nav::sym_detail(snap, h.consts[c.index()].sym));
            Item::new(&v.name, K::CONSTANT, v.group).detail(d)
        }
        VisibleKind::Builtin(b) => {
            let d = builtin_docs::builtin(b);
            Item::new(&v.name, K::FUNCTION, v.group)
                .detail(d.sig.lines().next().map(str::to_string))
                .doc(&d.text())
                .call(Some(builtin_docs::sig_has_args(d.sig)))
        }
        VisibleKind::BuiltinConst(c) => {
            let d = builtin_docs::constant(c);
            Item::new(&v.name, K::CONSTANT, v.group)
                .detail(Some(d.sig.into()))
                .doc(&d.text())
        }
    }
}

/// 差し込んでも名前解決まで届かないとき：古い版で、カーソルを含む関数の仮引数・ローカル、
/// 最上位の定義、組み込みを並べる（4.3）。
fn old_names(views: &Views, off: u32) -> Vec<Item> {
    use lt::CompletionItemKind as K;
    let mut out = Vec::new();
    let Some(v) = views.typed.as_ref().or(views.names.as_ref()) else {
        return builtins_only();
    };
    let Some(hir) = v.snap.front.hir.as_ref() else {
        return builtins_only();
    };
    let pos = (0..=off)
        .rev()
        .take(4096)
        .find_map(|k| v.to_old(k))
        .unwrap_or(0);
    // カーソルを含む関数（内側から）
    let mut chain: Vec<FnId> = (0..hir.fns.len())
        .map(|i| FnId(i as u32))
        .filter(|f| {
            let s = hir.span(hir.func(*f).id);
            s.lo <= pos && pos <= s.hi
        })
        .collect();
    chain.sort_by_key(|f| {
        let s = hir.span(hir.func(*f).id);
        s.hi - s.lo
    });
    for (depth, f) in chain.iter().enumerate() {
        for (i, s) in hir.symbols.iter().enumerate() {
            if s.owner == Owner::Fn(*f) && s.decl.lo < pos && !matches!(s.kind, SymbolKind::Fn(_)) {
                let id = SymbolId(i as u32);
                let g = if depth == 0 { G_INNER } else { 1 };
                out.push(
                    Item::new(hir_name(v, s.name), K::VARIABLE, g)
                        .detail(nav::sym_detail(v.snap, id)),
                );
            }
        }
    }
    for (i, s) in hir.symbols.iter().enumerate() {
        let id = SymbolId(i as u32);
        let kind = match &s.kind {
            SymbolKind::TopVar { .. } => K::VARIABLE,
            SymbolKind::Fn(f) if hir.func(*f).parent.is_none() && hir.func(*f).method.is_none() => {
                K::FUNCTION
            }
            SymbolKind::Struct(_) => K::STRUCT,
            SymbolKind::Enum(_) => K::ENUM,
            SymbolKind::Const(_) => K::CONSTANT,
            _ => continue,
        };
        let call = match s.kind {
            SymbolKind::Fn(f) => Some(fn_has_args(hir, f)),
            _ => None,
        };
        out.push(
            Item::new(hir_name(v, s.name), kind, G_TOP)
                .detail(nav::sym_detail(v.snap, id))
                .call(call),
        );
    }
    out.extend(builtins_only());
    out.extend(keywords());
    out
}

/// 呼び出しに書く引数があるか（`self` は数えない）。
fn fn_has_args(hir: &Hir, f: FnId) -> bool {
    hir.func(f).params.iter().any(|p| !p.is_self)
}

fn hir_name(v: &View, s: kpc_base::Sym) -> String {
    v.snap.interner.resolve(s).to_string()
}

fn builtins_only() -> Vec<Item> {
    Builtin::ALL
        .iter()
        .map(|(n, b)| {
            let d = builtin_docs::builtin(*b);
            Item::new(*n, lt::CompletionItemKind::FUNCTION, G_BUILTIN)
                .detail(d.sig.lines().next().map(str::to_string))
                .doc(&d.text())
                .call(Some(builtin_docs::sig_has_args(d.sig)))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// `式.` の後

fn member(views: &Views, text: &[u8], word: Span, recv: Option<Span>) -> Vec<Item> {
    let enc = views.cur.index.encoding();
    let ins = Inserted::new(text, word);
    let snap = analysis::analyze(&ins.text, 0, enc);
    let mut tys = member_types(&snap, ins.ins);
    let mut used = snap;
    if tys.is_empty()
        && let Some(i2) = ins.with_closers(&used.front.tokens)
    {
        let s2 = analysis::analyze(&i2.text, 0, enc);
        tys = member_types(&s2, i2.ins);
        used = s2;
    }
    if !tys.is_empty() {
        return member_items(&used, &tys);
    }
    // 古い版で、受け手の名前の型を綴りで引く（4.3・7.9）
    let (Some(r), Some(v)) = (recv, views.typed.as_ref()) else {
        return Vec::new();
    };
    let name = String::from_utf8_lossy(&text[r.lo as usize..r.hi as usize]).to_string();
    let Some(ix) = v.snap.names.as_ref() else {
        return Vec::new();
    };
    let tys: Vec<Ty> = nav::sym_by_spelling(v, r.lo, &name)
        .and_then(|s| ix.sym_types.get(&s))
        .map(|ts| ts.iter().map(|(_, t)| t.clone()).collect())
        .unwrap_or_default();
    member_items(v.snap, &tys)
}

/// `受け手.仮の識別子` の受け手の型（すべてのインスタンスの和）。
fn member_types(snap: &Snapshot, ins: Span) -> Vec<Ty> {
    let (Some(ix), Some(typed)) = (snap.names.as_ref(), snap.front.typed.as_ref()) else {
        return Vec::new();
    };
    let Some((body, base)) = ix.method_recv.get(&ins.lo).or(ix.field_base.get(&ins.lo)) else {
        return Vec::new();
    };
    let mut out: Vec<Ty> = Vec::new();
    for i in &ix.bodies[*body as usize].insts {
        if let Some(t) = typed.expr_types.get(&(*i, *base))
            && !out.contains(t)
        {
            out.push(t.clone());
        }
    }
    out
}

fn member_items(snap: &Snapshot, tys: &[Ty]) -> Vec<Item> {
    use lt::CompletionItemKind as K;
    let Some(hir) = snap.front.hir.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let methods = |fs: &[FnId], out: &mut Vec<Item>| {
        for f in fs {
            let func = hir.func(*f);
            if crate::index::is_operator(func) {
                continue;
            }
            out.push(
                Item::new(snap.interner.resolve(func.name), K::METHOD, G_INNER)
                    .detail(nav::fn_detail(snap, *f))
                    .call(Some(fn_has_args(hir, *f))),
            );
        }
    };
    for t in tys {
        match t {
            Ty::Struct(s, _) => {
                let st = &hir.structs[s.index()];
                for (i, f) in st.fields.iter().enumerate() {
                    out.push(
                        Item::new(snap.interner.resolve(f.name), K::FIELD, G_INNER)
                            .detail(nav::field_type(snap, *s, i as u32)),
                    );
                }
                methods(&st.methods, &mut out);
            }
            Ty::Enum(e) => methods(&hir.enums[e.index()].methods, &mut out),
            _ => {}
        }
        for (n, d) in builtin_docs::methods_for(t) {
            out.push(
                Item::new(n, K::METHOD, G_BUILTIN)
                    .detail(d.sig.lines().next().map(str::to_string))
                    .doc(&d.text())
                    .call(Some(builtin_docs::method_has_args(n, &d))),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line_index::Encoding;

    fn closers(src: &str) -> String {
        let cur = src.find('|').unwrap() as u32;
        let text = src.replace('|', "");
        let snap = analysis::analyze(text.as_bytes(), 0, Encoding::Utf8);
        missing_closers(&snap.front.tokens, cur)
    }

    #[test]
    fn missing_closers_two_stacks() {
        assert_eq!(closers("print(f(a, |\n"), "))");
        // エディタが自動で入れた `f(1)` と外側の `}`：補うのは solve( の ) だけ
        assert_eq!(closers("fn g() {\n    solve(|f(1)\n}\n"), ")");
        assert_eq!(closers("a = [(1, |]\n"), ")");
        assert_eq!(closers("x = 1|\n"), "");
    }

    #[test]
    fn read_type_context() {
        let ctx = |src: &str| {
            let cur = src.find('|').unwrap() as u32;
            let text = src.replace('|', "");
            let snap = analysis::analyze(text.as_bytes(), 0, Encoding::Utf8);
            let toks = &snap.front.tokens;
            let pi = toks
                .iter()
                .rposition(|t| t.span.hi <= cur && t.kind != TokenKind::Eof)
                .unwrap();
            in_read_type(toks, pi)
        };
        assert!(ctx("read n: |"));
        assert!(ctx("read n: int, a: [|"));
        assert!(ctx("read a: (int, |"));
        assert!(!ctx("read a: [int; |"));
        assert!(!ctx("read n: int, |"));
        assert!(!ctx("x = f(|"));
    }
}
