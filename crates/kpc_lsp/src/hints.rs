//! インレイヒント（LSP 7.11）。型注釈の無い宣言の横に推論した型を出す。どこに注釈が無いかは
//! AST で、その名前が宣言かどうかと型は索引（6.1・6.3）で決める。

use crate::index::{Role, Target};
use crate::requests::Views;
use crate::shift::View;
use kpc_base::Span;
use kpc_sema::Ty;
use kpc_sema::hir::SymbolKind;
use kpc_sema::typed::InstanceKind;
use kpc_syntax::ast;
use kpc_syntax::visit::{self as av, Visitor};
use kpc_syntax::{Punct, TokenKind};
use lsp_types as lt;

/// 型を出す候補：名前の位置（型は名前の後ろ）と、戻り値の型を出す関数の `)` の位置。
#[derive(Default)]
struct Spots {
    names: Vec<Span>,
    /// （関数の名前の位置, 仮引数の並びの `(` の位置）
    rets: Vec<(Span, Span)>,
}

struct Collect<'a> {
    spans: &'a [Span],
    out: Spots,
}

impl Collect<'_> {
    fn place(&mut self, p: &ast::Place) {
        match &p.kind {
            ast::PlaceKind::Name(i) => self.out.names.push(self.spans[i.id.index()]),
            ast::PlaceKind::Tuple(ps) => {
                for q in ps {
                    self.place(q);
                }
            }
            _ => {}
        }
    }
}

impl Visitor for Collect<'_> {
    fn visit_item(&mut self, item: &ast::Item) {
        if let ast::ItemKind::Const { name, ty: None, .. } = &item.kind {
            self.out.names.push(self.spans[name.id.index()]);
        }
        av::walk_item(self, item);
    }

    fn visit_fn(&mut self, f: &ast::FnDecl) {
        if f.ret.is_none()
            && let ast::FnName::Ident(n) = &f.name
        {
            self.out
                .rets
                .push((self.spans[n.id.index()], self.spans[f.id.index()]));
        }
        av::walk_fn(self, f);
    }

    fn visit_stmt(&mut self, s: &ast::Stmt) {
        match &s.kind {
            ast::StmtKind::Assign { lhs, .. } | ast::StmtKind::LetMany { lhs, ty: None, .. } => {
                for p in lhs {
                    self.place(p);
                }
            }
            ast::StmtKind::Let { name, ty: None, .. } => {
                self.out.names.push(self.spans[name.id.index()])
            }
            _ => {}
        }
        av::walk_stmt(self, s);
    }

    fn visit_for_pat(&mut self, p: &ast::ForPat) {
        if let ast::ForPat::Name { name, .. } = p {
            self.out.names.push(self.spans[name.id.index()]);
        }
        av::walk_for_pat(self, p);
    }

    fn visit_expr(&mut self, e: &ast::Expr) {
        if let ast::ExprKind::Closure { params, body } = &e.kind {
            for p in params {
                if p.ty.is_none() {
                    self.visit_for_pat(&p.pat);
                }
            }
            self.visit_expr(body);
            return;
        }
        av::walk_expr(self, e);
    }
}

/// すべてのインスタンスで同じ型（違えば None。7.11）。
fn same<'a>(mut tys: impl Iterator<Item = &'a Ty>) -> Option<&'a Ty> {
    let first = tys.next()?;
    (tys.all(|t| t == first) && !matches!(first, Ty::Error | Ty::Never)).then_some(first)
}

