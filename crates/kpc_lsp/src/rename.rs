//! 名前の変更（LSP 7.5）。出現の表から書き換える位置を集め、書き換えた本文をもう一度解析して
//! 意味が変わらないことを確かめてから返す。今の版で要る段階まで通ったときだけ受け付ける。

use crate::analysis::{self, Snapshot};
use crate::index::{self, Index, Target};
use kpc_base::{Severity, Span};
use kpc_sema::hir::*;
use kpc_syntax::TokenKind;
use kpc_syntax::ast;
use kpc_syntax::visit::{self as av, Visitor};
use lsp_types as lt;
use std::collections::{BTreeSet, HashMap};

pub type Refusal = String;

/// 変える対象：指す先と、書き換える位置（位置の順）。
struct Plan {
    target: Target,
    old: String,
    spans: Vec<Span>,
}

/// カーソルの下の名前を変えられるか確かめ、指す先と書き換える位置を集める（7.5 の 1・2・4・5）。
fn plan(snap: &Snapshot, pos: lt::Position) -> Result<Plan, Refusal> {
    let (Some(hir), Some(ix)) = (snap.front.hir.as_ref(), snap.names.as_ref()) else {
        return Err("構文エラーがあるので名前を変えられない（直してから変える）".into());
    };
    let off = snap.index.offset(pos);
    let Some(o) = ix.occ_at(off) else {
        return Err("ここには変えられる名前が無い".into());
    };
    if o.targets.len() != 1 {
        return Err(
            "この名前は複数の定義を指している（多相の関数の中のフィールドなど）ので変えられない"
                .into(),
        );
    }
    let t = o.targets[0].clone();
    let needs_types = match &t {
        Target::Sym(s) => {
            let sy = hir.sym(*s);
            match &sy.kind {
                SymbolKind::Fn(f) => {
                    let func = hir.func(*f);
                    if index::is_operator(func) {
                        return Err("演算子の実装は名前を変えられない".into());
                    }
                    if hir.user_main == Some(*f) {
                        return Err("`fn main` は有無で意味が変わるので名前を変えられない".into());
                    }
                    let name = snap.interner.resolve(func.name);
                    if func.method.is_some() && matches!(name, "neg" | "hash") {
                        return Err(format!("`fn {name}` は名前で意味が決まるので変えられない"));
                    }
                    func.method.is_some()
                }
                SymbolKind::Param { .. } => {
                    let is_self = hir
                        .fns
                        .iter()
                        .flat_map(|f| &f.params)
                        .any(|p| p.sym == *s && p.is_self);
                    if is_self {
                        return Err("`self` は名前を変えられない".into());
                    }
                    matches!(sy.owner, Owner::Fn(f) if hir.func(f).method.is_some())
                }
                _ => false,
            }
        }
        Target::Field(..) => true,
        Target::Variant(..) | Target::Label(_) => false,
        Target::Builtin(_)
        | Target::BuiltinMethod(_)
        | Target::BuiltinConst(_)
        | Target::BuiltinArg(..)
        | Target::AdjMode(_) => {
            return Err("組み込みの名前は変えられない".into());
        }
    };
    if needs_types && snap.front.typed.is_none() {
        return Err(
            "フィールド・メソッド・メソッドの仮引数は、名前解決のエラーを直してから変える".into(),
        );
    }
    let spans: Vec<Span> = ix.occs_of(&t).map(|o| o.span).collect();
    if ix.occs_of(&t).any(|o| o.targets.len() != 1) {
        return Err("書き換える位置に、複数の定義を指す名前がある（多相の関数の中のフィールドなど）ので変えられない".into());
    }
    let text = snap.index.text();
    let old = String::from_utf8_lossy(&text[o.span.lo as usize..o.span.hi as usize]).to_string();
    if spans
        .iter()
        .any(|s| text[s.lo as usize..s.hi as usize] != *old.as_bytes())
    {
        return Err("変換器のバグ: 書き換える位置の綴りがそろっていない".into());
    }
    leftovers(snap, ix, &t, &old)?;
    Ok(Plan {
        target: t,
        old,
        spans,
    })
}

