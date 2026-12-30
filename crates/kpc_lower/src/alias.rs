//! 段階 A のうち、読み取り専用の名前の別名の解析（C++出力 3.1 の A.8）。
//!
//! 印の無い引数と `for` の変数は C++ では `const T&` で受けるので、指している元の変数が
//! 途中で書き換わると値が変わってしまう（仕様は「代入は常にコピー」）。小さい値は値で受けて避け、
//! 配列などは、呼び出し先やループの本体が元の変数を書き換えうるときだけ写しを渡す。
//! ここでは、その写しが要る場所を求める。
//!
//! - 書き換える変数：本体ごとの直接の書き換え（[`lift::Writes`]）に、呼び出し先のものを
//!   不動点まで足す。呼び出し先自身の変数は、呼び出し側からは見えないので除く
//! - 同じ変数かどうか：`ref` の仮引数と `for mut` の変数は、渡された（回している）変数の別名。
//!   呼び出しの場所をさかのぼって比べる

use crate::lift::{self, Writes};
use kpc_sema::hir::*;
use kpc_sema::ty::Ty;
use kpc_sema::typed::{CallTarget, InstanceKind, TypedHir};
use kpc_sema::visit::{self, Node};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type Syms = BTreeSet<SymbolId>;

/// 写しが要る場所。
#[derive(Default, Debug)]
pub struct Alias {
    /// 写して渡す実引数（受け手と演算子の被演算子を含む）。
    pub args: HashSet<NodeId>,
    /// 写しで受ける `for` の変数。
    pub vars: HashSet<SymbolId>,
    /// 仮引数を値で受けるクロージャ（組み込みの `map` などが要素の参照を渡すもの）。
    pub closures: HashSet<ClosureId>,
    /// 本体が回している変数を書き換えうるループ（回す式の NodeId）。
    pub loops: HashSet<NodeId>,
    /// 要素を `ref` で渡していて、呼び出し先がその入れ物も書き換えうる呼び出し。
    pub ref_calls: HashSet<NodeId>,
    /// 渡したクロージャが、受け手などの変数を書き換えうる組み込みの呼び出し。
    pub closure_calls: HashSet<NodeId>,
    /// 長さを変える所に検査を入れるか（`ref_calls`・`closure_calls` か、`for mut` の `loops` がある）。
    pub touch: bool,
    /// 自分に戻ってくる呼び出しがあるか（デバッグ用のスタックを広げるかを決める。9.1）。
    pub recursive: bool,
}

/// 本体（かその一部）が書き換える変数と、呼び出す本体。
#[derive(Default)]
struct Effects {
    writes: Syms,
    calls: BTreeSet<Owner>,
}

struct Site {
    at: NodeId,
    callee: Owner,
    /// 印の無い引数（実引数の NodeId と、中身がたどれる変数）。
    plain: Vec<(NodeId, Syms)>,
    /// `ref` の仮引数に渡した変数。
    refs: BTreeMap<SymbolId, Syms>,
    /// `refs` のうち、添字を通した場所（コレクションの要素など）を渡したもの。
    elems: Syms,
}

struct Loop {
    at: NodeId,
    vars: Vec<SymbolId>,
    over: Syms,
    body: Effects,
}

struct Analysis<'a> {
    hir: &'a Hir,
    typed: &'a TypedHir,
    mut_nodes: HashSet<NodeId>,
    node_fn: HashMap<NodeId, BTreeSet<FnId>>,
    /// 呼び出しの位置 → 呼び出し先（どのインスタンスでも）。
    callees: HashMap<NodeId, BTreeSet<Owner>>,
    /// 式の位置 → その値のクロージャ。
    closure_vals: HashMap<NodeId, BTreeSet<ClosureId>>,
    sites: Vec<Site>,
    loops: Vec<Loop>,
    /// 組み込みがクロージャに渡す値の元の変数。
    passed: Vec<(NodeId, ClosureId, Syms)>,
    /// `for mut` の変数 → 回している変数。
    mut_vars: HashMap<SymbolId, Syms>,
}

