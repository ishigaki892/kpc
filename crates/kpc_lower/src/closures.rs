//! クロージャ・ネストした関数・memo fn・testcases の下げ（C++出力 7 章）。
//!
//! - ネストした関数：元の仮引数の後ろにキャプチャの引数を足す（書き換えるものは `T&`、
//!   読むだけのものは `const T&`）。呼び出し側は自分の中でのその変数の名前を渡す
//! - クロージャ：`kp_clos_<n>` の構造体。キャプチャはポインタのメンバーで持ち、本体の中では
//!   `(*u_k)` で参照する。呼ぶ前にデバッグ用は `kp_chk_init` で作ったものかを確かめる
//! - memo fn：メモを引く外側の関数と、利用者の本体 `__body` の 2 つにする
//! - testcases：本体を `void kp_testcases_<n>()` にし、`main()` のループから呼ぶ

use crate::build::{Builder, FnCx, Lowered, Val};
use crate::coll::{never, value};
use crate::ir::*;
use crate::lift::{self, CapKey};
use crate::types::by_value;
use kpc_sema::hir::*;
use kpc_sema::ty::Ty;
use kpc_sema::typed::{CallTarget, InstanceId, InstanceKind};
use std::collections::HashMap;

impl Builder<'_> {
    // ================================================================
    // キャプチャ
    // ================================================================

    /// `start` から親をたどったインスタンスの列。
    fn inst_chain(&self, start: Option<InstanceId>) -> Vec<InstanceId> {
        let mut out = Vec::new();
        let mut i = start;
        while let Some(k) = i {
            out.push(k);
            i = self.typed.instance(k).parent;
        }
        out
    }

    /// memo fn `fid` の入れ物のうち、`start` から親をたどった本体に置かれるもの（インスタンスの順）。
    pub(crate) fn memo_insts(&self, start: Option<InstanceId>, fid: FnId) -> Vec<InstanceId> {
        let chain = self.inst_chain(start);
        self.typed
            .instances
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                i.kind == InstanceKind::Fn(fid) && i.parent.is_some_and(|p| chain.contains(&p))
            })
            .map(|(k, _)| InstanceId(k as u32))
            .collect()
    }

    /// memo の入れ物の C++ の型（7.3）。
    pub(crate) fn memo_ty(&mut self, m: InstanceId) -> CType {
        let inst = self.typed.instance(m).clone();
        let InstanceKind::Fn(fid) = inst.kind else {
            unreachable!()
        };
        let v = self.cty(&inst.ret).cpp();
        match &self.hir.func(fid).memo {
            Some(HirMemo::Array(_)) => {
                let st = if inst.ret == Ty::Bool {
                    "char".to_string()
                } else {
                    v
                };
                CType::Named(format!("kp_memo_arr<{st}>"))
            }
            Some(HirMemo::Hash) if inst.params.is_empty() => {
                CType::Named(format!("std::optional<{v}>"))
            }
            Some(HirMemo::Hash) => {
                let key = memo_key_ty(&inst.params);
                let k = self.cty(&key).cpp();
                let h = self.hash_ty(&key);
                if Self::has_struct(&key) {
                    let e = self.eq_ty(&key);
                    CType::Named(format!("std::unordered_map<{k}, {v}, {h}, {e}>"))
                } else {
                    CType::Named(format!("std::unordered_map<{k}, {v}, {h}>"))
                }
            }
            None => unreachable!("memo でない関数の入れ物"),
        }
    }

    /// memo の入れ物を参照する式（クロージャの本体の中ではポインタのメンバーの先）。
    pub(crate) fn memo_expr(&self, cx: &FnCx, m: InstanceId) -> CExpr {
        let v = CExpr::Var(self.plan.memo_names[&m].clone());
        if cx.memo_derefs.contains(&m) {
            CExpr::Unary("*", Box::new(v))
        } else {
            v
        }
    }

    /// ネストした関数のキャプチャの引数（7.2）。
    pub(crate) fn capture_params(
        &mut self,
        inst: InstanceId,
        fid: FnId,
        names: &HashMap<SymbolId, String>,
    ) -> Vec<CParam> {
        let u = Owner::Fn(fid);
        let mut out = Vec::new();
        for &s in self.plan.lift.caps(u) {
            let t = self.sym_ty_in(inst, s);
            out.push(CParam {
                ty: self.cty(&t),
                kind: if self.plan.lift.writes(u, s) {
                    RefKind::Ref
                } else {
                    RefKind::ConstRef
                },
                name: names[&s].clone(),
            });
        }
        let parent = self.typed.instance(inst).parent;
        for f in self.plan.lift.memo_caps(u).to_vec() {
            for m in self.memo_insts(parent, f) {
                out.push(CParam {
                    ty: self.memo_ty(m),
                    kind: RefKind::Ref,
                    name: self.plan.memo_names[&m].clone(),
                });
            }
        }
        out
    }

    /// ネストした関数を呼ぶときに足すキャプチャの実引数（7.2）。
    pub(crate) fn capture_args(&self, cx: &FnCx, callee: InstanceId) -> Vec<CExpr> {
        let InstanceKind::Fn(fid) = self.typed.instance(callee).kind else {
            return Vec::new();
        };
        if self.hir.func(fid).parent.is_none() {
            return Vec::new();
        }
        let u = Owner::Fn(fid);
        let mut out: Vec<CExpr> = self
            .plan
            .lift
            .caps(u)
            .iter()
            .map(|&s| self.var_expr(cx, s))
            .collect();
        let parent = self.typed.instance(callee).parent;
        for &f in self.plan.lift.memo_caps(u) {
            for m in self.memo_insts(parent, f) {
                out.push(self.memo_expr(cx, m));
            }
        }
        out
    }

    // ================================================================
    // 本体
    // ================================================================

    /// 関数の本体のブロックを下げ、末尾の値を返す。
    pub(crate) fn fn_body_block(&mut self, cx: &mut FnCx, b: &HirBlock, ret_ty: &Ty) -> Vec<CStmt> {
        let mut body = Vec::new();
        self.stmts(cx, &b.stmts, &mut body);
        match &b.tail {
            Some(t) => {
                body.push(CStmt::Line(self.span(t.id)));
                self.tail_return(cx, t, ret_ty, &mut body);
            }
            None => {
                if *ret_ty != Ty::Unit {
                    body.push(CStmt::Unreachable(self.pos(self.span(b.id))));
                }
            }
        }
        body
    }

    /// 末尾の式を `return` にする。
    pub(crate) fn tail_return(
        &mut self,
        cx: &mut FnCx,
        t: &HirExpr,
        ret_ty: &Ty,
        body: &mut Vec<CStmt>,
    ) {
        let l = self.expr(cx, t);
        body.extend(l.pre);
        match l.val {
            Val::Expr(e) if *ret_ty != Ty::Unit => body.push(CStmt::Return(Some(e))),
            Val::Expr(e) => self.discard(e, body),
            Val::Unit | Val::Never => {}
        }
        if *ret_ty != Ty::Unit && matches!(self.ty(cx, t.id), Ty::Never) {
            body.push(CStmt::Unreachable(self.pos(self.span(t.id))));
        }
    }

    /// memo fn のメモを引く外側の関数（7.3）。`params` は本体と同じ（キャプチャを含む）。
    pub(crate) fn memo_outer(
        &mut self,
        inst: InstanceId,
        params: Vec<CParam>,
        span: kpc_base::Span,
    ) -> CFunc {
        self.use_rt(RuntimeId::Memo);
        let i = self.typed.instance(inst).clone();
        let InstanceKind::Fn(fid) = i.kind else {
            unreachable!()
        };
        let func = self.hir.func(fid);
        let name = self.plan.inst_names[inst.index()].clone().unwrap();
        let c = CExpr::Var(self.plan.memo_names[&inst].clone());
        let vt = self.cty(&i.ret);
        let n = func.params.len();
        let all: Vec<CExpr> = params.iter().map(|p| CExpr::Var(p.name.clone())).collect();
        let call = CExpr::call(format!("{name}__body"), all);
        let r = CExpr::var("kp_r");
        let mut body = Vec::new();
        let decl_r = CStmt::Decl {
            ty: vt.clone(),
            name: "kp_r".into(),
            init: Some(call),
            konst: false,
        };
        let mcall = |recv: CExpr, m: &str, args: Vec<CExpr>| CExpr::MethodCall {
            recv: Box::new(recv),
            name: m.into(),
            args,
        };
        match &func.memo {
            Some(HirMemo::Hash) if n == 0 => {
                body.push(CStmt::If {
                    cond: mcall(c.clone(), "has_value", vec![]),
                    then: vec![CStmt::Return(Some(CExpr::Unary("*", Box::new(c.clone()))))],
                    els: vec![],
                });
                body.push(decl_r);
                body.push(CStmt::Expr(mcall(c, "emplace", vec![r.clone()])));
            }
            Some(HirMemo::Hash) => {
                let key = if n == 1 {
                    CExpr::Var(params[0].name.clone())
                } else {
                    let kt = self.cty(&memo_key_ty(&i.params));
                    body.push(CStmt::Decl {
                        ty: kt.clone(),
                        name: "kp_k".into(),
                        init: Some(CExpr::Init {
                            ty: kt,
                            elems: params[..n]
                                .iter()
                                .map(|p| CExpr::Var(p.name.clone()))
                                .collect(),
                        }),
                        konst: true,
                    });
                    CExpr::var("kp_k")
                };
                let mt = self.memo_ty(inst);
                body.push(CStmt::Decl {
                    ty: CType::Named(format!("const {}*", vt.cpp())),
                    name: "kp_p".into(),
                    init: Some(CExpr::Call {
                        f: "kp_memo_find".into(),
                        targs: vec![mt],
                        args: vec![c.clone(), key.clone()],
                        pos: None,
                    }),
                    konst: false,
                });
                body.push(CStmt::If {
                    cond: CExpr::Binary(
                        "!=",
                        Box::new(CExpr::var("kp_p")),
                        Box::new(CExpr::Raw("nullptr".into())),
                    ),
                    then: vec![CStmt::Return(Some(CExpr::Unary(
                        "*",
                        Box::new(CExpr::var("kp_p")),
                    )))],
                    els: vec![],
                });
                body.push(decl_r);
                body.push(CStmt::Expr(mcall(
                    c,
                    "insert_or_assign",
                    vec![key, r.clone()],
                )));
            }
            Some(HirMemo::Array(dims)) => {
                let d = dims.len();
                let is_bool = i.ret == Ty::Bool;
                let st = if is_bool {
                    CType::Named("char".into())
                } else {
                    vt.clone()
                };
                let mut args = vec![c.clone()];
                args.extend(params[..d].iter().map(|p| CExpr::Var(p.name.clone())));
                body.push(CStmt::Decl {
                    ty: CType::Named("std::size_t".into()),
                    name: "kp_ix".into(),
                    init: Some(CExpr::Call {
                        f: format!("kp_memo_idx{d}"),
                        targs: vec![st],
                        args,
                        pos: Some(self.pos(span)),
                    }),
                    konst: true,
                });
                let ix = || Box::new(CExpr::var("kp_ix"));
                let done = CExpr::Index(
                    Box::new(CExpr::Member(Box::new(c.clone()), "done".into())),
                    ix(),
                );
                let val = CExpr::Index(
                    Box::new(CExpr::Member(Box::new(c.clone()), "val".into())),
                    ix(),
                );
                let read = if is_bool {
                    CExpr::Cast(CType::Bool, Box::new(val.clone()))
                } else {
                    val.clone()
                };
                body.push(CStmt::If {
                    cond: done.clone(),
                    then: vec![CStmt::Return(Some(read))],
                    els: vec![],
                });
                body.push(decl_r);
                let stored = if is_bool {
                    CExpr::Cast(CType::Char, Box::new(r.clone()))
                } else {
                    r.clone()
                };
                body.push(CStmt::Expr(CExpr::Binary(
                    "=",
                    Box::new(val),
                    Box::new(stored),
                )));
                body.push(CStmt::Expr(CExpr::Binary(
                    "=",
                    Box::new(done),
                    Box::new(CExpr::Lit(CLit::Int(1))),
                )));
            }
            None => unreachable!(),
        }
        body.push(CStmt::Return(Some(r)));
        CFunc {
            name,
            ret: vt,
            params,
            body,
            span,
        }
    }

    /// 関数の定義の文：memo の入れ物を置き、配列版なら確保する（7.3）。
    pub(crate) fn fn_def(&mut self, cx: &mut FnCx, fid: FnId, out: &mut Vec<CStmt>) {
        let func = self.hir.func(fid);
        let Some(memo) = &func.memo else { return };
        let nested = func.parent.is_some();
        let ms: Vec<InstanceId> = self
            .typed
            .instances
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                i.kind == InstanceKind::Fn(fid)
                    && if nested {
                        i.parent == Some(cx.inst)
                    } else {
                        i.parent.is_none()
                    }
            })
            .map(|(k, _)| InstanceId(k as u32))
            .collect();
        if !nested && !matches!(memo, HirMemo::Array(_)) {
            return;
        }
        if !nested && !matches!(self.typed.instance(cx.inst).kind, InstanceKind::Root(_)) {
            return;
        }
        let span = self.span(func.id);
        for m in ms {
            let c = self.memo_expr(cx, m);
            if nested {
                if cx.hoisted_memo.contains(&fid) {
                    // 巻き上げた入れ物は定義の位置で空にし直す。
                    let f = if self.typed.instance(m).params.is_empty() {
                        "reset"
                    } else {
                        "clear"
                    };
                    out.push(CStmt::Expr(CExpr::MethodCall {
                        recv: Box::new(c.clone()),
                        name: f.into(),
                        args: vec![],
                    }));
                } else {
                    out.push(CStmt::Decl {
                        ty: self.memo_ty(m),
                        name: self.plan.memo_names[&m].clone(),
                        init: None,
                        konst: false,
                    });
                }
            }
            if let HirMemo::Array(sizes) = memo {
                self.use_rt(RuntimeId::Memo);
                let refs: Vec<&HirExpr> = sizes.iter().collect();
                let Some(vs) = self.operands(cx, &refs, out) else {
                    return;
                };
                let ret = self.typed.instance(m).ret.clone();
                let st = if ret == Ty::Bool {
                    CType::Named("char".into())
                } else {
                    self.cty(&ret)
                };
                let mut args = vec![c];
                args.extend(vs);
                out.push(CStmt::Expr(CExpr::Call {
                    f: format!("kp_memo_alloc{}", sizes.len()),
                    targs: vec![st],
                    args,
                    pos: Some(self.pos(span)),
                }));
            }
        }
    }

    /// `f.clear()`（7.3）：記録された全インスタンスの入れ物を空にする。
    pub(crate) fn memo_clear(&mut self, cx: &mut FnCx, e: &HirExpr) -> Lowered {
        let insts = match self.typed.callees.get(&(cx.inst, e.id)) {
            Some(CallTarget::MemoClear(v)) => v.clone(),
            _ => panic!("変換器のバグ: f.clear() の呼び出し先が無い"),
        };
        let mut pre = Vec::new();
        for m in insts {
            let c = self.memo_expr(cx, m);
            let InstanceKind::Fn(fid) = self.typed.instance(m).kind else {
                continue;
            };
            let s = match &self.hir.func(fid).memo {
                Some(HirMemo::Array(_)) => {
                    let ret = self.typed.instance(m).ret.clone();
                    let st = if ret == Ty::Bool {
                        CType::Named("char".into())
                    } else {
                        self.cty(&ret)
                    };
                    CExpr::Call {
                        f: "kp_memo_reset".into(),
                        targs: vec![st],
                        args: vec![c],
                        pos: None,
                    }
                }
                _ => CExpr::MethodCall {
                    recv: Box::new(c),
                    name: if self.typed.instance(m).params.is_empty() {
                        "reset".into()
                    } else {
                        "clear".into()
                    },
                    args: vec![],
                },
            };
            pre.push(CStmt::Expr(s));
        }
        Lowered {
            pre,
            val: Val::Unit,
        }
    }

    // ================================================================
    // 巻き上げ（7.2・3.1 の A.7）
    // ================================================================

    /// ブロックの先頭に、キャプチャが最初の代入より前に使われうる変数と memo の入れ物を宣言する。
    pub(crate) fn hoist(&mut self, cx: &mut FnCx, ss: &[HirStmt], out: &mut Vec<CStmt>) {
        for (i, s) in ss.iter().enumerate() {
            let mut decls = Vec::new();
            stmt_decls(s, &mut decls);
            for sym in decls {
                if self.plan.captured.contains(&sym)
                    && !self.plan.globals.contains_key(&sym)
                    && !cx.hoisted.contains(&sym)
                    && lift::used_before(self.hir, &self.plan.lift, ss, i, CapKey::Var(sym))
                {
                    let t = self.sym_ty(cx, sym);
                    out.push(CStmt::Decl {
                        ty: self.cty(&t),
                        name: self.var_name(cx, sym),
                        init: None,
                        konst: false,
                    });
                    cx.hoisted.insert(sym);
                }
            }
            if let HirStmtKind::Fn(fid) = s.kind
                && let f = self.hir.func(fid)
                && f.parent.is_some()
                && matches!(f.memo, Some(HirMemo::Hash))
                && lift::used_before(self.hir, &self.plan.lift, ss, i, CapKey::Memo(fid))
            {
                for (k, inst) in self.typed.instances.iter().enumerate() {
                    if inst.kind == InstanceKind::Fn(fid) && inst.parent == Some(cx.inst) {
                        let m = InstanceId(k as u32);
                        out.push(CStmt::Decl {
                            ty: self.memo_ty(m),
                            name: self.plan.memo_names[&m].clone(),
                            init: None,
                            konst: false,
                        });
                    }
                }
                cx.hoisted_memo.insert(fid);
            }
        }
    }

    // ================================================================
    // クロージャ（7.1）
    // ================================================================

    /// クロージャの構造体と `operator()`。
    pub fn build_closure(&mut self, idx: u32) -> CClosure {
        let tc = self.typed.closures[idx as usize].clone();
        let cid = tc.closure;
        let owner = tc.owner;
        let u = Owner::Closure(cid);
        let caps: Vec<SymbolId> = self.plan.lift.caps(u).to_vec();
        let names = self.local_names(u, &caps);
        let mut cx = FnCx::new(owner, names);
        let mut members = Vec::new();
        for &s in &caps {
            let t = self.cty(&self.sym_ty_in(owner, s)).cpp();
            let ptr = if self.plan.lift.writes(u, s) {
                format!("{t}*")
            } else {
                format!("const {t}*")
            };
            members.push((CType::Named(ptr), cx.names[&s].clone()));
            cx.derefs.insert(s);
        }
        for f in self.plan.lift.memo_caps(u).to_vec() {
            for m in self.memo_insts(Some(owner), f) {
                let t = self.memo_ty(m).cpp();
                members.push((
                    CType::Named(format!("{t}*")),
                    self.plan.memo_names[&m].clone(),
                ));
                cx.memo_derefs.insert(m);
            }
        }
        let cl = self.hir.closure(cid);
        let params: Vec<CParam> = cl
            .params
            .iter()
            .zip(&tc.params)
            .map(|(p, t)| CParam {
                ty: self.cty(t),
                kind: if by_value(t) || self.plan.alias.closures.contains(&cid) {
                    RefKind::Value
                } else {
                    RefKind::ConstRef
                },
                name: cx.names[&p.sym].clone(),
            })
            .collect();
        let body = match &cl.body.kind {
            HirExprKind::Block(b) => self.fn_body_block(&mut cx, b, &tc.ret),
            _ => {
                let mut body = Vec::new();
                self.tail_return(&mut cx, &cl.body, &tc.ret, &mut body);
                body
            }
        };
        let name = self.plan.closure_names[idx as usize].clone();
        CClosure {
            name: name.clone(),
            members,
            op: CFunc {
                name: format!("{name}::operator()"),
                ret: self.cty(&tc.ret),
                params,
                body,
                span: self.span(cl.id),
            },
        }
    }

    /// クロージャのリテラル：`kp_clos_1{&u_k, &u_cnt}`（デバッグ用は最後に `true`）。
    pub(crate) fn closure_new(&mut self, cx: &mut FnCx, e: &HirExpr, cid: ClosureId) -> Lowered {
        let Ty::Closure(idx) = self.ty(cx, e.id) else {
            panic!("変換器のバグ: クロージャの型が無い")
        };
        let owner = self.typed.closures[idx as usize].owner;
        let u = Owner::Closure(cid);
        let addr = |x: CExpr| CExpr::Unary("&", Box::new(x));
        let mut ptrs: Vec<CExpr> = self
            .plan
            .lift
            .caps(u)
            .iter()
            .map(|&s| addr(self.var_expr(cx, s)))
            .collect();
        for &f in self.plan.lift.memo_caps(u) {
            for m in self.memo_insts(Some(owner), f) {
                ptrs.push(addr(self.memo_expr(cx, m)));
            }
        }
        value(
            vec![],
            CExpr::ClosureNew {
                ty: CType::Named(self.plan.closure_names[idx as usize].clone()),
                ptrs,
            },
        )
    }

    /// クロージャの値の呼び出し（6.9）。呼ぶ値を先に評価し、デバッグ用は作ったものかを確かめる。
    pub(crate) fn closure_call(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        callee: Lowered,
        args: &[HirArg],
    ) -> Lowered {
        let idx = match self.typed.callees.get(&(cx.inst, e.id)) {
            Some(CallTarget::Closure(i)) => *i,
            _ => panic!("変換器のバグ: クロージャの呼び出し先が無い"),
        };
        let mut pre = callee.pre;
        let Val::Expr(f) = callee.val else {
            return never(pre);
        };
        let ct = Ty::Closure(idx);
        let f = if f.is_pure() {
            f
        } else {
            self.pure_or_temp_force(cx, f, &ct, &mut pre)
        };
        let refs: Vec<&HirExpr> = args.iter().map(|a| &a.value).collect();
        let Some(vs) = self.operands(cx, &refs, &mut pre) else {
            return never(pre);
        };
        let vs = self.detach(cx, &refs, vs, &mut pre);
        self.use_rt(RuntimeId::Clos);
        let checked = CExpr::Check {
            f: "kp_chk_init".into(),
            inner: Box::new(CExpr::Arg(0)),
            args: vec![f],
            pos: self.pos(self.span(e.id)),
        };
        let call = CExpr::Invoke {
            callee: Box::new(checked),
            args: vs,
        };
        match &self.typed.closures[idx as usize].ret {
            Ty::Unit => {
                pre.push(CStmt::Expr(call));
                Lowered {
                    pre,
                    val: Val::Unit,
                }
            }
            Ty::Never => {
                pre.push(CStmt::Expr(call));
                never(pre)
            }
            _ => value(pre, call),
        }
    }

    // ================================================================
    // testcases（7.4）
    // ================================================================

    /// `testcases` の本体の関数 `void kp_testcases_<n>()`。
    pub fn build_testcases(&mut self, inst: InstanceId) -> CFunc {
        let InstanceKind::Testcases(t) = self.typed.instance(inst).kind else {
            unreachable!()
        };
        let tc = &self.hir.testcases[t.index()];
        let mut cx = FnCx::new(inst, self.local_names(Owner::Testcases(t), &[]));
        let body = self.fn_body_block(&mut cx, &tc.body, &Ty::Unit);
        CFunc {
            name: self.plan.inst_names[inst.index()].clone().unwrap(),
            ret: CType::Void,
            params: Vec::new(),
            body,
            span: self.span(tc.id),
        }
    }

    /// `testcases { … }` の文：回数を読んで（か `n` を 1 回だけ評価して）本体の関数を呼ぶ。
    pub(crate) fn testcases_stmt(&mut self, cx: &mut FnCx, t: TcId, out: &mut Vec<CStmt>) {
        let tc = &self.hir.testcases[t.index()];
        let Some(k) = self
            .typed
            .instances
            .iter()
            .position(|i| i.kind == InstanceKind::Testcases(t))
        else {
            return;
        };
        let name = self.plan.inst_names[k].clone().unwrap();
        let tn = self.fresh(cx, "T");
        match &tc.count {
            Some(n) => {
                let l = self.expr(cx, n);
                out.extend(l.pre);
                let Val::Expr(v) = l.val else { return };
                out.push(CStmt::Decl {
                    ty: CType::I64,
                    name: tn.clone(),
                    init: Some(v),
                    konst: true,
                });
            }
            None => {
                self.use_rt(RuntimeId::In);
                out.push(CStmt::Decl {
                    ty: CType::I64,
                    name: tn.clone(),
                    init: Some(CExpr::Call {
                        f: "kp_read_int".into(),
                        targs: vec![],
                        args: vec![],
                        pos: Some(self.pos(self.span(tc.id))),
                    }),
                    konst: true,
                });
            }
        }
        let iv = self.fresh(cx, "i");
        out.push(CStmt::For {
            init: Box::new(CStmt::Decl {
                ty: CType::I64,
                name: iv.clone(),
                init: Some(CExpr::Lit(CLit::Int(0))),
                konst: false,
            }),
            cond: CExpr::Binary("<", Box::new(CExpr::var(&iv)), Box::new(CExpr::var(&tn))),
            step: CExpr::Unary("++", Box::new(CExpr::var(&iv))),
            body: vec![CStmt::Expr(CExpr::call(name, vec![]))],
        });
    }
}

/// memo（ハッシュ版）のキーの型：仮引数が 1 つならその型、2 つ以上ならタプル。
fn memo_key_ty(params: &[Ty]) -> Ty {
    if params.len() == 1 {
        params[0].clone()
    } else {
        Ty::Tuple(params.to_vec())
    }
}

/// 文が新しく宣言する変数（代入と read の左辺の名前）。
fn stmt_decls(s: &HirStmt, out: &mut Vec<SymbolId>) {
    fn place(p: &HirPlace, out: &mut Vec<SymbolId>) {
        match &p.kind {
            HirPlaceKind::Name { sym, decl: true } => out.push(*sym),
            HirPlaceKind::Tuple(ps) => ps.iter().for_each(|q| place(q, out)),
            _ => {}
        }
    }
    match &s.kind {
        HirStmtKind::Assign { lhs, .. } => lhs.iter().for_each(|p| place(p, out)),
        HirStmtKind::Read(items) => items.iter().for_each(|it| place(&it.place, out)),
        _ => {}
    }
}
