//! スコープの木（クロージャの返却と格納の検査に使う。全体 6.3）。
//!
//! ブロック・関数・クロージャ・`for`・`match` の分岐・内包表記ごとにスコープを 1 つ作り、
//! 各シンボルがどのスコープで宣言されたかを記録する。最上位の関数とメソッドは、
//! 本体の最上位のスコープの子とする。

use crate::hir::*;
use std::collections::HashMap;

pub(super) type ScopeId = usize;

pub(super) struct Scopes {
    parent: Vec<Option<ScopeId>>,
    /// スコープが属する本体（関数・クロージャ・testcases・根）。
    unit: Vec<Owner>,
    sym: HashMap<SymbolId, ScopeId>,
}

impl Scopes {
    pub(super) fn build(hir: &Hir) -> Scopes {
        let mut s = Scopes {
            parent: Vec::new(),
            unit: Vec::new(),
            sym: HashMap::new(),
        };
        let root = s.new_scope(None, Owner::Top);
        let mut b = Builder { hir, s: &mut s };
        for st in &hir.top {
            b.stmt(st, root, Owner::Top);
        }
        for (i, f) in hir.fns.iter().enumerate() {
            if f.parent.is_none() {
                b.func(FnId(i as u32), root);
            }
        }
        for (body, unit) in [(&hir.gen_body, Owner::Gen), (&hir.brute_body, Owner::Brute)] {
            if let Some(blk) = body {
                let sc = b.s.new_scope(Some(root), unit);
                b.block(blk, sc, unit);
            }
        }
        s
    }

    fn new_scope(&mut self, parent: Option<ScopeId>, unit: Owner) -> ScopeId {
        self.parent.push(parent);
        self.unit.push(unit);
        self.parent.len() - 1
    }

    pub(super) fn of_sym(&self, s: SymbolId) -> Option<ScopeId> {
        self.sym.get(&s).copied()
    }

    pub(super) fn unit(&self, sc: ScopeId) -> Owner {
        self.unit[sc]
    }

    fn depth(&self, mut sc: ScopeId) -> usize {
        let mut d = 0;
        while let Some(p) = self.parent[sc] {
            sc = p;
            d += 1;
        }
        d
    }

    /// `inner` が `outer` と同じか、その内側か。
    pub(super) fn within(&self, inner: ScopeId, outer: ScopeId) -> bool {
        let mut x = Some(inner);
        while let Some(s) = x {
            if s == outer {
                return true;
            }
            x = self.parent[s];
        }
        false
    }

    /// クロージャのキャプチャのうち、いちばん内側のスコープ（キャプチャの寿命の終わり）。
    pub(super) fn innermost(&self, hir: &Hir, caps: &[Capture]) -> Option<ScopeId> {
        caps.iter()
            .filter_map(|c| match c {
                Capture::Var(s) => self.of_sym(*s),
                Capture::Memo(f) => self.of_sym(hir.func(*f).sym),
            })
            .max_by_key(|&sc| self.depth(sc))
    }
}

struct Builder<'a, 'b> {
    hir: &'a Hir,
    s: &'b mut Scopes,
}

impl Builder<'_, '_> {
    fn declare(&mut self, sym: SymbolId, sc: ScopeId) {
        self.s.sym.entry(sym).or_insert(sc);
    }

    fn func(&mut self, f: FnId, parent: ScopeId) {
        let hir = self.hir;
        let func = hir.func(f);
        let unit = Owner::Fn(f);
        self.declare(func.sym, parent);
        let fs = self.s.new_scope(Some(parent), unit);
        for p in &func.params {
            self.declare(p.sym, fs);
        }
        self.block(&func.body, fs, unit);
    }

    fn block(&mut self, b: &HirBlock, sc: ScopeId, unit: Owner) {
        let bs = self.s.new_scope(Some(sc), unit);
        for st in &b.stmts {
            self.stmt(st, bs, unit);
        }
        if let Some(t) = &b.tail {
            self.expr(t, bs, unit);
        }
    }

    fn stmt(&mut self, st: &HirStmt, sc: ScopeId, unit: Owner) {
        let hir = self.hir;
        match &st.kind {
            HirStmtKind::Assign { lhs, rhs, .. } => {
                for e in rhs {
                    self.expr(e, sc, unit);
                }
                for p in lhs {
                    self.place(p, sc, unit);
                }
            }
            HirStmtKind::Compound { lhs, rhs, .. } => {
                self.expr(rhs, sc, unit);
                self.place(lhs, sc, unit);
            }
            HirStmtKind::Read(items) => {
                for it in items {
                    self.place(&it.place, sc, unit);
                }
            }
            HirStmtKind::Expr(e) => self.expr(e, sc, unit),
            HirStmtKind::Testcases(t) => {
                let tc = &hir.testcases[t.index()];
                if let Some(c) = &tc.count {
                    self.expr(c, sc, unit);
                }
                let u = Owner::Testcases(*t);
                let ts = self.s.new_scope(Some(sc), u);
                self.block(&tc.body, ts, u);
            }
            HirStmtKind::Watch(items) => {
                for it in items {
                    self.expr(&it.var, sc, unit);
                }
            }
            HirStmtKind::Const(_) => {}
            HirStmtKind::Fn(f) => self.func(*f, sc),
        }
    }

