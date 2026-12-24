//! プログラム全体を見る検査（構造体の値の循環、memo fn の形とキー、グローバルに入れた
//! クロージャ、コレクションのキーの型、gen / brute から届く最上位の変数、`fn main`）。

use super::types::{CmpProblem, HashProblem, Judge, capturing_closures, memo_key};
use super::{Checker, codes};
use crate::hir::*;
use crate::ty::{CollTy, Ty};
use crate::typed::{CallTarget, InstanceKind};
use crate::visit::{self, Node};
use kpc_base::{Diagnostic, Span};
use std::collections::{BTreeMap, HashMap, HashSet};

/// 訪問器に本体を渡す関数。
type Walker<'w> = dyn FnMut(&mut dyn FnMut(Node)) + 'w;

/// 最上位の変数に（呼び出し先を通しても）触れる関数と定数（全体 6.3、未決事項 16）。
#[derive(Default)]
pub(super) struct TopTouch {
    pub fns: HashSet<FnId>,
    pub consts: HashSet<SymbolId>,
}

impl TopTouch {
    pub(super) fn build(c: &Checker) -> TopTouch {
        let hir = c.hir;
        let is_top = |s: SymbolId| matches!(hir.sym(s).kind, SymbolKind::TopVar { .. });
        let is_const = |s: SymbolId| matches!(hir.sym(s).kind, SymbolKind::Const(_));
        // 本体ごとの直接の事実：最上位の変数に触れるか、参照する定数、呼ぶ関数。
        struct Facts {
            top: bool,
            consts: Vec<SymbolId>,
            calls: Vec<FnId>,
        }
        let collect = |f: &mut Walker| {
            let mut fx = Facts {
                top: false,
                consts: Vec::new(),
                calls: Vec::new(),
            };
            f(&mut |n: Node| {
                if let Some(s) = visit::named_sym(&n) {
                    if is_top(s) {
                        fx.top = true;
                    } else if is_const(s) {
                        fx.consts.push(s);
                    }
                }
                if let Node::Expr(e) = n
                    && let HirExprKind::Call {
                        callee: Callee::User(g),
                        ..
                    } = e.kind
                {
                    fx.calls.push(g);
                }
            });
            fx
        };
        let mut fn_facts: Vec<Facts> = hir
            .fns
            .iter()
            .map(|f| collect(&mut |g| visit::block(hir, &f.body, g)))
            .collect();
        // メソッド・演算子の呼び出しは型付きの表から足す。
        let mut extra: Vec<(FnId, FnId)> = Vec::new();
        for (&(inst, _), t) in &c.typed.callees {
            if let CallTarget::User { inst: callee, .. } = t
                && let InstanceKind::Fn(from) = c.typed.instance(inst).kind
                && let InstanceKind::Fn(to) = c.typed.instance(*callee).kind
            {
                extra.push((from, to));
            }
        }
        extra.sort();
        for (from, to) in extra {
            fn_facts[from.index()].calls.push(to);
        }
        let const_facts: Vec<(SymbolId, Facts)> = hir
            .consts
            .iter()
            .map(|k| (k.sym, collect(&mut |g| visit::expr(hir, &k.value, g))))
            .collect();
        let mut t = TopTouch::default();
        loop {
            let mut changed = false;
            for (i, fx) in fn_facts.iter().enumerate() {
                let f = FnId(i as u32);
                if !t.fns.contains(&f)
                    && (fx.top
                        || fx.consts.iter().any(|k| t.consts.contains(k))
                        || fx.calls.iter().any(|g| t.fns.contains(g)))
                {
                    t.fns.insert(f);
                    changed = true;
                }
            }
            for (k, fx) in &const_facts {
                if !t.consts.contains(k)
                    && (fx.top
                        || fx.consts.iter().any(|x| t.consts.contains(x))
                        || fx.calls.iter().any(|g| t.fns.contains(g)))
                {
                    t.consts.insert(*k);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        t
    }
}

impl Checker<'_> {
    pub(super) fn program_checks(&mut self) {
        self.main_rule();
        self.struct_cycles();
        self.memo_rules();
        self.global_closures();
        self.collection_keys();
    }

    /// `fn main` があるときに最上位に書けるのは、定義と初期値付きのグローバル変数だけ
    /// （仕様書「関数とクロージャ」の `fn main`）。
    fn main_rule(&mut self) {
        let Some(main) = self.hir.user_main else {
            return;
        };
        let main_span = self.hir.func(main).name_span;
        let bad = self.hir.top.iter().find(|s| match &s.kind {
            HirStmtKind::Const(_) | HirStmtKind::Fn(_) => false,
            HirStmtKind::Assign { lhs, .. } => !lhs
                .iter()
                .all(|p| matches!(p.kind, HirPlaceKind::Name { decl: true, .. })),
            _ => true,
        });
        if let Some(first) = bad {
            let d = Diagnostic::new(
                codes::MAIN_WITH_TOP_STMTS,
                self.hir.span(first.id),
                "`fn main` があるので、最上位に実行文は書けない",
            )
            .label(main_span, "`fn main` の定義")
            .help("この文を `fn main` の中へ移すか、`fn main` をやめて最上位に書く");
            self.push(d);
        }
    }

    /// 構造体が自分自身を値として含む（`[T]` を通すものだけ許す）。
    fn struct_cycles(&mut self) {
        let hir = self.hir;
        let n = hir.structs.len();
        // 値として含む構造体（`[T]` の中は辿らない）。
        // `held` は、型引数を値として持つか（構造体と何番目かの組）。
        fn reach(t: &HirType, held: &HashSet<(StructId, u32)>, out: &mut Reach) {
            match &t.kind {
                HirTypeKind::Struct(s, args) => {
                    out.structs.push(*s);
                    for (i, x) in args.iter().enumerate() {
                        if held.contains(&(*s, i as u32)) {
                            reach(x, held, out);
                        }
                    }
                }
                HirTypeKind::Param(i, _) => out.params.push(*i),
                HirTypeKind::Tuple(ts) | HirTypeKind::Coll { args: ts, .. } => {
                    ts.iter().for_each(|x| reach(x, held, out))
                }
                _ => {}
            }
        }
        let all = |held: &HashSet<(StructId, u32)>| -> Vec<Reach> {
            hir.structs
                .iter()
                .map(|s| {
                    let mut out = Reach::default();
                    s.fields.iter().for_each(|f| reach(&f.ty, held, &mut out));
                    out
                })
                .collect()
        };
        let mut held = HashSet::new();
        loop {
            let before = held.len();
            for (i, r) in all(&held).into_iter().enumerate() {
                held.extend(r.params.iter().map(|&p| (StructId(i as u32), p)));
            }
            if held.len() == before {
                break;
            }
        }
        let edges: Vec<Vec<StructId>> = all(&held).into_iter().map(|r| r.structs).collect();
        let reaches = |from: usize, to: usize| -> bool {
            let mut seen = vec![false; n];
            let mut stack: Vec<usize> = edges[from].iter().map(|s| s.index()).collect();
            while let Some(x) = stack.pop() {
                if x == to {
                    return true;
                }
                if !std::mem::replace(&mut seen[x], true) {
                    stack.extend(edges[x].iter().map(|s| s.index()));
                }
            }
            false
        };
        let mut reported: Vec<usize> = Vec::new();
        for i in 0..n {
            if !reaches(i, i) {
                continue;
            }
            // 同じ循環の中で先に報告したものがあれば出さない（1 つの誤りに 1 つ）。
            if reported.iter().any(|&j| reaches(i, j) && reaches(j, i)) {
                continue;
            }
            reported.push(i);
            let s = &hir.structs[i];
            let name = self.interner.resolve(s.name).to_string();
            let d = Diagnostic::new(
                codes::STRUCT_CYCLE,
                hir.sym(s.sym).decl,
                format!("構造体 `{name}` が自分自身を値として含んでいる"),
            )
            .help("自分自身を含むフィールドは `[T]` の配列にする（`set` や `map` などの中は不可）");
            self.push(d);
        }
    }

    /// memo fn の形（`ref` の仮引数、値を返さない、配列版の次元）とハッシュ版のキーの型。
    fn memo_rules(&mut self) {
        let hir = self.hir;
        for (i, f) in hir.fns.iter().enumerate() {
            let Some(memo) = &f.memo else { continue };
            let name = self.interner.resolve(f.name).to_string();
            for p in &f.params {
                if p.mode == PassMode::Ref {
                    let d = Diagnostic::new(
                        codes::MEMO_SHAPE,
                        hir.span(p.id),
                        format!("memo fn `{name}` の仮引数に `ref` は付けられない（メモのキーにならない）"),
                    )
                    .help("`ref` を外す。呼び出し元の変数を書き換えたいなら memo fn にしない");
                    self.push(d);
                }
            }
            if let HirMemo::Array(sizes) = memo
                && sizes.len() >= 4
            {
                let d = Diagnostic::new(
                    codes::MEMO_SHAPE,
                    f.name_span,
                    format!(
                        "配列版の memo fn `{name}` は 3 次元までしか作れない（{} 次元が書かれている）",
                        sizes.len()
                    ),
                )
                .help("ハッシュ版の `memo fn` にする");
                self.push(d);
            }
            let fid = FnId(i as u32);
            let insts: Vec<usize> = self
                .typed
                .instances
                .iter()
                .enumerate()
                .filter(|(_, x)| x.kind == InstanceKind::Fn(fid))
                .map(|(j, _)| j)
                .collect();
            for j in insts {
                let inst = &self.typed.instances[j];
                if matches!(inst.ret, Ty::Unit) {
                    let d = Diagnostic::new(
                        codes::MEMO_SHAPE,
                        f.name_span,
                        format!("memo fn `{name}` が値を返さない（メモに入れる値が無い）"),
                    )
                    .help("値を返すようにするか、`memo` を外す");
                    self.push(d);
                }
                if matches!(memo, HirMemo::Hash)
                    && let Some((k, t)) = inst.params.iter().enumerate().find(|(_, t)| !memo_key(t))
                {
                    let shown = t.show(hir, self.interner).to_string();
                    let d = Diagnostic::new(
                        codes::MEMO_KEY,
                        f.name_span,
                        format!("memo fn `{name}` の {} 番目の引数の型 `{shown}` はメモのキーにできない", k + 1),
                    )
                    .label(hir.span(f.params[k].id), "この引数")
                    .help("キーにできるのは整数・char・bool・str と、それらのタプル");
                    self.push(d);
                }
            }
        }
    }

    /// 関数から参照される最上位の変数に、キャプチャ付きのクロージャを入れた。
    fn global_closures(&mut self) {
        let hir = self.hir;
        let mut syms: Vec<(&SymbolId, &Ty)> = self.typed.global_types.iter().collect();
        syms.sort_by_key(|(s, _)| **s);
        for (s, t) in syms {
            if !matches!(hir.sym(*s).kind, SymbolKind::TopVar { global: true }) {
                continue;
            }
            let mut cs = Vec::new();
            capturing_closures(hir, self.typed, t, &mut cs);
            if cs.is_empty() {
                continue;
            }
            let sym = hir.sym(*s);
            let name = self.interner.resolve(sym.name).to_string();
            let cl = hir.closure(self.typed.closures[cs[0] as usize].closure);
            let d = Diagnostic::new(
                codes::GLOBAL_CLOSURE,
                sym.decl,
                format!("関数から使う最上位の変数 `{name}` に、外側の変数をキャプチャしたクロージャは入れられない"),
            )
            .label(hir.span(cl.id), "このクロージャ")
            .help("クロージャを関数の中で作るか、`fn` で書く");
            self.push(d);
        }
    }

    /// 順序付きのコレクションのキーは順序で比べられ、hashset / hashmap のキーはハッシュを
    /// 作れること。型が最初に現れた位置で 1 回だけ報告する。
    fn collection_keys(&mut self) {
        let hir = self.hir;
        let mut entries: Vec<(Span, Ty)> = self
            .typed
            .expr_types
            .iter()
            .map(|(&(_, id), t)| (self.typed.span(hir, id), t.clone()))
            .collect();
        // 構造体のフィールドの型も（使われていなくても C++ の定義に出るため）。
        for st in &hir.structs {
            if st.params.is_empty() {
                for f in &st.fields {
                    entries.push((hir.span(f.id), Ty::from_hir(hir, &f.ty, &[])));
                }
            }
        }
        // 型引数のある構造体は、使われた型ごとにフィールドの型を見る。
        let mut done: HashSet<Ty> = HashSet::new();
        let mut i = 0;
        while i < entries.len() {
            let mut gs = Vec::new();
            generic_structs(&entries[i].1, &mut gs);
            for g in gs {
                if let Ty::Struct(s, args) = &g
                    && done.insert(g.clone())
                {
                    let fs = Ty::fields(hir, *s, args);
                    let spans = hir.structs[s.index()].fields.iter().map(|f| hir.span(f.id));
                    entries.extend(spans.zip(fs));
                }
            }
            i += 1;
        }
        entries.sort_by(|a, b| (a.0.lo, a.0.hi).cmp(&(b.0.lo, b.0.hi)).then(a.1.cmp(&b.1)));
        let judge = Judge {
            hir,
            interner: self.interner,
        };
        let mut seen: HashMap<Ty, ()> = HashMap::new();
        let mut found: BTreeMap<(u32, u32), Vec<Diagnostic>> = BTreeMap::new();
        for (span, t) in entries {
            let mut colls = Vec::new();
            collect_colls(&t, &mut colls);
            for (k, key) in colls {
                if seen.insert(Ty::Coll(k, vec![key.clone()]), ()).is_some() {
                    continue;
                }
                let kname = k.name();
                let shown = key.show(hir, self.interner).to_string();
                let d = if matches!(k, CollTy::HashSet | CollTy::HashMap) {
                    match judge.hash(&key) {
                        Ok(()) => continue,
                        Err(p) => self.hash_diag(span, kname, &shown, p),
                    }
                } else {
                    match judge.ord(&key) {
                        Ok(()) => continue,
                        Err(p) => {
                            let why = self.cmp_reason(&p);
                            Diagnostic::new(
                                codes::BAD_COMPARE,
                                span,
                                format!("`{kname}` のキー `{shown}` は大小を比べられない（{why}）"),
                            )
                            .help(Self::cmp_help(
                                &p,
                                "キーには `.val()` の値を使うか、`hashset` / `hashmap` にする",
                                "構造体なら `fn <` を定義する",
                            ))
                        }
                    }
                };
                found.entry((span.lo, span.hi)).or_default().push(d);
            }
        }
        for (_, ds) in found {
            for d in ds {
                self.push(d);
            }
        }
    }

    pub(super) fn hash_diag(
        &self,
        span: Span,
        what: &str,
        shown: &str,
        p: HashProblem,
    ) -> Diagnostic {
        match p {
            HashProblem::NeedsFnHash(s) => {
                let name = self.interner.resolve(self.hir.structs[s.index()].name);
                Diagnostic::new(
                    codes::NO_HASH,
                    span,
                    format!("`{what}` のキー `{shown}` にはハッシュが要るが、比較を自分で定義した構造体 `{name}` に `fn hash` が無い"),
                )
                .label(self.hir.sym(self.hir.structs[s.index()].sym).decl, "ここで定義")
                .help("`impl` に `fn hash(self) -> int { … }` を書く（`a == b` なら同じ値を返すこと）")
            }
            HashProblem::NotHashable(t) => {
                let ts = t.show(self.hir, self.interner).to_string();
                Diagnostic::new(
                    codes::NO_HASH,
                    span,
                    format!("`{what}` のキー `{shown}` はハッシュを作れない（`{ts}` を含む）"),
                )
                .help("キーにできるのは整数・modint・char・bool・str・列挙型・構造体と、それらのタプル・配列")
            }
        }
    }

    /// S0007 の直し方。modint なら `.val()` で比べる案内、ほかは `other`（open-questions Q12）。
    pub(super) fn cmp_help(p: &CmpProblem, modint: &str, other: &str) -> String {
        match p {
            CmpProblem::Modint(_) => format!("modint は大小を比べられない。{modint}"),
            _ => other.to_string(),
        }
    }

    pub(super) fn cmp_reason(&self, p: &CmpProblem) -> String {
        match p {
            CmpProblem::EqOnly(s) => format!(
                "構造体 `{}` は `fn ==` だけを定義しているので、順序の比較に使えない",
                self.interner.resolve(self.hir.structs[s.index()].name)
            ),
            CmpProblem::Modint(t) => {
                format!("`{}` には大小の比較が無い", t.show(self.hir, self.interner))
            }
            CmpProblem::Other(t) => {
                format!("`{}` は比べられない型", t.show(self.hir, self.interner))
            }
        }
    }
}

/// 構造体が値として持つもの。
#[derive(Default)]
struct Reach {
    structs: Vec<StructId>,
    params: Vec<u32>,
}

/// 型の中の、型引数のある構造体。
fn generic_structs(t: &Ty, out: &mut Vec<Ty>) {
    match t {
        Ty::Vec(e) => generic_structs(e, out),
        Ty::Tuple(ts) | Ty::Coll(_, ts) => ts.iter().for_each(|x| generic_structs(x, out)),
        Ty::Struct(_, ts) if !ts.is_empty() => {
            out.push(t.clone());
            ts.iter().for_each(|x| generic_structs(x, out));
        }
        _ => {}
    }
}

/// 型の中の、キーの比較かハッシュが要るコレクション（種類とキーの型）。
fn collect_colls(t: &Ty, out: &mut Vec<(CollTy, Ty)>) {
    match t {
        Ty::Coll(k, ts) => {
            if !matches!(k, CollTy::Deque | CollTy::Option) {
                out.push((*k, ts[0].clone()));
            }
            for x in ts {
                collect_colls(x, out);
            }
        }
        Ty::Vec(e) => collect_colls(e, out),
        Ty::Tuple(ts) | Ty::Struct(_, ts) => ts.iter().for_each(|x| collect_colls(x, out)),
        _ => {}
    }
}
