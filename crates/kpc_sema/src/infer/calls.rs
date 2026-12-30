//! 関数の呼び出しと単相化（型推論 6 章）。
//!
//! 利用者の関数の呼び出しは、引数の型が落ち着いてからキーを決めてインスタンスに結び付ける。
//! 落ち着かないまま進めなくなったら、見込みを使わずに解けるもの（未確定のインスタンス）を
//! 先に解き、それも無ければ見込みでキーを決める（6.2・6.3）。

use super::builtins::{builtin_fixed_result, builtin_mutates};
use super::solve::MethodOfKey;
use super::store::{Lower, SITE_DECL, SITE_EMPTY, Shape, State, TyVar};
use super::{
    ArgV, CallSite, Deferred, Infer, Inst, KeyTy, MAX_INSTANCES, MAX_TYPE_SIZE, PTree, codes,
};
use crate::hir::*;
use crate::ty::NumTy;
use crate::typed::{CallTarget, InstanceId, InstanceKind};
use kpc_base::{Span, Sym};
use std::collections::{HashMap, HashSet};

/// 呼び出しを結び付ける段階（6.2）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// 落ち着いた呼び出し（2）。
    Settled,
    /// 見込みを使わずに解ける行き詰まった呼び出し（3。未確定のインスタンス）。
    Stuck,
    /// 見込みの呼び出し（3）。
    Speculative,
}

