//! 段階 A のうち、ネストした関数とクロージャのキャプチャの計画（C++出力 3.1 の A.5〜A.7、
//! 7.1・7.2）。
//!
//! - キャプチャの一覧：名前解決のキャプチャ（呼び出し先のキャプチャを合わせた不動点）から
//!   グローバル変数を除き、変数を宣言した位置の順に並べる。memo の入れ物は FnId の順
//! - 書き換えるキャプチャ：その本体と、そこから呼ぶネストした関数・作るクロージャの本体の
//!   どこかに、代入・複合代入・read・書き換えるメソッド・`ref` への受け渡し・`for mut`・
//!   `chmin` / `chmax`・`shuffle` があるもの。変化が無くなるまで呼び出しをたどる
//! - 巻き上げ：ブロックの先頭から最初の代入までに、その変数をキャプチャするネストした関数の
//!   呼び出しか、クロージャのリテラルがあるもの（A.7）

use kpc_sema::hir::*;
use kpc_sema::typed::{CallTarget, TypedHir};
use kpc_sema::visit::{self, Node};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// キャプチャの計画（本体ごと）。
#[derive(Default, Debug)]
pub struct Lift {
    /// 本体 → キャプチャする変数（グローバルを除く。宣言の位置の順）。
    pub caps: BTreeMap<Owner, Vec<SymbolId>>,
    /// 本体 → キャプチャする memo の入れ物（FnId の順）。
    pub memo_caps: BTreeMap<Owner, Vec<FnId>>,
    /// 本体 → 書き換えるキャプチャ。
    pub writes: BTreeMap<Owner, BTreeSet<SymbolId>>,
}

