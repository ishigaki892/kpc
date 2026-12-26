//! 構造体・列挙型・利用者の関数の呼び出し・match の下げ（C++出力 6.4・6.6・6.7・6.9）。

use crate::build::{Builder, FnCx, Lowered, Val, user_name};
use crate::coll::{is_place, is_shared, never, tuple_member, value};
use crate::ir::*;
use crate::types::by_value;
use kpc_sema::hir::*;
use kpc_sema::ty::Ty;
use kpc_sema::typed::{CallTarget, InstanceId, InstanceKind};

/// match の 1 つの分岐の検査と束縛。
struct ArmTest {
    /// 検査（None は常に真）。
    cond: Option<CExpr>,
    /// 束縛の文（分岐の本体の前に置く）。
    binds: Vec<CStmt>,
}

impl Builder<'_> {
    // ================================================================
    // 利用者の関数・メソッド・演算子の呼び出し（6.9）
    // ================================================================

    /// 利用者の関数のインスタンスを呼ぶ。`recv` はメソッドの受け手（`self`）。
    /// 実引数は書かれた順（受け手が先）に評価し、名前付きの実引数と省略された既定値の写しを
    /// 仮引数の順に並べ直す。`ref` の仮引数には場所をそのまま渡す（書き込みの文脈）。
    pub(crate) fn user_call(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        inst: InstanceId,
        recv: Option<&HirExpr>,
        args: &[HirArg],
    ) -> Lowered {
        let InstanceKind::Fn(fid) = self.typed.instance(inst).kind else {
            panic!("変換器のバグ: 関数でないインスタンスの呼び出し")
        };
        let func = self.hir.func(fid);
        let np = func.params.len();
        // 書かれた順の (仮引数の番号, 式)。
        let mut order: Vec<(usize, &HirExpr)> = Vec::new();
        if let Some(r) = recv {
            order.push((0, r));
        }
        let free: Vec<usize> = (0..np).filter(|&i| !func.params[i].is_self).collect();
        let mut npos = 0;
        for a in args {
            let pi = match a.name {
                None => {
                    let pi = free[npos];
                    npos += 1;
                    pi
                }
                Some((n, _)) => free
                    .iter()
                    .copied()
                    .find(|&i| self.hir.sym(func.params[i].sym).name == n)
                    .expect("変換器のバグ: 名前付き引数の行き先が無い"),
            };
            order.push((pi, &a.value));
        }
        // 省略された既定値の写し（呼び出しごと。型推論 2.2）。
        let given: Vec<usize> = order.iter().map(|(i, _)| *i).collect();
        for pi in 0..np {
            if !given.contains(&pi) {
                let d = self
                    .typed
                    .defaults
                    .get(&(cx.inst, e.id, pi as u32))
                    .expect("変換器のバグ: 既定値の写しが無い");
                order.push((pi, d));
            }
        }
        // 下げる。`ref` の仮引数は書き込みの文脈で場所を下げる。
        let mut pre = Vec::new();
        let mut parts: Vec<(usize, Vec<CStmt>, CExpr, bool)> = Vec::new();
        for (pi, x) in &order {
            let is_ref = func.params[*pi].mode == PassMode::Ref;
            let l = if is_ref {
                self.lvalue_expr(cx, x)
            } else {
                self.expr(cx, x)
            };
            match l.val {
                Val::Expr(v) => parts.push((*pi, l.pre, v, is_ref)),
                Val::Unit => unreachable!("値なしの実引数は型推論が止める"),
                Val::Never => {
                    for (_, p, v, _) in parts {
                        let imp = !p.is_empty() || !v.is_pure();
                        pre.extend(p);
                        if imp {
                            self.discard(v, &mut pre);
                        }
                    }
                    pre.extend(l.pre);
                    return never(pre);
                }
            }
        }
        // 最後の純粋でない実引数より前の、純粋でない実引数は先に評価しておく（6.1）。
        // `ref` の実引数は値でなく参照に取る（場所を 1 回だけ評価する）。
        let last = parts
            .iter()
            .rposition(|(_, p, v, _)| !p.is_empty() || !v.is_pure());
        // 呼び出し先が元の変数を書き換えうる引数は写しを渡す（6.9）。写すのは評価した時点の値
        // なので、それより左の引数も先に評価しておく。
        let ptys = self.typed.instance(inst).params.clone();
        let copied: Vec<bool> = order
            .iter()
            .map(|(pi, x)| {
                func.params[*pi].mode == PassMode::Plain
                    && !by_value(&ptys[*pi])
                    && self.plan.alias.args.contains(&x.id)
            })
            .collect();
        let last = last.max(copied.iter().rposition(|&c| c));
        let mut slots: Vec<Option<CExpr>> = vec![None; np];
        let mut lent = Vec::new();
        for (k, (pi, p, v, is_ref)) in parts.into_iter().enumerate() {
            pre.extend(p);
            if is_ref {
                crate::coll::containers(&v, &mut lent);
            }
            let guard = copied[k] || matches!(last, Some(l) if k < l) && !self.is_stable(&v, cx);
            // 印なしの引数は読むだけなので、コレクションと ACL の型の場所は写さない（6.1）
            let v = if guard
                && !copied[k]
                && func.params[pi].mode == PassMode::Plain
                && is_shared(&ptys[pi])
                && is_place(&v)
            {
                self.borrowed(cx, v, &ptys[pi], &mut pre)
            } else if guard {
                let t = if is_ref {
                    self.fresh(cx, "r")
                } else {
                    self.fresh(cx, "t")
                };
                let ty = if is_ref {
                    CType::Named(format!("{}&", self.cty(&ptys[pi]).cpp()))
                } else {
                    self.cty(&ptys[pi])
                };
                pre.push(CStmt::Decl {
                    ty,
                    name: t.clone(),
                    init: Some(v),
                    konst: false,
                });
                CExpr::Var(t)
            } else {
                v
            };
            slots[pi] = Some(v);
        }
        let name = self.plan.inst_names[inst.index()]
            .clone()
            .expect("変換器のバグ: インスタンスの名前が無い");
        let mut all: Vec<CExpr> = slots.into_iter().map(Option::unwrap).collect();
        all.extend(self.capture_args(cx, inst));
        let call = CExpr::call(name, all);
        let l = if self.typed.instance(inst).ret == Ty::Unit {
            pre.push(CStmt::Expr(call));
            Lowered {
                pre,
                val: Val::Unit,
            }
        } else if self.typed.instance(inst).ret == Ty::Never {
            pre.push(CStmt::Expr(call));
            never(pre)
        } else {
            value(pre, call)
        };
        self.lock_refs(cx, e, lent, l)
    }

    /// 演算子とクロージャに渡す、評価済みの値 `vs`。呼び出し先が元の変数を書き換えうるものは
    /// 写しにする（6.9。利用者の関数は [`Self::user_call`] が自分でする）。
    pub(crate) fn detach(
        &mut self,
        cx: &mut FnCx,
        es: &[&HirExpr],
        vs: Vec<CExpr>,
        pre: &mut Vec<CStmt>,
    ) -> Vec<CExpr> {
        let tys: Vec<Ty> = es.iter().map(|e| self.ty_of(cx, e)).collect();
        let copied: Vec<bool> = es
            .iter()
            .zip(&tys)
            .map(|(e, t)| !by_value(t) && self.plan.alias.args.contains(&e.id))
            .collect();
        let Some(last) = copied.iter().rposition(|&c| c) else {
            return vs;
        };
        let mut out = Vec::new();
        for (k, v) in vs.into_iter().enumerate() {
            if k > last || !copied[k] && self.is_stable(&v, cx) {
                out.push(v);
                continue;
            }
            let t = self.fresh(cx, "t");
            pre.push(CStmt::Decl {
                ty: self.cty(&tys[k]),
                name: t.clone(),
                init: Some(v),
                konst: false,
            });
            out.push(CExpr::Var(t));
        }
        out
    }

    /// 式の位置に記録された利用者の演算子（構造体の `+` など）の呼び出し先。
    pub(crate) fn user_op(&self, cx: &FnCx, id: NodeId) -> Option<InstanceId> {
        match self.typed.callees.get(&(cx.inst, id)) {
            Some(CallTarget::User { inst, .. }) => Some(*inst),
            _ => None,
        }
    }

    /// 演算子のインスタンスを、評価済みの被演算子で呼ぶ。
    pub(crate) fn op_call_expr(&self, inst: InstanceId, args: Vec<CExpr>) -> CExpr {
        let name = self.plan.inst_names[inst.index()]
            .clone()
            .expect("変換器のバグ: 演算子のインスタンスの名前が無い");
        CExpr::call(name, args)
    }

    // ================================================================
    // 構造体・列挙型の式（6.7）
    // ================================================================

    /// `P(a, b)`：集成体の初期化 `u_P{a, b}`（要素は左から右に評価される）。
    pub(crate) fn struct_new(&mut self, cx: &mut FnCx, e: &HirExpr, args: &[HirArg]) -> Lowered {
        let mut pre = Vec::new();
        let parts = args.iter().map(|a| self.part(cx, &a.value)).collect();
        let Some(vs) = self.sequence(cx, parts, &mut pre, true) else {
            return never(pre);
        };
        let ty = self.cty(&self.ty(cx, e.id));
        value(pre, CExpr::Init { ty, elems: vs })
    }

    /// `P { y: e1, x: e2 }`：書かれた順に評価し、フィールドの定義順に並べて `u_P{…}` にする。
    pub(crate) fn struct_lit(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        sid: StructId,
        fields: &[(kpc_base::Sym, kpc_base::Span, HirExpr)],
    ) -> Lowered {
        let st = &self.hir.structs[sid.index()];
        let mut pre = Vec::new();
        let parts: Vec<(Lowered, Ty)> = fields.iter().map(|(_, _, x)| self.part(cx, x)).collect();
        // 並べ替えるので、純粋でない値は最後の 1 つも含めて先に評価する。
        let Some(vs) = self.sequence(cx, parts, &mut pre, true) else {
            return never(pre);
        };
        let mut vs: Vec<CExpr> = vs
            .into_iter()
            .zip(fields)
            .map(|(v, (_, _, x))| {
                if v.is_pure() {
                    v
                } else {
                    let t = self.ty_of(cx, x);
                    self.pure_or_temp_force(cx, v, &t, &mut pre)
                }
            })
            .collect();
        let mut slots: Vec<Option<CExpr>> = vec![None; st.fields.len()];
        for (n, _, _) in fields.iter().rev() {
            let k = st
                .fields
                .iter()
                .position(|f| f.name == *n)
                .expect("変換器のバグ: フィールドが無い");
            slots[k] = vs.pop();
        }
        let ty = self.cty(&self.ty(cx, e.id));
        value(
            pre,
            CExpr::Init {
                ty,
                elems: slots
                    .into_iter()
                    .map(|s| s.expect("変換器のバグ: フィールドの値が無い"))
                    .collect(),
            },
        )
    }

    /// `p.x`（読み取り）。
    pub(crate) fn field(&mut self, cx: &mut FnCx, base: &HirExpr, name: kpc_base::Sym) -> Lowered {
        let l = self.expr(cx, base);
        match l.val {
            Val::Expr(v) => value(
                l.pre,
                CExpr::Member(Box::new(v), user_name(self.interner.resolve(name))),
            ),
            _ => l,
        }
    }

    /// 列挙子 `Dir::U` → `u_Dir::u_U`。
    pub(crate) fn variant(&self, eid: EnumId, index: u32) -> CExpr {
        let en = &self.hir.enums[eid.index()];
        let v = self.interner.resolve(en.variants[index as usize].0);
        CExpr::Lit(CLit::Named(format!(
            "{}::{}",
            self.plan.enum_names[eid.index()],
            user_name(v)
        )))
    }

    // ================================================================
    // match（6.6）
    // ================================================================

    pub(crate) fn match_expr(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        scrut: &HirExpr,
        arms: &[HirArm],
    ) -> Lowered {
        let ty = self.ty(cx, e.id);
        let as_value = e.value && !matches!(ty, Ty::Unit | Ty::Never);
        let l = self.expr(cx, scrut);
        let mut pre = l.pre;
        let Val::Expr(sv) = l.val else {
            return Lowered { pre, val: l.val };
        };
        let st = self.ty_of(cx, scrut);
        // 対象は `const T& kp_s1 = e;` に取る（右辺値なら寿命が延びる）。
        let s = self.fresh(cx, "s");
        pre.push(CStmt::Decl {
            ty: CType::Named(format!("const {}&", self.cty(&st).cpp())),
            name: s.clone(),
            init: Some(sv),
            konst: false,
        });
        let sx = CExpr::Var(s);
        let slot = if as_value {
            let t = self.fresh(cx, "v");
            pre.push(CStmt::Decl {
                ty: self.cty(&ty),
                name: t.clone(),
                init: None,
                konst: false,
            });
            Some(t)
        } else {
            None
        };
        let unreachable = CStmt::Unreachable(self.pos(self.span(e.id)));
        let exhaustive_tail = as_value || matches!(st, Ty::Enum(_));
        if arms.iter().any(|a| a.guard.is_some()) {
            // ガードがあれば分岐ごとに `if (検査) { 束縛; if (ガード) { 本体; goto kp_m1; } }`。
            cx.label += 1;
            let label = format!("kp_m{}", cx.label);
            let mut block = Vec::new();
            let mut closed = false;
            for arm in arms {
                let test = self.arm_test(cx, &arm.pat, &sx, &st);
                let mut inner = test.binds;
                let mut body = self.arm_body(cx, &arm.body, slot.as_deref());
                body.push(CStmt::Goto(label.clone()));
                match &arm.guard {
                    Some(g) => {
                        let (gp, gc) = self.cond(cx, g);
                        inner.extend(gp);
                        if let Some(c) = gc {
                            inner.push(CStmt::If {
                                cond: c,
                                then: body,
                                els: vec![],
                            });
                        }
                    }
                    None => inner.extend(body),
                }
                match test.cond {
                    Some(c) => block.push(CStmt::If {
                        cond: c,
                        then: inner,
                        els: vec![],
                    }),
                    None => {
                        let irrefutable = arm.guard.is_none();
                        block.push(CStmt::Block(inner));
                        if irrefutable {
                            closed = true;
                            break;
                        }
                    }
                }
            }
            if !closed && exhaustive_tail {
                block.push(unreachable);
            }
            pre.push(CStmt::Block(block));
            pre.push(CStmt::Label(label));
        } else {
            // ガードが無ければ `if … else if … else` の連鎖。
            let mut tests = Vec::new();
            for arm in arms {
                let test = self.arm_test(cx, &arm.pat, &sx, &st);
                let mut then = test.binds;
                then.extend(self.arm_body(cx, &arm.body, slot.as_deref()));
                let stop = test.cond.is_none();
                tests.push((test.cond, then));
                if stop {
                    break;
                }
            }
            let mut els: Vec<CStmt> = match tests.last() {
                Some((None, _)) => tests.pop().unwrap().1,
                _ if exhaustive_tail => vec![unreachable],
                _ => vec![],
            };
            while let Some((c, then)) = tests.pop() {
                els = vec![CStmt::If {
                    cond: c.expect("常に真の分岐は最後"),
                    then,
                    els,
                }];
            }
            pre.extend(els);
        }
        match slot {
            Some(t) => value(pre, CExpr::Var(t)),
            None if ty == Ty::Never => never(pre),
            None => Lowered {
                pre,
                val: Val::Unit,
            },
        }
    }

    /// 分岐の本体（値の match なら値の一時変数に代入する）。
    fn arm_body(&mut self, cx: &mut FnCx, body: &HirExpr, slot: Option<&str>) -> Vec<CStmt> {
        match slot {
            Some(t) => self.branch_assign(cx, body, t),
            None => match &body.kind {
                HirExprKind::Block(b) => self.block_stmts(cx, b),
                _ => {
                    let l = self.expr(cx, body);
                    let mut out = l.pre;
                    if let Val::Expr(v) = l.val {
                        self.discard(v, &mut out);
                    }
                    out
                }
            },
        }
    }

    /// パターンの検査と束縛。`|` の候補が束縛を持てば、変数を先に既定値で宣言し、
    /// 当たった候補を確かめ直して代入する。
    fn arm_test(&mut self, cx: &mut FnCx, p: &HirPat, s: &CExpr, t: &Ty) -> ArmTest {
        let cond = self.pat_cond(p, s, t);
        let mut binds = Vec::new();
        if or_binds(p) {
            // 変数を束縛する `|` が（入れ子のどこかに）あれば、変数を先に既定値で宣言し、
            // 候補ごとに `if (検査) { 代入 } else …` で代入する（カンマ演算子を出さない）。
            let mut syms = Vec::new();
            pat_syms(p, &mut syms);
            for sym in &syms {
                binds.push(CStmt::Decl {
                    ty: self.cty(&self.sym_ty(cx, *sym)),
                    name: self.var_name(cx, *sym),
                    init: None,
                    konst: false,
                });
            }
            binds.extend(self.bind_stmts(cx, p, s, t));
        } else {
            let mut acc = Vec::new();
            pat_bindings(p, s, t, &mut acc);
            for (sym, x) in acc {
                binds.push(CStmt::Decl {
                    ty: self.cty(&self.sym_ty(cx, sym)),
                    name: self.var_name(cx, sym),
                    init: Some(x),
                    konst: false,
                });
            }
        }
        ArmTest { cond, binds }
    }

    /// 当てはまったと分かっているパターンの変数への代入（宣言は済んでいる）。`s` は純粋。
    fn bind_stmts(&mut self, cx: &FnCx, p: &HirPat, s: &CExpr, t: &Ty) -> Vec<CStmt> {
        match &p.kind {
            HirPatKind::Bind(sym) => vec![CStmt::Expr(CExpr::Binary(
                "=",
                Box::new(CExpr::Var(self.var_name(cx, *sym))),
                Box::new(s.clone()),
            ))],
            HirPatKind::Tuple(ps) => {
                let Ty::Tuple(ts) = t else { return Vec::new() };
                let mut out = Vec::new();
                for (i, (q, et)) in ps.iter().zip(ts).enumerate() {
                    let m = tuple_member(s.clone(), i, ts.len());
                    out.extend(self.bind_stmts(cx, q, &m, et));
                }
                out
            }
            HirPatKind::Or(alts) if alts.iter().any(pat_binds_any) => {
                // 候補を後ろから組む（最後の候補は検査を省く）。
                let mut chain: Vec<CStmt> = Vec::new();
                for (i, alt) in alts.iter().enumerate().rev() {
                    let assigns = self.bind_stmts(cx, alt, s, t);
                    let c = if i + 1 == alts.len() {
                        None
                    } else {
                        self.pat_cond(alt, s, t)
                    };
                    chain = match c {
                        None => assigns,
                        Some(c) => vec![CStmt::If {
                            cond: c,
                            then: assigns,
                            els: chain,
                        }],
                    };
                }
                chain
            }
            _ => Vec::new(),
        }
    }

    /// パターンの検査の式（None は常に真）。`s` は純粋。
    fn pat_cond(&mut self, p: &HirPat, s: &CExpr, t: &Ty) -> Option<CExpr> {
        let uc = |e: CExpr| CExpr::Cast(CType::UChar, Box::new(e));
        let eq = |a: CExpr, b: CExpr| CExpr::Binary("==", Box::new(a), Box::new(b));
        match &p.kind {
            HirPatKind::Bind(_) | HirPatKind::Wild => None,
            HirPatKind::Int(v) => {
                let lit = self.int_lit(v.unsigned_abs(), *v < 0, t);
                Some(eq(s.clone(), lit))
            }
            HirPatKind::Char(c) => Some(eq(uc(s.clone()), CExpr::Lit(CLit::Int(*c as i64)))),
            HirPatKind::Str(id) => Some(eq(
                s.clone(),
                CExpr::Lit(CLit::Str(self.strs.get(*id).to_vec())),
            )),
            HirPatKind::Bool(true) => Some(s.clone()),
            HirPatKind::Bool(false) => Some(CExpr::Unary("!", Box::new(s.clone()))),
            HirPatKind::Range { lo, hi, inclusive } => {
                let (x, l, h) = match (lo, hi) {
                    (RangeLit::Char(a), RangeLit::Char(b)) => (
                        uc(s.clone()),
                        CExpr::Lit(CLit::Int(*a as i64)),
                        CExpr::Lit(CLit::Int(*b as i64)),
                    ),
                    (RangeLit::Int(a), RangeLit::Int(b)) => (
                        s.clone(),
                        self.int_lit(a.unsigned_abs(), *a < 0, t),
                        self.int_lit(b.unsigned_abs(), *b < 0, t),
                    ),
                    _ => panic!("変換器のバグ: 範囲のパターンの端の種類が違う"),
                };
                let upper = if *inclusive { "<=" } else { "<" };
                Some(CExpr::Binary(
                    "&&",
                    Box::new(CExpr::Binary("<=", Box::new(l), Box::new(x.clone()))),
                    Box::new(CExpr::Binary(upper, Box::new(x), Box::new(h))),
                ))
            }
            HirPatKind::Tuple(ps) => {
                let Ty::Tuple(ts) = t else {
                    panic!("変換器のバグ: タプルでない {t} のタプルのパターン")
                };
                let mut acc: Option<CExpr> = None;
                for (i, (q, et)) in ps.iter().zip(ts).enumerate() {
                    let m = tuple_member(s.clone(), i, ts.len());
                    if let Some(c) = self.pat_cond(q, &m, et) {
                        acc = Some(match acc {
                            None => c,
                            Some(a) => CExpr::Binary("&&", Box::new(a), Box::new(c)),
                        });
                    }
                }
                acc
            }
            HirPatKind::Variant { enum_id, index } => {
                Some(eq(s.clone(), self.variant(*enum_id, *index)))
            }
            HirPatKind::Or(alts) => {
                let mut acc: Option<CExpr> = None;
                for a in alts {
                    let c = self.pat_cond(a, s, t)?;
                    acc = Some(match acc {
                        None => c,
                        Some(x) => CExpr::Binary("||", Box::new(x), Box::new(c)),
                    });
                }
                acc
            }
        }
    }
}