pub fn analyze(hir: &Hir, typed: &TypedHir) -> Alias {
    let (mut_nodes, node_fn) = lift::call_tables(typed);
    let mut a = Analysis {
        hir,
        typed,
        mut_nodes,
        node_fn,
        callees: HashMap::new(),
        closure_vals: HashMap::new(),
        sites: Vec::new(),
        loops: Vec::new(),
        passed: Vec::new(),
        mut_vars: HashMap::new(),
    };
    a.tables();
    let units = a.units();
    let mut writes: BTreeMap<Owner, Syms> = BTreeMap::new();
    let mut calls: BTreeMap<Owner, BTreeSet<Owner>> = BTreeMap::new();
    for &u in &units {
        let mut nodes = Vec::new();
        a.body(u, &mut |n| nodes.push(n));
        let e = a.effects(&nodes);
        writes.insert(u, a.outer(u, e.writes));
        calls.insert(u, e.calls);
        a.collect(&nodes);
    }
    // 不動点：呼び出し先が書き換える、自分の外の変数。
    loop {
        let mut changed = false;
        for &u in &units {
            let mut add = Syms::new();
            for v in &calls[&u] {
                add.extend(writes[v].difference(&writes[&u]));
            }
            let add = a.outer(u, add);
            if !add.is_empty() {
                changed = true;
                writes.get_mut(&u).unwrap().extend(add);
            }
        }
        if !changed {
            break;
        }
    }
    let mut out = Alias {
        recursive: recursive(&calls),
        ..Alias::default()
    };
    for s in &a.sites {
        let mut w = writes[&s.callee].clone();
        w.extend(s.refs.values().flatten());
        for (id, roots) in &s.plain {
            if a.overlap(roots, &w) {
                out.args.insert(*id);
            }
        }
        for (p, roots) in &s.refs {
            if !s.elems.contains(p) {
                continue;
            }
            let mut w = writes[&s.callee].clone();
            w.extend(s.refs.iter().filter(|(q, _)| *q != p).flat_map(|(_, r)| r));
            if a.overlap(roots, &w) {
                out.ref_calls.insert(s.at);
                out.touch = true;
            }
        }
    }
    for l in &a.loops {
        let mut w = l.body.writes.clone();
        for v in &l.body.calls {
            w.extend(&writes[v]);
        }
        if a.overlap(&l.over, &w) {
            out.vars.extend(&l.vars);
        }
        // 回している要素の中だけを書き換えるもの（`for mut x in a { x += 1 }`）では長さは変わらない
        let own = a.inside(&l.vars);
        w.retain(|v| !own.contains(v));
        if a.overlap(&l.over, &w) {
            out.loops.insert(l.at);
            out.touch |= l.vars.iter().any(|v| a.mut_vars.contains_key(v));
        }
    }
    for (at, c, roots) in &a.passed {
        if a.overlap(roots, &writes[&Owner::Closure(*c)]) {
            out.closures.insert(*c);
            out.closure_calls.insert(*at);
            out.touch = true;
        }
    }
    out
}

/// 呼び出しのつながりに輪があるか。
fn recursive(calls: &BTreeMap<Owner, BTreeSet<Owner>>) -> bool {
    calls.keys().any(|&u| {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<Owner> = calls[&u].iter().copied().collect();
        while let Some(v) = stack.pop() {
            if v == u {
                return true;
            }
            if seen.insert(v) {
                stack.extend(&calls[&v]);
            }
        }
        false
    })
}

impl<'a> Analysis<'a> {
    fn tables(&mut self) {
        let closure = |i: u32| self.typed.closures[i as usize].closure;
        for ((_, n), t) in &self.typed.callees {
            let u = match t {
                CallTarget::User { inst, .. } => match self.typed.instance(*inst).kind {
                    InstanceKind::Fn(f) => Owner::Fn(f),
                    _ => continue,
                },
                CallTarget::Closure(i) => Owner::Closure(closure(*i)),
                _ => continue,
            };
            self.callees.entry(*n).or_default().insert(u);
        }
        for ((_, n), t) in &self.typed.expr_types {
            if let Ty::Closure(i) = t {
                self.closure_vals.entry(*n).or_default().insert(closure(*i));
            }
        }
    }

    fn units(&self) -> Vec<Owner> {
        let mut us = vec![Owner::Top, Owner::Gen, Owner::Brute];
        us.extend((0..self.hir.fns.len() as u32).map(|i| Owner::Fn(FnId(i))));
        us.extend((0..self.hir.closures.len() as u32).map(|i| Owner::Closure(ClosureId(i))));
        us.extend((0..self.hir.testcases.len() as u32).map(|i| Owner::Testcases(TcId(i))));
        us
    }

