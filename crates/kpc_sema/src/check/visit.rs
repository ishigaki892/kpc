//! HIR のすべての式と左辺をたどる小さな訪問器。ネストした関数の本体には入らない
//! （別の本体として扱う）。クロージャの本体には入る。

use crate::hir::*;

pub(super) enum Node<'a> {
    Expr(&'a HirExpr),
    Place(&'a HirPlace),
}

pub(super) fn expr<'a>(hir: &'a Hir, e: &'a HirExpr, f: &mut dyn FnMut(Node<'a>)) {
    f(Node::Expr(e));
    let mut x = |c: &'a HirExpr| expr(hir, c, f);
    match &e.kind {
        HirExprKind::Int { .. }
        | HirExprKind::Float { .. }
        | HirExprKind::Bool(_)
        | HirExprKind::Char(_)
        | HirExprKind::Str(_)
        | HirExprKind::Var(_)
        | HirExprKind::Const { .. }
        | HirExprKind::Continue { .. }
        | HirExprKind::Variant { .. }
        | HirExprKind::MemoClear(_)
        | HirExprKind::AdjMode { .. }
        | HirExprKind::Return(None) => {}
        HirExprKind::FStr(parts) => {
            for p in parts {
                if let HirFStrPart::Expr(c) = p {
                    x(c);
                }
            }
        }
        HirExprKind::Unary { expr: c, .. }
        | HirExprKind::Paren(c)
        | HirExprKind::FromEnd(c)
        | HirExprKind::Return(Some(c))
        | HirExprKind::Field { base: c, .. }
        | HirExprKind::TupleIndex { base: c, .. } => x(c),
        HirExprKind::Break { value, .. } => {
            if let Some(c) = value {
                x(c);
            }
        }
        HirExprKind::Binary { lhs, rhs, .. } => {
            x(lhs);
            x(rhs);
        }
        HirExprKind::ChainCompare { terms, .. }
        | HirExprKind::Tuple(terms)
        | HirExprKind::Array(terms) => {
            for t in terms {
                x(t);
            }
        }
        HirExprKind::Collection { elems, .. } => {
            for t in elems {
                x(t);
            }
        }
        HirExprKind::Range { lo, hi, .. } => {
            x(lo);
            x(hi);
        }
        HirExprKind::Call { callee, args } => {
            if let Callee::Expr(c) = callee {
                x(c);
            }
            for a in args {
                x(&a.value);
            }
        }
        HirExprKind::MethodCall { recv, args, .. } => {
            x(recv);
            for a in args {
                x(&a.value);
            }
        }
        HirExprKind::If { cond, then, els } => {
            expr(hir, cond, f);
            block(hir, then, f);
            if let Some(c) = els {
                expr(hir, c, f);
            }
        }
        HirExprKind::Block(b) | HirExprKind::Loop { body: b } => block(hir, b, f),
        HirExprKind::While { cond, body } => {
            expr(hir, cond, f);
            block(hir, body, f);
        }
        HirExprKind::For { iter, body, .. } => {
            expr(hir, iter, f);
            block(hir, body, f);
        }
        HirExprKind::Match { scrut, arms } => {
            expr(hir, scrut, f);
            for a in arms {
                if let Some(g) = &a.guard {
                    expr(hir, g, f);
                }
                expr(hir, &a.body, f);
            }
        }
        HirExprKind::Index { base, index } => {
            x(base);
            x(index);
        }
        HirExprKind::Slice { base, lo, hi, .. } => {
            x(base);
            if let Some(c) = lo {
                x(c);
            }
            if let Some(c) = hi {
                x(c);
            }
        }
        HirExprKind::Repeat { elem, count } => {
            x(elem);
            x(count);
        }
        HirExprKind::Comprehension { elem, clauses } => {
            for c in clauses {
                expr(hir, &c.iter, f);
                for k in &c.conds {
                    expr(hir, k, f);
                }
            }
            expr(hir, elem, f);
        }
        HirExprKind::MapLit { entries, .. } => {
            for (k, v) in entries {
                x(k);
                x(v);
            }
        }
        HirExprKind::StructLit { fields, .. } => {
            for (_, _, v) in fields {
                x(v);
            }
        }
        HirExprKind::Closure(c) => expr(hir, &hir.closure(*c).body, f),
    }
}

pub(super) fn block<'a>(hir: &'a Hir, b: &'a HirBlock, f: &mut dyn FnMut(Node<'a>)) {
    for s in &b.stmts {
        stmt(hir, s, f);
    }
    if let Some(t) = &b.tail {
        expr(hir, t, f);
    }
}

pub(super) fn stmt<'a>(hir: &'a Hir, s: &'a HirStmt, f: &mut dyn FnMut(Node<'a>)) {
    match &s.kind {
        HirStmtKind::Assign { lhs, rhs, .. } => {
            for e in rhs {
                expr(hir, e, f);
            }
            for p in lhs {
                place(hir, p, f);
            }
        }
        HirStmtKind::Compound { lhs, rhs, .. } => {
            expr(hir, rhs, f);
            place(hir, lhs, f);
        }
        HirStmtKind::Read(items) => {
            for it in items {
                place(hir, &it.place, f);
            }
        }
        HirStmtKind::Expr(e) => expr(hir, e, f),
        HirStmtKind::Testcases(t) => {
            let tc = &hir.testcases[t.index()];
            if let Some(c) = &tc.count {
                expr(hir, c, f);
            }
        }
        HirStmtKind::Const(_) | HirStmtKind::Fn(_) => {}
    }
}

pub(super) fn place<'a>(hir: &'a Hir, p: &'a HirPlace, f: &mut dyn FnMut(Node<'a>)) {
    f(Node::Place(p));
    match &p.kind {
        HirPlaceKind::Name { .. } | HirPlaceKind::Wild => {}
        HirPlaceKind::Index { base, index } => {
            expr(hir, base, f);
            expr(hir, index, f);
        }
        HirPlaceKind::Field { base, .. } | HirPlaceKind::TupleIndex { base, .. } => {
            expr(hir, base, f)
        }
        HirPlaceKind::Tuple(ps) => {
            for q in ps {
                place(hir, q, f);
            }
        }
    }
}

/// 式や左辺が直接名指すシンボル（`x`、`x = …` の `x`）。
pub(super) fn named_sym(n: &Node) -> Option<SymbolId> {
    match n {
        Node::Expr(e) => match e.kind {
            HirExprKind::Var(s) => Some(s),
            _ => None,
        },
        Node::Place(p) => match p.kind {
            HirPlaceKind::Name { sym, .. } => Some(sym),
            _ => None,
        },
    }
}