    fn place(&mut self, p: &HirPlace, sc: ScopeId, unit: Owner) {
        match &p.kind {
            HirPlaceKind::Name { sym, decl } => {
                if *decl {
                    self.declare(*sym, sc);
                }
            }
            HirPlaceKind::Wild => {}
            HirPlaceKind::Index { base, index } => {
                self.expr(base, sc, unit);
                self.expr(index, sc, unit);
            }
            HirPlaceKind::Field { base, .. } | HirPlaceKind::TupleIndex { base, .. } => {
                self.expr(base, sc, unit)
            }
            HirPlaceKind::Tuple(ps) => {
                for q in ps {
                    self.place(q, sc, unit);
                }
            }
        }
    }

    fn for_pat(&mut self, p: &HirForPat, sc: ScopeId) {
        match &p.kind {
            HirForPatKind::Bind(s) => self.declare(*s, sc),
            HirForPatKind::Wild => {}
            HirForPatKind::Tuple(ps) => {
                for q in ps {
                    self.for_pat(q, sc);
                }
            }
        }
    }

    fn pat(&mut self, p: &HirPat, sc: ScopeId) {
        match &p.kind {
            HirPatKind::Bind(s) => self.declare(*s, sc),
            HirPatKind::Tuple(ps) | HirPatKind::Or(ps) => {
                for q in ps {
                    self.pat(q, sc);
                }
            }
            _ => {}
        }
    }

    fn expr(&mut self, e: &HirExpr, sc: ScopeId, unit: Owner) {
        let hir = self.hir;
        match &e.kind {
            HirExprKind::If { cond, then, els } => {
                self.expr(cond, sc, unit);
                self.block(then, sc, unit);
                if let Some(x) = els {
                    self.expr(x, sc, unit);
                }
            }
            HirExprKind::Block(b) | HirExprKind::Loop { body: b } => self.block(b, sc, unit),
            HirExprKind::While { cond, body } => {
                self.expr(cond, sc, unit);
                self.block(body, sc, unit);
            }
            HirExprKind::For { pat, iter, body } => {
                self.expr(iter, sc, unit);
                let fs = self.s.new_scope(Some(sc), unit);
                self.for_pat(pat, fs);
                self.block(body, fs, unit);
            }
            HirExprKind::Match { scrut, arms } => {
                self.expr(scrut, sc, unit);
                for a in arms {
                    let asc = self.s.new_scope(Some(sc), unit);
                    self.pat(&a.pat, asc);
                    if let Some(g) = &a.guard {
                        self.expr(g, asc, unit);
                    }
                    self.expr(&a.body, asc, unit);
                }
            }
            HirExprKind::Comprehension { elem, clauses, .. } => {
                let cs = self.s.new_scope(Some(sc), unit);
                for c in clauses {
                    self.expr(&c.iter, cs, unit);
                    self.for_pat(&c.pat, cs);
                    for k in &c.conds {
                        self.expr(k, cs, unit);
                    }
                }
                self.expr(elem, cs, unit);
            }
            HirExprKind::Closure(c) => {
                let u = Owner::Closure(*c);
                let cs = self.s.new_scope(Some(sc), u);
                let cl = hir.closure(*c);
                for p in &cl.params {
                    self.declare(p.sym, cs);
                }
                self.expr(&cl.body, cs, u);
            }
            // 束縛もブロックも作らない式：子の式を同じスコープでたどる。
            _ => self.children(e, sc, unit),
        }
    }

    /// 束縛もブロックも持たない式の直接の子。
    fn children(&mut self, e: &HirExpr, sc: ScopeId, unit: Owner) {
        let go = |s: &mut Self, c: &HirExpr| s.expr(c, sc, unit);
        match &e.kind {
            HirExprKind::FStr(parts) => {
                for p in parts {
                    if let HirFStrPart::Expr(c, _) = p {
                        go(self, c);
                    }
                }
            }
            HirExprKind::Unary { expr: c, .. }
            | HirExprKind::Paren(c)
            | HirExprKind::FromEnd(c)
            | HirExprKind::Return(Some(c))
            | HirExprKind::Field { base: c, .. }
            | HirExprKind::TupleIndex { base: c, .. } => go(self, c),
            HirExprKind::Break { value: Some(c), .. } => go(self, c),
            HirExprKind::Binary { lhs, rhs, .. } => {
                go(self, lhs);
                go(self, rhs);
            }
            HirExprKind::ChainCompare { terms, .. }
            | HirExprKind::Tuple(terms)
            | HirExprKind::Array(terms)
            | HirExprKind::Collection { elems: terms, .. } => {
                for t in terms {
                    go(self, t);
                }
            }
            HirExprKind::Range { lo, hi, .. } => {
                go(self, lo);
                go(self, hi);
            }
            HirExprKind::Call { callee, args } => {
                if let Callee::Expr(c) = callee {
                    go(self, c);
                }
                for a in args {
                    go(self, &a.value);
                }
            }
            HirExprKind::MethodCall { recv, args, .. } => {
                go(self, recv);
                for a in args {
                    go(self, &a.value);
                }
            }
            HirExprKind::Index { base, index } => {
                go(self, base);
                go(self, index);
            }
            HirExprKind::Slice { base, lo, hi, .. } => {
                go(self, base);
                for c in [lo, hi].into_iter().flatten() {
                    go(self, c);
                }
            }
            HirExprKind::Repeat { elem, count } => {
                go(self, elem);
                go(self, count);
            }
            HirExprKind::MapLit { entries, .. } => {
                for (k, v) in entries {
                    go(self, k);
                    go(self, v);
                }
            }
            HirExprKind::StructLit { fields, .. } => {
                for (_, _, v) in fields {
                    go(self, v);
                }
            }
            _ => {}
        }
    }
}