    fn body(&self, u: Owner, f: &mut dyn FnMut(Node<'a>)) {
        let hir = self.hir;
        match u {
            Owner::Top => {
                for s in &hir.top {
                    visit::stmt_in(hir, s, false, f);
                }
                for c in &hir.consts {
                    visit::expr_in(hir, &c.value, false, f);
                }
            }
            Owner::Fn(i) => visit::block_in(hir, &hir.func(i).body, false, f),
            Owner::Closure(i) => visit::expr_in(hir, &hir.closure(i).body, false, f),
            Owner::Testcases(i) => visit::block_in(hir, &hir.testcases[i.index()].body, false, f),
            Owner::Gen | Owner::Brute => {
                let b = if u == Owner::Gen {
                    &hir.gen_body
                } else {
                    &hir.brute_body
                };
                if let Some(b) = b {
                    visit::block_in(hir, b, false, f);
                }
            }
        }
    }

    /// 本体 `u` 自身の変数を除く（呼び出し側からは見えない）。
    fn outer(&self, u: Owner, s: Syms) -> Syms {
        s.into_iter()
            .filter(|&x| self.hir.sym(x).owner != u)
            .collect()
    }

    fn effects(&self, nodes: &[Node<'a>]) -> Effects {
        let mut w = Writes::new(self.hir, &self.mut_nodes, &self.node_fn);
        let mut calls = BTreeSet::new();
        for n in nodes {
            w.node(*n);
            let Node::Expr(e) = n else { continue };
            if let Some(us) = self.callees.get(&e.id) {
                calls.extend(us);
            }
            // 組み込みに渡したクロージャは、その中で呼ばれる
            for (_, c) in self.closure_args(e) {
                calls.insert(Owner::Closure(c));
            }
        }
        Effects {
            writes: w.out,
            calls,
        }
    }

    /// 組み込みの関数・メソッドの引数のうち、値がクロージャのもの。
    fn closure_args(&self, e: &HirExpr) -> Vec<(NodeId, ClosureId)> {
        let args = match &e.kind {
            HirExprKind::Call {
                callee: Callee::Builtin(_),
                args,
            }
            | HirExprKind::MethodCall { args, .. }
                if !self.callees.contains_key(&e.id) =>
            {
                args
            }
            _ => return Vec::new(),
        };
        let mut out = Vec::new();
        for a in args {
            if let Some(cs) = self.closure_vals.get(&a.value.id) {
                out.extend(cs.iter().map(|&c| (a.value.id, c)));
            }
        }
        out
    }

    /// 値の中身を持っているかもしれない変数。場所なら根の変数、ほかの式なら出てくる変数すべて
    /// （`g.last()` のように中への参照を返すものがある）。
    fn roots(&self, e: &HirExpr) -> Syms {
        if let Some(s) = lift::expr_root(e) {
            return [s].into();
        }
        let mut out = Syms::new();
        visit::expr_in(self.hir, e, false, &mut |n| {
            out.extend(visit::named_sym(&n));
        });
        out
    }

    /// 呼び出しとループを集める。
    fn collect(&mut self, nodes: &[Node<'a>]) {
        for n in nodes {
            let Node::Expr(e) = *n else { continue };
            self.call(e);
            match &e.kind {
                HirExprKind::For { pat, iter, body } => {
                    let mut inner = Vec::new();
                    visit::block_in(self.hir, body, false, &mut |n| inner.push(n));
                    self.add_loop(pat, iter, &inner);
                }
                HirExprKind::Comprehension { elem, clauses, .. } => {
                    let mut inner = Vec::new();
                    visit::expr_in(self.hir, elem, false, &mut |n| inner.push(n));
                    for c in clauses {
                        for x in c.conds.iter().chain([&c.iter]) {
                            visit::expr_in(self.hir, x, false, &mut |n| inner.push(n));
                        }
                    }
                    for c in clauses {
                        self.add_loop(&c.pat, &c.iter, &inner);
                    }
                }
                _ => {}
            }
        }
    }

    fn add_loop(&mut self, pat: &HirForPat, iter: &HirExpr, inner: &[Node<'a>]) {
        let mut vars = Vec::new();
        lift::for_syms(pat, &mut vars);
        let over = self.roots(iter);
        for s in &vars {
            if self.hir.sym(*s).kind == (SymbolKind::LoopVar { mutable: true }) {
                self.mut_vars.insert(*s, over.clone());
            }
        }
        let body = self.effects(inner);
        self.loops.push(Loop {
            at: iter.id,
            vars,
            over,
            body,
        });
    }

    fn call(&mut self, e: &'a HirExpr) {
        let (recv, args): (Option<&'a HirExpr>, &'a [HirArg]) = match &e.kind {
            HirExprKind::Call { args, .. } => (None, args),
            HirExprKind::MethodCall { recv, args, .. } => (Some(recv), args),
            _ => (None, &[]),
        };
        for (at, c) in self.closure_args(e) {
            let mut roots = Syms::new();
            for x in recv.into_iter().chain(args.iter().map(|a| &a.value)) {
                if x.id != at {
                    roots.extend(self.roots(x));
                }
            }
            self.passed.push((e.id, c, roots));
        }
        for &u in self.callees.get(&e.id).cloned().iter().flatten() {
            let mut site = Site {
                at: e.id,
                callee: u,
                plain: Vec::new(),
                refs: BTreeMap::new(),
                elems: Syms::new(),
            };
            let given: Vec<(usize, &HirExpr)> = match (&e.kind, u) {
                (HirExprKind::Binary { lhs, rhs, .. }, _) => vec![(0, lhs), (1, rhs)],
                (HirExprKind::Unary { expr, .. }, _) => vec![(0, expr)],
                // 省略された既定値は変数を含まない（R0011）ので見なくてよい
                (_, Owner::Fn(f)) => {
                    let mut v: Vec<(usize, &HirExpr)> = recv.map(|r| (0, r)).into_iter().collect();
                    v.extend(lift::arg_params(self.hir, f, args));
                    v
                }
                _ => args.iter().map(|a| &a.value).enumerate().collect(),
            };
            for (pi, x) in given {
                let roots = self.roots(x);
                let param = match u {
                    Owner::Fn(f) => self.hir.func(f).params.get(pi),
                    _ => None,
                };
                match param {
                    Some(p) if p.mode == PassMode::Ref => {
                        let mut index = false;
                        visit::expr_in(self.hir, x, false, &mut |n| {
                            index |= matches!(n, Node::Expr(e) if matches!(e.kind, HirExprKind::Index { .. }));
                        });
                        if index {
                            site.elems.insert(p.sym);
                        }
                        site.refs.entry(p.sym).or_default().extend(roots);
                    }
                    Some(p) if p.mode == PassMode::Mut => {}
                    _ => site.plain.push((x.id, roots)),
                }
            }
            self.sites.push(site);
        }
    }

    /// `vars` と、その中を回す `for mut` の変数。
    fn inside(&self, vars: &[SymbolId]) -> Syms {
        let mut own: Syms = vars.iter().copied().collect();
        loop {
            let n = own.len();
            for (v, over) in &self.mut_vars {
                if !over.is_empty() && over.is_subset(&own) {
                    own.insert(*v);
                }
            }
            if own.len() == n {
                return own;
            }
        }
    }

    fn overlap(&self, a: &Syms, b: &Syms) -> bool {
        a.iter()
            .any(|&x| b.iter().any(|&y| self.may(x, y, &mut HashSet::new())))
    }

    /// 2 つの名前が同じ変数を指しうるか。
    fn may(&self, a: SymbolId, b: SymbolId, seen: &mut HashSet<(SymbolId, SymbolId)>) -> bool {
        if a == b {
            return true;
        }
        if !seen.insert((a, b)) {
            return false;
        }
        let ref_fn = |s: SymbolId| match (&self.hir.sym(s).kind, self.hir.sym(s).owner) {
            (
                SymbolKind::Param {
                    mode: PassMode::Ref,
                    ..
                },
                Owner::Fn(f),
            ) => Some(f),
            _ => None,
        };
        let any = |xs: &Syms, ys: &Syms, seen: &mut HashSet<_>| {
            xs.iter().any(|&x| ys.iter().any(|&y| self.may(x, y, seen)))
        };
        let one = |s: SymbolId| Syms::from([s]);
        if let Some(over) = self.mut_vars.get(&a) {
            return any(over, &one(b), seen);
        }
        if let Some(over) = self.mut_vars.get(&b) {
            return any(&one(a), over, seen);
        }
        let sites = |f: FnId| {
            self.sites
                .iter()
                .filter(move |s| s.callee == Owner::Fn(f))
                .map(|s| &s.refs)
        };
        match (ref_fn(a), ref_fn(b)) {
            // 同じ関数の 2 つの `ref` は、同じ呼び出しで渡されたものどうしを比べる
            (Some(f), Some(g)) if f == g => sites(f).any(|r| match (r.get(&a), r.get(&b)) {
                (Some(x), Some(y)) => any(x, y, seen),
                _ => false,
            }),
            (Some(f), _) => sites(f).any(|r| r.get(&a).is_some_and(|x| any(x, &one(b), seen))),
            (_, Some(g)) => sites(g).any(|r| r.get(&b).is_some_and(|y| any(&one(a), y, seen))),
            _ => false,
        }
    }
}