impl Lift {
    pub fn caps(&self, u: Owner) -> &[SymbolId] {
        self.caps.get(&u).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn memo_caps(&self, u: Owner) -> &[FnId] {
        self.memo_caps.get(&u).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn writes(&self, u: Owner, s: SymbolId) -> bool {
        self.writes.get(&u).is_some_and(|w| w.contains(&s))
    }
}

pub fn analyze(hir: &Hir, typed: &TypedHir) -> Lift {
    let mut lift = Lift::default();
    let is_global = |s: SymbolId| matches!(hir.sym(s).kind, SymbolKind::TopVar { global: true });
    let mut units: Vec<Owner> = Vec::new();
    for (i, f) in hir.fns.iter().enumerate() {
        if f.parent.is_some() {
            units.push(Owner::Fn(FnId(i as u32)));
        }
    }
    for i in 0..hir.closures.len() {
        units.push(Owner::Closure(ClosureId(i as u32)));
    }
    for &u in &units {
        let cs = match u {
            Owner::Fn(f) => &hir.func(f).captures,
            Owner::Closure(c) => &hir.closure(c).captures,
            _ => unreachable!(),
        };
        let mut vars: Vec<SymbolId> = Vec::new();
        let mut memos: Vec<FnId> = Vec::new();
        for c in cs {
            match c {
                Capture::Var(s) if !is_global(*s) => vars.push(*s),
                Capture::Var(_) => {}
                Capture::Memo(f) => memos.push(*f),
            }
        }
        vars.sort_by_key(|s| (hir.sym(*s).decl.lo, *s));
        memos.sort();
        lift.caps.insert(u, vars);
        lift.memo_caps.insert(u, memos);
    }
    let (mut_nodes, node_fn) = call_tables(typed);
    // 本体ごとの直接の書き換えと、呼ぶネストした関数・作るクロージャ。
    let mut direct: BTreeMap<Owner, BTreeSet<SymbolId>> = BTreeMap::new();
    let mut edges: BTreeMap<Owner, BTreeSet<Owner>> = BTreeMap::new();
    for &u in &units {
        let mut w = Writes::new(hir, &mut_nodes, &node_fn);
        match u {
            Owner::Fn(f) => {
                let f = hir.func(f);
                visit::block_in(hir, &f.body, false, &mut |n| w.node(n));
            }
            Owner::Closure(c) => {
                visit::expr_in(hir, &hir.closure(c).body, false, &mut |n| w.node(n));
            }
            _ => unreachable!(),
        }
        direct.insert(u, w.out);
        edges.insert(u, w.calls);
    }
    // 不動点：呼び出し先・作ったクロージャが書き換える、自分のキャプチャ。
    let mut writes: BTreeMap<Owner, BTreeSet<SymbolId>> = BTreeMap::new();
    for &u in &units {
        let caps: BTreeSet<SymbolId> = lift.caps(u).iter().copied().collect();
        writes.insert(u, direct[&u].intersection(&caps).copied().collect());
    }
    loop {
        let mut changed = false;
        for &u in &units {
            let caps: BTreeSet<SymbolId> = lift.caps(u).iter().copied().collect();
            let mut add = Vec::new();
            for v in &edges[&u] {
                if let Some(ws) = writes.get(v) {
                    for s in ws {
                        if caps.contains(s) && !writes[&u].contains(s) {
                            add.push(*s);
                        }
                    }
                }
            }
            if !add.is_empty() {
                changed = true;
                writes.get_mut(&u).unwrap().extend(add);
            }
        }
        if !changed {
            break;
        }
    }
    lift.writes = writes;
    lift
}

/// 書き換えるメソッドの呼び出しと、利用者の関数を呼ぶメソッドの位置（どのインスタンスでも）。
pub(crate) fn call_tables(typed: &TypedHir) -> (HashSet<NodeId>, HashMap<NodeId, BTreeSet<FnId>>) {
    let mut mut_nodes: HashSet<NodeId> = HashSet::new();
    let mut node_fn: HashMap<NodeId, BTreeSet<FnId>> = HashMap::new();
    for ((_, n), t) in &typed.callees {
        match t {
            CallTarget::Method { mutates: true, .. } => {
                mut_nodes.insert(*n);
            }
            CallTarget::User { inst, ref_self } => {
                if *ref_self {
                    mut_nodes.insert(*n);
                }
                if let kpc_sema::typed::InstanceKind::Fn(f) = typed.instance(*inst).kind {
                    node_fn.entry(*n).or_default().insert(f);
                }
            }
            _ => {}
        }
    }
    (mut_nodes, node_fn)
}

/// 書かれた実引数と、その行き先の仮引数の番号（`self` を除く）。
pub(crate) fn arg_params<'h>(hir: &Hir, f: FnId, args: &'h [HirArg]) -> Vec<(usize, &'h HirExpr)> {
    let func = hir.func(f);
    let free: Vec<usize> = (0..func.params.len())
        .filter(|&i| !func.params[i].is_self)
        .collect();
    let mut npos = 0;
    let mut out = Vec::new();
    for a in args {
        let pi = match a.name {
            None => {
                npos += 1;
                free.get(npos - 1).copied()
            }
            Some((n, _)) => free
                .iter()
                .copied()
                .find(|&i| hir.sym(func.params[i].sym).name == n),
        };
        if let Some(pi) = pi {
            out.push((pi, &a.value));
        }
    }
    out
}

/// 本体の中の書き換えを集める（クロージャの本体には入らない）。
pub(crate) struct Writes<'a> {
    hir: &'a Hir,
    mut_nodes: &'a HashSet<NodeId>,
    node_fn: &'a HashMap<NodeId, BTreeSet<FnId>>,
    pub(crate) out: BTreeSet<SymbolId>,
    calls: BTreeSet<Owner>,
}

