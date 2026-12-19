//! 下げが扱える範囲の確かめ（暫定）。
//!
//! 型推論は全文法を扱うが、下げはまだ全部を作っていない（CLAUDE.md 7 章の 8 を層ごとに進めている）。
//! 下げを広げる（実装の順番 8）までは、範囲の外の構文・型があれば下げる前に見つけて
//! 「開発中」の診断にし、下げの中で内部エラーにしない。下げを広げたら消す。

use kpc_base::Span;
use kpc_sema::hir::*;
use kpc_sema::ty::Ty;
use kpc_sema::typed::{InstanceKind, RootKind, TypedHir};

/// 範囲の外の最初のもの（位置と、何が扱えないか）。
pub fn unsupported(hir: &Hir, typed: &TypedHir) -> Option<(Span, String)> {
    let mut found: Vec<(Span, String)> = Vec::new();
    for inst in &typed.instances {
        match inst.kind {
            InstanceKind::Root(RootKind::Top) => {}
            InstanceKind::Root(_) => {}
            InstanceKind::Testcases(t) => {
                found.push((hir.span(hir.testcases[t.index()].id), "testcases".into()))
            }
            InstanceKind::Fn(f) => {
                let func = hir.func(f);
                if func.parent.is_some() {
                    found.push((func.name_span, "ネストした関数".into()));
                }
                if func.memo.is_some() {
                    found.push((func.name_span, "memo fn".into()));
                }
            }
        }
    }
    if hir.gen_body.is_some() || hir.brute_body.is_some() {
        found.push((Span { lo: 0, hi: 0 }, "gen / brute".into()));
    }
    let types = typed
        .expr_types
        .iter()
        .map(|((_, n), t)| (typed.span(hir, *n), t))
        .chain(
            typed
                .sym_types
                .iter()
                .map(|((_, s), t)| (hir.sym(*s).decl, t)),
        )
        .chain(
            typed
                .global_types
                .iter()
                .map(|(s, t)| (hir.sym(*s).decl, t)),
        );
    for (sp, t) in types {
        if !ty_ok(t) {
            found.push((sp, format!("型 {t}")));
        }
    }
    let mut w = Walker {
        hir,
        found: Vec::new(),
    };
    for s in &hir.top {
        w.stmt(s);
    }
    for f in &hir.fns {
        w.block(&f.body);
    }
    found.extend(w.found);
    found
        .into_iter()
        .min_by_key(|(s, m)| (s.lo, s.hi, m.clone()))
}

fn ty_ok(t: &Ty) -> bool {
    match t {
        Ty::Int
        | Ty::I128
        | Ty::Float
        | Ty::F80
        | Ty::Bool
        | Ty::Char
        | Ty::Str
        | Ty::Range
        | Ty::Unit
        | Ty::Never => true,
        Ty::Tuple(ts) => ts.iter().all(ty_ok),
        Ty::Vec(e) => ty_ok(e),
        Ty::Coll(_, ts) => ts.iter().all(ty_ok),
        Ty::Struct(_) | Ty::Enum(_) => true,
        _ => false,
    }
}

struct Walker<'a> {
    hir: &'a Hir,
    found: Vec<(Span, String)>,
}

