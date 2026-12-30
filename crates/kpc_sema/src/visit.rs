//! HIR のすべての式と左辺をたどる小さな訪問器。ネストした関数の本体には入らない
//! （別の本体として扱う）。クロージャの本体には、`_in` 版の `cl` が真のときだけ入る
//! （意味検査は入る。下げのキャプチャの解析はクロージャを別の本体として扱う）。

use crate::hir::*;

#[derive(Clone, Copy)]
pub enum Node<'a> {
    Expr(&'a HirExpr),
    Place(&'a HirPlace),
    /// 文（中の式と左辺より先に渡す）。
    Stmt(&'a HirStmt),
}

pub fn expr_in<'a>(hir: &'a Hir, e: &'a HirExpr, cl: bool, f: &mut dyn FnMut(Node<'a>)) {
    f(Node::Expr(e));
    let mut x = |c: &'a HirExpr| expr_in(hir, c, cl, f);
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
                if let HirFStrPart::Expr(c, _) = p {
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
            expr_in(hir, cond, cl, f);
            block_in(hir, then, cl, f);
            if let Some(c) = els {
                expr_in(hir, c, cl, f);
            }
        }
        HirExprKind::Block(b) | HirExprKind::Loop { body: b } => block_in(hir, b, cl, f),
        HirExprKind::While { cond, body } => {
            expr_in(hir, cond, cl, f);
            block_in(hir, body, cl, f);
        }
        HirExprKind::For { iter, body, .. } => {
            expr_in(hir, iter, cl, f);
            block_in(hir, body, cl, f);
        }
        HirExprKind::Match { scrut, arms } => {
            expr_in(hir, scrut, cl, f);
            for a in arms {
                if let Some(g) = &a.guard {
                    expr_in(hir, g, cl, f);
                }
                expr_in(hir, &a.body, cl, f);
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
        HirExprKind::Comprehension { elem, clauses, .. } => {
            for c in clauses {
                expr_in(hir, &c.iter, cl, f);
                for k in &c.conds {
                    expr_in(hir, k, cl, f);
                }
            }
            expr_in(hir, elem, cl, f);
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
        HirExprKind::Closure(c) => {
            if cl {
                expr_in(hir, &hir.closure(*c).body, cl, f)
            }
        }
    }
}

pub fn block_in<'a>(hir: &'a Hir, b: &'a HirBlock, cl: bool, f: &mut dyn FnMut(Node<'a>)) {
    for s in &b.stmts {
        stmt_in(hir, s, cl, f);
    }
    if let Some(t) = &b.tail {
        expr_in(hir, t, cl, f);
    }
}

pub fn stmt_in<'a>(hir: &'a Hir, s: &'a HirStmt, cl: bool, f: &mut dyn FnMut(Node<'a>)) {
    f(Node::Stmt(s));
    match &s.kind {
        HirStmtKind::Assign { lhs, rhs, .. } => {
            for e in rhs {
                expr_in(hir, e, cl, f);
            }
            for p in lhs {
                place_in(hir, p, cl, f);
            }
        }
        HirStmtKind::Compound { lhs, rhs, .. } => {
            expr_in(hir, rhs, cl, f);
            place_in(hir, lhs, cl, f);
        }
        HirStmtKind::Read(items) => {
            for it in items {
                place_in(hir, &it.place, cl, f);
            }
        }
        HirStmtKind::Expr(e) => expr_in(hir, e, cl, f),
        HirStmtKind::Testcases(t) => {
            let tc = &hir.testcases[t.index()];
            if let Some(c) = &tc.count {
                expr_in(hir, c, cl, f);
            }
        }
        HirStmtKind::Watch(items) => {
            for it in items {
                expr_in(hir, &it.var, cl, f);
            }
        }
        HirStmtKind::Const(_) | HirStmtKind::Fn(_) => {}
    }
}

pub fn place_in<'a>(hir: &'a Hir, p: &'a HirPlace, cl: bool, f: &mut dyn FnMut(Node<'a>)) {
    f(Node::Place(p));
    match &p.kind {
        HirPlaceKind::Name { .. } | HirPlaceKind::Wild => {}
        HirPlaceKind::Index { base, index } => {
            expr_in(hir, base, cl, f);
            expr_in(hir, index, cl, f);
        }
        HirPlaceKind::Field { base, .. } | HirPlaceKind::TupleIndex { base, .. } => {
            expr_in(hir, base, cl, f)
        }
        HirPlaceKind::Tuple(ps) => {
            for q in ps {
                place_in(hir, q, cl, f);
            }
        }
    }
}

/// 式や左辺が直接名指すシンボル（`x`、`x = …` の `x`）。
pub fn named_sym(n: &Node) -> Option<SymbolId> {
    match n {
        Node::Expr(e) => match e.kind {
            HirExprKind::Var(s) => Some(s),
            _ => None,
        },
        Node::Place(p) => match p.kind {
            HirPlaceKind::Name { sym, .. } => Some(sym),
            _ => None,
        },
        Node::Stmt(_) => None,
    }
}

pub fn expr<'a>(hir: &'a Hir, e: &'a HirExpr, f: &mut dyn FnMut(Node<'a>)) {
    expr_in(hir, e, true, f)
}

pub fn block<'a>(hir: &'a Hir, b: &'a HirBlock, f: &mut dyn FnMut(Node<'a>)) {
    block_in(hir, b, true, f)
}

pub fn stmt<'a>(hir: &'a Hir, s: &'a HirStmt, f: &mut dyn FnMut(Node<'a>)) {
    stmt_in(hir, s, true, f)
}

pub fn place<'a>(hir: &'a Hir, p: &'a HirPlace, f: &mut dyn FnMut(Node<'a>)) {
    place_in(hir, p, true, f)
}
