//! 型の確定と表の書き出し（型推論 7.2 の 2〜8）。

use super::store::{Lower, Shape, State, TyVar};
use super::{Deferred, Infer, MAX_TYPE_SIZE, NumKind, codes};
use crate::hir::*;
use crate::ty::{NumTy, Ty};
use crate::typed::*;
use kpc_base::Span;
use std::collections::{BTreeMap, HashMap, HashSet};

/// 確定の途中の作業場所。
#[derive(Default)]
struct Fin {
    /// 同値類の代表 → 確定した型。
    ty: HashMap<u32, Ty>,
    /// リテラルの同値類で、確定を計算中のもの（循環の印）。
    busy: HashSet<u32>,
    /// 同型の照会で互いが行き先になる受け取れるリテラルの葉のまとまり（代表 → 仲間）。
    group: HashMap<u32, Vec<u32>>,
    /// T0002 を出した同値類。
    undetermined: HashSet<u32>,
    /// 型の大きさ（[`Infer::type_size`]）の覚え書き。
    sizes: HashMap<TyVar, usize>,
    /// T0027 を出したか。
    too_big: bool,
}

impl Infer<'_> {
    pub(super) fn finish(mut self) -> TypedHir {
        self.pending_number_methods();
        self.solve();
        let mut fin = Fin::default();
        self.group_same_leaves(&mut fin);
        self.inherit_sites();
        // 2・3：表に現れる型変数を、位置の順に確定させる（決まらない型の報告を決定的にする）。
        let mut entries: Vec<(Span, TyVar)> = Vec::new();
        for (&(inst, id), &v) in &self.expr_vars {
            let _ = inst;
            entries.push((self.span(id), v));
        }
        for (&(_, sym), &v) in &self.sym_vars {
            entries.push((self.hir.sym(sym).decl, v));
        }
        for (&sym, &v) in &self.global_vars {
            entries.push((self.hir.sym(sym).decl, v));
        }
        entries.sort_by_key(|(s, v)| (s.lo, s.hi, v.0));
        for (span, v) in entries {
            self.final_ty(&mut fin, v, span);
        }
        for i in 0..self.insts.len() {
            let (ps, r) = (self.insts[i].params.clone(), self.insts[i].ret);
            let sp = self.inst_span(i);
            for p in ps {
                self.final_ty(&mut fin, p, sp);
            }
            self.final_ty(&mut fin, r, sp);
        }
        for i in 0..self.closures.len() {
            let sp = self.span(self.hir.closure(self.closures[i].closure).id);
            let (ps, r) = (self.closures[i].params.clone(), self.closures[i].ret);
            for p in ps {
                self.final_ty(&mut fin, p, sp);
            }
            self.final_ty(&mut fin, r, sp);
        }
        for i in 0..self.acl.len() {
            let sp = self.span(self.acl[i].node);
            let (s, f) = (self.acl[i].s, self.acl[i].f);
            self.final_ty(&mut fin, s, sp);
            if let Some(f) = f {
                self.final_ty(&mut fin, f, sp);
            }
        }
        // 4：照会を確かめる。
        let mut coercions: HashMap<(InstanceId, NodeId), (Ty, Ty)> = HashMap::new();
        self.check_lookups(&mut fin, &mut coercions);
        // 6：型変換の位置。
        self.flow_coercions(&mut fin, &mut coercions);
        for n in std::mem::take(&mut self.char_as_int) {
            coercions.entry(n).or_insert((Ty::Char, Ty::Int));
        }
        // 7：演算子を確かめ直し、印を付ける。
        let mut marks: HashMap<(InstanceId, NodeId), OpMark> = HashMap::new();
        self.check_operators(&mut fin, &mut coercions, &mut marks);
        self.check_infs(&mut fin, &coercions);
        // 8：表を書き出す。
        self.write_tables(&mut fin, coercions, marks)
    }

    /// 受け手が数値の下限のままで解けなかったメソッド呼び出し（int・float にメソッドは無い）。
    fn pending_number_methods(&mut self) {
        for i in 0..self.deferred.len() {
            if self.deferred[i].done {
                continue;
            }
            let Deferred::Method {
                recv,
                name,
                name_span,
                out,
                ..
            } = self.deferred[i].d.clone()
            else {
                continue;
            };
            let State::Open(l) = self.state(recv) else {
                continue;
            };
            if l == Lower::None {
                continue;
            }
            self.deferred[i].done = true;
            let t = l.num().unwrap().ty();
            let text = self.interner.resolve(name).to_string();
            let hint = self.typo_member(&Shape::Num(l.num().unwrap()), &text, true);
            self.error(
                codes::NO_METHOD,
                name_span,
                format!("`{t}` にメソッド `{text}` は無い"),
                &hint,
            );
            self.set_error(out);
        }
    }

    fn inst_span(&self, i: usize) -> Span {
        match self.insts[i].kind {
            InstanceKind::Fn(f) => self.hir.func(f).name_span,
            InstanceKind::Testcases(t) => self.span(self.hir.testcases[t.index()].id),
            InstanceKind::Root(_) => Span { lo: 0, hi: 0 },
        }
    }

    /// 同型の照会でつながった受け取れるリテラルの葉をまとめる（7.2 の 2）。
    fn group_same_leaves(&mut self, fin: &mut Fin) {
        let mut parent: HashMap<u32, u32> = HashMap::new();
        fn root(p: &mut HashMap<u32, u32>, x: u32) -> u32 {
            let mut r = x;
            while let Some(&q) = p.get(&r) {
                if q == r {
                    break;
                }
                r = q;
            }
            p.insert(x, r);
            r
        }
        for i in 0..self.lookups.len() {
            let l = &self.lookups[i];
            if !l.same || !l.active {
                continue;
            }
            let (a, b) = (l.a, l.b);
            let (ra, rb) = (self.find(a), self.find(b));
            if ra == rb {
                continue;
            }
            let la = self.lit_lower(ra);
            let lb = self.lit_lower(rb);
            let (Some(x), Some(y)) = (la, lb) else {
                continue;
            };
            if x.join(y).is_none() {
                continue;
            }
            let (ga, gb) = (root(&mut parent, ra.0), root(&mut parent, rb.0));
            if ga != gb {
                let (lo, hi) = (ga.min(gb), ga.max(gb));
                parent.insert(hi, lo);
                parent.insert(lo, lo);
            }
        }
        let keys: Vec<u32> = {
            let mut k: Vec<u32> = parent.keys().copied().collect();
            k.sort();
            k
        };
        for k in keys {
            let r = root(&mut parent, k);
            fin.group.entry(r).or_default().push(k);
        }
        // 仲間の多いまとまりだけ残す。
        let groups: Vec<(u32, Vec<u32>)> = fin.group.drain().collect();
        for (r, mut ms) in groups {
            ms.sort();
            ms.dedup();
            if ms.len() > 1 {
                for &m in &ms {
                    fin.group.insert(m, ms.clone());
                }
                let _ = r;
            }
        }
    }

    /// 受け取れるリテラル（または数値）の下限を持つ同値類なら、その下限。
    fn lit_lower(&mut self, v: TyVar) -> Option<Lower> {
        let d = self.data(v);
        match d.state {
            State::Open(l) if d.adoptable && l != Lower::None => Some(l),
            _ => None,
        }
    }

    /// 型変数の確定した型（7.2 の 2・3）。`ctx` は決まらないときに報告する既定の位置。
    fn final_ty(&mut self, fin: &mut Fin, v: TyVar, ctx: Span) -> Ty {
        self.limit_size(fin, v, ctx);
        self.final_ty_depth(fin, v, ctx, 0)
    }

    /// 木として数えると大きすぎる型（`x = (x0, x0)` を重ねたものなど）を T0027 にして誤り型に
    /// する。上限を超えた一番内側の型で報告するので、それを含む型からは出ない。
    fn limit_size(&mut self, fin: &mut Fin, v: TyVar, ctx: Span) {
        while self.type_size(v, &mut fin.sizes) > MAX_TYPE_SIZE {
            let mut r = self.find(v);
            let mut span = ctx;
            while let State::Known(s) = self.state(r) {
                span = self.data(r).site.map_or(span, |s| s.span);
                let big = s
                    .children()
                    .iter()
                    .copied()
                    .find(|&c| self.type_size(c, &mut fin.sizes) > MAX_TYPE_SIZE);
                let Some(c) = big else { break };
                r = self.find(c);
            }
            // 続けて大きくなる型からも出るので、最初の 1 つだけ報告する
            if !fin.too_big {
                fin.too_big = true;
                self.error(
                    codes::TYPE_TOO_BIG,
                    span,
                    "型が大きくなりすぎた".to_string(),
                    "同じタプルを重ねて含めないようにする（構造体か配列にまとめる）",
                );
            }
            self.set_error(r);
            fin.sizes.clear();
        }
    }

    fn final_ty_depth(&mut self, fin: &mut Fin, v: TyVar, ctx: Span, depth: u32) -> Ty {
        let r = self.find(v);
        if let Some(t) = fin.ty.get(&r.0) {
            return t.clone();
        }
        if depth > 64 {
            return Ty::Error;
        }
        let t = match self.state(r) {
            State::Error => Ty::Error,
            State::Known(s) => match s {
                Shape::Num(n) => n.ty(),
                Shape::Bool => Ty::Bool,
                Shape::Char => Ty::Char,
                Shape::Str => Ty::Str,
                Shape::Unit => Ty::Unit,
                Shape::Never => Ty::Never,
                Shape::Range => Ty::Range,
                Shape::Struct(s, ts) => {
                    let sp = self.data(r).site.map_or(ctx, |s| s.span);
                    Ty::Struct(
                        s,
                        ts.iter()
                            .map(|&c| self.final_ty_depth(fin, c, sp, depth + 1))
                            .collect(),
                    )
                }
                Shape::Enum(e) => Ty::Enum(e),
                Shape::Closure(c) => Ty::Closure(c),
                Shape::Acl(a) => Ty::Acl(a),
                Shape::Opaque(o) => Ty::Opaque(o),
                Shape::Tuple(ts) => {
                    let sp = self.data(r).site.map_or(ctx, |s| s.span);
                    Ty::Tuple(
                        ts.iter()
                            .map(|&c| self.final_ty_depth(fin, c, sp, depth + 1))
                            .collect(),
                    )
                }
                Shape::Coll(k, ts) => {
                    let sp = self.data(r).site.map_or(ctx, |s| s.span);
                    let ch: Vec<Ty> = ts
                        .iter()
                        .map(|&c| self.final_ty_depth(fin, c, sp, depth + 1))
                        .collect();
                    if k == crate::ty::CollTy::Vec {
                        Ty::Vec(Box::new(ch.into_iter().next().unwrap()))
                    } else {
                        Ty::Coll(k, ch)
                    }
                }
            },
            State::Open(Lower::None) => self.undetermined(fin, r, ctx),
            State::Open(l) => {
                if self.data(r).adoptable && l.is_lit() {
                    self.resolve_lit(fin, r, l, ctx)
                } else {
                    l.num().unwrap().ty()
                }
            }
        };
        fin.ty.insert(r.0, t.clone());
        t
    }

    /// 要素の型の同値類は、入れ物の報告の位置（変数の宣言など）を受け継ぐ（7.2 の 3）。
    fn inherit_sites(&mut self) {
        for _ in 0..16 {
            let mut changed = false;
            for i in 0..self.vars.len() {
                if self.vars[i].parent != i as u32 {
                    continue;
                }
                let (Some(site), State::Known(s)) = (self.vars[i].site, self.vars[i].state.clone())
                else {
                    continue;
                };
                for c in s.children().to_vec() {
                    let d = self.data(c);
                    let nb = super::store::Site::better(d.site, Some(site));
                    if nb != d.site {
                        d.site = nb;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// 形も下限も無い同値類（7.2 の 3）。
    fn undetermined(&mut self, fin: &mut Fin, r: TyVar, ctx: Span) -> Ty {
        // 決まらない同値類から流れ込んだだけの同値類は、元の同値類でまとめて 1 回だけ報告する。
        if fin.undetermined.contains(&r.0) {
            return Ty::Error;
        }
        let mut group = vec![r];
        let mut derived = false;
        let mut i = 0;
        while i < group.len() {
            let x = group[i];
            i += 1;
            let ins = self.vars[x.0 as usize].in_flows.clone();
            for f in ins {
                let src = self.flows[f as usize].src;
                let sr = self.find(src);
                if fin.undetermined.contains(&sr.0) {
                    derived = true;
                    continue;
                }
                if group.contains(&sr) || fin.ty.contains_key(&sr.0) {
                    continue;
                }
                let d = &self.vars[sr.0 as usize];
                if d.state == State::Open(Lower::None) && !d.got_error && !d.got_never {
                    group.push(sr);
                }
            }
        }
        if derived {
            for &x in &group {
                fin.undetermined.insert(x.0);
                if x != r {
                    fin.ty.insert(x.0, Ty::Error);
                }
            }
            return Ty::Error;
        }
        if group.len() > 1 {
            let sources: Vec<TyVar> = group
                .iter()
                .copied()
                .filter(|&x| {
                    !self.vars[x.0 as usize]
                        .in_flows
                        .clone()
                        .into_iter()
                        .any(|f| {
                            let sr = self.find(self.flows[f as usize].src);
                            sr != x && group.contains(&sr)
                        })
                })
                .collect();
            let pick = if sources.is_empty() { &group } else { &sources };
            let mut best: Option<super::store::Site> = None;
            for &x in pick {
                best = super::store::Site::better(best, self.vars[x.0 as usize].site);
            }
            let first = pick[0];
            let site_span = best.map_or(ctx, |s| s.span);
            for &x in &group {
                fin.undetermined.insert(x.0);
                if x != r {
                    fin.ty.insert(x.0, Ty::Error);
                }
            }
            let _ = first;
            let d = self
                .report(codes::UNDETERMINED, site_span, "型が決まらない".to_string())
                .map(|d| d.help("`a: [int] = []` のように型注釈を付ける"));
            self.emit(d);
            return Ty::Error;
        }
        let d = self.data(r);
        let (got_never, got_error, is_ret, unit_ok, adoptable, site) = (
            d.got_never,
            d.got_error,
            d.is_ret,
            d.unit_ok,
            d.adoptable,
            d.site,
        );
        if got_error {
            return Ty::Error;
        }
        if got_never && is_ret {
            return Ty::Unit;
        }
        if got_never && adoptable && unit_ok {
            return Ty::Never;
        }
        if fin.undetermined.insert(r.0) {
            let span = site.map_or(ctx, |s| s.span);
            let msg = "型が決まらない".to_string();
            let d = self.report(codes::UNDETERMINED, span, msg).map(|d| {
                let d = if got_never {
                    d.note("値を返さない式だけが入っている")
                } else {
                    d
                };
                d.help("`a: [int] = []` のように型注釈を付ける")
            });
            self.emit(d);
        }
        Ty::Error
    }

    /// 受け取れるリテラルの同値類を、行き先の確定した型の meet で決める（7.2 の 2）。
    fn resolve_lit(&mut self, fin: &mut Fin, r: TyVar, l: Lower, ctx: Span) -> Ty {
        let members: Vec<u32> = fin.group.get(&r.0).cloned().unwrap_or_else(|| vec![r.0]);
        let mut lower = l;
        for &m in &members {
            if let State::Open(ml) = self.vars[m as usize].state.clone()
                && let Some(j) = lower.join(ml)
            {
                lower = j;
            }
        }
        for &m in &members {
            fin.busy.insert(m);
        }
        let mut dests: Vec<TyVar> = Vec::new();
        for &m in &members {
            let d = &self.vars[m as usize];
            for &f in &d.out_flows {
                dests.push(self.flows[f as usize].dst);
            }
            for &lid in &d.lookups {
                let lk = &self.lookups[lid as usize];
                if !lk.active {
                    continue;
                }
                if lk.same {
                    dests.push(lk.a);
                    dests.push(lk.b);
                } else {
                    dests.push(lk.b);
                }
            }
        }
        let mut meet: Option<NumTy> = None;
        for dv in dests {
            let dr = self.find(dv);
            if members.contains(&dr.0) || fin.busy.contains(&dr.0) {
                continue;
            }
            let t = self.final_ty(fin, dr, ctx);
            if let Some(n) = t.num() {
                meet = Some(match meet {
                    None => n,
                    Some(m) => m.meet(n),
                });
            }
        }
        for &m in &members {
            fin.busy.remove(&m);
        }
        let def = lower.default_ty().unwrap();
        let t = match meet {
            Some(m) if m == def || lower.accepts(m) => m,
            _ => def,
        }
        .ty();
        for &m in &members {
            fin.ty.insert(m, t.clone());
        }
        t
    }

    /// 確定した型（計算済みのもの。無ければ計算する）。
    fn fty(&mut self, fin: &mut Fin, v: TyVar, ctx: Span) -> Ty {
        self.final_ty(fin, v, ctx)
    }

    // ================================================================
    // 照会（7.2 の 4）
    // ================================================================

    fn check_lookups(&mut self, fin: &mut Fin, co: &mut HashMap<(InstanceId, NodeId), (Ty, Ty)>) {
        for i in 0..self.lookups.len() {
            let (a, b, node, span, same, active) = {
                let l = &self.lookups[i];
                (l.a, l.b, l.node, l.span, l.same, l.active)
            };
            if !active {
                continue;
            }
            let ta = self.fty(fin, a, span);
            let tb = self.fty(fin, b, span);
            if ta.is_error() || tb.is_error() || ta == Ty::Never || tb == Ty::Never {
                continue;
            }
            if ta == tb {
                continue;
            }
            let ok = !same && matches!((ta.num(), tb.num()), (Some(x), Some(y)) if x.widens_to(y));
            if ok {
                if let Some(n) = node {
                    co.entry(n).or_insert((ta.clone(), tb.clone()));
                }
                continue;
            }
            let sa = ta.show(self.hir, self.interner).to_string();
            let sb = tb.show(self.hir, self.interner).to_string();
            let msg = if same {
                format!("型が合わない：`{sa}` と `{sb}` は比べられない")
            } else {
                format!("型が合わない：`{sa}` の値は `{sb}` の中から探せない")
            };
            self.error(codes::MISMATCH, span, msg, "同じ型にそろえる");
        }
    }

    // ================================================================
    // 型変換（7.2 の 6）
    // ================================================================

    fn flow_coercions(&mut self, fin: &mut Fin, co: &mut HashMap<(InstanceId, NodeId), (Ty, Ty)>) {
        for i in 0..self.flows.len() {
            let (src, dst, node, span) = {
                let f = &self.flows[i];
                (f.src, f.dst, f.node, f.span)
            };
            let ts = self.fty(fin, src, span);
            let td = self.fty(fin, dst, span);
            if ts == td || ts.is_error() || td.is_error() {
                continue;
            }
            if matches!(ts, Ty::Never) {
                continue;
            }
            match (ts.num(), td.num()) {
                (Some(x), Some(y)) if x.widens_to(y) => {
                    if let Some(n) = node {
                        co.entry(n).or_insert((ts, td));
                    }
                }
                (Some(_), Some(_)) => {}
                _ => {
                    // 封印のために待っていた辺（4.2）。
                    let sa = ts.show(self.hir, self.interner).to_string();
                    let sb = td.show(self.hir, self.interner).to_string();
                    self.error(
                        codes::MISMATCH,
                        span,
                        format!("型が合わない：`{sb}` の場所に `{sa}` の値を入れようとしている"),
                        &format!("`{sb}` の値にする"),
                    );
                }
            }
        }
    }

    // ================================================================
    // 演算子（7.2 の 7）
    // ================================================================

    /// T1004：`INF` を modint の場所へ。法で割った余りになり、大小の印として働かない。
    fn check_infs(&mut self, fin: &mut Fin, co: &HashMap<(InstanceId, NodeId), (Ty, Ty)>) {
        for (node, v, span) in std::mem::take(&mut self.infs) {
            let t = match co.get(&node) {
                Some((_, to)) => to.clone(),
                None => self.fty(fin, v, span),
            };
            if t.num().is_some_and(|n| n.is_modint()) {
                let d = self
                    .report(
                        codes::INF_TO_MODINT,
                        span,
                        "`INF` を modint の場所へ入れている（法で割った余りになり、`is_inf` や大小の比較に使えない）"
                            .into(),
                    )
                    .map(|d| d.help("届いたかどうかは `bool` の配列など、別の変数で持つ"));
                self.emit(d);
            }
        }
    }

    fn check_operators(
        &mut self,
        fin: &mut Fin,
        co: &mut HashMap<(InstanceId, NodeId), (Ty, Ty)>,
        marks: &mut HashMap<(InstanceId, NodeId), OpMark>,
    ) {
        for i in 0..self.deferred.len() {
            let inst = self.deferred[i].inst;
            let done = self.deferred[i].done;
            let d = self.deferred[i].d.clone();
            match d {
                Deferred::Arith {
                    op,
                    l,
                    out,
                    node,
                    span,
                    ..
                } if done => {
                    if matches!(self.fty(fin, l, span), Ty::Struct(..)) {
                        continue;
                    }
                    let t = self.fty(fin, out, span);
                    let Some(n) = t.num() else { continue };
                    let int_only = matches!(
                        op,
                        BinOp::Rem
                            | BinOp::CeilDiv
                            | BinOp::BitAnd
                            | BinOp::BitOr
                            | BinOp::BitXor
                            | BinOp::Shl
                            | BinOp::Shr
                    );
                    if int_only && !n.is_int() {
                        let ts = t.show(self.hir, self.interner).to_string();
                        self.error(
                            codes::BAD_OPERATOR,
                            span,
                            format!("演算子 `{}` は `{ts}` に使えない", op.as_str()),
                            "整数（int・i128）に使う",
                        );
                        continue;
                    }
                    let mark = match op {
                        BinOp::Div if n.is_int() => Some(OpMark::IntDiv),
                        BinOp::Div if n.is_float() => Some(OpMark::FloatDiv),
                        BinOp::Div => Some(OpMark::ModDiv),
                        BinOp::Rem | BinOp::CeilDiv => Some(OpMark::IntDiv),
                        _ => None,
                    };
                    if let Some(m) = mark {
                        marks.insert((inst, node), m);
                    }
                    // T1002：整数の割り算の結果を浮動小数点の場所へ。
                    if op == BinOp::Div
                        && n.is_int()
                        && let Some((_, to)) = co.get(&(inst, node))
                        && to.num().is_some_and(|t| t.is_float())
                    {
                        let d = self
                            .report(
                                codes::INT_DIV_TO_FLOAT,
                                span,
                                "整数の割り算の結果を浮動小数点の場所へ入れている（切り捨てた値になる）"
                                    .into(),
                            )
                            .map(|d| d.help("`float(a) / b` と書く"));
                        self.emit(d);
                    }
                    // T1003：int の掛け算の結果を i128 の場所へ（掛け算は int で行われる）。
                    if op == BinOp::Mul
                        && t == Ty::Int
                        && !self.const_muls.contains(&node)
                        && matches!(co.get(&(inst, node)), Some((_, Ty::I128)))
                    {
                        let d = self
                            .report(
                                codes::INT_MUL_TO_I128,
                                span,
                                "`int` の掛け算の結果を `i128` の場所へ入れている（掛け算は `int` で行うので、大きいとあふれる）"
                                    .into(),
                            )
                            .map(|d| d.help("`i128(a) * b` と書く"));
                        self.emit(d);
                    }
                }
                Deferred::Pow {
                    l,
                    r,
                    out,
                    r_node,
                    node,
                    span,
                    l_done,
                    ..
                } if l_done => {
                    if matches!(self.fty(fin, l, span), Ty::Struct(..)) {
                        continue;
                    }
                    let to = self.fty(fin, out, span);
                    let tr = self.fty(fin, r, span);
                    if to.is_error() || tr.is_error() {
                        continue;
                    }
                    let (Some(n), rn) = (to.num(), tr.num()) else {
                        continue;
                    };
                    let ok = if n.is_float() {
                        rn.is_some_and(|x| !x.is_modint() && x.widens_to(n))
                    } else {
                        tr == Ty::Int
                    };
                    if !ok {
                        let s = tr.show(self.hir, self.interner).to_string();
                        let help = if n.is_float() {
                            "指数は modint 以外の数値にする"
                        } else {
                            "整数・modint の `**` の指数は int にする"
                        };
                        self.error(
                            codes::BAD_OPERATOR,
                            span,
                            format!("`**` の指数に `{s}` は使えない"),
                            help,
                        );
                        continue;
                    }
                    if tr != to && n.is_float() {
                        co.insert((inst, r_node), (tr, to.clone()));
                    }
                    let m = if n.is_int() {
                        OpMark::IntPow
                    } else if n.is_float() {
                        OpMark::FloatPow
                    } else {
                        OpMark::ModPow
                    };
                    marks.insert((inst, node), m);
                }
                Deferred::Unary {
                    op: UnOp::BitNot,
                    out,
                    span,
                    ..
                } if done => {
                    let t = self.fty(fin, out, span);
                    if let Some(n) = t.num()
                        && !n.is_int()
                    {
                        let ts = t.show(self.hir, self.interner).to_string();
                        self.error(
                            codes::BAD_OPERATOR,
                            span,
                            format!("演算子 `~` は `{ts}` に使えない"),
                            "整数（int・i128）に使う",
                        );
                    }
                }
                Deferred::CharOrStr { v, span } => {
                    let t = self.fty(fin, v, span);
                    if !matches!(t, Ty::Char | Ty::Str | Ty::Error | Ty::Never) {
                        let ts = t.show(self.hir, self.interner).to_string();
                        self.error(
                            codes::MISMATCH,
                            span,
                            format!("ここには `char` か `str` を書く（`{ts}` を書いている）"),
                            "",
                        );
                    }
                }
                Deferred::PowInts { args, span } => {
                    let int = args.iter().flatten().all(|v| {
                        let t = self.fty(fin, *v, span);
                        t.num().is_some_and(|n| n.is_int())
                    });
                    if int {
                        self.error(
                            codes::MISMATCH,
                            span,
                            "`pow` は浮動小数点の累乗（どちらの引数も整数）".to_string(),
                            "整数の累乗は `x ** y` と書く。浮動小数点で計算するなら `pow(float(x), y)`",
                        );
                    }
                }
                Deferred::NumCheck { v, what, span } => {
                    let t = self.fty(fin, v, span);
                    if t.is_error() || t == Ty::Never {
                        continue;
                    }
                    let n = t.num();
                    let ok = match (n, what) {
                        (None, _) => false,
                        (Some(n), NumKind::Integer) => n.is_int(),
                        (Some(n), NumKind::NonModint) => !n.is_modint(),
                        (Some(n), NumKind::IntOrMint) => matches!(n, NumTy::Int | NumTy::Mint(_)),
                    };
                    if !ok {
                        let ts = t.show(self.hir, self.interner).to_string();
                        let want = match what {
                            NumKind::Integer => "整数（int・i128）",
                            NumKind::NonModint => "modint 以外の数値",
                            NumKind::IntOrMint => "int か mint",
                        };
                        self.error(
                            codes::MISMATCH,
                            span,
                            format!("ここには{want}を渡す（`{ts}` を渡している）"),
                            "",
                        );
                    }
                }
                _ => {}
            }
        }
    }

    // ================================================================
    // 表（7.2 の 5・8）
    // ================================================================

    fn write_tables(
        &mut self,
        fin: &mut Fin,
        mut coercions: HashMap<(InstanceId, NodeId), (Ty, Ty)>,
        mut marks: HashMap<(InstanceId, NodeId), OpMark>,
    ) -> TypedHir {
        let hir = self.hir;
        let mut expr_types: HashMap<(InstanceId, NodeId), Ty> = HashMap::new();
        let ev: Vec<((InstanceId, NodeId), TyVar)> =
            self.expr_vars.iter().map(|(k, v)| (*k, *v)).collect();
        for (k, v) in ev {
            let sp = self.span(k.1);
            let t = self.fty(fin, v, sp);
            expr_types.insert(k, t);
        }
        let mut sym_types: HashMap<(InstanceId, SymbolId), Ty> = HashMap::new();
        let sv: Vec<((InstanceId, SymbolId), TyVar)> =
            self.sym_vars.iter().map(|(k, v)| (*k, *v)).collect();
        for (k, v) in sv {
            let sp = hir.sym(k.1).decl;
            let t = self.fty(fin, v, sp);
            sym_types.insert(k, t);
        }
        let mut global_types: HashMap<SymbolId, Ty> = HashMap::new();
        let gv: Vec<(SymbolId, TyVar)> = self.global_vars.iter().map(|(k, v)| (*k, *v)).collect();
        for (k, v) in gv {
            let sp = hir.sym(k).decl;
            let t = self.fty(fin, v, sp);
            global_types.insert(k, t);
        }
        let mut instances: Vec<Instance> = Vec::new();
        for i in 0..self.insts.len() {
            let sp = self.inst_span(i);
            let params: Vec<Ty> = self.insts[i]
                .params
                .clone()
                .into_iter()
                .map(|p| self.fty(fin, p, sp))
                .collect();
            let ret = {
                let r = self.insts[i].ret;
                self.fty(fin, r, sp)
            };
            let key: Vec<Ty> = match self.insts[i].kind {
                InstanceKind::Fn(f) => {
                    let func = hir.func(f);
                    if matches!(func.memo, Some(HirMemo::Array(_))) {
                        Vec::new()
                    } else {
                        func.params
                            .iter()
                            .zip(&params)
                            .filter(|(p, _)| hir.is_key_param(func, p))
                            .map(|(_, t)| t.clone())
                            .collect()
                    }
                }
                _ => Vec::new(),
            };
            instances.push(Instance {
                kind: self.insts[i].kind,
                parent: self.insts[i].parent,
                key,
                serial: 0,
                params,
                ret,
            });
        }
        let mut callees = std::mem::take(&mut self.callees);
        let closures: Vec<TypedClosure> = (0..self.closures.len())
            .map(|i| {
                let sp = self.span(hir.closure(self.closures[i].closure).id);
                let (ps, r) = (self.closures[i].params.clone(), self.closures[i].ret);
                TypedClosure {
                    closure: self.closures[i].closure,
                    owner: self.closures[i].owner,
                    params: ps.into_iter().map(|p| self.fty(fin, p, sp)).collect(),
                    ret: self.fty(fin, r, sp),
                }
            })
            .collect();
        let acl_sites: Vec<AclSite> = (0..self.acl.len())
            .map(|i| {
                let sp = self.span(self.acl[i].node);
                let a = &self.acl[i];
                let (inst, node, kind, s, f, op, mp, cp) = (
                    a.inst,
                    a.node,
                    a.kind,
                    a.s,
                    a.f,
                    a.op,
                    a.mapping,
                    a.composition,
                );
                let clos = |me: &mut Self, fin: &mut Fin, v: Option<TyVar>| match v {
                    Some(v) => match me.fty(fin, v, sp) {
                        Ty::Closure(c) => Some(c),
                        _ => None,
                    },
                    None => None,
                };
                AclSite {
                    inst,
                    node,
                    kind,
                    s: self.fty(fin, s, sp),
                    f: f.map(|f| self.fty(fin, f, sp)),
                    op: clos(self, fin, op),
                    mapping: clos(self, fin, mp),
                    composition: clos(self, fin, cp),
                }
            })
            .collect();
        let mut defaults = std::mem::take(&mut self.defaults);

        // 5：未確定のインスタンスをまとめる。
        let mut merged_into: Vec<Option<InstanceId>> = vec![None; instances.len()];
        for p in 0..instances.len() {
            if !self.insts[p].provisional {
                continue;
            }
            let has_child = instances
                .iter()
                .any(|i| i.parent == Some(InstanceId(p as u32)))
                || closures.iter().any(|c| c.owner.index() == p)
                || acl_sites.iter().any(|a| a.inst.index() == p);
            if has_child {
                continue;
            }
            let target = (0..p).find(|&q| {
                merged_into[q].is_none()
                    && instances[q].kind == instances[p].kind
                    && instances[q].parent == instances[p].parent
                    && instances[q].key == instances[p].key
                    && instances[q].params == instances[p].params
                    && instances[q].ret == instances[p].ret
                    && same_tables(
                        InstanceId(q as u32),
                        InstanceId(p as u32),
                        &expr_types,
                        &sym_types,
                        &callees,
                        &coercions,
                        &marks,
                    )
            });
            if let Some(q) = target {
                merged_into[p] = Some(InstanceId(q as u32));
            }
        }
        // 番号を付け直す。
        let mut renum: Vec<InstanceId> = Vec::with_capacity(instances.len());
        let mut next = 0u32;
        for (i, m) in merged_into.iter().enumerate() {
            match m {
                None => {
                    renum.push(InstanceId(next));
                    next += 1;
                }
                Some(_) => {
                    let _ = i;
                    renum.push(InstanceId(u32::MAX));
                }
            }
        }
        let map = |id: InstanceId| -> InstanceId {
            match merged_into[id.index()] {
                Some(q) => renum[q.index()],
                None => renum[id.index()],
            }
        };
        let dropped = |id: InstanceId| merged_into[id.index()].is_some();
        let new_instances: Vec<Instance> = instances
            .into_iter()
            .enumerate()
            .filter(|(i, _)| merged_into[*i].is_none())
            .map(|(_, mut inst)| {
                inst.parent = inst.parent.map(map);
                inst
            })
            .collect();
        let expr_types: HashMap<_, _> = expr_types
            .into_iter()
            .filter(|((i, _), _)| !dropped(*i))
            .map(|((i, n), t)| ((map(i), n), t))
            .collect();
        let sym_types: HashMap<_, _> = sym_types
            .into_iter()
            .filter(|((i, _), _)| !dropped(*i))
            .map(|((i, n), t)| ((map(i), n), t))
            .collect();
        coercions = coercions
            .into_iter()
            .filter(|((i, _), _)| !dropped(*i))
            .map(|((i, n), t)| ((map(i), n), t))
            .collect();
        marks = marks
            .into_iter()
            .filter(|((i, _), _)| !dropped(*i))
            .map(|((i, n), t)| ((map(i), n), t))
            .collect();
        // `f.clear()` の呼び出し先（7.2 の 8）。
        for (n, f) in std::mem::take(&mut self.memo_clears) {
            let list: Vec<InstanceId> = new_instances
                .iter()
                .enumerate()
                .filter(|(_, i)| i.kind == InstanceKind::Fn(f))
                .map(|(k, _)| InstanceId(k as u32))
                .collect();
            callees.insert(n, CallTarget::MemoClear(list));
        }
        callees = callees
            .into_iter()
            .filter(|((i, _), _)| !dropped(*i))
            .map(|((i, n), mut t)| {
                if let CallTarget::User { inst, .. } = &mut t {
                    *inst = map(*inst);
                }
                ((map(i), n), t)
            })
            .collect();
        defaults = defaults
            .into_iter()
            .filter(|((i, _, _), _)| !dropped(*i))
            .map(|((i, n, k), e)| ((map(i), n, k), e))
            .collect();
        let closures: Vec<TypedClosure> = closures
            .into_iter()
            .map(|mut c| {
                c.owner = map(c.owner);
                c
            })
            .collect();
        let acl_sites: Vec<AclSite> = acl_sites
            .into_iter()
            .map(|mut a| {
                a.inst = map(a.inst);
                a
            })
            .collect();
        // 通し番号（同じ関数・同じ親・同じキーの中で作った順）。
        let mut instances = new_instances;
        let mut seen: BTreeMap<String, u32> = BTreeMap::new();
        for inst in instances.iter_mut() {
            let k = format!("{:?}|{:?}|{:?}", inst.kind, inst.parent, inst.key);
            let c = seen.entry(k).or_insert(0);
            inst.serial = *c;
            *c += 1;
        }
        self.warn_uncalled(&instances, &closures);
        let root_of = |k: RootKind| {
            instances
                .iter()
                .position(|i| i.kind == InstanceKind::Root(k))
                .map(|p| InstanceId(p as u32))
        };
        let root = root_of(RootKind::Top);
        let gen_root = root_of(RootKind::Gen);
        let brute_root = root_of(RootKind::Brute);
        TypedHir {
            instances,
            expr_types,
            sym_types,
            global_types,
            coercions,
            callees,
            op_marks: marks,
            defaults,
            extra_spans: std::mem::take(&mut self.extra_spans),
            closures,
            acl_sites,
            root,
            gen_root,
            brute_root,
        }
    }

    /// 型を省いた仮引数を持つ関数で、どこからも呼ばれないもの（T1001。6.6）。
    fn warn_uncalled(&mut self, instances: &[Instance], closures: &[TypedClosure]) {
        let hir = self.hir;
        for (i, f) in hir.fns.iter().enumerate() {
            let fid = FnId(i as u32);
            if !self.has_key_params(f) || instances.iter().any(|x| x.kind == InstanceKind::Fn(fid))
            {
                continue;
            }
            let parent_checked = match f.parent {
                None | Some(Owner::Top) | Some(Owner::Gen) | Some(Owner::Brute) => true,
                Some(Owner::Fn(g)) => instances.iter().any(|x| x.kind == InstanceKind::Fn(g)),
                Some(Owner::Testcases(t)) => instances
                    .iter()
                    .any(|x| x.kind == InstanceKind::Testcases(t)),
                Some(Owner::Closure(c)) => closures.iter().any(|x| x.closure == c),
            };
            if !parent_checked {
                continue;
            }
            let name = self.interner.resolve(f.name).to_string();
            let d = self
                .report(
                    codes::UNCALLED,
                    f.name_span,
                    format!(
                        "関数 `{name}` は一度も呼ばれないので、型を決められず本体を検査していない"
                    ),
                )
                .map(|d| d.help("呼び出すか、仮引数に型注釈を付ける"));
            self.emit(d);
        }
    }
}

/// 2 つのインスタンスの本体の型表がすべて一致するか（6.3）。
fn same_tables(
    a: InstanceId,
    b: InstanceId,
    expr: &HashMap<(InstanceId, NodeId), Ty>,
    sym: &HashMap<(InstanceId, SymbolId), Ty>,
    callees: &HashMap<(InstanceId, NodeId), CallTarget>,
    co: &HashMap<(InstanceId, NodeId), (Ty, Ty)>,
    marks: &HashMap<(InstanceId, NodeId), OpMark>,
) -> bool {
    fn pick<K: Ord + Copy, V: Clone>(
        m: &HashMap<(InstanceId, K), V>,
        i: InstanceId,
    ) -> BTreeMap<K, V> {
        m.iter()
            .filter(|((x, _), _)| *x == i)
            .map(|((_, k), v)| (*k, v.clone()))
            .collect()
    }
    pick(expr, a) == pick(expr, b)
        && pick(sym, a) == pick(sym, b)
        && pick(callees, a) == pick(callees, b)
        && pick(co, a) == pick(co, b)
        && pick(marks, a) == pick(marks, b)
}