impl Walker<'_> {
    fn no(&mut self, e: &HirExpr, what: &str) {
        self.found.push((self.hir.span(e.id), what.to_string()));
    }

    fn block(&mut self, b: &HirBlock) {
        for s in &b.stmts {
            self.stmt(s);
        }
        if let Some(t) = &b.tail {
            self.expr(t);
        }
    }

    fn place(&mut self, p: &HirPlace) {
        match &p.kind {
            HirPlaceKind::Name { .. } | HirPlaceKind::Wild => {}
            HirPlaceKind::Index { base, index } => {
                self.expr(base);
                self.expr(index);
            }
            HirPlaceKind::TupleIndex { base, .. } => self.expr(base),
            HirPlaceKind::Tuple(ps) => {
                for q in ps {
                    self.place(q);
                }
            }
            HirPlaceKind::Field { base, .. } => self.expr(base),
        }
    }

    fn stmt(&mut self, s: &HirStmt) {
        match &s.kind {
            HirStmtKind::Assign { lhs, rhs, .. } => {
                for p in lhs {
                    self.place(p);
                }
                for e in rhs {
                    self.expr(e);
                }
            }
            HirStmtKind::Compound { lhs, rhs, .. } => {
                self.place(lhs);
                self.expr(rhs);
            }
            HirStmtKind::Read(items) => {
                for it in items {
                    self.place(&it.place);
                }
            }
            HirStmtKind::Expr(e) => self.expr(e),
            HirStmtKind::Testcases(_) | HirStmtKind::Const(_) | HirStmtKind::Fn(_) => {}
        }
    }

    fn expr(&mut self, e: &HirExpr) {
        match &e.kind {
            HirExprKind::Int { .. }
            | HirExprKind::Float { .. }
            | HirExprKind::Bool(_)
            | HirExprKind::Char(_)
            | HirExprKind::Str(_)
            | HirExprKind::Var(_)
            | HirExprKind::Const { .. }
            | HirExprKind::Continue { .. } => {}
            HirExprKind::FStr(parts) => {
                for p in parts {
                    if let HirFStrPart::Expr(x) = p {
                        self.expr(x);
                    }
                }
            }
            HirExprKind::Paren(x) | HirExprKind::FromEnd(x) => self.expr(x),
            HirExprKind::Unary { expr, .. } => self.expr(expr),
            HirExprKind::Binary { lhs, rhs, .. } => {
                self.expr(lhs);
                self.expr(rhs);
            }
            HirExprKind::ChainCompare { terms, ops } => {
                if ops.iter().any(|o| matches!(o, CmpOp::In | CmpOp::NotIn)) {
                    self.no(e, "連鎖比較の in");
                }
                for t in terms {
                    self.expr(t);
                }
            }
            HirExprKind::Range { lo, hi, .. } => {
                self.expr(lo);
                self.expr(hi);
            }
            HirExprKind::Call { callee, args } => {
                let ok = match callee {
                    Callee::User(_) | Callee::TypeConv(_) | Callee::Struct(_) => true,
                    Callee::Builtin(b) => !matches!(
                        b,
                        Builtin::Dbg
                            | Builtin::Adj
                            | Builtin::Bfs
                            | Builtin::Toposort
                            | Builtin::Dijkstra
                            | Builtin::Segtree
                            | Builtin::LazySegtree
                            | Builtin::Dsu
                            | Builtin::Fenwick
                            | Builtin::SccGraph
                            | Builtin::MaxFlow
                            | Builtin::McfGraph
                            | Builtin::TwoSat
                            | Builtin::Convolution
                            | Builtin::SuffixArray
                            | Builtin::LcpArray
                            | Builtin::ZAlgorithm
                            | Builtin::PowMod
                            | Builtin::InvMod
                            | Builtin::FloorSum
                            | Builtin::Crt
                    ),
                    _ => false,
                };
                if !ok {
                    self.no(e, "この呼び出し");
                }
                for a in args {
                    self.expr(&a.value);
                }
            }
            HirExprKind::MethodCall { recv, args, .. } => {
                self.expr(recv);
                for a in args {
                    self.expr(&a.value);
                }
            }
            HirExprKind::If { cond, then, els } => {
                self.expr(cond);
                self.block(then);
                if let Some(x) = els {
                    self.expr(x);
                }
            }
            HirExprKind::Block(b) | HirExprKind::Loop { body: b } => self.block(b),
            HirExprKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            HirExprKind::For { iter, body, .. } => {
                self.expr(iter);
                self.block(body);
            }
            HirExprKind::Break { value, .. } => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            HirExprKind::Return(v) => {
                if let Some(v) = v {
                    self.expr(v);
                }
            }
            HirExprKind::Index { base, index } => {
                self.expr(base);
                self.expr(index);
            }
            HirExprKind::Slice { base, lo, hi, .. } => {
                self.expr(base);
                for x in [lo, hi].into_iter().flatten() {
                    self.expr(x);
                }
            }
            HirExprKind::TupleIndex { base, .. } => self.expr(base),
            HirExprKind::Tuple(xs) | HirExprKind::Array(xs) => {
                for x in xs {
                    self.expr(x);
                }
            }
            HirExprKind::Repeat { elem, count } => {
                self.expr(elem);
                self.expr(count);
            }
            HirExprKind::Collection { elems, .. } => {
                for x in elems {
                    self.expr(x);
                }
            }
            HirExprKind::MapLit { entries, .. } => {
                for (k, v) in entries {
                    self.expr(k);
                    self.expr(v);
                }
            }
            HirExprKind::Comprehension { elem, clauses } => {
                self.expr(elem);
                for c in clauses {
                    self.expr(&c.iter);
                    for x in &c.conds {
                        self.expr(x);
                    }
                }
            }
            HirExprKind::StructLit { fields, .. } => {
                for (_, _, x) in fields {
                    self.expr(x);
                }
            }
            HirExprKind::Field { base, .. } => self.expr(base),
            HirExprKind::Variant { .. } => {}
            HirExprKind::Match { scrut, arms } => {
                self.expr(scrut);
                for a in arms {
                    if let Some(g) = &a.guard {
                        self.expr(g);
                    }
                    self.expr(&a.body);
                }
            }
            _ => self.no(e, "この式"),
        }
    }
}
