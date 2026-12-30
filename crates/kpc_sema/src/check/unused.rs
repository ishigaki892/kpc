//! 値が一度も使われない変数の警告（S1002）。宣言が要らないので、`ans` を `asn` と打ち間違えても
//! 新しい変数になるだけでエラーにならない。それを見つける。
//!
//! 数えるのは名前を 1 つだけ書いて宣言した変数（`x = …`・`let x = …`）。入力の変数・ループの変数・
//! 仮引数・タプルの分解・`const` は、使わないのが普通のことも多いので数えない。

use super::{Checker, codes};
use crate::hir::*;
use crate::visit::{self, Node};
use kpc_base::Diagnostic;
use std::collections::BTreeMap;

/// 本体（関数・testcases・根）ごとの文の列。呼ばれない関数の本体も見る。
fn bodies(hir: &Hir) -> Vec<&HirBlock> {
    let fns = hir.fns.iter().map(|f| &f.body);
    let tcs = hir.testcases.iter().map(|t| &t.body);
    let roots = hir.gen_body.iter().chain(&hir.brute_body);
    fns.chain(tcs).chain(roots).collect()
}

/// 本体の外にある式（memo の大きさと `const`）。
fn used_outside<'a>(hir: &'a Hir, f: &mut dyn FnMut(Node<'a>)) {
    for x in &hir.fns {
        if let Some(HirMemo::Array(es)) = &x.memo {
            es.iter().for_each(|e| visit::expr(hir, e, f));
        }
    }
    for c in &hir.consts {
        visit::expr(hir, &c.value, f);
    }
}

/// `read` の型の中の長さの式。
fn read_lens<'a>(t: &'a HirReadType, out: &mut Vec<&'a HirExpr>) {
    match &t.kind {
        HirReadTypeKind::Tuple(ts) => ts.iter().for_each(|t| read_lens(t, out)),
        HirReadTypeKind::Array { elem, len } => {
            if let HirReadLen::Expr(e) = len {
                out.push(e);
            }
            read_lens(elem, out);
        }
        _ => {}
    }
}

impl<'a> Checker<'a> {
    pub(super) fn unused_vars(&mut self) {
        let hir: &'a Hir = self.hir;
        let mut used = vec![false; hir.symbols.len()];
        let mut decls: BTreeMap<SymbolId, kpc_base::Span> = BTreeMap::new();
        let mut lens: Vec<&'a HirExpr> = Vec::new();
        let mut see = |n: Node<'a>, lens: &mut Vec<&'a HirExpr>| match n {
            Node::Expr(e) => match &e.kind {
                HirExprKind::Var(s)
                | HirExprKind::Call {
                    callee: Callee::Var(s),
                    ..
                } => used[s.index()] = true,
                _ => {}
            },
            Node::Stmt(s) => match &s.kind {
                HirStmtKind::Assign { lhs, rhs, .. } if lhs.len() == rhs.len() => {
                    for p in lhs {
                        if let HirPlaceKind::Name { sym, decl: true } = p.kind {
                            decls.insert(sym, hir.span(p.id));
                        }
                    }
                }
                HirStmtKind::Read(items) => items.iter().for_each(|it| read_lens(&it.ty, lens)),
                _ => {}
            },
            Node::Place(_) => {}
        };
        for s in &hir.top {
            visit::stmt(hir, s, &mut |n| see(n, &mut lens));
        }
        for b in bodies(hir) {
            visit::block(hir, b, &mut |n| see(n, &mut lens));
        }
        used_outside(hir, &mut |n| see(n, &mut lens));
        for e in std::mem::take(&mut lens) {
            visit::expr(hir, e, &mut |n| see(n, &mut lens));
        }
        for (s, at) in decls {
            let name = self.name(s);
            if used[s.index()] || name.starts_with('_') || hir.hidden.contains(&s) {
                continue;
            }
            let owner = hir.sym(s).owner;
            // 同じ本体か最上位の、ほかの変数の打ち間違いか
            let others = hir.symbols.iter().enumerate().filter(|(i, o)| {
                *i != s.index()
                    && used[*i]
                    && (o.owner == owner || matches!(o.kind, SymbolKind::TopVar { .. }))
                    && matches!(
                        o.kind,
                        SymbolKind::TopVar { .. } | SymbolKind::Local | SymbolKind::Param { .. }
                    )
            });
            let others = others.map(|(_, o)| self.interner.resolve(o.name));
            let help = match kpc_base::similar(&name, others) {
                Some(c) => format!(
                    "`{c}` の打ち間違いなら直す。使わない変数なら、消すか名前を `_{name}` にする"
                ),
                None => format!("使わない変数なら、消すか名前を `_{name}` にする"),
            };
            let d = Diagnostic::new(
                codes::UNUSED_VAR,
                at,
                format!("変数 `{name}` の値が一度も使われていない"),
            )
            .help(help);
            self.push(d);
        }
    }
}