impl<'a> Writes<'a> {
    pub(crate) fn new(
        hir: &'a Hir,
        mut_nodes: &'a HashSet<NodeId>,
        node_fn: &'a HashMap<NodeId, BTreeSet<FnId>>,
    ) -> Writes<'a> {
        Writes {
            hir,
            mut_nodes,
            node_fn,
            out: BTreeSet::new(),
            calls: BTreeSet::new(),
        }
    }

    pub(crate) fn node(&mut self, n: Node) {
        match n {
            Node::Place(p) => {
                if let Some(s) = place_root(p) {
                    self.out.insert(s);
                }
            }
            Node::Expr(e) => self.expr(e),
            Node::Stmt(_) => {}
        }
    }

    fn root(&mut self, e: &HirExpr) {
        if let Some(s) = expr_root(e) {
            self.out.insert(s);
        }
    }

    /// 利用者の関数の `ref` の仮引数に渡した実引数。
    fn ref_args(&mut self, f: FnId, args: &[HirArg]) {
        for (pi, x) in arg_params(self.hir, f, args) {
            if self.hir.func(f).params[pi].mode == PassMode::Ref {
                self.root(x);
            }
        }
    }

    fn expr(&mut self, e: &HirExpr) {
        match &e.kind {
            HirExprKind::Call { callee, args } => match callee {
                Callee::User(f) => {
                    if self.hir.func(*f).parent.is_some() {
                        self.calls.insert(Owner::Fn(*f));
                    }
                    self.ref_args(*f, args);
                }
                Callee::Builtin(
                    Builtin::Chmin | Builtin::Chmax | Builtin::Shuffle | Builtin::NextPermutation,
                ) => {
                    if let Some(a) = args.first() {
                        self.root(&a.value);
                    }
                }
                _ => {}
            },
            HirExprKind::MethodCall { recv, args, .. } => {
                if self.mut_nodes.contains(&e.id) {
                    self.root(recv);
                }
                for &f in self.node_fn.get(&e.id).into_iter().flatten() {
                    self.ref_args(f, args);
                }
            }
            HirExprKind::For { pat, iter, .. } => {
                let mut syms = Vec::new();
                for_syms(pat, &mut syms);
                if syms
                    .iter()
                    .any(|s| matches!(self.hir.sym(*s).kind, SymbolKind::LoopVar { mutable: true }))
                {
                    self.root(iter);
                }
            }
            HirExprKind::Closure(c) => {
                self.calls.insert(Owner::Closure(*c));
            }
            _ => {}
        }
    }
}

pub(crate) fn for_syms(p: &HirForPat, out: &mut Vec<SymbolId>) {
    match &p.kind {
        HirForPatKind::Bind(s) => out.push(*s),
        HirForPatKind::Wild => {}
        HirForPatKind::Tuple(ps) => ps.iter().for_each(|q| for_syms(q, out)),
    }
}

/// 式が指す場所の根の変数（`a[i].x` の `a`）。
pub fn expr_root(e: &HirExpr) -> Option<SymbolId> {
    match &e.kind {
        HirExprKind::Var(s) => Some(*s),
        HirExprKind::Paren(x)
        | HirExprKind::Index { base: x, .. }
        | HirExprKind::Field { base: x, .. }
        | HirExprKind::TupleIndex { base: x, .. } => expr_root(x),
        _ => None,
    }
}

fn place_root(p: &HirPlace) -> Option<SymbolId> {
    match &p.kind {
        HirPlaceKind::Name { sym, .. } => Some(*sym),
        HirPlaceKind::Index { base, .. }
        | HirPlaceKind::Field { base, .. }
        | HirPlaceKind::TupleIndex { base, .. } => expr_root(base),
        HirPlaceKind::Tuple(_) | HirPlaceKind::Wild => None,
    }
}

/// 巻き上げの判定（A.7）：`stmts[..=upto]` のどこかに、`key` をキャプチャするネストした関数の
/// 呼び出しか、クロージャのリテラルがあるか。
pub fn used_before(hir: &Hir, lift: &Lift, stmts: &[HirStmt], upto: usize, key: CapKey) -> bool {
    let has = |u: Owner| match key {
        CapKey::Var(s) => lift.caps(u).contains(&s),
        CapKey::Memo(f) => lift.memo_caps(u).contains(&f),
    };
    let mut hit = false;
    for s in &stmts[..=upto] {
        visit::stmt_in(hir, s, false, &mut |n| {
            if let Node::Expr(e) = n {
                match &e.kind {
                    HirExprKind::Call {
                        callee: Callee::User(f),
                        ..
                    } if hir.func(*f).parent.is_some() && has(Owner::Fn(*f)) => hit = true,
                    HirExprKind::Closure(c) if has(Owner::Closure(*c)) => hit = true,
                    _ => {}
                }
            }
        });
        if hit {
            return true;
        }
    }
    false
}

/// キャプチャするもの（変数か memo の入れ物）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CapKey {
    Var(SymbolId),
    Memo(FnId),
}