/// `textDocument/inlayHint`。`types` は型のヒント、`coercions` は暗黙の型変換のヒントを出すか
/// （設定 7.13）。
pub fn inlay_hints(
    views: &Views,
    range: lt::Range,
    types: bool,
    coercions: bool,
) -> Vec<lt::InlayHint> {
    let Some(v) = views.typed.as_ref() else {
        return Vec::new();
    };
    let snap = v.snap;
    let (Some(hir), Some(typed), Some(ix)) = (
        snap.front.hir.as_ref(),
        snap.front.typed.as_ref(),
        snap.names.as_ref(),
    ) else {
        return Vec::new();
    };
    let mut c = Collect {
        spans: &snap.front.ast.spans,
        out: Spots::default(),
    };
    av::walk_ast(&mut c, &snap.front.ast);
    let show = |t: &Ty| t.show(hir, &snap.interner).to_string();
    // (古い版の位置, ラベル, 種類)
    let mut raw: Vec<(u32, String, Span)> = Vec::new();
    if !types {
        c.out = Spots::default();
    }
    for s in c.out.names {
        let Some(o) = ix.occs.iter().find(|o| o.span == s) else {
            continue;
        };
        let [Target::Sym(sym)] = o.targets.as_slice() else {
            continue;
        };
        if o.role != Role::Def {
            continue;
        }
        if matches!(
            hir.sym(*sym).kind,
            SymbolKind::Fn(_) | SymbolKind::Struct(_) | SymbolKind::Enum(_)
        ) {
            continue;
        }
        let Some(tys) = ix.sym_types.get(sym) else {
            continue;
        };
        if let Some(t) = same(tys.iter().map(|(_, t)| t)) {
            if matches!(t, Ty::Closure(_)) {
                continue;
            }
            raw.push((s.hi, format!(": {}", show(t)), s));
        }
    }
    for (name, _) in c.out.rets {
        let Some(o) = ix.occs.iter().find(|o| o.span == name) else {
            continue;
        };
        let [Target::Sym(sym)] = o.targets.as_slice() else {
            continue;
        };
        let SymbolKind::Fn(f) = hir.sym(*sym).kind else {
            continue;
        };
        let rets = typed
            .instances
            .iter()
            .filter(|i| i.kind == InstanceKind::Fn(f))
            .map(|i| &i.ret);
        let Some(t) = same(rets) else { continue };
        if matches!(t, Ty::Unit) {
            continue;
        }
        let Some(close) = params_close(snap, name.hi) else {
            continue;
        };
        raw.push((close.hi, format!(" -> {}", show(t)), close));
    }
    if coercions {
        let mut seen = std::collections::BTreeSet::new();
        for ((_, id), (from, to)) in &typed.coercions {
            if id.index() >= hir.spans.len() {
                continue;
            }
            let sp = hir.span(*id);
            let label = format!(" ({} -> {})", show(from), show(to));
            if seen.insert((sp.lo, sp.hi, label.clone())) {
                raw.push((sp.hi, label, sp));
            }
        }
    }
    let cur = views.cur;
    let lo = cur.index.offset(range.start);
    let hi = cur.index.offset(range.end);
    let mut out: Vec<(u32, lt::InlayHint)> = Vec::new();
    for (pos, label, anchor) in raw {
        let Some(new_pos) = shift_pos(v, anchor, pos) else {
            continue;
        };
        if new_pos < lo || new_pos > hi {
            continue;
        }
        out.push((
            new_pos,
            lt::InlayHint {
                position: cur.index.position(new_pos),
                label: lt::InlayHintLabel::String(label.clone()),
                kind: Some(lt::InlayHintKind::TYPE),
                text_edits: None,
                tooltip: None,
                padding_left: None,
                padding_right: None,
                data: None,
            },
        ));
    }
    out.sort_by_key(|(p, h)| (*p, format!("{:?}", h.label)));
    out.into_iter().map(|(_, h)| h).collect()
}

/// 関数の名前の後ろの、仮引数の並びを閉じる `)` の位置。
fn params_close(snap: &crate::analysis::Snapshot, after: u32) -> Option<Span> {
    let toks = &snap.front.tokens;
    let i = toks.partition_point(|t| t.span.lo < after);
    let mut depth = 0;
    for t in &toks[i..] {
        match t.kind {
            TokenKind::Punct(Punct::LParen) => depth += 1,
            TokenKind::Punct(Punct::RParen) => {
                depth -= 1;
                if depth == 0 {
                    return Some(t.span);
                }
            }
            TokenKind::Punct(Punct::LBrace) if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// 古い版の位置を今の本文へずらす。古い版で答えるときは、編集した行には出さない（7.11）。
fn shift_pos(v: &View, anchor: Span, pos: u32) -> Option<u32> {
    if v.is_current() {
        return Some(pos);
    }
    let ix = &v.snap.index;
    let line = ix.position(anchor.lo).line;
    let line_span = Span::new(
        ix.offset(lt::Position::new(line, 0)),
        ix.offset(lt::Position::new(line + 1, 0)),
    );
    v.to_new(line_span)?;
    let n = v.to_new(anchor)?;
    Some(pos - anchor.hi + n.hi)
}