/// 取りこぼしの検査（7.5 の 5）：フィールド・メソッドでは同じ綴りの `.名前`、メソッドの仮引数では
/// 同じ綴りの名前付き引数を渡すメソッド呼び出しのうち、指す先が決まっていないものがあれば断る。
fn leftovers(snap: &Snapshot, ix: &Index, t: &Target, old: &str) -> Result<(), Refusal> {
    let hir = snap.front.hir.as_ref().unwrap();
    let member = match t {
        Target::Field(..) => true,
        Target::Sym(s) => {
            matches!(hir.sym(*s).kind, SymbolKind::Fn(f) if hir.func(f).method.is_some())
        }
        _ => false,
    };
    let method_param = match t {
        Target::Sym(s) => {
            matches!(hir.sym(*s).kind, SymbolKind::Param { .. })
                && matches!(hir.sym(*s).owner, Owner::Fn(f) if hir.func(f).method.is_some())
        }
        _ => false,
    };
    if !member && !method_param {
        return Ok(());
    }
    struct Find<'a> {
        spans: &'a [Span],
        interner: &'a kpc_base::Interner,
        old: &'a str,
        member: bool,
        method_param: bool,
        out: Vec<Span>,
    }
    impl Find<'_> {
        fn hit(&mut self, i: &ast::Ident) {
            if self.interner.resolve(i.sym) == self.old {
                self.out.push(self.spans[i.id.index()]);
            }
        }
    }
    impl Visitor for Find<'_> {
        fn visit_expr(&mut self, e: &ast::Expr) {
            match &e.kind {
                ast::ExprKind::Field { name, .. } if self.member => self.hit(name),
                ast::ExprKind::MethodCall { name, args, .. } => {
                    if self.member {
                        self.hit(name);
                    }
                    if self.method_param {
                        for a in args {
                            if let Some(n) = &a.name {
                                self.hit(n);
                            }
                        }
                    }
                }
                ast::ExprKind::StructLit { fields, .. } if self.member => {
                    for f in fields {
                        self.hit(&f.0);
                    }
                }
                _ => {}
            }
            av::walk_expr(self, e);
        }

        fn visit_place(&mut self, p: &ast::Place) {
            if let ast::PlaceKind::Field { name, .. } = &p.kind
                && self.member
            {
                self.hit(name);
            }
            av::walk_place(self, p);
        }
    }
    let mut f = Find {
        spans: &snap.front.ast.spans,
        interner: &snap.interner,
        old,
        member,
        method_param,
        out: Vec::new(),
    };
    av::walk_ast(&mut f, &snap.front.ast);
    for s in f.out {
        let known = ix.occs.iter().any(|o| o.span == s);
        if !known {
            let lc = snap.index.position(s.lo);
            return Err(format!(
                "{}:{} の `{old}` は指す先が分からない（呼ばれない関数の中か、型が決まらない式）ので変えられない",
                lc.line + 1,
                lc.character + 1
            ));
        }
    }
    Ok(())
}

/// 新しい名前を確かめる（7.5 の 3）。ラベルは先頭の `'` を外して受け付ける。
fn check_name(snap: &Snapshot, t: &Target, new: &str) -> Result<String, Refusal> {
    let name = match t {
        Target::Label(_) => new.strip_prefix('\'').unwrap_or(new),
        _ => new,
    };
    let mut interner = kpc_syntax::new_interner();
    let mut strs = kpc_base::StrTable::new();
    let mut sink = kpc_base::DiagnosticSink::new();
    let toks = kpc_syntax::lex(name.as_bytes(), &mut interner, &mut strs, &mut sink);
    let real: Vec<_> = toks
        .iter()
        .filter(|t| !matches!(t.kind, TokenKind::Eof | TokenKind::Newline))
        .collect();
    match real.as_slice() {
        [tk] if matches!(tk.kind, TokenKind::Ident(_))
            && tk.span == kpc_base::Span::new(0, name.len() as u32) => {}
        [tk] if matches!(tk.kind, TokenKind::Kw(_)) => {
            return Err(format!("`{name}` は予約語なので名前にできない"));
        }
        _ => return Err(format!("`{name}` は名前（識別子 1 つ）でない")),
    }
    let hir = snap.front.hir.as_ref().unwrap();
    if let Target::Sym(s) = t
        && let SymbolKind::Fn(f) = hir.sym(*s).kind
    {
        let func = hir.func(f);
        if func.parent.is_none() && func.method.is_none() && name == "main" {
            return Err("最上位の関数を `main` にすると意味が変わるので変えられない".into());
        }
        if func.method.is_some() && matches!(name, "neg" | "hash") {
            return Err(format!(
                "メソッドを `{name}` にすると意味が変わるので変えられない"
            ));
        }
    }
    Ok(name.to_string())
}

/// 指す先を版をまたいで比べるための鍵：定義の位置（組み込みは指す先そのもの）。
#[derive(Clone, PartialEq, Eq, Debug)]
enum Key {
    Def(u32, u32),
    Other(Target),
}

fn key(ix: &Index, t: &Target) -> Key {
    match ix.defs.get(t) {
        Some(s) => Key::Def(s.lo, s.hi),
        None => Key::Other(t.clone()),
    }
}

