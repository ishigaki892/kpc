//! 式と文ごとの制約を作る（型推論 5 章）。インスタンスを作るときに本体を 1 回たどる（4.5）。

use super::store::{Lower, SITE_DECL, SITE_EMPTY, SITE_EXPR, Shape, State, TyVar};
use super::{Deferred, Infer, Inst, LoopInfo, PTree, codes};
use crate::hir::*;
use crate::ty::{CollTy, NumTy};
use crate::typed::{InstanceId, InstanceKind};
use kpc_base::Span;

/// 制約を作る位置の文脈（インスタンスを作るときに退避する）。
pub(super) struct GenCtx {
    cur: InstanceId,
    ret_stack: Vec<TyVar>,
    write_ctx: bool,
}

impl Infer<'_> {
    pub(super) fn save_ctx(&mut self) -> GenCtx {
        GenCtx {
            cur: self.cur,
            ret_stack: std::mem::take(&mut self.ret_stack),
            write_ctx: std::mem::replace(&mut self.write_ctx, false),
        }
    }

    pub(super) fn restore_ctx(&mut self, c: GenCtx) {
        self.cur = c.cur;
        self.ret_stack = c.ret_stack;
        self.write_ctx = c.write_ctx;
    }

    // ================================================================
    // シンボル
    // ================================================================

    /// クロージャの中のシンボルは、クロージャを書いた本体のもの（5.7）。
    pub(super) fn normalize_owner(&self, mut o: Owner) -> Owner {
        while let Owner::Closure(c) = o {
            o = self.hir.closure(c).parent;
        }
        o
    }

    /// 今のインスタンスから親をたどって、本体が `o` のインスタンスを探す。
    pub(super) fn owner_inst(&self, o: Owner) -> Option<InstanceId> {
        let o = self.normalize_owner(o);
        let mut x = Some(self.cur);
        while let Some(i) = x {
            let inst: &Inst = &self.insts[i.index()];
            if inst.body_owner == o {
                return Some(i);
            }
            x = inst.parent;
        }
        None
    }

    pub(super) fn global_var(&mut self, sym: SymbolId) -> TyVar {
        if let Some(&v) = self.global_vars.get(&sym) {
            return v;
        }
        let saved = std::mem::replace(&mut self.global_ctx, true);
        let v = self.open();
        self.global_ctx = saved;
        let decl = self.hir.sym(sym).decl;
        self.set_site(v, decl, SITE_DECL);
        self.global_vars.insert(sym, v);
        v
    }

    pub(super) fn sym_var(&mut self, sym: SymbolId) -> TyVar {
        let s = self.hir.sym(sym);
        if matches!(s.kind, SymbolKind::TopVar { .. } | SymbolKind::Const(_)) {
            return self.global_var(sym);
        }
        let inst = self.owner_inst(s.owner).unwrap_or(self.cur);
        if let Some(&v) = self.sym_vars.get(&(inst, sym)) {
            return v;
        }
        let saved = self.cur;
        self.cur = inst;
        let v = self.open();
        self.cur = saved;
        let decl = s.decl;
        self.set_site(v, decl, SITE_DECL);
        self.sym_vars.insert((inst, sym), v);
        v
    }

    // ================================================================
    // 定数（5.4）
    // ================================================================

    pub(super) fn gen_consts(&mut self) {
        let hir = self.hir;
        for c in &hir.consts {
            let cv = self.global_var(c.sym);
            let span = self.span(c.id);
            let int_ann = match &c.ty {
                None => Some(None),
                Some(t) => match t.kind {
                    HirTypeKind::Int => Some(Some(NumTy::Int)),
                    HirTypeKind::I128 => Some(Some(NumTy::I128)),
                    _ => None,
                },
            };
            match (c.int_value, int_ann) {
                (Some(v), Some(ann)) => {
                    let fits_int = i64::try_from(v).is_ok();
                    let t = match ann {
                        Some(t) => t,
                        None if fits_int => NumTy::Int,
                        None => NumTy::I128,
                    };
                    if t == NumTy::Int && !fits_int {
                        let vs = self.span(c.value.id);
                        self.error(
                            codes::MISMATCH,
                            vs,
                            format!("定数の値 {v} が `int` に収まらない"),
                            "型注釈を `i128` にする",
                        );
                        self.set_error(cv);
                        continue;
                    }
                    let k = self.known(Shape::Num(t));
                    self.unify(cv, k, span);
                }
                _ => {
                    if let Some(t) = &c.ty {
                        let tv = self.ty_var(t);
                        let ts = self.span(t.id);
                        self.unify(cv, tv, ts);
                    }
                    let ev = self.expr(&c.value);
                    let es = self.span(c.value.id);
                    self.flow(ev, cv, Some(self.here(c.value.id)), es);
                }
            }
        }
    }

    // ================================================================
    // ブロックと文（5.3・5.4）
    // ================================================================

    pub(super) fn block(&mut self, b: &HirBlock, value: bool) -> TyVar {
        let mut last_never = false;
        for s in &b.stmts {
            last_never = self.stmt(s);
        }
        let v = match &b.tail {
            Some(t) => {
                let tv = self.expr(t);
                if value {
                    let j = self.join_var();
                    let sp = self.span(t.id);
                    self.flow(tv, j, Some(self.here(t.id)), sp);
                    j
                } else if matches!(self.state(tv), State::Known(Shape::Never)) {
                    self.known(Shape::Never)
                } else {
                    self.known(Shape::Unit)
                }
            }
            None if last_never => self.known(Shape::Never),
            None => self.known(Shape::Unit),
        };
        self.record(b.id, v);
        v
    }

    /// 文の制約を作る。戻り値は文が `Never` の式文か（ブロックの型に使う）。
    pub(super) fn stmt(&mut self, s: &HirStmt) -> bool {
        match &s.kind {
            HirStmtKind::Assign { lhs, ty, rhs } => {
                if ty.is_none() {
                    self.note_reassigns(lhs, rhs);
                }
                // 型注釈（左辺全体の型）。`(型変数, 位置)`
                let ann = ty.as_ref().map(|t| (self.ty_var(t), self.span(t.id)));
                // 右辺が `Never` の式なら、文も到達しない（`x = return 1`。ブロックの型に使う）。
                let mut never = false;
                if lhs.len() == rhs.len() {
                    let rvs: Vec<TyVar> = rhs.iter().map(|e| self.expr(e)).collect();
                    for &rv in &rvs {
                        never |= matches!(self.state(rv), State::Known(Shape::Never));
                    }
                    // 左辺ごとの注釈の型
                    let anns: Vec<Option<TyVar>> = match ann {
                        Some((tv, _)) if lhs.len() == 1 => vec![Some(tv)],
                        Some((tv, ts)) => {
                            let vs: Vec<TyVar> = lhs.iter().map(|_| self.open()).collect();
                            let t = self.known(Shape::Tuple(vs.clone()));
                            self.unify(t, tv, ts);
                            vs.into_iter().map(Some).collect()
                        }
                        None => vec![None; lhs.len()],
                    };
                    for (i, (p, rv)) in lhs.iter().zip(rvs).enumerate() {
                        let e = &rhs[i];
                        let sp = self.span(e.id);
                        if let HirPlaceKind::Tuple(_) = p.kind {
                            // 注釈があれば、その型の変数に入れてから分けるのと同じ
                            let rv = match anns[i] {
                                Some(tv) => {
                                    self.flow(rv, tv, Some(self.here(e.id)), sp);
                                    tv
                                }
                                None => rv,
                            };
                            let tree = self.place_tree(p);
                            self.watch(
                                Deferred::Destructure {
                                    rhs: rv,
                                    lhs: tree,
                                    span: sp,
                                },
                                &[rv],
                            );
                            continue;
                        }
                        let pv = self.place(p);
                        if let (Some(tv), Some((_, ts))) = (anns[i], ann) {
                            self.unify(pv, tv, ts);
                        }
                        self.flow(rv, pv, Some(self.here(e.id)), sp);
                    }
                } else {
                    // `a, b = e`：右辺が 1 つ（5.4 の Destructure）。
                    let e = &rhs[0];
                    let rv = self.expr(e);
                    never |= matches!(self.state(rv), State::Known(Shape::Never));
                    let sp = self.span(e.id);
                    let rv = match ann {
                        Some((tv, _)) => {
                            self.flow(rv, tv, Some(self.here(e.id)), sp);
                            tv
                        }
                        None => rv,
                    };
                    let trees: Vec<PTree> = lhs.iter().map(|p| self.place_tree(p)).collect();
                    self.watch(
                        Deferred::Destructure {
                            rhs: rv,
                            lhs: PTree::Tuple(trees, s.id),
                            span: sp,
                        },
                        &[rv],
                    );
                }
                never
            }
            HirStmtKind::Compound { op, lhs, rhs } => {
                use kpc_syntax::ast::CompoundOp as C;
                let rv = self.expr(rhs);
                let pv = self.place(lhs);
                let map_base = match &lhs.kind {
                    HirPlaceKind::Index { base, .. } => {
                        self.expr_vars.get(&(self.cur, base.id)).copied()
                    }
                    _ => None,
                };
                let span = self.span(s.id);
                let bop = match op {
                    C::Min | C::Max => {
                        // `x <?= e`：`e ⊑ x`（5.4）。
                        let rs = self.span(rhs.id);
                        self.flow(rv, pv, Some(self.here(rhs.id)), rs);
                        return false;
                    }
                    C::Add => BinOp::Add,
                    C::Sub => BinOp::Sub,
                    C::Mul => BinOp::Mul,
                    C::Div => BinOp::Div,
                    C::CeilDiv => BinOp::CeilDiv,
                    C::Rem => BinOp::Rem,
                    C::Pow => BinOp::Pow,
                    C::BitAnd => BinOp::BitAnd,
                    C::BitOr => BinOp::BitOr,
                    C::BitXor => BinOp::BitXor,
                    C::Shl => BinOp::Shl,
                    C::Shr => BinOp::Shr,
                };
                self.watch(
                    Deferred::Compound {
                        op: bop,
                        place: pv,
                        rhs: rv,
                        map_base,
                        place_node: lhs.id,
                        rhs_node: rhs.id,
                        node: s.id,
                        span,
                    },
                    &[pv],
                );
                false
            }
            HirStmtKind::Read(items) => {
                for it in items {
                    let tv = self.read_ty(&it.ty);
                    let pv = self.place(&it.place);
                    let sp = self.span(it.id);
                    if let HirPlaceKind::Name { sym, decl: false } = it.place.kind {
                        self.reassigns.insert((pv, sp.lo, sp.hi), (sym, None));
                    }
                    self.flow(tv, pv, Some(self.here(it.ty.id)), sp);
                }
                false
            }
            HirStmtKind::Expr(e) => {
                let v = self.expr(e);
                matches!(self.state(v), State::Known(Shape::Never))
            }
            HirStmtKind::Testcases(tc) => {
                self.gen_testcases(*tc);
                false
            }
            HirStmtKind::Watch(items) => {
                for it in items {
                    self.expr(&it.var);
                }
                false
            }
            HirStmtKind::Const(_) => false,
            HirStmtKind::Fn(f) => {
                let hir = self.hir;
                let func = hir.func(*f);
                if let Some(HirMemo::Array(sizes)) = &func.memo {
                    for e in sizes {
                        let v = self.expr(e);
                        let int = self.int();
                        let sp = self.span(e.id);
                        self.flow(v, int, Some(self.here(e.id)), sp);
                    }
                }
                // 型注釈だけのネストした関数は、親のインスタンスを作ったときに作る（6.6）。
                if let Some(o) = func.parent
                    && !self.has_key_params(func)
                {
                    let parent = self.owner_inst(o);
                    self.instance_for(*f, parent, Vec::new(), None, false, None);
                }
                false
            }
        }
    }

    fn gen_testcases(&mut self, tc: TcId) {
        let hir = self.hir;
        let t = &hir.testcases[tc.index()];
        if let Some(c) = &t.count {
            let v = self.expr(c);
            let int = self.int();
            let sp = self.span(c.id);
            self.flow(v, int, Some(self.here(c.id)), sp);
        }
        let id = InstanceId(self.insts.len() as u32);
        let parent = self.cur;
        let ctx = self.save_ctx();
        self.cur = id;
        self.insts.push(Inst {
            kind: InstanceKind::Testcases(tc),
            parent: Some(parent),
            creator: None,
            key: Vec::new(),
            provisional: false,
            params: Vec::new(),
            ret: TyVar(0),
            body_owner: Owner::Testcases(tc),
            self_ty: None,
        });
        let ret = self.known(Shape::Unit);
        self.insts[id.index()].ret = ret;
        self.ret_stack = vec![ret];
        self.block(&t.body, false);
        self.restore_ctx(ctx);
    }

    fn read_ty(&mut self, rt: &HirReadType) -> TyVar {
        let span = self.span(rt.id);
        let s = match &rt.kind {
            HirReadTypeKind::Int | HirReadTypeKind::Int1 => Shape::Num(NumTy::Int),
            HirReadTypeKind::I128 => Shape::Num(NumTy::I128),
            HirReadTypeKind::Float => Shape::Num(NumTy::Float),
            HirReadTypeKind::F80 => Shape::Num(NumTy::F80),
            HirReadTypeKind::Str | HirReadTypeKind::Line => Shape::Str,
            HirReadTypeKind::Char => Shape::Char,
            HirReadTypeKind::Mint(p) => match self.mint_modulus(*p, span) {
                Some(m) => Shape::Num(NumTy::Mint(m)),
                None => {
                    let v = self.err_var();
                    self.record(rt.id, v);
                    return v;
                }
            },
            HirReadTypeKind::Dmint(k) => Shape::Num(NumTy::Dmint(k.unwrap_or(0) as i32)),
            HirReadTypeKind::Tuple(ts) => {
                Shape::Tuple(ts.iter().map(|t| self.read_ty(t)).collect())
            }
            HirReadTypeKind::Array { elem, len } => {
                if let HirReadLen::Expr(e) = len {
                    let v = self.expr(e);
                    let int = self.int();
                    let sp = self.span(e.id);
                    self.flow(v, int, Some(self.here(e.id)), sp);
                }
                Shape::Coll(CollTy::Vec, vec![self.read_ty(elem)])
            }
        };
        let v = self.known(s);
        self.data(v).origin = Some(span);
        self.record(rt.id, v);
        v
    }

    // ================================================================
    // 左辺（5.4・5.5）
    // ================================================================

    pub(super) fn place(&mut self, p: &HirPlace) -> TyVar {
        let v = match &p.kind {
            HirPlaceKind::Name { sym, .. } => self.sym_var(*sym),
            HirPlaceKind::Wild => self.open(),
            HirPlaceKind::Index { base, index } => self.index_expr(p.id, base, index, true),
            HirPlaceKind::Field {
                base,
                name,
                name_span,
            } => {
                self.write_ctx = true;
                let bv = self.expr(base);
                self.field_expr(bv, *name, *name_span)
            }
            HirPlaceKind::TupleIndex { base, index } => {
                self.write_ctx = true;
                let bv = self.expr(base);
                let span = self.span(p.id);
                self.tuple_index_expr(bv, *index, span)
            }
            HirPlaceKind::Tuple(ps) => {
                let ch: Vec<TyVar> = ps.iter().map(|q| self.place(q)).collect();
                self.known(Shape::Tuple(ch))
            }
        };
        self.record(p.id, v);
        v
    }

    /// 前からある変数に入る代入を覚えておく。型が合わないときに、その変数の話として説明する。
    fn note_reassigns(&mut self, lhs: &[HirPlace], rhs: &[HirExpr]) {
        let mut has_old = false;
        for p in lhs {
            leaves(p, &mut |_, decl| has_old |= !decl);
        }
        if !has_old {
            return;
        }
        let names: Option<Vec<String>> = lhs.iter().map(|p| self.place_text(p)).collect();
        let new_var = names.map(|v| format!("let {} = …", v.join(", ")));
        for (i, p) in lhs.iter().enumerate() {
            let sp = self.span(rhs[if rhs.len() == lhs.len() { i } else { 0 }].id);
            leaves(p, &mut |sym, decl| {
                if !decl {
                    let v = self.sym_var(sym);
                    self.reassigns
                        .insert((v, sp.lo, sp.hi), (sym, new_var.clone()));
                }
            });
        }
    }

    /// 左辺を `let` に書ける形なら、その表記。
    fn place_text(&self, p: &HirPlace) -> Option<String> {
        match &p.kind {
            HirPlaceKind::Name { sym, .. } => {
                Some(self.interner.resolve(self.hir.sym(*sym).name).to_string())
            }
            HirPlaceKind::Wild => Some("_".into()),
            HirPlaceKind::Tuple(ps) => {
                let v: Option<Vec<String>> = ps.iter().map(|q| self.place_text(q)).collect();
                Some(format!("({})", v?.join(", ")))
            }
            _ => None,
        }
    }

    fn place_tree(&mut self, p: &HirPlace) -> PTree {
        match &p.kind {
            HirPlaceKind::Tuple(ps) => {
                let ch: Vec<PTree> = ps.iter().map(|q| self.place_tree(q)).collect();
                // 型表には左辺の組の型も載せる。
                let vs: Vec<TyVar> = ch
                    .iter()
                    .map(|t| match t {
                        PTree::Leaf(v) => *v,
                        PTree::Tuple(_, id) => self.expr_vars[&(self.cur, *id)],
                    })
                    .collect();
                let v = self.known(Shape::Tuple(vs));
                self.record(p.id, v);
                PTree::Tuple(ch, p.id)
            }
            _ => PTree::Leaf(self.place(p)),
        }
    }

    // ================================================================
    // 式（5.1〜5.8）
    // ================================================================

    fn int_lit_lower(&mut self, mag: u128, neg: bool, span: Span) -> Option<Lower> {
        let i64_lim = if neg { 1u128 << 63 } else { (1u128 << 63) - 1 };
        let i128_lim = if neg {
            1u128 << 127
        } else {
            (1u128 << 127) - 1
        };
        if mag <= i64_lim {
            Some(Lower::IntLit)
        } else if mag <= i128_lim {
            Some(Lower::I128Lit)
        } else {
            self.error(
                codes::MISMATCH,
                span,
                "整数が i128 に収まらない（2^127 は `-` を付けたときだけ書ける）".into(),
                "I128_MIN を使うか、値を小さくする",
            );
            None
        }
    }

    pub(super) fn expr(&mut self, e: &HirExpr) -> TyVar {
        let write = std::mem::replace(&mut self.write_ctx, false);
        let span = self.span(e.id);
        let v = match &e.kind {
            HirExprKind::Int { mag, neg } => match self.int_lit_lower(*mag, *neg, span) {
                Some(l) => self.new_var(State::Open(l), true),
                None => self.err_var(),
            },
            HirExprKind::Float { .. } => self.new_var(State::Open(Lower::FloatLit), true),
            HirExprKind::Bool(_) => self.known(Shape::Bool),
            HirExprKind::Char(_) => self.known(Shape::Char),
            HirExprKind::Str(_) => self.known(Shape::Str),
            HirExprKind::FStr(parts) => {
                for p in parts {
                    if let HirFStrPart::Expr(x, _) = p {
                        self.expr(x);
                    }
                }
                self.known(Shape::Str)
            }
            HirExprKind::Var(s) => self.sym_var(*s),
            HirExprKind::Const { which, .. } => match which {
                BuiltinConst::Inf => {
                    let v = self.new_var(State::Open(Lower::IntLit), true);
                    self.infs.push((self.here(e.id), v, self.span(e.id)));
                    v
                }
                BuiltinConst::IntMin | BuiltinConst::IntMax => self.int(),
                BuiltinConst::I128Min | BuiltinConst::I128Max => {
                    self.known(Shape::Num(NumTy::I128))
                }
                BuiltinConst::Dir4 | BuiltinConst::Dir8 => {
                    let (a, b) = (self.int(), self.int());
                    let t = self.known(Shape::Tuple(vec![a, b]));
                    self.vec_of(t)
                }
                BuiltinConst::Nothing => {
                    let t = self.new_var(State::Open(Lower::None), true);
                    self.set_site(t, span, SITE_EMPTY);
                    self.new_var(State::Known(Shape::Coll(CollTy::Option, vec![t])), true)
                }
                // 浮動小数点リテラルと同じく、行き先の型（float か f80）を受け取る
                BuiltinConst::Pi | BuiltinConst::E => {
                    self.new_var(State::Open(Lower::FloatLit), true)
                }
            },
            HirExprKind::Unary { op, expr } => {
                let ev = self.expr(expr);
                match op {
                    UnOp::Not => self.known(Shape::Bool),
                    _ => {
                        let out = self.open();
                        self.watch(
                            Deferred::Unary {
                                op: *op,
                                e: ev,
                                out,
                                e_node: expr.id,
                                node: e.id,
                                span,
                            },
                            &[ev],
                        );
                        out
                    }
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => self.binary(e, *op, lhs, rhs, span),
            HirExprKind::ChainCompare { terms, ops } => {
                let vs: Vec<TyVar> = terms.iter().map(|t| self.expr(t)).collect();
                for i in 0..terms.len() - 1 {
                    // 隣り合う 2 項ごとにその演算子の規則（`in` を含む）を当てる（CLAUDE.md 8 章）。
                    // 連鎖比較の項には型変換を記録しない（open-questions Q4）。
                    if matches!(ops[i], CmpOp::In | CmpOp::NotIn) {
                        self.watch(
                            Deferred::In {
                                l: vs[i],
                                r: vs[i + 1],
                                l_node: None,
                                span,
                            },
                            &[vs[i + 1]],
                        );
                        continue;
                    }
                    let op = cmp_binop(ops[i]);
                    self.watch(
                        Deferred::Cmp {
                            op,
                            l: vs[i],
                            r: vs[i + 1],
                            l_node: terms[i].id,
                            r_node: terms[i + 1].id,
                            node: e.id,
                            chain: true,
                            span,
                        },
                        &[vs[i], vs[i + 1]],
                    );
                }
                self.known(Shape::Bool)
            }
            HirExprKind::Range { lo, hi, .. } => {
                for x in [lo, hi] {
                    let xv = self.expr(x);
                    let int = self.int();
                    let sp = self.span(x.id);
                    self.flow(xv, int, Some(self.here(x.id)), sp);
                }
                self.known(Shape::Range)
            }
            HirExprKind::Call { callee, args } => self.call(e, callee, args),
            HirExprKind::Paren(x) => {
                self.write_ctx = write;
                let xv = self.expr(x);
                if e.value && !write {
                    let j = self.join_var();
                    let sp = self.span(x.id);
                    self.flow(xv, j, Some(self.here(x.id)), sp);
                    j
                } else {
                    if let Some(c) = self.chain_lookups.get(&self.here(x.id)).cloned() {
                        self.chain_lookups.insert(self.here(e.id), c);
                    }
                    xv
                }
            }
            HirExprKind::If { cond, then, els } => self.if_expr(e, cond, then, els.as_deref()),
            HirExprKind::Block(b) => self.block(b, e.value),
            HirExprKind::While { cond, body } => {
                self.expr(cond);
                self.loops.insert(
                    self.here(e.id),
                    LoopInfo {
                        join: None,
                        breaks: 0,
                    },
                );
                self.block(body, false);
                self.known(Shape::Unit)
            }
            HirExprKind::For { pat, iter, body } => {
                let mutable = matches!(pat.kind, HirForPatKind::Bind(s) if matches!(self.hir.sym(s).kind, SymbolKind::LoopVar { mutable: true }));
                let elem = self.iter_elem(iter, mutable);
                let pv = self.for_pat(pat);
                let sp = self.span(iter.id);
                self.unify(pv, elem, sp);
                self.loops.insert(
                    self.here(e.id),
                    LoopInfo {
                        join: None,
                        breaks: 0,
                    },
                );
                self.block(body, false);
                self.known(Shape::Unit)
            }
            HirExprKind::Loop { body } => {
                let j = self.join_var();
                self.loops.insert(
                    self.here(e.id),
                    LoopInfo {
                        join: Some(j),
                        breaks: 0,
                    },
                );
                self.block(body, false);
                let breaks = self.loops[&self.here(e.id)].breaks;
                if breaks == 0 {
                    self.known(Shape::Never)
                } else if e.value {
                    j
                } else {
                    self.known(Shape::Unit)
                }
            }
            HirExprKind::Break { target, value } => {
                let key = (self.cur, *target);
                let join = self.loops.get(&key).and_then(|l| l.join);
                if let Some(l) = self.loops.get_mut(&key) {
                    l.breaks += 1;
                }
                match value {
                    Some(x) => {
                        let xv = self.expr(x);
                        if let Some(j) = join {
                            let sp = self.span(x.id);
                            self.flow(xv, j, Some(self.here(x.id)), sp);
                        }
                    }
                    None => {
                        if let Some(j) = join {
                            let u = self.known(Shape::Unit);
                            self.flow(u, j, None, span);
                        }
                    }
                }
                self.known(Shape::Never)
            }
            HirExprKind::Continue { .. } => self.known(Shape::Never),
            HirExprKind::Return(v) => {
                let ret = *self.ret_stack.last().expect("return の行き先");
                match v {
                    Some(x) => {
                        let xv = self.expr(x);
                        let sp = self.span(x.id);
                        self.flow(xv, ret, Some(self.here(x.id)), sp);
                    }
                    None => {
                        let u = self.known(Shape::Unit);
                        self.flow(u, ret, None, span);
                    }
                }
                self.known(Shape::Never)
            }
            HirExprKind::Match { scrut, arms } => self.match_expr(e, scrut, arms),
            HirExprKind::Variant { enum_id, .. } => self.known(Shape::Enum(*enum_id)),
            HirExprKind::FromEnd(k) => {
                let kv = self.expr(k);
                let int = self.int();
                let sp = self.span(k.id);
                self.flow(kv, int, Some(self.here(k.id)), sp);
                self.int()
            }
            HirExprKind::Index { base, index } => {
                self.write_ctx = write;
                self.index_expr(e.id, base, index, write)
            }
            HirExprKind::Slice { base, lo, hi, .. } => {
                let bv = self.expr(base);
                for x in [lo, hi].into_iter().flatten() {
                    let xv = self.expr(x);
                    let int = self.int();
                    let sp = self.span(x.id);
                    self.flow(xv, int, Some(self.here(x.id)), sp);
                }
                let out = self.open();
                self.watch(Deferred::Slice { a: bv, out, span }, &[bv]);
                out
            }
            HirExprKind::Field {
                base,
                name,
                name_span,
            } => {
                self.write_ctx = write;
                let bv = self.expr(base);
                if let Some(c) = self.chain_lookups.get(&self.here(base.id)).cloned() {
                    self.chain_lookups.insert(self.here(e.id), c);
                }
                self.field_expr(bv, *name, *name_span)
            }
            HirExprKind::TupleIndex { base, index } => {
                self.write_ctx = write;
                let bv = self.expr(base);
                if let Some(c) = self.chain_lookups.get(&self.here(base.id)).cloned() {
                    self.chain_lookups.insert(self.here(e.id), c);
                }
                self.tuple_index_expr(bv, *index, span)
            }
            HirExprKind::MethodCall {
                recv,
                name,
                name_span,
                args,
            } => self.method_call(e, recv, *name, *name_span, args),
            HirExprKind::MemoClear(f) => {
                self.memo_clears.push((self.here(e.id), *f));
                self.known(Shape::Unit)
            }
            HirExprKind::Tuple(es) => {
                let ch: Vec<TyVar> = es
                    .iter()
                    .map(|x| {
                        let xv = self.expr(x);
                        let a = self.new_var(State::Open(Lower::None), true);
                        let sp = self.span(x.id);
                        self.flow(xv, a, Some(self.here(x.id)), sp);
                        a
                    })
                    .collect();
                self.new_var(State::Known(Shape::Tuple(ch)), true)
            }
            HirExprKind::Array(es) => {
                let a = self.new_var(State::Open(Lower::None), true);
                if es.is_empty() {
                    self.set_site(a, span, SITE_EMPTY);
                }
                for x in es {
                    let xv = self.expr(x);
                    let sp = self.span(x.id);
                    self.flow(xv, a, Some(self.here(x.id)), sp);
                }
                self.new_var(State::Known(Shape::Coll(CollTy::Vec, vec![a])), true)
            }
            HirExprKind::Repeat { elem, count } => {
                let a = self.new_var(State::Open(Lower::None), true);
                let xv = self.expr(elem);
                let sp = self.span(elem.id);
                self.flow(xv, a, Some(self.here(elem.id)), sp);
                let cv = self.expr(count);
                let int = self.int();
                let cs = self.span(count.id);
                self.flow(cv, int, Some(self.here(count.id)), cs);
                self.new_var(State::Known(Shape::Coll(CollTy::Vec, vec![a])), true)
            }
            HirExprKind::Comprehension { elem, clauses, .. } => {
                for c in clauses {
                    let ev = self.iter_elem(&c.iter, false);
                    let pv = self.for_pat(&c.pat);
                    let sp = self.span(c.iter.id);
                    self.unify(pv, ev, sp);
                    for cond in &c.conds {
                        self.expr(cond);
                    }
                }
                let a = self.new_var(State::Open(Lower::None), true);
                let xv = self.expr(elem);
                let sp = self.span(elem.id);
                self.flow(xv, a, Some(self.here(elem.id)), sp);
                self.new_var(State::Known(Shape::Coll(CollTy::Vec, vec![a])), true)
            }
            HirExprKind::Collection { kind, args, elems } => {
                let k = CollTy::from_kw(*kind);
                let ch = self.coll_args(k, args, span);
                if elems.is_empty()
                    && let Some(&a) = ch.first()
                {
                    self.set_site(a, span, SITE_EMPTY);
                }
                for x in elems {
                    let xv = self.expr(x);
                    let sp = self.span(x.id);
                    self.flow(xv, ch[0], Some(self.here(x.id)), sp);
                }
                self.new_var(State::Known(Shape::Coll(k, ch)), true)
            }
            HirExprKind::MapLit {
                kind,
                args,
                entries,
            } => {
                let k = CollTy::from_kw(*kind);
                let ch = self.coll_args(k, args, span);
                if entries.is_empty() {
                    for &a in &ch {
                        self.set_site(a, span, SITE_EMPTY);
                    }
                }
                for (kx, vx) in entries {
                    for (x, dst) in [(kx, ch[0]), (vx, ch[1])] {
                        let xv = self.expr(x);
                        let sp = self.span(x.id);
                        self.flow(xv, dst, Some(self.here(x.id)), sp);
                    }
                }
                self.new_var(State::Known(Shape::Coll(k, ch)), true)
            }
            HirExprKind::StructLit { struct_id, fields } => {
                self.struct_lit(*struct_id, fields, span)
            }
            HirExprKind::Closure(c) => self.closure_lit(*c),
            HirExprKind::AdjMode { .. } => self.known(Shape::Bool),
        };
        if !matches!(e.kind, HirExprKind::Var(_)) {
            self.set_site(v, span, SITE_EXPR);
        }
        self.record(e.id, v);
        v
    }

    /// コレクションのリテラルの型引数（`set<int>[]`。無ければ受け取れる新しい型変数）。
    fn coll_args(&mut self, k: CollTy, args: &[HirType], span: Span) -> Vec<TyVar> {
        if args.is_empty() {
            return (0..k.arity())
                .map(|_| self.new_var(State::Open(Lower::None), true))
                .collect();
        }
        if args.len() != k.arity() {
            self.error(
                codes::BAD_TYPE,
                span,
                format!("`{}` の型引数は {} 個", k.name(), k.arity()),
                "",
            );
            return (0..k.arity()).map(|_| self.err_var()).collect();
        }
        args.iter().map(|t| self.ty_var(t)).collect()
    }

    fn binary(
        &mut self,
        e: &HirExpr,
        op: BinOp,
        lhs: &HirExpr,
        rhs: &HirExpr,
        span: Span,
    ) -> TyVar {
        let lv = self.expr(lhs);
        let rv = self.expr(rhs);
        match op {
            BinOp::And | BinOp::Or => self.known(Shape::Bool),
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                self.watch(
                    Deferred::Cmp {
                        op,
                        l: lv,
                        r: rv,
                        l_node: lhs.id,
                        r_node: rhs.id,
                        node: e.id,
                        chain: false,
                        span,
                    },
                    &[lv, rv],
                );
                self.known(Shape::Bool)
            }
            BinOp::In | BinOp::NotIn => {
                self.watch(
                    Deferred::In {
                        l: lv,
                        r: rv,
                        l_node: Some(lhs.id),
                        span,
                    },
                    &[rv],
                );
                self.known(Shape::Bool)
            }
            BinOp::Pow => {
                let out = self.open();
                self.watch(
                    Deferred::Pow {
                        l: lv,
                        r: rv,
                        out,
                        l_node: lhs.id,
                        r_node: rhs.id,
                        node: e.id,
                        span,
                        l_done: false,
                        r_float: false,
                    },
                    &[lv, rv],
                );
                out
            }
            _ => {
                let out = self.open();
                if op == BinOp::Mul && self.is_const_expr(lhs) && self.is_const_expr(rhs) {
                    self.const_muls.insert(e.id);
                }
                self.watch(
                    Deferred::Arith {
                        op,
                        l: lv,
                        r: rv,
                        out,
                        l_node: lhs.id,
                        r_node: rhs.id,
                        node: e.id,
                        span,
                    },
                    &[lv, rv],
                );
                out
            }
        }
    }

    /// 値が書いた時点で決まっている整数の式か。
    fn is_const_expr(&self, e: &HirExpr) -> bool {
        match &e.kind {
            HirExprKind::Int { .. } => true,
            HirExprKind::Var(s) => {
                matches!(self.hir.sym(*s).kind, SymbolKind::Const(_))
            }
            HirExprKind::Paren(x) | HirExprKind::Unary { expr: x, .. } => self.is_const_expr(x),
            HirExprKind::Binary { lhs, rhs, .. } => {
                self.is_const_expr(lhs) && self.is_const_expr(rhs)
            }
            _ => false,
        }
    }

    fn if_expr(
        &mut self,
        e: &HirExpr,
        cond: &HirExpr,
        then: &HirBlock,
        els: Option<&HirExpr>,
    ) -> TyVar {
        let span = self.span(e.id);
        self.expr(cond);
        match els {
            Some(els) => {
                let tv = self.block(then, e.value);
                let ev = self.expr(els);
                if e.value {
                    let j = self.join_var();
                    let tsp = self.span(then.id);
                    let esp = self.span(els.id);
                    self.flow(tv, j, None, tsp);
                    self.flow(ev, j, None, esp);
                    j
                } else {
                    let tn = matches!(self.state(tv), State::Known(Shape::Never));
                    let en = matches!(self.state(ev), State::Known(Shape::Never));
                    if tn && en {
                        self.known(Shape::Never)
                    } else {
                        self.known(Shape::Unit)
                    }
                }
            }
            None => {
                let tv = self.block(then, e.value);
                if e.value {
                    let out = self.join_var();
                    self.watch(
                        Deferred::IfNoElse {
                            then: tv,
                            out,
                            span,
                        },
                        &[tv],
                    );
                    out
                } else {
                    self.known(Shape::Unit)
                }
            }
        }
    }

    /// `a[i]`（式と左辺）。書き込みの文脈なら map のキーは流入、読み取りなら照会（5.5）。
    fn index_expr(&mut self, id: NodeId, base: &HirExpr, index: &HirExpr, write: bool) -> TyVar {
        self.write_ctx = write;
        let bv = self.expr(base);
        let from_end = matches!(index.kind, HirExprKind::FromEnd(_));
        let iv = self.expr(index);
        let out = self.open();
        let span = self.span(id);
        let did = self.watch(
            Deferred::Index {
                a: bv,
                i: iv,
                out,
                i_node: index.id,
                write,
                from_end,
                span,
            },
            &[bv, iv],
        );
        // 受け手の中の `[]` の一覧（保留の制約の番号）。書き換えるメソッドの受け手になったら
        // 書き込みの文脈に差し替える（5.5）。
        let mut chain = self
            .chain_lookups
            .get(&self.here(base.id))
            .cloned()
            .unwrap_or_default();
        chain.push(did);
        self.chain_lookups.insert(self.here(id), chain);
        out
    }

    pub(super) fn field_expr(&mut self, bv: TyVar, name: kpc_base::Sym, span: Span) -> TyVar {
        let out = self.open();
        self.watch(
            Deferred::Field {
                e: bv,
                name,
                out,
                span,
            },
            &[bv],
        );
        out
    }

    fn tuple_index_expr(&mut self, bv: TyVar, index: u32, span: Span) -> TyVar {
        let out = self.open();
        self.watch(
            Deferred::TupleIndex {
                e: bv,
                index,
                out,
                span,
            },
            &[bv],
        );
        out
    }

    fn method_call(
        &mut self,
        e: &HirExpr,
        recv: &HirExpr,
        name: kpc_base::Sym,
        name_span: Span,
        args: &[HirArg],
    ) -> TyVar {
        let span = self.span(e.id);
        let text = self.interner.resolve(name);
        if text == "enumerate" {
            // `a.enumerate()` は for と内包表記の回す値の位置だけ（T0022）。
            self.expr(recv);
            for a in args {
                self.expr(&a.value);
            }
            self.error(
                codes::ITER_ONLY,
                span,
                "`enumerate` は `for` と内包表記の回す値の位置だけで使える".into(),
                "`for (i, x) in a.enumerate() { ... }` のように書く",
            );
            return self.err_var();
        }
        let rv = self.expr(recv);
        let mut chains = vec![
            self.chain_lookups
                .get(&self.here(recv.id))
                .cloned()
                .unwrap_or_default(),
        ];
        let argvs: Vec<super::ArgV> = args
            .iter()
            .map(|a| {
                let v = self.expr(&a.value);
                chains.push(
                    self.chain_lookups
                        .get(&self.here(a.value.id))
                        .cloned()
                        .unwrap_or_default(),
                );
                super::ArgV {
                    var: v,
                    node: a.value.id,
                    span: self.span(a.value.id),
                    name: a.name,
                }
            })
            .collect();
        let out = self.result_var();
        let mut on = vec![rv];
        on.extend(argvs.iter().map(|a| a.var));
        self.watch(
            Deferred::Method {
                recv: rv,
                recv_node: recv.id,
                name,
                name_span,
                args: argvs,
                out,
                node: e.id,
                span,
                chains,
            },
            &on,
        );
        out
    }

    fn struct_lit(
        &mut self,
        sid: StructId,
        fields: &[(kpc_base::Sym, Span, HirExpr)],
        span: Span,
    ) -> TyVar {
        let hir = self.hir;
        let st = &hir.structs[sid.index()];
        let (out, fvs) = self.new_struct(sid, span);
        let mut seen = vec![false; st.fields.len()];
        let mut bad = false;
        for (name, nspan, x) in fields {
            let xv = self.expr(x);
            match st.fields.iter().position(|f| f.name == *name) {
                Some(i) if !seen[i] => {
                    seen[i] = true;
                    let fv = fvs[i];
                    let sp = self.span(x.id);
                    self.flow(xv, fv, Some(self.here(x.id)), sp);
                }
                Some(_) => {
                    let n = self.interner.resolve(*name).to_string();
                    self.error(
                        codes::STRUCT_LIT,
                        *nspan,
                        format!("フィールド `{n}` が 2 回ある"),
                        "",
                    );
                    bad = true;
                }
                None => {
                    let n = self.interner.resolve(*name).to_string();
                    let sn = self.interner.resolve(st.name).to_string();
                    let names = st.fields.iter().map(|f| self.interner.resolve(f.name));
                    self.error(
                        codes::STRUCT_LIT,
                        *nspan,
                        format!("構造体 `{sn}` にフィールド `{n}` は無い"),
                        &match kpc_base::similar(&n, names) {
                            Some(c) => format!("もしかして `{c}`"),
                            None => String::new(),
                        },
                    );
                    bad = true;
                }
            }
        }
        if !bad && seen.iter().any(|s| !s) {
            let missing: Vec<&str> = st
                .fields
                .iter()
                .zip(&seen)
                .filter(|(_, s)| !**s)
                .map(|(f, _)| self.interner.resolve(f.name))
                .collect();
            self.error(
                codes::STRUCT_LIT,
                span,
                format!("フィールド {} が足りない", missing.join("・")),
                "すべてのフィールドを書く",
            );
        }
        out
    }

    /// クロージャのリテラル（5.7）。リテラルと今のインスタンスの組ごとに 1 つの型。
    fn closure_lit(&mut self, c: ClosureId) -> TyVar {
        if let Some(&idx) = self.closure_map.get(&(c, self.cur)) {
            return self.known(Shape::Closure(idx));
        }
        let hir = self.hir;
        let cl = hir.closure(c);
        let params: Vec<TyVar> = cl
            .params
            .iter()
            .map(|p| {
                let v = self.sym_var(p.sym);
                if let Some(t) = &p.ty {
                    let tv = self.ty_var(t);
                    let sp = self.span(t.id);
                    self.unify(v, tv, sp);
                }
                v
            })
            .collect();
        let ret = self.result_var();
        self.data(ret).is_ret = true;
        let idx = self.closures.len() as u32;
        self.closures.push(super::TClos {
            closure: c,
            owner: self.cur,
            params,
            ret,
        });
        self.closure_map.insert((c, self.cur), idx);
        self.ret_stack.push(ret);
        let bv = self.expr(&cl.body);
        let sp = self.span(cl.body.id);
        self.flow(bv, ret, Some(self.here(cl.body.id)), sp);
        self.ret_stack.pop();
        self.known(Shape::Closure(idx))
    }

    // ================================================================
    // for・内包表記・match（5.6）
    // ================================================================

    /// `for` の束縛のパターンの型変数（タプルは子ごと）。
    fn for_pat(&mut self, p: &HirForPat) -> TyVar {
        let v = match &p.kind {
            HirForPatKind::Bind(s) => self.sym_var(*s),
            HirForPatKind::Wild => self.open(),
            HirForPatKind::Tuple(ps) => {
                let ch: Vec<TyVar> = ps.iter().map(|q| self.for_pat(q)).collect();
                self.known(Shape::Tuple(ch))
            }
        };
        self.record(p.id, v);
        v
    }

    /// 回す値の要素の型変数。`enumerate` と `zip` はここでだけ書ける（5.6）。
    fn iter_elem(&mut self, iter: &HirExpr, write: bool) -> TyVar {
        let span = self.span(iter.id);
        let special = match &iter.kind {
            HirExprKind::Call {
                callee: Callee::Builtin(b),
                args,
            } if b.iter_only() => Some((*b, args.iter().map(|a| &a.value).collect::<Vec<_>>())),
            HirExprKind::MethodCall {
                recv, name, args, ..
            } if self.interner.resolve(*name) == "enumerate" && args.is_empty() => {
                Some((Builtin::Enumerate, vec![&**recv]))
            }
            _ => None,
        };
        if let Some((b, srcs)) = special {
            let want = match b {
                Builtin::Zip | Builtin::Product | Builtin::Combinations | Builtin::Windows => 2,
                Builtin::Adj4 | Builtin::Adj8 => 3,
                _ => 1,
            };
            if srcs.len() != want {
                for s in &srcs {
                    self.expr(s);
                }
                self.error(
                    codes::ARITY,
                    span,
                    format!("`{}` の引数は {want} 個", b.name()),
                    "",
                );
                let v = self.err_var();
                self.record(iter.id, v);
                return v;
            }
            if !matches!(b, Builtin::Enumerate | Builtin::Zip) {
                return self.enum_elem(iter, b, &srcs);
            }
            let mut elems = Vec::new();
            if b == Builtin::Enumerate {
                elems.push(self.int());
            }
            for s in srcs {
                self.write_ctx = write;
                let sv = self.expr(s);
                let ev = self.open();
                let sp = self.span(s.id);
                self.watch(
                    Deferred::Iter {
                        src: sv,
                        elem: ev,
                        span: sp,
                    },
                    &[sv],
                );
                elems.push(ev);
            }
            let t = self.known(Shape::Tuple(elems));
            self.record(iter.id, t);
            self.callees
                .insert(self.here(iter.id), crate::typed::CallTarget::Builtin(b));
            return t;
        }
        self.write_ctx = write;
        let sv = self.expr(iter);
        let ev = self.open();
        self.watch(
            Deferred::Iter {
                src: sv,
                elem: ev,
                span,
            },
            &[sv],
        );
        ev
    }

    /// 列挙（`combinations` など）の要素の型変数（5.6 の表）。
    fn enum_elem(&mut self, iter: &HirExpr, b: Builtin, srcs: &[&HirExpr]) -> TyVar {
        let mut elems = Vec::new();
        for (i, s) in srcs.iter().enumerate() {
            self.write_ctx = false;
            let sv = self.expr(s);
            let sp = self.span(s.id);
            let int_arg = b == Builtin::Subsets
                || i == 1 && matches!(b, Builtin::Combinations | Builtin::Windows)
                || i > 0 && matches!(b, Builtin::Adj4 | Builtin::Adj8);
            if int_arg {
                let int = self.int();
                self.flow(sv, int, Some(self.here(s.id)), sp);
                continue;
            }
            if matches!(b, Builtin::Adj4 | Builtin::Adj8) {
                self.watch(Deferred::Grid { src: sv, span: sp }, &[sv]);
                continue;
            }
            let ev = self.open();
            let d = if b == Builtin::Windows {
                Deferred::Windows {
                    src: sv,
                    out: ev,
                    span: sp,
                }
            } else {
                Deferred::Iter {
                    src: sv,
                    elem: ev,
                    span: sp,
                }
            };
            self.watch(d, &[sv]);
            elems.push(ev);
        }
        let t = match b {
            Builtin::Subsets => {
                let int = self.int();
                self.vec_of(int)
            }
            Builtin::Windows => elems[0],
            Builtin::Adj4 | Builtin::Adj8 => {
                let (x, y) = (self.int(), self.int());
                self.known(Shape::Tuple(vec![x, y]))
            }
            Builtin::Pairwise => self.known(Shape::Tuple(vec![elems[0], elems[0]])),
            Builtin::Product => self.known(Shape::Tuple(elems)),
            _ => self.vec_of(elems[0]),
        };
        self.record(iter.id, t);
        self.callees
            .insert(self.here(iter.id), crate::typed::CallTarget::Builtin(b));
        t
    }

    fn match_expr(&mut self, e: &HirExpr, scrut: &HirExpr, arms: &[HirArm]) -> TyVar {
        let sv = self.expr(scrut);
        let j = if e.value { Some(self.join_var()) } else { None };
        let mut all_never = !arms.is_empty();
        for arm in arms {
            self.pattern(&arm.pat, sv);
            if let Some(g) = &arm.guard {
                self.expr(g);
            }
            let bv = self.expr(&arm.body);
            if let Some(j) = j {
                let sp = self.span(arm.body.id);
                self.flow(bv, j, Some(self.here(arm.body.id)), sp);
            } else if !matches!(self.state(bv), State::Known(Shape::Never)) {
                all_never = false;
            }
        }
        match j {
            Some(j) => j,
            None if all_never => self.known(Shape::Never),
            None => self.known(Shape::Unit),
        }
    }

    /// パターンの制約（5.6）。`s` は対象の型変数。
    fn pattern(&mut self, p: &HirPat, s: TyVar) {
        let span = self.span(p.id);
        let v = match &p.kind {
            HirPatKind::Int(v) => {
                let l = if i64::try_from(*v).is_ok() {
                    Lower::IntLit
                } else {
                    Lower::I128Lit
                };
                let lit = self.new_var(State::Open(l), true);
                self.lookup(lit, s, Some(self.here(p.id)), span, false);
                lit
            }
            HirPatKind::Char(_) => {
                let c = self.known(Shape::Char);
                self.unify(s, c, span);
                s
            }
            HirPatKind::Str(_) => {
                let c = self.known(Shape::Str);
                self.unify(s, c, span);
                s
            }
            HirPatKind::Bool(_) => {
                let c = self.known(Shape::Bool);
                self.unify(s, c, span);
                s
            }
            HirPatKind::Range { lo, .. } => {
                match lo {
                    RangeLit::Int(_) => {
                        let lit = self.new_var(State::Open(Lower::IntLit), true);
                        self.lookup(lit, s, Some(self.here(p.id)), span, false);
                        self.record(p.id, lit);
                        return;
                    }
                    RangeLit::Char(_) => {
                        let c = self.known(Shape::Char);
                        self.unify(s, c, span);
                    }
                }
                s
            }
            HirPatKind::Tuple(ps) => {
                let ch: Vec<TyVar> = ps.iter().map(|_| self.open()).collect();
                let t = self.known(Shape::Tuple(ch.clone()));
                self.unify(s, t, span);
                for (q, c) in ps.iter().zip(ch) {
                    self.pattern(q, c);
                }
                s
            }
            HirPatKind::Variant { enum_id, .. } => {
                let t = self.known(Shape::Enum(*enum_id));
                self.unify(s, t, span);
                s
            }
            HirPatKind::Bind(sym) => {
                let bv = self.sym_var(*sym);
                self.flow(s, bv, Some(self.here(p.id)), span);
                s
            }
            HirPatKind::Wild => s,
            HirPatKind::Or(ps) => {
                for q in ps {
                    self.pattern(q, s);
                }
                s
            }
        };
        self.record(p.id, v);
    }
}

pub(super) fn cmp_binop(op: CmpOp) -> BinOp {
    match op {
        CmpOp::Eq => BinOp::Eq,
        CmpOp::Ne => BinOp::Ne,
        CmpOp::Lt => BinOp::Lt,
        CmpOp::Le => BinOp::Le,
        CmpOp::Gt => BinOp::Gt,
        CmpOp::Ge => BinOp::Ge,
        CmpOp::In => BinOp::In,
        CmpOp::NotIn => BinOp::NotIn,
    }
}

/// 左辺の中の変数（とその場で宣言するか）を順に渡す。
fn leaves(p: &HirPlace, f: &mut impl FnMut(SymbolId, bool)) {
    match &p.kind {
        HirPlaceKind::Name { sym, decl } => f(*sym, *decl),
        HirPlaceKind::Tuple(ps) => ps.iter().for_each(|q| leaves(q, f)),
        _ => {}
    }
}
