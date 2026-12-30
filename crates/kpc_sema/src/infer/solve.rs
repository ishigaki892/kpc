//! 保留の制約を解く（型推論 4.1・5.2・5.5・5.6）。
//!
//! 待っている同値類の形が決まったら、新しい制約に置き換える。誤り型を見張っていたら出力も
//! 誤り型にして消す（4.1）。

use super::store::{Lower, SealVerdict, Shape, State, TyVar};
use super::{ArgV, Deferred, Infer, MAX_TYPE_SIZE, PTree, codes};
use crate::hir::*;
use crate::ty::{CollTy, NumTy, OpaqueTy};
use crate::typed::CallTarget;
use kpc_base::Span;
use std::collections::HashMap;

impl Infer<'_> {
    pub(super) fn solve_deferred(&mut self, id: u32) {
        let e = &self.deferred[id as usize];
        if e.done {
            return;
        }
        let d = e.d.clone();
        let saved = self.cur;
        self.cur = e.inst;
        let done = self.try_deferred(id, d);
        if done {
            self.deferred[id as usize].done = true;
        }
        self.cur = saved;
    }

    fn try_deferred(&mut self, id: u32, d: Deferred) -> bool {
        match d {
            Deferred::Arith {
                op,
                l,
                r,
                out,
                l_node,
                r_node,
                node,
                span,
            } => self.try_arith(op, l, r, out, l_node, r_node, node, span),
            Deferred::Pow { .. } => self.try_pow(id, d),
            Deferred::Cmp {
                op,
                l,
                r,
                l_node,
                r_node,
                node,
                chain,
                span,
            } => self.try_cmp(op, l, r, l_node, r_node, node, chain, span),
            Deferred::In { l, r, l_node, span } => self.try_in(l, r, l_node, span),
            Deferred::CharOrStr { .. }
            | Deferred::NumCheck { .. }
            | Deferred::PowInts { .. }
            | Deferred::ModCtx { .. } => false,
            Deferred::Unary {
                op,
                e,
                out,
                e_node,
                node,
                span,
            } => self.try_unary(op, e, out, e_node, node, span),
            Deferred::IfNoElse { then, out, span } => self.try_if_no_else(then, out, span),
            Deferred::Iter { src, elem, span } => self.try_iter(src, elem, span),
            Deferred::Windows { src, out, span } => {
                if self.shape(src) == Some(Shape::Str) {
                    self.unify(out, src, span);
                    return true;
                }
                let e = self.open();
                if !self.try_iter(src, e, span) {
                    return false;
                }
                if self.is_error(e) {
                    self.set_error(out);
                } else {
                    let v = self.vec_of(e);
                    self.unify(out, v, span);
                }
                true
            }
            Deferred::Grid { src, span } => {
                let row = match self.state(src) {
                    State::Open(Lower::None) => return false,
                    State::Error => return true,
                    State::Known(Shape::Coll(CollTy::Vec, ts)) => Some(ts[0]),
                    _ => None,
                };
                if let Some(r) = row {
                    match self.state(r) {
                        State::Open(Lower::None) => return false,
                        State::Error | State::Known(Shape::Str | Shape::Coll(CollTy::Vec, _)) => {
                            return true;
                        }
                        _ => {}
                    }
                }
                let t = self.describe(src);
                self.error(
                    codes::MISMATCH,
                    span,
                    format!("型が合わない：隣のマスを回せるのは 2 次元の配列か `[str]` で、`{t}` は使えない"),
                    "グリッド `g` のマス (i, j) の隣なら `adj4(g, i, j)` と書く",
                );
                true
            }
            Deferred::Index {
                a,
                i,
                out,
                i_node,
                write,
                from_end,
                span,
                ..
            } => self.try_index(id, a, i, out, i_node, write, from_end, span),
            Deferred::Slice { a, out, span } => self.try_slice(a, out, span),
            Deferred::Field { e, name, out, span } => self.try_field(e, name, out, span),
            Deferred::TupleIndex {
                e,
                index,
                out,
                span,
            } => self.try_tuple_index(e, index, out, span),
            Deferred::Method { .. } => self.try_method(id, d),
            Deferred::CallValue {
                f,
                args,
                out,
                node,
                span,
            } => self.try_call_value(f, &args, out, node, span),
            Deferred::Builtin {
                b,
                args,
                out,
                node,
                span,
                method,
            } => self.try_builtin(id, b, &args, out, node, span, method),
            Deferred::Conv { target, arg, span } => self.try_conv(&target, arg, span),
            Deferred::ClosureArg {
                f,
                params,
                ret,
                span,
            } => self.try_closure_arg(f, &params, ret, span),
            Deferred::Destructure { rhs, lhs, span } => self.try_destructure(rhs, &lhs, span),
            Deferred::Compound {
                op,
                place,
                rhs,
                map_base: _,
                place_node,
                rhs_node,
                node,
                span,
            } => self.try_compound(op, place, rhs, place_node, rhs_node, node, span),
            Deferred::Look { id } => self.try_look(id),
        }
    }

    // ================================================================
    // 演算子（5.2）
    // ================================================================

    /// 演算の被演算子を数値として流す型変数。`char` は `Int` として流す（型変換を記録する）。
    /// 数値でも `char` でもなく、形が決まっているなら None。
    fn operand(&mut self, v: TyVar, node: NodeId) -> Option<TyVar> {
        match self.state(v) {
            State::Known(Shape::Char) => {
                self.char_as_int.push(self.here(node));
                Some(self.int())
            }
            State::Known(Shape::Num(_)) | State::Open(_) | State::Known(Shape::Never) => Some(v),
            _ => None,
        }
    }

    fn bad_operator(&mut self, op: &str, v: TyVar, span: Span) {
        let t = self.describe(v);
        self.error(
            codes::BAD_OPERATOR,
            span,
            format!("演算子 `{op}` は `{t}` に使えない"),
            "",
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn try_arith(
        &mut self,
        op: BinOp,
        l: TyVar,
        r: TyVar,
        out: TyVar,
        l_node: NodeId,
        r_node: NodeId,
        node: NodeId,
        span: Span,
    ) -> bool {
        if self.is_error(l) || self.is_error(r) {
            self.set_error(out);
            return true;
        }
        let shift = matches!(op, BinOp::Shl | BinOp::Shr);
        let lh = self.has_shape(l);
        let rh = self.has_shape(r);
        if !(lh || (rh && !shift)) {
            return false;
        }
        let ls = self.shape(l);
        let rs = self.shape(r);
        if op == BinOp::Add {
            // 右が先に char に決まったら、str + char かもしれないので左を待つ（5.2）。
            if rs == Some(Shape::Char) && !lh {
                return false;
            }
            if ls == Some(Shape::Str) {
                let s = self.known(Shape::Str);
                self.unify(out, s, span);
                self.watch(Deferred::CharOrStr { v: r, span }, &[]);
                return true;
            }
            if rs == Some(Shape::Str) && (!lh || ls == Some(Shape::Str)) {
                let s = self.known(Shape::Str);
                self.unify(l, s, span);
                let s2 = self.known(Shape::Str);
                self.unify(out, s2, span);
                return true;
            }
        }
        // 配列の連結 `a + b`：要素の型が同じ配列どうし。結果は新しい配列
        let vec = |s: &Option<Shape>| matches!(s, Some(Shape::Coll(CollTy::Vec, _)));
        if op == BinOp::Add && (vec(&ls) || vec(&rs) && !lh) {
            self.unify(l, r, span);
            self.flow(l, out, None, span);
            return true;
        }
        if let Some(Shape::Struct(sid, _)) = ls {
            let oop = match op {
                BinOp::Add => Some(OverloadOp::Add),
                BinOp::Sub => Some(OverloadOp::Sub),
                BinOp::Mul => Some(OverloadOp::Mul),
                BinOp::Div => Some(OverloadOp::Div),
                BinOp::Rem => Some(OverloadOp::Rem),
                _ => None,
            };
            let recv = ArgV {
                var: l,
                node: l_node,
                span: self.span(l_node),
                name: None,
            };
            let arg = ArgV {
                var: r,
                node: r_node,
                span: self.span(r_node),
                name: None,
            };
            if let Some(o) = oop
                && self.op_call(
                    MethodOfKey::Struct(sid),
                    o,
                    node,
                    span,
                    recv,
                    vec![arg],
                    out,
                )
            {
                return true;
            }
            self.bad_operator(op.as_str(), l, span);
            self.set_error(out);
            return true;
        }
        if let Some(Shape::Struct(..)) = rs {
            self.bad_operator(op.as_str(), r, span);
            self.set_error(out);
            return true;
        }
        let lo = if lh { self.operand(l, l_node) } else { Some(l) };
        let ro = if rh { self.operand(r, r_node) } else { Some(r) };
        let (Some(lo), Some(ro)) = (lo, ro) else {
            let bad = if lo.is_none() { l } else { r };
            self.bad_operator(op.as_str(), bad, span);
            self.set_error(out);
            return true;
        };
        let ls = self.span(l_node);
        let rsp = self.span(r_node);
        let lnode = (lo == l).then(|| self.here(l_node));
        let rnode = (ro == r).then(|| self.here(r_node));
        self.flow(lo, out, lnode, ls);
        if shift {
            let int = self.int();
            self.flow(ro, int, rnode, rsp);
        } else {
            self.flow(ro, out, rnode, rsp);
        }
        true
    }

    fn try_pow(&mut self, id: u32, d: Deferred) -> bool {
        let Deferred::Pow {
            l,
            r,
            out,
            l_node,
            r_node,
            span,
            l_done,
            r_float,
            ..
        } = d
        else {
            unreachable!()
        };
        if !l_done {
            if self.is_error(l) || self.is_error(r) {
                self.set_error(out);
                return true;
            }
            if !self.has_shape(l) {
                return false;
            }
            match self.operand(l, l_node) {
                Some(lo) if !matches!(self.state(l), State::Known(Shape::Struct(..))) => {
                    let ls = self.span(l_node);
                    let lnode = (lo == l).then(|| self.here(l_node));
                    self.flow(lo, out, lnode, ls);
                }
                _ => {
                    self.bad_operator("**", l, span);
                    self.set_error(out);
                    return true;
                }
            }
            if let Deferred::Pow { l_done, .. } = &mut self.deferred[id as usize].d {
                *l_done = true;
            }
        }
        // 右に浮動小数点の下限が付いたら `r ⊑ out` を足す（5.2）。
        if !r_float && self.num_of(r).is_some_and(|t| t.is_float()) {
            let rs = self.span(r_node);
            self.flow(r, out, Some(self.here(r_node)), rs);
            if let Deferred::Pow { r_float, .. } = &mut self.deferred[id as usize].d {
                *r_float = true;
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn try_cmp(
        &mut self,
        op: BinOp,
        l: TyVar,
        r: TyVar,
        l_node: NodeId,
        r_node: NodeId,
        node: NodeId,
        chain: bool,
        span: Span,
    ) -> bool {
        if self.is_error(l) || self.is_error(r) {
            return true;
        }
        let lh = self.has_shape(l);
        let rh = self.has_shape(r);
        if !(lh || rh) {
            return false;
        }
        let ls = self.shape(l);
        let rs = self.shape(r);
        // char が先に決まったら、もう片方の形も待つ（5.2）。
        if (ls == Some(Shape::Char) && !rh) || (rs == Some(Shape::Char) && !lh) {
            return false;
        }
        let sid = match (&ls, &rs) {
            (Some(Shape::Struct(s, _)), _) | (_, Some(Shape::Struct(s, _))) => Some(*s),
            _ => None,
        };
        if let Some(sid) = sid {
            self.lookup(l, r, None, span, true);
            let oop = if matches!(op, BinOp::Eq | BinOp::Ne) {
                OverloadOp::Eq
            } else {
                OverloadOp::Lt
            };
            if self.find_op(MethodOfKey::Struct(sid), oop).is_some() {
                let recv = ArgV {
                    var: l,
                    node: l_node,
                    span: self.span(l_node),
                    name: None,
                };
                let arg = ArgV {
                    var: r,
                    node: r_node,
                    span: self.span(r_node),
                    name: None,
                };
                let out = self.result_var();
                self.op_call(
                    MethodOfKey::Struct(sid),
                    oop,
                    node,
                    span,
                    recv,
                    vec![arg],
                    out,
                );
            }
            return true;
        }
        let both_char = ls == Some(Shape::Char) && rs == Some(Shape::Char);
        let numish = |s: &Option<Shape>, has: bool| match s {
            Some(Shape::Num(_)) | Some(Shape::Char) | Some(Shape::Never) => true,
            Some(_) => false,
            None => has,
        };
        let ln = numish(&ls, lh);
        let rn = numish(&rs, rh);
        if !both_char && ((ln && (rn || !rh)) || (rn && !lh)) {
            let c = self.open();
            for (v, n, has) in [(l, l_node, lh), (r, r_node, rh)] {
                let o = if has { self.operand(v, n) } else { Some(v) };
                let o = o.unwrap_or(v);
                let sp = self.span(n);
                let node = (!chain && o == v).then(|| self.here(n));
                self.flow(o, c, node, sp);
            }
            return true;
        }
        // 数値以外は同型の照会（4.4）。
        self.lookup(l, r, None, span, true);
        true
    }

    fn try_in(&mut self, l: TyVar, r: TyVar, l_node: Option<NodeId>, span: Span) -> bool {
        if self.is_error(r) || self.is_error(l) {
            return true;
        }
        let Some(s) = self.shape(r) else {
            return false;
        };
        let node = l_node.map(|n| self.here(n));
        match s {
            Shape::Range | Shape::Opaque(OpaqueTy::IntervalSet) => {
                let int = self.int();
                self.lookup(l, int, node, span, false);
            }
            Shape::Coll(CollTy::MinHeap | CollTy::MaxHeap | CollTy::Option, _) => {
                self.bad_operator("in", r, span);
            }
            Shape::Coll(_, ts) => {
                self.lookup(l, ts[0], node, span, false);
            }
            Shape::Str => {
                self.watch(Deferred::CharOrStr { v: l, span }, &[]);
            }
            _ => self.bad_operator("in", r, span),
        }
        true
    }

    fn try_unary(
        &mut self,
        op: UnOp,
        e: TyVar,
        out: TyVar,
        e_node: NodeId,
        node: NodeId,
        span: Span,
    ) -> bool {
        if self.is_error(e) {
            self.set_error(out);
            return true;
        }
        if !self.has_shape(e) {
            return false;
        }
        let sym = if op == UnOp::Neg { "-" } else { "~" };
        if let Some(Shape::Struct(sid, _)) = self.shape(e) {
            let recv = ArgV {
                var: e,
                node: e_node,
                span: self.span(e_node),
                name: None,
            };
            if op == UnOp::Neg
                && self.op_call(
                    MethodOfKey::Struct(sid),
                    OverloadOp::Neg,
                    node,
                    span,
                    recv,
                    vec![],
                    out,
                )
            {
                return true;
            }
            self.bad_operator(sym, e, span);
            self.set_error(out);
            return true;
        }
        match self.operand(e, e_node) {
            Some(o) => {
                let sp = self.span(e_node);
                let n = (o == e).then(|| self.here(e_node));
                self.flow(o, out, n, sp);
            }
            None => {
                self.bad_operator(sym, e, span);
                self.set_error(out);
            }
        }
        true
    }

    fn try_if_no_else(&mut self, then: TyVar, out: TyVar, span: Span) -> bool {
        let s = self.state(then);
        let only_never = self.data(then).got_never && s == State::Open(Lower::None);
        match s {
            State::Open(Lower::None) if !only_never => false,
            State::Error => {
                self.set_error(out);
                true
            }
            State::Known(Shape::Unit) | State::Known(Shape::Never) | State::Open(_)
                if only_never || matches!(s, State::Known(_)) =>
            {
                let u = self.known(Shape::Unit);
                self.unify(out, u, span);
                true
            }
            _ => {
                self.error(
                    codes::IF_WITHOUT_ELSE,
                    span,
                    "値として使う `if` には `else` が要る".into(),
                    "`else` を書くか、値を捨てるなら末尾に `;` を付ける",
                );
                self.set_error(out);
                true
            }
        }
    }

    fn try_iter(&mut self, src: TyVar, elem: TyVar, span: Span) -> bool {
        match self.state(src) {
            State::Open(Lower::None) => false,
            State::Error => {
                self.set_error(elem);
                true
            }
            State::Known(Shape::Range) => {
                let int = self.int();
                self.unify(elem, int, span);
                true
            }
            State::Known(Shape::Coll(
                CollTy::Vec
                | CollTy::Deque
                | CollTy::Set
                | CollTy::MultiSet
                | CollTy::OrdSet
                | CollTy::OrdMultiSet
                | CollTy::HashSet,
                ts,
            )) => {
                self.unify(elem, ts[0], span);
                true
            }
            State::Known(Shape::Coll(CollTy::Map | CollTy::HashMap, ts)) => {
                let t = self.known(Shape::Tuple(ts.clone()));
                self.unify(elem, t, span);
                true
            }
            State::Known(Shape::Opaque(OpaqueTy::IntervalSet)) => {
                let (a, b) = (self.int(), self.int());
                let t = self.known(Shape::Tuple(vec![a, b]));
                self.unify(elem, t, span);
                true
            }
            State::Known(Shape::Str) => {
                let c = self.known(Shape::Char);
                self.unify(elem, c, span);
                true
            }
            _ => {
                let t = self.describe(src);
                self.error(
                    codes::NOT_ITERABLE,
                    span,
                    format!("`{t}` は `for` で回せない"),
                    "",
                );
                self.set_error(elem);
                true
            }
        }
    }

    // ================================================================
    // 添字・フィールド（5.5）
    // ================================================================

    fn bad_index(&mut self, msg: String, span: Span, out: TyVar) -> bool {
        self.error(codes::BAD_INDEX, span, msg, "");
        self.set_error(out);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn try_index(
        &mut self,
        id: u32,
        a: TyVar,
        i: TyVar,
        out: TyVar,
        i_node: NodeId,
        write: bool,
        from_end: bool,
        span: Span,
    ) -> bool {
        if self.is_error(a) {
            self.set_error(out);
            return true;
        }
        let Some(s) = self.shape(a) else {
            if self.has_shape(a) {
                let t = self.describe(a);
                return self.bad_index(format!("`{t}` は添字にできない"), span, out);
            }
            return false;
        };
        let isp = self.span(i_node);
        match s {
            Shape::Coll(CollTy::Vec | CollTy::Deque, _) | Shape::Str => {
                if self.is_error(i) {
                    self.set_error(out);
                    return true;
                }
                if !self.has_shape(i) {
                    return false;
                }
                let is_vec = matches!(s, Shape::Coll(CollTy::Vec, _));
                let elem = s.children().first().copied();
                match self.shape(i) {
                    Some(Shape::Range) => {
                        if matches!(s, Shape::Coll(CollTy::Deque, _)) {
                            return self.bad_index("deque は範囲で切り出せない".into(), isp, out);
                        }
                        let t = if is_vec {
                            self.known(Shape::Coll(CollTy::Vec, vec![elem.unwrap()]))
                        } else {
                            self.known(Shape::Str)
                        };
                        self.unify(out, t, span);
                    }
                    Some(Shape::Num(_)) | None => {
                        let int = self.int();
                        let n = (!from_end).then(|| self.here(i_node));
                        self.flow(i, int, n, isp);
                        match elem {
                            Some(t) => self.unify(out, t, span),
                            None => {
                                let c = self.known(Shape::Char);
                                self.unify(out, c, span);
                            }
                        }
                    }
                    Some(_) => {
                        let t = self.describe(i);
                        return self.bad_index(format!("添字が `int` でない（`{t}`）"), isp, out);
                    }
                }
                true
            }
            Shape::Coll(CollTy::Map | CollTy::HashMap, ts) => {
                if from_end {
                    return self.bad_index("map の添字に `^` は使えない".into(), isp, out);
                }
                if write {
                    self.flow(i, ts[0], Some(self.here(i_node)), isp);
                } else {
                    let lid = self.lookup(i, ts[0], Some(self.here(i_node)), isp, false);
                    self.index_lookup.insert(id, lid);
                }
                self.unify(out, ts[1], span);
                true
            }
            _ => {
                let t = self.describe(a);
                self.bad_index(format!("`{t}` は添字にできない"), span, out)
            }
        }
    }

    /// 受け手の中の `[]` を書き込みの文脈にする（5.5）。
    pub(super) fn mark_write(&mut self, chain: &[u32]) {
        for &did in chain {
            if let Some(&lid) = self.index_lookup.get(&did) {
                self.lookup_to_flow(lid);
            } else if let Deferred::Index { write, .. } = &mut self.deferred[did as usize].d {
                *write = true;
            }
        }
    }

    fn try_slice(&mut self, a: TyVar, out: TyVar, span: Span) -> bool {
        if self.is_error(a) {
            self.set_error(out);
            return true;
        }
        match self.state(a) {
            State::Open(Lower::None) => false,
            State::Known(Shape::Coll(CollTy::Vec, ts)) => {
                let t = self.known(Shape::Coll(CollTy::Vec, ts));
                self.unify(out, t, span);
                true
            }
            State::Known(Shape::Str) => {
                let t = self.known(Shape::Str);
                self.unify(out, t, span);
                true
            }
            _ => {
                let t = self.describe(a);
                self.bad_index(format!("`{t}` は切り出せない"), span, out)
            }
        }
    }

    fn try_field(&mut self, e: TyVar, name: kpc_base::Sym, out: TyVar, span: Span) -> bool {
        if self.is_error(e) {
            self.set_error(out);
            return true;
        }
        if !self.has_shape(e) {
            return false;
        }
        let n = self.interner.resolve(name).to_string();
        let shape = self.shape(e);
        let typo = |me: &Self| match &shape {
            Some(s) => me.typo_member(s, &n, false),
            None => String::new(),
        };
        if let Some(Shape::Struct(sid, targs)) = shape.clone() {
            let st = &self.hir.structs[sid.index()];
            if let Some(i) = st.fields.iter().position(|f| f.name == name) {
                let fv = self.field_vars(sid, &targs)[i];
                self.unify(out, fv, span);
                return true;
            }
            let sn = self.interner.resolve(st.name).to_string();
            let names: Vec<&str> = st
                .fields
                .iter()
                .map(|f| self.interner.resolve(f.name))
                .collect();
            self.error(
                codes::NO_FIELD,
                span,
                format!("構造体 `{sn}` にフィールド `{n}` は無い"),
                &match typo(self) {
                    t if t.is_empty() => format!("フィールドは {}", names.join("・")),
                    t => t,
                },
            );
        } else {
            let t = self.describe(e);
            let help = typo(self);
            self.error(
                codes::NO_FIELD,
                span,
                format!("`{t}` にフィールド `{n}` は無い"),
                &help,
            );
        }
        self.set_error(out);
        true
    }

    fn try_tuple_index(&mut self, e: TyVar, index: u32, out: TyVar, span: Span) -> bool {
        if self.is_error(e) {
            self.set_error(out);
            return true;
        }
        if !self.has_shape(e) {
            return false;
        }
        match self.shape(e) {
            Some(Shape::Tuple(ts)) if (index as usize) < ts.len() => {
                self.unify(out, ts[index as usize], span);
            }
            Some(Shape::Tuple(ts)) => {
                self.error(
                    codes::TUPLE_INDEX,
                    span,
                    format!("タプルの添字 {index} が範囲外（要素は {} 個）", ts.len()),
                    "",
                );
                self.set_error(out);
            }
            _ => {
                let t = self.describe(e);
                self.error(
                    codes::TUPLE_INDEX,
                    span,
                    format!("`{t}` はタプルでないので `.{index}` は使えない"),
                    "",
                );
                self.set_error(out);
            }
        }
        true
    }

    // ================================================================
    // 値の呼び出し・クロージャ（5.7）
    // ================================================================

    fn try_call_value(
        &mut self,
        f: TyVar,
        args: &[ArgV],
        out: TyVar,
        node: NodeId,
        span: Span,
    ) -> bool {
        if self.is_error(f) {
            self.set_error(out);
            return true;
        }
        if !self.has_shape(f) {
            return false;
        }
        let Some(Shape::Closure(c)) = self.shape(f) else {
            let t = self.describe(f);
            self.error(
                codes::NOT_CALLABLE,
                span,
                format!("`{t}` は関数でもクロージャでもないので呼び出せない"),
                "",
            );
            self.set_error(out);
            return true;
        };
        let (params, ret, cid) = {
            let cl = &self.closures[c as usize];
            (cl.params.clone(), cl.ret, cl.closure)
        };
        if params.len() != args.len() {
            self.error(
                codes::ARITY,
                span,
                format!(
                    "クロージャの引数は {} 個なのに {} 個渡している",
                    params.len(),
                    args.len()
                ),
                "",
            );
            self.set_error(out);
            return true;
        }
        let modes: Vec<PassMode> = self
            .hir
            .closure(cid)
            .params
            .iter()
            .map(|p| p.mode)
            .collect();
        for ((a, p), m) in args.iter().zip(params).zip(modes) {
            if let Some((_, ns)) = a.name {
                self.error(
                    codes::NAMED_ARG,
                    ns,
                    "クロージャの呼び出しに名前付き引数は書けない".into(),
                    "",
                );
            }
            if m == PassMode::Ref {
                self.unify(a.var, p, a.span);
            } else {
                self.flow(a.var, p, Some(self.here(a.node)), a.span);
            }
        }
        self.flow(ret, out, None, span);
        self.callees.insert(self.here(node), CallTarget::Closure(c));
        true
    }

    fn try_closure_arg(
        &mut self,
        f: TyVar,
        params: &[TyVar],
        ret: Option<(TyVar, bool)>,
        span: Span,
    ) -> bool {
        if self.is_error(f) {
            for &p in params {
                self.set_error(p);
            }
            return true;
        }
        if !self.has_shape(f) {
            return false;
        }
        let Some(Shape::Closure(c)) = self.shape(f) else {
            let t = self.describe(f);
            self.error(
                codes::MISMATCH,
                span,
                format!("クロージャを渡すところに `{t}` を渡している"),
                "`|x| ...` の形のクロージャを書く",
            );
            return true;
        };
        let (cps, cret) = {
            let cl = &self.closures[c as usize];
            (cl.params.clone(), cl.ret)
        };
        if cps.len() != params.len() {
            self.error(
                codes::ARITY,
                span,
                format!(
                    "このクロージャの引数は {} 個にする（{} 個書いている）",
                    params.len(),
                    cps.len()
                ),
                "",
            );
            return true;
        }
        for (cp, p) in cps.into_iter().zip(params) {
            self.unify(cp, *p, span);
        }
        match ret {
            Some((r, true)) => self.unify(cret, r, span),
            Some((r, false)) => self.flow(cret, r, None, span),
            None => {}
        }
        true
    }

    // ================================================================
    // 代入（5.4）
    // ================================================================

    fn try_destructure(&mut self, rhs: TyVar, lhs: &PTree, span: Span) -> bool {
        let PTree::Tuple(trees, _) = lhs else {
            unreachable!("分割の左辺は組");
        };
        if self.is_error(rhs) {
            self.ptree_error(lhs);
            return true;
        }
        if !self.has_shape(rhs) {
            return false;
        }
        match self.shape(rhs) {
            Some(Shape::Tuple(ts)) if ts.len() == trees.len() => {
                for (t, sub) in ts.into_iter().zip(trees) {
                    match sub {
                        PTree::Leaf(v) => self.flow(t, *v, None, span),
                        PTree::Tuple(..) => {
                            self.watch(
                                Deferred::Destructure {
                                    rhs: t,
                                    lhs: sub.clone(),
                                    span,
                                },
                                &[t],
                            );
                        }
                    }
                }
            }
            Some(Shape::Tuple(ts)) => {
                self.error(
                    codes::DESTRUCTURE,
                    span,
                    format!(
                        "分割の要素数が合わない（左辺は {} 個、右辺は {} 個）",
                        trees.len(),
                        ts.len()
                    ),
                    "",
                );
                self.ptree_error(lhs);
            }
            _ => {
                let t = self.describe(rhs);
                self.error(
                    codes::DESTRUCTURE,
                    span,
                    format!("`{t}` はタプルでないので分割できない"),
                    "",
                );
                self.ptree_error(lhs);
            }
        }
        true
    }

    /// 分割の左辺の変数は、誤りの後で決まらなくても報告しない（8.1）。
    fn ptree_error(&mut self, t: &PTree) {
        match t {
            PTree::Leaf(v) => {
                self.data(*v).got_error = true;
                self.notify(*v);
            }
            PTree::Tuple(ts, _) => {
                for x in ts {
                    self.ptree_error(x);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn try_compound(
        &mut self,
        op: BinOp,
        place: TyVar,
        rhs: TyVar,
        place_node: NodeId,
        rhs_node: NodeId,
        node: NodeId,
        span: Span,
    ) -> bool {
        if self.is_error(place) {
            self.record(node, place);
            return true;
        }
        if !self.has_shape(place) {
            return false;
        }
        let rs = self.span(rhs_node);
        match self.shape(place) {
            Some(Shape::Char) if matches!(op, BinOp::Add | BinOp::Sub) => {
                // `c += k`：`k ⊑ Int`（5.4）。
                let int = self.int();
                self.flow(rhs, int, Some(self.here(rhs_node)), rs);
                self.record(node, place);
            }
            Some(Shape::Str) if op == BinOp::Add => {
                self.watch(Deferred::CharOrStr { v: rhs, span: rs }, &[]);
                self.record(node, place);
            }
            Some(Shape::Coll(CollTy::Vec, _)) if op == BinOp::Add => {
                // `a += b` は `a.extend(b)` と同じ
                self.flow(rhs, place, Some(self.here(rhs_node)), rs);
                self.record(node, place);
            }
            Some(Shape::Struct(sid, _)) => {
                let oop = match op {
                    BinOp::Add => Some(OverloadOp::Add),
                    BinOp::Sub => Some(OverloadOp::Sub),
                    BinOp::Mul => Some(OverloadOp::Mul),
                    BinOp::Div => Some(OverloadOp::Div),
                    BinOp::Rem => Some(OverloadOp::Rem),
                    _ => None,
                };
                let out = self.result_var();
                let recv = ArgV {
                    var: place,
                    node: place_node,
                    span: self.span(place_node),
                    name: None,
                };
                let arg = ArgV {
                    var: rhs,
                    node: rhs_node,
                    span: rs,
                    name: None,
                };
                if let Some(o) = oop
                    && self.op_call(
                        MethodOfKey::Struct(sid),
                        o,
                        node,
                        span,
                        recv,
                        vec![arg],
                        out,
                    )
                {
                    self.flow(out, place, Some(self.here(node)), span);
                    self.record(node, out);
                } else {
                    self.bad_operator(op.as_str(), place, span);
                    self.record(node, place);
                }
            }
            Some(Shape::Num(_)) | None => {
                // `x op= e` は `x = x op e` と同じ制約（5.4）。結果は文の NodeId に記録する。
                let out = self.open();
                self.record(node, out);
                let d = if op == BinOp::Pow {
                    Deferred::Pow {
                        l: place,
                        r: rhs,
                        out,
                        l_node: place_node,
                        r_node: rhs_node,
                        node,
                        span,
                        l_done: false,
                        r_float: false,
                    }
                } else {
                    Deferred::Arith {
                        op,
                        l: place,
                        r: rhs,
                        out,
                        l_node: place_node,
                        r_node: rhs_node,
                        node,
                        span,
                    }
                };
                self.watch(d, &[place, rhs]);
                self.flow(out, place, Some(self.here(node)), span);
            }
            Some(_) => {
                self.bad_operator(op.as_str(), place, span);
                self.record(node, place);
            }
        }
        true
    }

    // ================================================================
    // 照会（4.4）
    // ================================================================

    fn try_look(&mut self, id: u32) -> bool {
        let (a, b, span, same, active) = {
            let l = &self.lookups[id as usize];
            (l.a, l.b, l.span, l.same, l.active)
        };
        if !active {
            return true;
        }
        if self.is_error(a) || self.is_error(b) {
            self.lookups[id as usize].active = false;
            return true;
        }
        let sa = self.shape(a).filter(|s| !matches!(s, Shape::Num(_)));
        let sb = self.shape(b).filter(|s| !matches!(s, Shape::Num(_)));
        let an = self.num_of(a).is_some();
        let bn = self.num_of(b).is_some();
        match (sa, sb) {
            (Some(x), Some(y)) => {
                self.lookups[id as usize].active = false;
                if !x.same_ctor(&y) {
                    if matches!((&x, &y), (Shape::Never, _) | (_, Shape::Never)) {
                        return true;
                    }
                    let tx = self.describe(a);
                    let ty = self.describe(b);
                    self.error(
                        codes::MISMATCH,
                        span,
                        format!("型が合わない：`{tx}` と `{ty}` は比べられない"),
                        "同じ型どうしで比べる",
                    );
                    return true;
                }
                let (xc, yc) = (x.children().to_vec(), y.children().to_vec());
                // 大きすぎる型は中を比べない（確定のときに T0027 になる）
                if !xc.is_empty() && self.type_size(a, &mut HashMap::new()) > MAX_TYPE_SIZE {
                    return true;
                }
                for (p, q) in xc.into_iter().zip(yc) {
                    self.lookup(p, q, None, span, same);
                }
                true
            }
            (Some(_), None) if bn => self.look_mismatch(id, a, b, span),
            (None, Some(_)) if an => self.look_mismatch(id, a, b, span),
            // 封印された側の形は外から決めない（4.2・4.3）。中で決まるまで待つ。
            (Some(_), None) if same && self.seal_verdict(b) != SealVerdict::Ok => false,
            (None, Some(_)) if same && self.seal_verdict(a) != SealVerdict::Ok => false,
            (Some(x), None) if same => {
                let ad = self.data(b).adoptable;
                let f = self.fresh_like(&x, ad);
                self.unify(b, f, span);
                false
            }
            (None, Some(y)) if same => {
                let ad = self.data(a).adoptable;
                let f = self.fresh_like(&y, ad);
                self.unify(a, f, span);
                false
            }
            _ => false,
        }
    }

    fn look_mismatch(&mut self, id: u32, a: TyVar, b: TyVar, span: Span) -> bool {
        self.lookups[id as usize].active = false;
        let tx = self.describe(a);
        let ty = self.describe(b);
        self.error(
            codes::MISMATCH,
            span,
            format!("型が合わない：`{tx}` と `{ty}`"),
            "",
        );
        true
    }

    /// 情報の無い相手への照会を流入（同型の照会なら同一化）に置き換える（7.2 の 1）。
    /// 順番が最も早いもの 1 つだけ。
    pub(super) fn replace_lookup(&mut self) -> bool {
        let mut best: Option<((u32, u32), u32)> = None;
        for i in 0..self.lookups.len() {
            let l = &self.lookups[i];
            if !l.active || l.sealed {
                continue;
            }
            let (a, b, same, order) = (l.a, l.b, l.same, l.order);
            let target_empty = matches!(self.state(b), State::Open(Lower::None));
            let a_empty = matches!(self.state(a), State::Open(Lower::None));
            let ok = if same {
                (target_empty || a_empty) && !(target_empty && a_empty)
            } else {
                target_empty && !a_empty
            };
            if ok && best.is_none_or(|(o, _)| order < o) {
                best = Some((order, i as u32));
            }
        }
        let Some((_, i)) = best else {
            return false;
        };
        let (a, b, node, span, same, from) = {
            let l = &mut self.lookups[i as usize];
            l.active = false;
            (l.a, l.b, l.node, l.span, l.same, l.from)
        };
        let saved = self.cur;
        self.cur = from;
        if same {
            self.unify(a, b, span);
        } else {
            self.flow(a, b, node, span);
        }
        self.cur = saved;
        true
    }
}

impl Infer<'_> {
    /// `comb`・`perm` の値の法を決める（9.2。ソースで最も早いもの 1 つだけ）。同じインスタンスの
    /// 中で値の行き先と一緒に計算する相手をたどり、最初に見つかった modint にする。
    pub(super) fn default_modint(&mut self) -> bool {
        let best = (0..self.deferred.len())
            .filter(|&i| !self.deferred[i].done)
            .filter_map(|i| match &self.deferred[i].d {
                Deferred::ModCtx { span, .. } => Some((span.lo, i)),
                _ => None,
            })
            .min();
        let Some((_, i)) = best else {
            return false;
        };
        self.deferred[i].done = true;
        let saved = self.cur;
        self.cur = self.deferred[i].inst;
        let Deferred::ModCtx { v, b, span } = self.deferred[i].d.clone() else {
            unreachable!()
        };
        let found = self.nearby_modint(v);
        let t = found.or_else(|| self.modulus.map(NumTy::Mint));
        match t {
            Some(t) => {
                let k = self.known(Shape::Num(t));
                self.unify(v, k, span);
            }
            None => {
                self.error(
                    codes::NO_MOD,
                    span,
                    format!("`{}` の値をどの法で求めるかが決まらない", b.name()),
                    "ファイルの先頭に `mod 998244353` のように法を書くか、`c: dmint = ...` のように型注釈を付ける",
                );
                self.set_error(v);
            }
        }
        self.cur = saved;
        true
    }

    fn nearby_modint(&mut self, v: TyVar) -> Option<NumTy> {
        let inst = self.cur;
        // 演算の両辺と結果のつながり（まだ解けていないものも、解けたものも見る）
        let ops: Vec<[TyVar; 3]> = self
            .deferred
            .iter()
            .filter(|e| e.inst == inst)
            .filter_map(|e| match e.d {
                Deferred::Arith { op, l, r, out, .. } if !matches!(op, BinOp::Shl | BinOp::Shr) => {
                    Some([l, r, out])
                }
                Deferred::Compound { place, rhs, .. } => Some([place, rhs, place]),
                Deferred::Cmp { l, r, .. } => Some([l, r, l]),
                _ => None,
            })
            .collect();
        let mut seen = vec![self.find(v)];
        let mut i = 0;
        while i < seen.len() {
            let x = seen[i];
            i += 1;
            if let Some(t) = self.num_of(x)
                && t.is_modint()
            {
                return Some(t);
            }
            let mut next: Vec<TyVar> = Vec::new();
            for f in self.data(x).out_flows.clone() {
                let fl = &self.flows[f as usize];
                if fl.from == inst {
                    next.push(fl.dst);
                }
            }
            for o in &ops {
                if self.find(o[0]) == x || self.find(o[1]) == x {
                    next.extend(o);
                }
            }
            for n in next {
                let n = self.find(n);
                if !seen.contains(&n) {
                    seen.push(n);
                }
            }
        }
        None
    }

    /// 解けずに残った保留に既定の扱いを当てる（7.2 の 1 の後。ソースで最も早いもの 1 つだけ）。
    /// - 空の map の値 `m[k] op= v`：値の型に情報が無ければ `v` の型から決める
    ///   （数値なら下限として `v ⊑ m[k]`、`char` なら `str`（`s += 'c'`）、ほかは同じ型）
    /// - `x.push(v)`：受け手の形が最後まで決まらなければ配列 `[T]` とみなす
    pub(super) fn default_stuck(&mut self) -> bool {
        let push = self.interner.get("push");
        let mut best: Option<(u32, usize)> = None;
        for i in 0..self.deferred.len() {
            if self.deferred[i].done {
                continue;
            }
            let lo = match self.deferred[i].d.clone() {
                Deferred::Compound {
                    place,
                    rhs,
                    map_base: Some(b),
                    span,
                    ..
                } if matches!(
                    self.state(b),
                    State::Known(Shape::Coll(CollTy::Map | CollTy::HashMap, _))
                ) && !self.has_shape(place)
                    && self.has_shape(rhs) =>
                {
                    span.lo
                }
                Deferred::Method {
                    recv, name, span, ..
                } if Some(name) == push && !self.has_shape(recv) => span.lo,
                _ => continue,
            };
            if best.is_none_or(|(o, _)| lo < o) {
                best = Some((lo, i));
            }
        }
        let Some((_, i)) = best else {
            return false;
        };
        let saved = self.cur;
        self.cur = self.deferred[i].inst;
        match self.deferred[i].d.clone() {
            Deferred::Compound {
                place, rhs, span, ..
            } => {
                if self.num_of(rhs).is_some() {
                    self.flow(rhs, place, None, span);
                } else if self.shape(rhs) == Some(Shape::Char) {
                    let s = self.known(Shape::Str);
                    self.unify(place, s, span);
                } else {
                    self.unify(place, rhs, span);
                }
            }
            Deferred::Method { recv, span, .. } => {
                let e = self.open();
                let v = self.known(Shape::Coll(CollTy::Vec, vec![e]));
                self.unify(recv, v, span);
            }
            _ => unreachable!(),
        }
        self.cur = saved;
        true
    }
}

/// 演算子・メソッドを探す型。
#[derive(Clone, Copy, Debug)]
pub(super) enum MethodOfKey {
    Struct(StructId),
    Enum(EnumId),
}