/// 書き換えた本文を解析して確かめる（7.5 の 6）。
fn verify(snap: &Snapshot, p: &Plan, new: &str) -> Result<(), Refusal> {
    let text = snap.index.text();
    let delta = new.len() as i64 - p.old.len() as i64;
    // 古い位置 → 新しい位置
    let shift = |x: u32| -> u32 {
        let before = p.spans.iter().filter(|s| s.hi <= x).count() as i64;
        (x as i64 + before * delta) as u32
    };
    let mut out = Vec::with_capacity(text.len());
    let mut last = 0usize;
    for s in &p.spans {
        out.extend_from_slice(&text[last..s.lo as usize]);
        out.extend_from_slice(new.as_bytes());
        last = s.hi as usize;
    }
    out.extend_from_slice(&text[last..]);
    let after = analysis::analyze(&out, snap.version, snap.index.encoding());
    let errors = |s: &Snapshot| {
        s.diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
    };
    let changed = || {
        Err::<(), Refusal>(
            "名前を変えると意味が変わる（別の名前を隠す・隠される、宣言と代入の判定が変わるなど）"
                .into(),
        )
    };
    if errors(&after) > errors(snap) {
        return changed();
    }
    let (Some(old_ix), Some(new_ix)) = (snap.names.as_ref(), after.names.as_ref()) else {
        return changed();
    };
    let new_at: HashMap<(u32, u32), &crate::index::Occ> = new_ix
        .occs
        .iter()
        .map(|o| ((o.span.lo, o.span.hi), o))
        .collect();
    // 書き換えた位置：すべて同じ 1 つの指す先で、その定義は書き換えた定義の位置
    let def = old_ix
        .defs
        .get(&p.target)
        .map(|s| Span::new(shift(s.lo), shift(s.lo) + new.len() as u32));
    let edited: BTreeSet<(u32, u32)> = p.spans.iter().map(|s| (s.lo, s.hi)).collect();
    let mut keys = BTreeSet::new();
    for s in &p.spans {
        let lo = shift(s.lo);
        let Some(o) = new_at.get(&(lo, lo + new.len() as u32)) else {
            return changed();
        };
        if o.targets.len() != 1 {
            return changed();
        }
        keys.insert(format!("{:?}", key(new_ix, &o.targets[0])));
    }
    if keys.len() != 1 {
        return changed();
    }
    if let Some(d) = def
        && keys.iter().next() != Some(&format!("{:?}", Key::Def(d.lo, d.hi)))
    {
        return changed();
    }
    // それ以外の出現の指す先が変わらない
    let map_key = |k: Key| match k {
        Key::Def(lo, hi) => {
            if edited.contains(&(lo, hi)) {
                let l = shift(lo);
                Key::Def(l, l + new.len() as u32)
            } else {
                Key::Def(shift(lo), shift(hi))
            }
        }
        k => k,
    };
    for o in &old_ix.occs {
        if edited.contains(&(o.span.lo, o.span.hi)) {
            continue;
        }
        let Some(n) = new_at.get(&(shift(o.span.lo), shift(o.span.hi))) else {
            return changed();
        };
        let a: Vec<Key> = o.targets.iter().map(|t| map_key(key(old_ix, t))).collect();
        let b: Vec<Key> = n.targets.iter().map(|t| key(new_ix, t)).collect();
        if a != b {
            return changed();
        }
    }
    if new_ix.occs.len() != old_ix.occs.len() {
        return changed();
    }
    Ok(())
}

/// `textDocument/prepareRename`。
pub fn prepare(snap: &Snapshot, pos: lt::Position) -> Result<lt::PrepareRenameResponse, Refusal> {
    let p = plan(snap, pos)?;
    let off = snap.index.offset(pos);
    let s = p
        .spans
        .iter()
        .find(|s| s.lo <= off && off <= s.hi)
        .copied()
        .unwrap_or(p.spans[0]);
    Ok(lt::PrepareRenameResponse::RangeWithPlaceholder {
        range: snap.index.range(s),
        placeholder: p.old,
    })
}

/// `textDocument/rename`。
// `WorkspaceEdit.changes` の型（`HashMap<Uri, _>`）は lsp-types が決めている。
#[allow(clippy::mutable_key_type)]
pub fn rename(
    snap: &Snapshot,
    uri: &lt::Uri,
    pos: lt::Position,
    new: &str,
) -> Result<lt::WorkspaceEdit, Refusal> {
    let p = plan(snap, pos)?;
    let name = check_name(snap, &p.target, new)?;
    if name == p.old {
        return Ok(lt::WorkspaceEdit::default());
    }
    verify(snap, &p, &name)?;
    let edits = p
        .spans
        .iter()
        .map(|s| lt::TextEdit {
            range: snap.index.range(*s),
            new_text: name.clone(),
        })
        .collect();
    let mut changes = HashMap::new();
    changes.insert(uri.clone(), edits);
    Ok(lt::WorkspaceEdit {
        changes: Some(changes),
        ..Default::default()
    })
}