/// 変数を束縛する `|` を（入れ子のどこかに）含むか。
fn or_binds(p: &HirPat) -> bool {
    match &p.kind {
        HirPatKind::Or(alts) => alts.iter().any(|a| pat_binds_any(a) || or_binds(a)),
        HirPatKind::Tuple(ps) => ps.iter().any(or_binds),
        _ => false,
    }
}

/// パターンが変数を束縛するか。
fn pat_binds_any(p: &HirPat) -> bool {
    match &p.kind {
        HirPatKind::Bind(_) => true,
        HirPatKind::Tuple(ps) | HirPatKind::Or(ps) => ps.iter().any(pat_binds_any),
        _ => false,
    }
}

/// パターンが束縛するシンボル（出てくる順）。
fn pat_syms(p: &HirPat, out: &mut Vec<SymbolId>) {
    match &p.kind {
        HirPatKind::Bind(s) => out.push(*s),
        HirPatKind::Tuple(ps) => ps.iter().for_each(|q| pat_syms(q, out)),
        HirPatKind::Or(ps) => {
            if let Some(q) = ps.first() {
                pat_syms(q, out);
            }
        }
        _ => {}
    }
}

/// パターンが束縛する変数と、その値の式（`s` の要素をたどる）。
fn pat_bindings(p: &HirPat, s: &CExpr, t: &Ty, out: &mut Vec<(SymbolId, CExpr)>) {
    match &p.kind {
        HirPatKind::Bind(sym) => out.push((*sym, s.clone())),
        HirPatKind::Tuple(ps) => {
            let Ty::Tuple(ts) = t else { return };
            for (i, (q, et)) in ps.iter().zip(ts).enumerate() {
                pat_bindings(q, &tuple_member(s.clone(), i, ts.len()), et, out);
            }
        }
        HirPatKind::Or(alts) => {
            if let Some(a) = alts.first() {
                pat_bindings(a, s, t, out);
            }
        }
        _ => {}
    }
}