impl Infer<'_> {
    // ================================================================
    // 呼び出しの生成
    // ================================================================

    pub(super) fn call(&mut self, e: &HirExpr, callee: &Callee, args: &[HirArg]) -> TyVar {
        let span = self.span(e.id);
        match callee {
            Callee::User(f) => self.user_call_gen(e, *f, args),
            Callee::Builtin(b) => self.builtin_call(e, *b, args),
            Callee::Struct(s) => self.struct_call(e, *s, args),
            Callee::TypeConv(t) => self.conv_call(e, t, args),
            Callee::Var(sym) => {
                let f = self.sym_var(*sym);
                self.value_call(e, f, args)
            }
            Callee::Expr(c) => {
                let f = self.expr(c);
                self.value_call(e, f, args)
            }
            Callee::SetMod(k) => {
                for a in args {
                    let v = self.expr(&a.value);
                    let int = self.int();
                    let sp = self.span(a.value.id);
                    self.flow(v, int, Some(self.here(a.value.id)), sp);
                }
                if args.len() != 1 {
                    self.error(
                        codes::ARITY,
                        span,
                        format!("`set_mod` の引数は 1 つ（{} 個渡している）", args.len()),
                        "",
                    );
                }
                self.callees
                    .insert(self.here(e.id), CallTarget::SetMod(k.unwrap_or(0) as i32));
                self.known(Shape::Unit)
            }
        }
    }

    fn user_call_gen(&mut self, e: &HirExpr, f: FnId, args: &[HirArg]) -> TyVar {
        let span = self.span(e.id);
        let hir = self.hir;
        let func = hir.func(f);
        let names: Vec<Option<(Sym, Span)>> = args.iter().map(|a| a.name).collect();
        let mapping = self.map_args(f, &names, span);
        let mut argvs = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let is_ref = mapping
                .as_ref()
                .and_then(|m| m.get(i))
                .is_some_and(|&pi| func.params[pi].mode == PassMode::Ref);
            self.write_ctx = is_ref;
            let v = self.expr(&a.value);
            argvs.push(ArgV {
                var: v,
                node: a.value.id,
                span: self.span(a.value.id),
                name: a.name,
            });
        }
        let out = self.result_var();
        match mapping {
            Some(m) => self.make_call_site(e.id, span, f, None, &argvs, &m, out),
            None => self.set_error(out),
        }
        out
    }

    /// 型推論の途中で分かった呼び出し（メソッド・演算子。6.5）。
    pub(super) fn user_call_solved(
        &mut self,
        node: NodeId,
        span: Span,
        f: FnId,
        recv: Option<ArgV>,
        args: &[ArgV],
        out: TyVar,
    ) {
        let names: Vec<Option<(Sym, Span)>> = args.iter().map(|a| a.name).collect();
        match self.map_args(f, &names, span) {
            Some(m) => self.make_call_site(node, span, f, recv, args, &m, out),
            None => self.set_error(out),
        }
    }

    /// 実引数を仮引数に対応させる（`self` を除く。位置の順、名前付きは名前で）。
    fn map_args(
        &mut self,
        f: FnId,
        names: &[Option<(Sym, Span)>],
        span: Span,
    ) -> Option<Vec<usize>> {
        let hir = self.hir;
        let func = hir.func(f);
        let free: Vec<usize> = (0..func.params.len())
            .filter(|&i| !func.params[i].is_self)
            .collect();
        let mut used = vec![false; func.params.len()];
        let mut out = Vec::new();
        let mut npos = 0;
        let fname = self.interner.resolve(func.name).to_string();
        for n in names {
            let pi = match n {
                None => {
                    let Some(&pi) = free.get(npos) else {
                        let total = names.len();
                        let d = self
                            .report(
                                codes::ARITY,
                                span,
                                format!(
                                    "`{fname}` の引数は {} 個なのに {total} 個渡している",
                                    free.len()
                                ),
                            )
                            .map(|d| d.label(func.name_span, "定義"));
                        self.emit(d);
                        return None;
                    };
                    npos += 1;
                    pi
                }
                Some((name, nspan)) => {
                    let found = free
                        .iter()
                        .copied()
                        .find(|&i| hir.sym(func.params[i].sym).name == *name);
                    let text = self.interner.resolve(*name).to_string();
                    match found {
                        Some(pi) if !used[pi] => pi,
                        Some(_) => {
                            self.error(
                                codes::NAMED_ARG,
                                *nspan,
                                format!("引数 `{text}` を 2 回渡している"),
                                "",
                            );
                            return None;
                        }
                        None => {
                            self.error(
                                codes::NAMED_ARG,
                                *nspan,
                                format!("`{fname}` に引数 `{text}` は無い"),
                                "",
                            );
                            return None;
                        }
                    }
                }
            };
            used[pi] = true;
            out.push(pi);
        }
        Some(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn make_call_site(
        &mut self,
        node: NodeId,
        span: Span,
        f: FnId,
        recv: Option<ArgV>,
        argvs: &[ArgV],
        mapping: &[usize],
        out: TyVar,
    ) {
        let hir = self.hir;
        let func = hir.func(f);
        let mut slots: Vec<Option<ArgV>> = vec![None; func.params.len()];
        if let Some(r) = recv {
            slots[0] = Some(r);
        }
        for (a, &pi) in argvs.iter().zip(mapping) {
            slots[pi] = Some(*a);
        }
        let mut missing = Vec::new();
        for (pi, p) in func.params.iter().enumerate() {
            if slots[pi].is_some() {
                continue;
            }
            match &p.default {
                Some(def) => {
                    let copy = self.copy_expr(def);
                    let v = self.expr(&copy);
                    slots[pi] = Some(ArgV {
                        var: v,
                        node: copy.id,
                        span: self.span(copy.id),
                        name: None,
                    });
                    self.defaults.insert((self.cur, node, pi as u32), copy);
                }
                None => missing.push(self.interner.resolve(hir.sym(p.sym).name).to_string()),
            }
        }
        if !missing.is_empty() {
            let fname = self.interner.resolve(func.name).to_string();
            let d = self
                .report(
                    codes::ARITY,
                    span,
                    format!("`{fname}` の引数 {} が足りない", missing.join("・")),
                )
                .map(|d| d.label(func.name_span, "定義"));
            self.emit(d);
            self.set_error(out);
            return;
        }
        let order = (self.cur.0, span.lo);
        self.calls.push(CallSite {
            caller: self.cur,
            node,
            span,
            func: f,
            args: slots.into_iter().map(Option::unwrap).collect(),
            out,
            order,
            done: false,
        });
    }

    /// 既定値の式を写して新しい NodeId を振る（6.5）。
    fn copy_expr(&mut self, e: &HirExpr) -> HirExpr {
        let mut c = e.clone();
        self.renumber(&mut c);
        c
    }

    fn renumber(&mut self, e: &mut HirExpr) {
        let sp = self.span(e.id);
        e.id = self.fresh_node(sp);
        match &mut e.kind {
            HirExprKind::Unary { expr, .. }
            | HirExprKind::Paren(expr)
            | HirExprKind::FromEnd(expr) => self.renumber(expr),
            HirExprKind::Binary { lhs, rhs, .. } => {
                self.renumber(lhs);
                self.renumber(rhs);
            }
            HirExprKind::Range { lo, hi, .. } => {
                self.renumber(lo);
                self.renumber(hi);
            }
            HirExprKind::ChainCompare { terms, .. }
            | HirExprKind::Tuple(terms)
            | HirExprKind::Array(terms) => {
                for t in terms {
                    self.renumber(t);
                }
            }
            HirExprKind::Repeat { elem, count } => {
                self.renumber(elem);
                self.renumber(count);
            }
            HirExprKind::Collection { args, elems, .. } => {
                for t in args {
                    self.renumber_ty(t);
                }
                for x in elems {
                    self.renumber(x);
                }
            }
            HirExprKind::MapLit { args, entries, .. } => {
                for t in args {
                    self.renumber_ty(t);
                }
                for (k, v) in entries {
                    self.renumber(k);
                    self.renumber(v);
                }
            }
            HirExprKind::Call { callee, args } => {
                match callee {
                    Callee::TypeConv(t) => self.renumber_ty(t),
                    Callee::Expr(x) => self.renumber(x),
                    _ => {}
                }
                for a in args {
                    self.renumber(&mut a.value);
                }
            }
            HirExprKind::StructLit { fields, .. } => {
                for (_, _, x) in fields {
                    self.renumber(x);
                }
            }
            HirExprKind::Field { base, .. } | HirExprKind::TupleIndex { base, .. } => {
                self.renumber(base)
            }
            HirExprKind::Index { base, index } => {
                self.renumber(base);
                self.renumber(index);
            }
            HirExprKind::MethodCall { recv, args, .. } => {
                self.renumber(recv);
                for a in args {
                    self.renumber(&mut a.value);
                }
            }
            HirExprKind::FStr(parts) => {
                for p in parts {
                    if let HirFStrPart::Expr(x, _) = p {
                        self.renumber(x);
                    }
                }
            }
            // 既定値に書けるのは変数を参照しない式だけ（13 章の決定 4）。ブロックなどは来ない。
            _ => {}
        }
    }

    fn renumber_ty(&mut self, t: &mut HirType) {
        let sp = self.span(t.id);
        t.id = self.fresh_node(sp);
        match &mut t.kind {
            HirTypeKind::Vec(e) => self.renumber_ty(e),
            HirTypeKind::Tuple(ts)
            | HirTypeKind::Coll { args: ts, .. }
            | HirTypeKind::Struct(_, ts) => {
                for x in ts {
                    self.renumber_ty(x);
                }
            }
            _ => {}
        }
    }

    /// 構造体の生成 `P(a, b)`（5.8）。
    fn struct_call(&mut self, e: &HirExpr, sid: StructId, args: &[HirArg]) -> TyVar {
        let span = self.span(e.id);
        let (out, fields) = self.new_struct(sid, span);
        let avs: Vec<TyVar> = args.iter().map(|a| self.expr(&a.value)).collect();
        self.callees
            .insert(self.here(e.id), CallTarget::Struct(sid));
        if let Some((_, ns)) = args.iter().find_map(|a| a.name) {
            self.error(
                codes::NAMED_ARG,
                ns,
                "構造体の生成に名前付き引数は書けない".into(),
                "名前で書くなら `P { x: 1, y: 2 }` の形にする",
            );
            return out;
        }
        if args.len() != fields.len() {
            let name = self
                .interner
                .resolve(self.hir.structs[sid.index()].name)
                .to_string();
            self.error(
                codes::ARITY,
                span,
                format!(
                    "構造体 `{name}` のフィールドは {} 個なのに {} 個渡している",
                    fields.len(),
                    args.len()
                ),
                "",
            );
            return out;
        }
        for ((a, av), fv) in args.iter().zip(avs).zip(fields) {
            let sp = self.span(a.value.id);
            self.flow(av, fv, Some(self.here(a.value.id)), sp);
        }
        out
    }

    /// 構造体の値を作る式の型と、そのフィールドの型。型引数は配列のリテラルの要素と同じく
    /// 下流の型を受け取れる。
    pub(super) fn new_struct(&mut self, sid: StructId, span: Span) -> (TyVar, Vec<TyVar>) {
        let n = self.hir.structs[sid.index()].params.len();
        if n == 0 {
            let v = self.known(Shape::Struct(sid, Vec::new()));
            return (v, self.struct_fields[sid.index()].clone());
        }
        let args: Vec<TyVar> = (0..n)
            .map(|_| {
                let a = self.new_var(State::Open(Lower::None), true);
                self.set_site(a, span, SITE_EMPTY);
                a
            })
            .collect();
        let v = self.new_var(State::Known(Shape::Struct(sid, args.clone())), true);
        (v, self.field_vars(sid, &args))
    }

    /// 構造体のフィールドの型（宣言順）。型引数があれば `args` を当てはめる。
    pub(super) fn field_vars(&mut self, sid: StructId, args: &[TyVar]) -> Vec<TyVar> {
        if args.is_empty() {
            return self.struct_fields[sid.index()].clone();
        }
        let hir = self.hir;
        let saved = self.ty_args.replace(args.to_vec());
        let fs = hir.structs[sid.index()]
            .fields
            .iter()
            .map(|f| self.ty_var(&f.ty))
            .collect();
        self.ty_args = saved;
        fs
    }

    fn value_call(&mut self, e: &HirExpr, f: TyVar, args: &[HirArg]) -> TyVar {
        let span = self.span(e.id);
        let argvs: Vec<ArgV> = args
            .iter()
            .map(|a| {
                let v = self.expr(&a.value);
                ArgV {
                    var: v,
                    node: a.value.id,
                    span: self.span(a.value.id),
                    name: a.name,
                }
            })
            .collect();
        let out = self.result_var();
        self.watch(
            Deferred::CallValue {
                f,
                args: argvs,
                out,
                node: e.id,
                span,
            },
            &[f],
        );
        out
    }

    // ================================================================
    // メソッドと演算子を探す（6.5）
    // ================================================================

    fn methods_of(&self, key: MethodOfKey) -> &[FnId] {
        match key {
            MethodOfKey::Struct(s) => &self.hir.structs[s.index()].methods,
            MethodOfKey::Enum(e) => &self.hir.enums[e.index()].methods,
        }
    }

    pub(super) fn find_method(&self, key: MethodOfKey, name: Sym) -> Option<FnId> {
        self.methods_of(key).iter().copied().find(|&f| {
            let func = self.hir.func(f);
            func.name == name && matches!(func.method, Some((_, None)))
        })
    }

    pub(super) fn find_op(&self, key: MethodOfKey, op: OverloadOp) -> Option<FnId> {
        self.methods_of(key)
            .iter()
            .copied()
            .find(|&f| matches!(self.hir.func(f).method, Some((_, Some(o))) if o == op))
    }

    /// 演算子の呼び出し（左の被演算子を `self` にしたメソッド。6.5）。無ければ false。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn op_call(
        &mut self,
        key: MethodOfKey,
        op: OverloadOp,
        node: NodeId,
        span: Span,
        recv: ArgV,
        args: Vec<ArgV>,
        out: TyVar,
    ) -> bool {
        let Some(f) = self.find_op(key, op) else {
            return false;
        };
        self.user_call_solved(node, span, f, Some(recv), &args, out);
        true
    }

    // ================================================================
    // 呼び出しを解く順番（6.2）
    // ================================================================

    fn pending_calls(&self) -> Vec<u32> {
        let mut v: Vec<u32> = (0..self.calls.len() as u32)
            .filter(|&c| !self.calls[c as usize].done)
            .collect();
        v.sort_by_key(|&c| (self.calls[c as usize].order, c));
        v
    }

    /// キーに入る仮引数の番号。
    pub(super) fn key_params(&self, f: FnId) -> Vec<usize> {
        let func = self.hir.func(f);
        if matches!(func.memo, Some(HirMemo::Array(_))) {
            return Vec::new();
        }
        (0..func.params.len())
            .filter(|&i| self.is_key_param(func, &func.params[i]))
            .collect()
    }

    fn has_ref_arg(&self, cid: u32) -> bool {
        let f = self.calls[cid as usize].func;
        self.hir
            .func(f)
            .params
            .iter()
            .any(|p| p.mode == PassMode::Ref)
    }

    /// 6.2 の 2：落ち着いた呼び出しを、順番が最も早いもの 1 つだけ解く。
    pub(super) fn resolve_settled_call(&mut self) -> bool {
        let pending = self.pending_calls();
        if pending.is_empty() {
            return false;
        }
        let all = self.unsettled(None);
        for cid in pending {
            let ok = self.args_settled(cid, &all)
                || (self.has_ref_arg(cid) && {
                    let ex = self.unsettled(Some(cid));
                    self.args_settled(cid, &ex)
                });
            if ok {
                self.bind_call(cid, Mode::Settled);
                return true;
            }
        }
        false
    }

    /// 6.2 の 3：見込みを使わずに解けるものを順に 1 つ、それも無ければ最も早いものを見込みで。
    pub(super) fn resolve_stuck_call(&mut self) -> bool {
        let pending = self.pending_calls();
        let Some(&first) = pending.first() else {
            return false;
        };
        let all = self.unsettled(None);
        for &cid in &pending {
            if self.stuck_ok(cid, &all) {
                self.bind_call(cid, Mode::Stuck);
                return true;
            }
        }
        self.bind_call(first, Mode::Speculative);
        true
    }

    /// キーに入る実引数がすべて落ち着いているか。
    fn args_settled(&mut self, cid: u32, set: &HashSet<u32>) -> bool {
        let f = self.calls[cid as usize].func;
        let args: Vec<TyVar> = self
            .key_params(f)
            .iter()
            .map(|&i| self.calls[cid as usize].args[i].var)
            .collect();
        let mut seen = HashSet::new();
        args.into_iter()
            .all(|v| self.fully_settled(v, set, &mut seen))
    }

    /// 型の中をたどる関数は、同じ同値類を 2 回たどらない（`(x, x)` を重ねた型で
    /// 指数的に増えないように）。`all` が偽で打ち切るので、2 回目は真でよい。
    fn fully_settled(&mut self, v: TyVar, set: &HashSet<u32>, seen: &mut HashSet<TyVar>) -> bool {
        let r = self.find(v);
        if set.contains(&r.0) {
            return false;
        }
        if !seen.insert(r) {
            return true;
        }
        match self.state(r) {
            State::Open(Lower::None) => false,
            State::Known(s) => match s {
                Shape::Closure(_) | Shape::Acl(_) => true,
                s => s
                    .children()
                    .to_vec()
                    .into_iter()
                    .all(|c| self.fully_settled(c, set, seen)),
            },
            _ => true,
        }
    }

    /// 落ち着いていない部分が `ref` の実引数か、形の決まらない型変数だけか（6.2 の 3）。
    fn stuck_ok(&mut self, cid: u32, set: &HashSet<u32>) -> bool {
        let f = self.calls[cid as usize].func;
        for i in self.key_params(f) {
            if self.hir.func(f).params[i].mode == PassMode::Ref {
                continue;
            }
            let v = self.calls[cid as usize].args[i].var;
            if !self.value_arg_ok(v, set, &mut HashSet::new()) {
                return false;
            }
        }
        true
    }

    fn value_arg_ok(&mut self, v: TyVar, set: &HashSet<u32>, seen: &mut HashSet<TyVar>) -> bool {
        let r = self.find(v);
        if !seen.insert(r) {
            return true;
        }
        match self.state(r) {
            State::Open(Lower::None) => true,
            State::Open(_) => !set.contains(&r.0),
            State::Known(s) => match s {
                Shape::Closure(_) | Shape::Acl(_) => true,
                s => s
                    .children()
                    .to_vec()
                    .into_iter()
                    .all(|c| self.value_arg_ok(c, set, seen)),
            },
            State::Error => true,
        }
    }

    /// 落ち着いていない型変数の集合（同値類の代表。6.2）。`exclude` の呼び出しの実引数は数えない。
    fn unsettled(&mut self, exclude: Option<u32>) -> HashSet<u32> {
        let mut seeds: Vec<TyVar> = Vec::new();
        for i in 0..self.deferred.len() {
            if self.deferred[i].done {
                continue;
            }
            let d = self.deferred[i].d.clone();
            self.deferred_seeds(&d, &mut seeds);
        }
        for cid in 0..self.calls.len() {
            let c = &self.calls[cid];
            if c.done {
                continue;
            }
            seeds.push(c.out);
            let func = self.hir.func(c.func);
            let args: Vec<(TyVar, bool)> = c
                .args
                .iter()
                .zip(&func.params)
                .map(|(a, p)| (a.var, p.mode == PassMode::Ref))
                .collect();
            for (v, is_ref) in args {
                if is_ref && exclude != Some(cid as u32) {
                    seeds.push(v);
                }
                self.closure_params(v, &mut seeds);
            }
        }
        let mut set: HashSet<u32> = HashSet::new();
        let mut stack: Vec<TyVar> = seeds;
        while let Some(v) = stack.pop() {
            let r = self.find(v);
            if !set.insert(r.0) {
                continue;
            }
            let outs = self.vars[r.0 as usize].out_flows.clone();
            for f in outs {
                let (src, dst) = (self.flows[f as usize].src, self.flows[f as usize].dst);
                if self.find(src) == r {
                    stack.push(dst);
                }
            }
            if let State::Known(s) = self.state(r) {
                stack.extend(s.children().iter().copied());
            }
        }
        // 中に落ち着いていない型変数を含む型変数も落ち着いていない（子から親）。
        loop {
            let mut changed = false;
            for i in 0..self.vars.len() {
                if self.vars[i].parent != i as u32 || set.contains(&(i as u32)) {
                    continue;
                }
                let State::Known(s) = self.vars[i].state.clone() else {
                    continue;
                };
                let ch = s.children().to_vec();
                if ch.into_iter().any(|c| {
                    let rc = self.find(c);
                    set.contains(&rc.0)
                }) {
                    set.insert(i as u32);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        set
    }

    fn closure_params(&mut self, v: TyVar, seeds: &mut Vec<TyVar>) {
        if let Some(Shape::Closure(c)) = self.shape(v) {
            seeds.extend(self.closures[c as usize].params.iter().copied());
        }
    }

    fn deferred_seeds(&mut self, d: &Deferred, seeds: &mut Vec<TyVar>) {
        match d {
            Deferred::Arith { out, .. }
            | Deferred::Unary { out, .. }
            | Deferred::IfNoElse { out, .. }
            | Deferred::Index { out, .. }
            | Deferred::Slice { out, .. }
            | Deferred::Field { out, .. }
            | Deferred::TupleIndex { out, .. }
            | Deferred::CallValue { out, .. } => seeds.push(*out),
            Deferred::Pow { out, l_done, .. } => {
                if !*l_done {
                    seeds.push(*out);
                }
            }
            Deferred::Iter { elem, .. } => seeds.push(*elem),
            Deferred::Windows { out, .. } => seeds.push(*out),
            Deferred::Grid { .. } => {}
            Deferred::Method {
                recv, args, out, ..
            } => {
                seeds.push(*out);
                if !self.has_shape(*recv) {
                    seeds.push(*recv);
                    seeds.extend(args.iter().map(|a| a.var));
                }
                for a in args {
                    self.closure_params(a.var, seeds);
                }
            }
            Deferred::Builtin { b, args, out, .. } => {
                if !builtin_fixed_result(*b) {
                    seeds.push(*out);
                }
                if builtin_mutates(*b)
                    && let Some(a) = args.first()
                {
                    seeds.push(a.var);
                }
                for a in args {
                    self.closure_params(a.var, seeds);
                }
            }
            Deferred::Destructure { lhs, .. } => ptree_leaves(lhs, seeds),
            Deferred::Compound { place, .. } => seeds.push(*place),
            Deferred::ModCtx { v, .. } => seeds.push(*v),
            Deferred::ClosureArg { params, ret, .. } => {
                seeds.extend(params.iter().copied());
                if let Some((r, _)) = ret {
                    seeds.push(*r);
                }
            }
            Deferred::Cmp { .. }
            | Deferred::In { .. }
            | Deferred::CharOrStr { .. }
            | Deferred::Conv { .. }
            | Deferred::Look { .. }
            | Deferred::PowInts { .. }
            | Deferred::NumCheck { .. } => {}
        }
    }

    // ================================================================
    // 呼び出しをインスタンスに結び付ける（6.3）
    // ================================================================

    fn bind_call(&mut self, cid: u32, mode: Mode) {
        self.calls[cid as usize].done = true;
        let (caller, node, span, f, args, out) = {
            let c = &self.calls[cid as usize];
            (c.caller, c.node, c.span, c.func, c.args.clone(), c.out)
        };
        let saved = self.cur;
        self.cur = caller;
        let hir = self.hir;
        let func = hir.func(f);
        // 実引数に誤り型を含む呼び出しはインスタンスを作らず、結果を誤り型にする（8.1）。
        let mut seen = HashSet::new();
        if args.iter().any(|a| self.contains_error(a.var, &mut seen)) {
            self.set_error(out);
            self.cur = saved;
            return;
        }
        let parent = match func.parent {
            Some(o) => match self.owner_inst(o) {
                Some(p) => Some(p),
                None => {
                    self.set_error(out);
                    self.cur = saved;
                    return;
                }
            },
            None => None,
        };
        // 型が大きすぎるキー（多相再帰で `(x, x)` を重ねたものなど）は T0020 と同じに扱う。
        let too_big: Vec<TyVar> = self
            .key_params(f)
            .into_iter()
            .map(|i| args[i].var)
            .filter(|&v| self.type_size(v, &mut HashMap::new()) > MAX_TYPE_SIZE)
            .collect();
        if !too_big.is_empty() {
            for v in too_big {
                // 同じ型を T0027 で重ねて報告しない
                self.set_error(v);
            }
            let name = self.interner.resolve(func.name).to_string();
            self.error(
                codes::TOO_MANY_INSTANCES,
                span,
                format!("`{name}` の引数の型が大きくなりすぎた（多相再帰）"),
                "引数の型が呼び出しのたびに変わらないようにする（型注釈を付ける）",
            );
            self.set_error(out);
            self.cur = saved;
            return;
        }
        let key: Vec<KeyTy> = self
            .key_params(f)
            .into_iter()
            .map(|i| {
                let is_ref = func.params[i].mode == PassMode::Ref;
                self.key_of(args[i].var, is_ref, 0)
            })
            .collect();
        let existing = (0..self.insts.len()).find(|&i| {
            let inst: &Inst = &self.insts[i];
            inst.kind == InstanceKind::Fn(f) && inst.parent == parent && {
                let k = inst.key.clone();
                self.key_eq_list(&k, &key)
            }
        });
        let inst = match existing {
            Some(i) => InstanceId(i as u32),
            None => {
                let count = self
                    .insts
                    .iter()
                    .filter(|i| i.kind == InstanceKind::Fn(f))
                    .count();
                if count >= MAX_INSTANCES {
                    let name = self.interner.resolve(func.name).to_string();
                    self.error(
                        codes::TOO_MANY_INSTANCES,
                        span,
                        format!("`{name}` の型ごとの版（単相化）が {MAX_INSTANCES} 個を超えた"),
                        "引数の型が呼び出しのたびに変わらないようにする（型注釈を付ける）",
                    );
                    self.set_error(out);
                    self.cur = saved;
                    return;
                }
                let provisional = key.iter().any(key_has_shared);
                let creator = provisional.then_some(caller);
                let spec = (mode == Mode::Speculative).then_some(cid);
                self.instance_for(f, parent, key, creator, provisional, spec)
            }
        };
        self.cur = caller;
        let params = self.insts[inst.index()].params.clone();
        let is_array_memo = matches!(func.memo, Some(HirMemo::Array(_)));
        for ((a, p), pv) in args.iter().zip(&func.params).zip(params) {
            if p.mode == PassMode::Ref {
                self.unify(a.var, pv, a.span);
            } else {
                let code = is_array_memo.then_some(codes::MEMO_ARRAY_KEY);
                self.flow_code(a.var, pv, Some((caller, a.node)), a.span, code);
            }
        }
        let ret = self.insts[inst.index()].ret;
        self.flow(ret, out, None, span);
        let ref_self = func
            .params
            .first()
            .is_some_and(|p| p.is_self && p.mode == PassMode::Ref);
        self.callees
            .insert((caller, node), CallTarget::User { inst, ref_self });
        self.cur = saved;
    }

    fn contains_error(&mut self, v: TyVar, seen: &mut HashSet<TyVar>) -> bool {
        let r = self.find(v);
        if !seen.insert(r) {
            return false;
        }
        match self.state(r) {
            State::Error => true,
            State::Known(s) => s
                .children()
                .to_vec()
                .into_iter()
                .any(|c| self.contains_error(c, seen)),
            _ => false,
        }
    }

    /// 型を木として数えたときの節の数（同じ同値類は覚えておく）。
    pub(super) fn type_size(&mut self, v: TyVar, memo: &mut HashMap<TyVar, usize>) -> usize {
        let r = self.find(v);
        if let Some(&n) = memo.get(&r) {
            return n;
        }
        memo.insert(r, 1);
        let n = match self.state(r) {
            State::Known(Shape::Closure(_) | Shape::Acl(_)) => 1,
            State::Known(s) => {
                let mut n = 1usize;
                for c in s.children().to_vec() {
                    n = n.saturating_add(self.type_size(c, memo));
                }
                n
            }
            _ => 1,
        };
        memo.insert(r, n);
        n
    }

    /// 実引数の型からキーを作る（6.1・6.3）。値渡しの数値の下限はその型に決め、`ref` の
    /// 確定していない部分と形の決まらない型変数は共有する。
    fn key_of(&mut self, v: TyVar, is_ref: bool, depth: u32) -> KeyTy {
        let r = self.find(v);
        if depth > 64 {
            return KeyTy::Shared(r);
        }
        match self.state(r) {
            State::Known(s) => {
                let ch = match &s {
                    Shape::Closure(_) | Shape::Acl(_) => Vec::new(),
                    s => s
                        .children()
                        .to_vec()
                        .into_iter()
                        .map(|c| self.key_of(c, is_ref, depth + 1))
                        .collect(),
                };
                KeyTy::Known(s, ch)
            }
            State::Open(Lower::None) | State::Error => KeyTy::Shared(r),
            State::Open(l) => {
                if is_ref {
                    KeyTy::Shared(r)
                } else {
                    KeyTy::Lit(l.default_ty().unwrap())
                }
            }
        }
    }

    fn key_eq_list(&mut self, a: &[KeyTy], b: &[KeyTy]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| self.key_eq(x, y))
    }

    fn key_eq(&mut self, a: &KeyTy, b: &KeyTy) -> bool {
        match (a, b) {
            (KeyTy::Known(s, c), KeyTy::Known(t, d)) => s.same_ctor(t) && self.key_eq_list(c, d),
            (KeyTy::Lit(n), KeyTy::Lit(m)) => n == m,
            (KeyTy::Lit(n), KeyTy::Known(Shape::Num(m), _))
            | (KeyTy::Known(Shape::Num(m), _), KeyTy::Lit(n)) => n == m,
            (KeyTy::Shared(x), KeyTy::Shared(y)) => self.find(*x) == self.find(*y),
            _ => false,
        }
    }

    /// キーから仮引数の型変数を作る（今のインスタンスの型変数として）。
    fn var_from_key(&mut self, k: &KeyTy, spec: Option<u32>) -> TyVar {
        match k {
            KeyTy::Known(s, ch) => {
                if ch.is_empty() {
                    self.known(s.clone())
                } else {
                    let vs: Vec<TyVar> = ch.iter().map(|c| self.var_from_key(c, spec)).collect();
                    self.known(s.with_children(vs))
                }
            }
            KeyTy::Lit(n) => {
                let v = self.known(Shape::Num(*n));
                self.data(v).spec = spec;
                v
            }
            KeyTy::Shared(v) => *v,
        }
    }

    /// 仮引数がすべて `v` の型の版を作る（比較の演算子）。もうあるか、型が決まっていなければ false。
    pub(super) fn op_instance(&mut self, f: FnId, v: TyVar, span: Span) -> bool {
        if self.contains_error(v, &mut HashSet::new()) {
            return false;
        }
        let k = self.key_of(v, false, 0);
        if key_has_shared(&k) {
            return false;
        }
        let key: Vec<KeyTy> = self.key_params(f).iter().map(|_| k.clone()).collect();
        for i in 0..self.insts.len() {
            if self.insts[i].kind == InstanceKind::Fn(f) {
                let have = self.insts[i].key.clone();
                if self.key_eq_list(&have, &key) {
                    return false;
                }
            }
        }
        if self
            .insts
            .iter()
            .filter(|i| i.kind == InstanceKind::Fn(f))
            .count()
            >= MAX_INSTANCES
        {
            self.error(
                codes::TOO_MANY_INSTANCES,
                span,
                format!("比較の型ごとの版（単相化）が {MAX_INSTANCES} 個を超えた"),
                "",
            );
            return false;
        }
        self.instance_for(f, None, key, None, false, None);
        true
    }

    /// 関数のインスタンスを作り、本体をたどって制約を作る（7.1）。
    pub(super) fn instance_for(
        &mut self,
        f: FnId,
        parent: Option<InstanceId>,
        key: Vec<KeyTy>,
        creator: Option<InstanceId>,
        provisional: bool,
        spec: Option<u32>,
    ) -> InstanceId {
        let hir = self.hir;
        let func = hir.func(f);
        let id = InstanceId(self.insts.len() as u32);
        self.insts.push(Inst {
            kind: InstanceKind::Fn(f),
            parent,
            creator,
            key: key.clone(),
            provisional,
            params: Vec::new(),
            ret: TyVar(0),
            body_owner: Owner::Fn(f),
            self_ty: None,
        });
        let ctx = self.save_ctx();
        self.cur = id;
        let is_array_memo = matches!(func.memo, Some(HirMemo::Array(_)));
        let mut ki = 0;
        let mut params = Vec::new();
        for p in &func.params {
            let v = if p.is_self && !self.is_key_param(func, p) {
                match func.method {
                    Some((MethodOf::Struct(s), _)) => self.known(Shape::Struct(s, Vec::new())),
                    Some((MethodOf::Enum(e), _)) => self.known(Shape::Enum(e)),
                    None => self.open(),
                }
            } else if is_array_memo {
                if let Some(t) = &p.ty {
                    self.ty_var(t)
                } else {
                    self.known(Shape::Num(NumTy::Int))
                }
            } else if let Some(t) = &p.ty {
                self.ty_var(t)
            } else {
                let k = key[ki].clone();
                ki += 1;
                self.var_from_key(&k, spec)
            };
            if p.is_self {
                self.insts[id.index()].self_ty = Some(v);
            }
            let decl = hir.sym(p.sym).decl;
            self.set_site(v, decl, SITE_DECL);
            self.sym_vars.insert((id, p.sym), v);
            params.push(v);
        }
        let ret = match &func.ret {
            Some(t) => self.ty_var(t),
            None => self.open(),
        };
        {
            let d = self.data(ret);
            d.unit_ok = true;
            d.is_ret = true;
        }
        self.insts[id.index()].params = params;
        self.insts[id.index()].ret = ret;
        self.seal_ret(ret, id);
        self.ret_stack = vec![ret];
        let bv = self.block(&func.body, true);
        let (node, span) = match &func.body.tail {
            Some(t) => (Some((id, t.id)), self.span(t.id)),
            None => (None, self.span(func.body.id)),
        };
        self.flow(bv, ret, node, span);
        self.restore_ctx(ctx);
        id
    }
}

fn key_has_shared(k: &KeyTy) -> bool {
    match k {
        KeyTy::Shared(_) => true,
        KeyTy::Known(_, ch) => ch.iter().any(key_has_shared),
        KeyTy::Lit(_) => false,
    }
}

fn ptree_leaves(t: &PTree, out: &mut Vec<TyVar>) {
    match t {
        PTree::Leaf(v) => out.push(*v),
        PTree::Tuple(ts, _) => {
            for x in ts {
                ptree_leaves(x, out);
            }
        }
    }
}
