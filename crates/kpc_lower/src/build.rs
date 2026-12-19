//! 段階 A（計画と名前）と段階 B（C++ IR を作る）。C++出力 3.1・3.2・5・6 章。
//!
//! 式は「前置きの文の列＋値の式」に下げる（6.1）。評価の順番は Rust と同じ（被演算子・
//! 実引数は左から右、代入は右辺が先）で、C++ で順番が決まっていない所は一時変数で守る。

use crate::ir::*;
use kpc_base::{Interner, SourceFile, Span, StrTable};
use kpc_sema::hir::*;
use kpc_sema::ty::Ty;
use kpc_sema::typed::{CallTarget, InstanceId, InstanceKind, OpMark, TypedHir};
use std::collections::{BTreeSet, HashMap};

/// `<sys/types.h>` が定義していて衝突する名前（C++出力 5.1）。
const AVOID: &[&str] = &[
    "u_char",
    "u_short",
    "u_int",
    "u_long",
    "u_quad_t",
    "u_int8_t",
    "u_int16_t",
    "u_int32_t",
    "u_int64_t",
];

pub fn user_name(base: &str) -> String {
    let n = format!("u_{base}");
    if AVOID.contains(&n.as_str()) {
        n + "_"
    } else {
        n
    }
}

pub fn ctype(t: &Ty) -> CType {
    match t {
        Ty::Int => CType::I64,
        Ty::I128 => CType::I128,
        Ty::Float => CType::F64,
        Ty::F80 => CType::F80,
        Ty::Bool => CType::Bool,
        Ty::Char => CType::Char,
        Ty::Str => CType::Str,
        Ty::Range => CType::Range,
        Ty::Unit => CType::Void,
        Ty::Tuple(ts) if ts.len() == 2 => {
            CType::Pair(Box::new(ctype(&ts[0])), Box::new(ctype(&ts[1])))
        }
        Ty::Tuple(ts) => CType::Tuple(ts.iter().map(ctype).collect()),
        Ty::Vec(e) => match **e {
            Ty::Bool => CType::Vec(Box::new(CType::Char)),
            _ => CType::Vec(Box::new(ctype(e))),
        },
        Ty::Never | Ty::Error => panic!("変換器のバグ: C++ の型にならない型 {t}"),
        // 下げを広げるまで（実装の順番 8）は、ドライバの事前の確かめで止める。
        _ => panic!("変換器のバグ: 下げが未対応の型 {t}"),
    }
}

/// 段階 A の計画（最上位の名前を確定させる）。
pub struct Plan {
    /// InstanceId → C++ の関数名（根は None）。
    pub inst_names: Vec<Option<String>>,
    /// グローバル変数の名前。
    pub globals: HashMap<SymbolId, String>,
    /// 最上位の名前の集合（関数の中の名前はこれを避ける）。
    pub top_names: BTreeSet<String>,
}

pub fn plan(hir: &Hir, typed: &TypedHir, interner: &Interner) -> Plan {
    let mut top_names = BTreeSet::new();
    let take = |base: String, top: &mut BTreeSet<String>| -> String {
        // 5.4 の衝突のパス：後から来た方に `_2`・`_3` を足す。
        if top.insert(base.clone()) {
            return base;
        }
        let mut k = 2;
        loop {
            let n = format!("{base}_{k}");
            if top.insert(n.clone()) {
                return n;
            }
            k += 1;
        }
    };
    let mut inst_names = Vec::new();
    for inst in &typed.instances {
        match inst.kind {
            InstanceKind::Root(_) | InstanceKind::Testcases(_) => inst_names.push(None),
            InstanceKind::Fn(f) => {
                let mut base = user_name(interner.resolve(hir.func(f).name));
                for k in &inst.key {
                    base.push('_');
                    base.push_str(&k.mangle(hir, interner));
                }
                if inst.serial > 0 {
                    base.push_str(&format!("_{}", inst.serial + 1));
                }
                inst_names.push(Some(take(base, &mut top_names)));
            }
        }
    }
    let mut globals = HashMap::new();
    let mut gsyms: Vec<SymbolId> = typed.global_types.keys().copied().collect();
    gsyms.sort();
    for s in gsyms {
        if let SymbolKind::TopVar { global: true } = hir.sym(s).kind {
            let base = user_name(interner.resolve(hir.sym(s).name));
            globals.insert(s, take(base, &mut top_names));
        }
    }
    Plan {
        inst_names,
        globals,
        top_names,
    }
}

pub struct Builder<'a> {
    pub hir: &'a Hir,
    pub typed: &'a TypedHir,
    pub interner: &'a Interner,
    pub strs: &'a StrTable,
    pub src: &'a SourceFile,
    pub plan: &'a Plan,
    pub runtime: BTreeSet<RuntimeId>,
}

/// 下げた式の値（6.1）。
pub enum Val {
    Expr(CExpr),
    Unit,
    Never,
}

pub struct Lowered {
    pub pre: Vec<CStmt>,
    pub val: Val,
}

#[derive(Clone)]
struct LoopCx {
    id: NodeId,
    /// このループの本体を囲む C++ のループの深さ。
    depth: usize,
    brk: Option<String>,
    cont: Option<String>,
}

/// C++ の関数 1 つを下げる間の状態。
struct FnCx {
    inst: InstanceId,
    names: HashMap<SymbolId, String>,
    temp: u32,
    label: u32,
    loops: Vec<LoopCx>,
    /// 今いる C++ のループの深さ。
    depth: usize,
}

impl<'a> Builder<'a> {
    pub fn pos(&self, span: Span) -> Pos {
        let lc = self.src.line_col(span.lo);
        Pos {
            line: lc.line,
            col: lc.col,
        }
    }

    fn use_rt(&mut self, id: RuntimeId) {
        self.runtime.insert(id);
    }

    /// C++ の関数の中のローカルの名前を付ける（5.2）。
    fn local_names(&self, owner: Owner) -> HashMap<SymbolId, String> {
        let mut syms: Vec<SymbolId> = (0..self.hir.symbols.len() as u32)
            .map(SymbolId)
            .filter(|s| {
                let sym = self.hir.sym(*s);
                sym.owner == owner
                    && !matches!(
                        sym.kind,
                        SymbolKind::Fn(_) | SymbolKind::TopVar { global: true }
                    )
            })
            .collect();
        syms.sort_by_key(|s| (self.hir.sym(*s).decl.lo, *s));
        let mut count: HashMap<String, u32> = HashMap::new();
        for s in &syms {
            *count
                .entry(user_name(self.interner.resolve(self.hir.sym(*s).name)))
                .or_default() += 1;
        }
        let mut next: HashMap<String, u32> = HashMap::new();
        let mut out = HashMap::new();
        for s in syms {
            let base = user_name(self.interner.resolve(self.hir.sym(s).name));
            let n = if count[&base] > 1 || self.plan.top_names.contains(&base) {
                let k = next.entry(base.clone()).or_insert(0);
                *k += 1;
                format!("{base}_{k}")
            } else {
                base
            };
            out.insert(s, n);
        }
        out
    }

    fn sym_ty(&self, cx: &FnCx, s: SymbolId) -> Ty {
        self.typed.sym_ty(cx.inst, s).clone()
    }

    fn ty(&self, cx: &FnCx, id: NodeId) -> Ty {
        self.typed.expr_ty(cx.inst, id).clone()
    }

    fn var_name(&self, cx: &FnCx, s: SymbolId) -> String {
        if let Some(n) = self.plan.globals.get(&s) {
            return n.clone();
        }
        cx.names
            .get(&s)
            .cloned()
            .unwrap_or_else(|| panic!("変換器のバグ: 名前の無いシンボル {s:?}"))
    }

    fn fresh(&self, cx: &mut FnCx, kind: &str) -> String {
        cx.temp += 1;
        format!("kp_{kind}{}", cx.temp)
    }

    // ================================================================
    // 関数と main
    // ================================================================

    pub fn build_fn(&mut self, inst: InstanceId) -> CFunc {
        let i = self.typed.instance(inst);
        let InstanceKind::Fn(fid) = i.kind else {
            unreachable!()
        };
        let f = self.hir.func(fid);
        let mut cx = FnCx {
            inst,
            names: self.local_names(Owner::Fn(fid)),
            temp: 0,
            label: 0,
            loops: Vec::new(),
            depth: 0,
        };
        let params = f
            .params
            .iter()
            .zip(&i.params)
            .map(|(p, t)| CParam {
                ty: ctype(t),
                kind: match p.mode {
                    PassMode::Plain => RefKind::ConstRef,
                    PassMode::Mut => RefKind::Value,
                    PassMode::Ref => RefKind::Ref,
                },
                name: cx.names[&p.sym].clone(),
            })
            .collect();
        let ret_ty = i.ret.clone();
        let mut body = Vec::new();
        self.stmts(&mut cx, &f.body.stmts, &mut body);
        match &f.body.tail {
            Some(t) => {
                body.push(CStmt::Line(self.hir.span(t.id)));
                let l = self.expr(&mut cx, t);
                body.extend(l.pre);
                match l.val {
                    Val::Expr(e) if ret_ty != Ty::Unit => body.push(CStmt::Return(Some(e))),
                    Val::Expr(e) => self.discard(e, &mut body),
                    Val::Unit => {}
                    Val::Never => {}
                }
                if ret_ty != Ty::Unit && matches!(self.ty(&cx, t.id), Ty::Never) {
                    body.push(CStmt::Unreachable(self.pos(self.hir.span(f.body.id))));
                }
            }
            None => {
                if ret_ty != Ty::Unit {
                    body.push(CStmt::Unreachable(self.pos(self.hir.span(f.body.id))));
                }
            }
        }
        CFunc {
            name: self.plan.inst_names[inst.index()].clone().unwrap(),
            ret: ctype(&ret_ty),
            params,
            body,
            span: self.hir.span(f.id),
        }
    }

    pub fn build_main(&mut self, root: InstanceId) -> Vec<CStmt> {
        let mut cx = FnCx {
            inst: root,
            names: self.local_names(Owner::Top),
            temp: 0,
            label: 0,
            loops: Vec::new(),
            depth: 0,
        };
        let mut out = Vec::new();
        self.stmts(&mut cx, &self.hir.top, &mut out);
        // 利用者の `fn main` があれば最後に呼ぶ（C++出力 7.5）。
        if let Some((i, _)) = self
            .hir
            .fns
            .iter()
            .enumerate()
            .find(|(_, f)| self.interner.resolve(f.name) == "main" && f.params.is_empty())
            && let Some(inst) = self.typed.instance_of_fn(FnId(i as u32))
        {
            let name = self.plan.inst_names[inst.index()].clone().unwrap();
            out.push(CStmt::Expr(CExpr::call(name, vec![])));
        }
        out
    }

    // ================================================================
    // 文
    // ================================================================

    fn stmts(&mut self, cx: &mut FnCx, ss: &[HirStmt], out: &mut Vec<CStmt>) {
        for s in ss {
            out.push(CStmt::Line(self.hir.span(s.id)));
            self.stmt(cx, s, out);
        }
    }

    /// 値を捨てる。呼び出しはそのまま文に、それ以外の純粋でない式は `(void)` で文にする。
    fn discard(&self, e: CExpr, out: &mut Vec<CStmt>) {
        match e {
            CExpr::Call { .. } => out.push(CStmt::Expr(e)),
            e if e.is_pure() && !matches!(e, CExpr::Check { .. }) => {}
            e => out.push(CStmt::Expr(CExpr::Cast(CType::Void, Box::new(e)))),
        }
    }

    fn stmt(&mut self, cx: &mut FnCx, s: &HirStmt, out: &mut Vec<CStmt>) {
        match &s.kind {
            HirStmtKind::Expr(e) => {
                let l = self.expr(cx, e);
                out.extend(l.pre);
                if let Val::Expr(v) = l.val {
                    self.discard(v, out);
                }
            }
            HirStmtKind::Assign { lhs, rhs, .. } if lhs.len() == 1 => {
                let l = self.expr(cx, &rhs[0]);
                out.extend(l.pre);
                match l.val {
                    Val::Expr(v) => self.assign(cx, &lhs[0], v, out),
                    Val::Unit => unreachable!("値なしの代入は型推論が止める"),
                    Val::Never => {}
                }
            }
            HirStmtKind::Assign { lhs, rhs, .. } => self.multi_assign(cx, lhs, rhs, out),
            HirStmtKind::Compound { op, lhs, rhs } => self.compound(cx, s, *op, lhs, rhs, out),
            HirStmtKind::Read(items) => {
                for it in items {
                    let (f, rt) = match it.ty.kind {
                        HirReadTypeKind::Int => ("kp_read_int", Ty::Int),
                        HirReadTypeKind::Int1 => ("kp_read_int1", Ty::Int),
                        HirReadTypeKind::I128 => ("kp_read_i128", Ty::I128),
                        HirReadTypeKind::Float => ("kp_read_float", Ty::Float),
                        HirReadTypeKind::F80 => ("kp_read_f80", Ty::F80),
                        HirReadTypeKind::Str => ("kp_read_str", Ty::Str),
                        HirReadTypeKind::Char => ("kp_read_char", Ty::Char),
                        HirReadTypeKind::Line => ("kp_read_line", Ty::Str),
                        _ => unreachable!("型推論が未実装として止める"),
                    };
                    self.use_rt(RuntimeId::In);
                    let call = CExpr::Call {
                        f: f.into(),
                        targs: vec![],
                        args: vec![],
                        pos: Some(self.pos(self.hir.span(it.id))),
                    };
                    let v = self.coerce(cx, it.ty.id, call, &rt);
                    self.assign(cx, &it.place, v, out);
                }
            }
            _ => unreachable!("変換器のバグ: 型推論が未実装として止めるはずの構文"),
        }
    }

    /// 値 `v` を左辺へ入れる。新しい変数なら宣言する。
    fn assign(&mut self, cx: &mut FnCx, p: &HirPlace, v: CExpr, out: &mut Vec<CStmt>) {
        match &p.kind {
            HirPlaceKind::Name { sym, decl } => {
                let name = self.var_name(cx, *sym);
                let is_global = self.plan.globals.contains_key(sym);
                if *decl && !is_global {
                    let ty = ctype(&self.sym_ty(cx, *sym));
                    out.push(CStmt::Decl {
                        ty,
                        name,
                        init: Some(v),
                        konst: false,
                    });
                } else {
                    out.push(CStmt::Expr(CExpr::Binary(
                        "=",
                        Box::new(CExpr::Var(name)),
                        Box::new(v),
                    )));
                }
            }
            HirPlaceKind::Wild => self.discard(v, out),
            _ => unreachable!("変換器のバグ: 型推論が未実装として止めるはずの構文"),
        }
    }

    /// 複数代入（6.4）。入れ替えだけの形は `std::swap` の列、それ以外は一時変数。
    fn multi_assign(
        &mut self,
        cx: &mut FnCx,
        lhs: &[HirPlace],
        rhs: &[HirExpr],
        out: &mut Vec<CStmt>,
    ) {
        // 1. 入れ替えだけの形
        let lsyms: Vec<Option<SymbolId>> = lhs
            .iter()
            .map(|p| match p.kind {
                HirPlaceKind::Name { sym, decl: false } => Some(sym),
                _ => None,
            })
            .collect();
        let rsyms: Vec<Option<SymbolId>> = rhs
            .iter()
            .map(|e| match e.kind {
                HirExprKind::Var(s) if self.typed.coercion(cx.inst, e.id).is_none() => Some(s),
                _ => None,
            })
            .collect();
        if lsyms.iter().all(Option::is_some) && rsyms.iter().all(Option::is_some) {
            let ls: Vec<SymbolId> = lsyms.into_iter().flatten().collect();
            let rs: Vec<SymbolId> = rsyms.into_iter().flatten().collect();
            let distinct: BTreeSet<SymbolId> = ls.iter().copied().collect();
            let mut sorted_l = ls.clone();
            sorted_l.sort();
            let mut sorted_r = rs.clone();
            sorted_r.sort();
            let same_ty = ls
                .iter()
                .all(|s| ctype(&self.sym_ty(cx, *s)) == ctype(&self.sym_ty(cx, ls[0])));
            if distinct.len() == ls.len() && sorted_l == sorted_r && same_ty {
                // 位置 i に rs[i] の値を入れる置換を、互換の列にする。
                let mut cur: Vec<SymbolId> = ls.clone(); // cur[i] = 今 i の場所にある元の値
                for i in 0..ls.len() {
                    if cur[i] == rs[i] {
                        continue;
                    }
                    let j = (i + 1..ls.len()).find(|&j| cur[j] == rs[i]).unwrap();
                    let a = self.var_name(cx, ls[i]);
                    let b = self.var_name(cx, ls[j]);
                    out.push(CStmt::Expr(CExpr::call(
                        "std::swap",
                        vec![CExpr::Var(a), CExpr::Var(b)],
                    )));
                    cur.swap(i, j);
                }
                return;
            }
        }
        // 2. それ以外：右辺を左から一時変数へ、その後で左辺に左から代入する。
        let mut temps = Vec::new();
        for e in rhs {
            let l = self.expr(cx, e);
            out.extend(l.pre);
            match l.val {
                Val::Expr(v) => {
                    let t = self.fresh(cx, "t");
                    out.push(CStmt::Decl {
                        ty: ctype(&self.ty(cx, e.id).clone()),
                        name: t.clone(),
                        init: Some(v),
                        konst: false,
                    });
                    temps.push(t);
                }
                Val::Unit => unreachable!(),
                Val::Never => return,
            }
        }
        for (p, t) in lhs.iter().zip(temps) {
            let v = if ctype_of_place(self, cx, p).is_some_and(|c| !c.is_small()) {
                CExpr::call("std::move", vec![CExpr::Var(t)])
            } else {
                CExpr::Var(t)
            };
            self.assign(cx, p, v, out);
        }

        fn ctype_of_place(b: &Builder, cx: &FnCx, p: &HirPlace) -> Option<CType> {
            match p.kind {
                HirPlaceKind::Name { sym, .. } => Some(ctype(&b.sym_ty(cx, sym))),
                HirPlaceKind::Wild => None,
                _ => unreachable!("型推論が未実装として止める"),
            }
        }
    }

    fn compound(
        &mut self,
        cx: &mut FnCx,
        s: &HirStmt,
        op: kpc_syntax::ast::CompoundOp,
        lhs: &HirPlace,
        rhs: &HirExpr,
        out: &mut Vec<CStmt>,
    ) {
        use kpc_syntax::ast::CompoundOp as C;
        let HirPlaceKind::Name { sym, .. } = lhs.kind else {
            unreachable!("複合代入の左辺は名前")
        };
        let l = self.expr(cx, rhs);
        out.extend(l.pre);
        let Val::Expr(mut rv) = l.val else { return };
        // 右辺が純粋でなければ、場所より先に一時変数へ評価する（6.4）。
        if !rv.is_pure() {
            let t = self.fresh(cx, "t");
            out.push(CStmt::Decl {
                ty: ctype(&self.ty(cx, rhs.id)),
                name: t.clone(),
                init: Some(rv),
                konst: false,
            });
            rv = CExpr::Var(t);
        }
        let name = self.var_name(cx, sym);
        let place_ty = self.sym_ty(cx, sym);
        let out_ty = self.ty(cx, s.id);
        let lv = self.coerce(cx, lhs.id, CExpr::Var(name.clone()), &place_ty);
        let bop = match op {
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
            C::Min | C::Max => unreachable!(),
        };
        let v = self.arith(cx, bop, s.id, &out_ty, lv, rv, self.hir.span(s.id));
        let v = self.coerce(cx, s.id, v, &out_ty);
        out.push(CStmt::Expr(CExpr::Binary(
            "=",
            Box::new(CExpr::Var(name)),
            Box::new(v),
        )));
    }

    // ================================================================
    // 式
    // ================================================================

    /// 型推論が付けた型変換を入れる（6.3）。
    fn coerce(&self, cx: &FnCx, id: NodeId, e: CExpr, _from: &Ty) -> CExpr {
        match self.typed.coercion(cx.inst, id) {
            Some((_, to)) => CExpr::Cast(ctype(to), Box::new(e)),
            None => e,
        }
    }

    fn val(e: CExpr) -> Lowered {
        Lowered {
            pre: Vec::new(),
            val: Val::Expr(e),
        }
    }

    /// 一時変数にしなくてよい純粋な式か（リテラル・読み取り専用の引数・`for` の変数だけを読む）。
    fn is_stable(&self, e: &CExpr, cx: &FnCx) -> bool {
        match e {
            CExpr::Lit(_) | CExpr::Raw(_) => true,
            CExpr::Var(n) => {
                cx.names.iter().any(|(s, name)| {
                    name == n
                        && matches!(
                            self.hir.sym(*s).kind,
                            SymbolKind::Param {
                                mode: PassMode::Plain,
                                ..
                            } | SymbolKind::LoopVar { mutable: false }
                        )
                }) || n.starts_with("kp_t")
            }
            CExpr::Unary(_, a) | CExpr::Cast(_, a) | CExpr::Get(a, _) => self.is_stable(a, cx),
            CExpr::Binary(_, a, b) | CExpr::Index(a, b) => {
                self.is_stable(a, cx) && self.is_stable(b, cx)
            }
            CExpr::Check { args, inner, .. } => {
                args.iter().all(|a| self.is_stable(a, cx)) && self.is_stable(inner, cx)
            }
            CExpr::Call { args, .. } => e.is_pure() && args.iter().all(|a| self.is_stable(a, cx)),
            CExpr::Cond(a, b, c) => {
                self.is_stable(a, cx) && self.is_stable(b, cx) && self.is_stable(c, cx)
            }
            CExpr::MethodCall { recv, args, .. } => {
                e.is_pure()
                    && self.is_stable(recv, cx)
                    && args.iter().all(|a| self.is_stable(a, cx))
            }
        }
    }

    /// 被演算子・実引数を左から右に下げる（6.1 の規則 1）。`Never` なら None。
    fn operands(
        &mut self,
        cx: &mut FnCx,
        es: &[&HirExpr],
        pre: &mut Vec<CStmt>,
    ) -> Option<Vec<CExpr>> {
        self.operands_with(cx, es, pre, false)
    }

    /// `raw` なら型変換を入れずに下げる（連鎖比較の項。[`Self::chain`]）。
    fn operands_with(
        &mut self,
        cx: &mut FnCx,
        es: &[&HirExpr],
        pre: &mut Vec<CStmt>,
        raw: bool,
    ) -> Option<Vec<CExpr>> {
        let mut parts: Vec<(Vec<CStmt>, CExpr, bool)> = Vec::new();
        for e in es {
            let l = if raw {
                self.expr_raw(cx, e)
            } else {
                self.expr(cx, e)
            };
            match l.val {
                Val::Expr(v) => {
                    let impure = !l.pre.is_empty() || !v.is_pure();
                    parts.push((l.pre, v, impure));
                }
                Val::Unit => unreachable!("値なしの被演算子は型推論が止める"),
                Val::Never => {
                    // それより左の純粋でない被演算子は評価済みにする（6.1 の Never）。
                    for (p, v, impure) in parts {
                        pre.extend(p);
                        if impure {
                            self.discard(v, pre);
                        }
                    }
                    pre.extend(l.pre);
                    return None;
                }
            }
        }
        let last_impure = parts.iter().rposition(|(_, _, imp)| *imp);
        let mut vals = Vec::new();
        for (i, (p, v, _impure)) in parts.into_iter().enumerate() {
            pre.extend(p);
            let needs_temp = matches!(last_impure, Some(k) if i < k) && !self.is_stable(&v, cx);
            if needs_temp {
                let t = self.fresh(cx, "t");
                let ty = ctype(&self.ty(cx, es[i].id));
                pre.push(CStmt::Decl {
                    ty,
                    name: t.clone(),
                    init: Some(v),
                    konst: false,
                });
                vals.push(CExpr::Var(t));
            } else {
                vals.push(v);
            }
        }
        Some(vals)
    }

    /// 検査ノードの引数にするため、純粋でない値を一時変数に取る（3.4）。
    fn pure_or_temp(&self, cx: &mut FnCx, v: CExpr, ty: &Ty, pre: &mut Vec<CStmt>) -> CExpr {
        if v.is_pure() {
            return v;
        }
        let t = self.fresh(cx, "t");
        pre.push(CStmt::Decl {
            ty: ctype(ty),
            name: t.clone(),
            init: Some(v),
            konst: false,
        });
        CExpr::Var(t)
    }

    fn expr(&mut self, cx: &mut FnCx, e: &HirExpr) -> Lowered {
        let ty = self.ty(cx, e.id);
        let mut l = self.expr_inner(cx, e, &ty);
        if let Val::Expr(v) = l.val {
            l.val = Val::Expr(self.coerce(cx, e.id, v, &ty));
        }
        l
    }

    /// 型推論が付けた型変換を入れずに下げる。
    fn expr_raw(&mut self, cx: &mut FnCx, e: &HirExpr) -> Lowered {
        let ty = self.ty(cx, e.id);
        self.expr_inner(cx, e, &ty)
    }

    fn int_lit(&mut self, mag: u128, neg: bool, ty: &Ty) -> CExpr {
        match ty {
            Ty::Int => {
                if neg && mag == 1u128 << 63 {
                    return CExpr::Lit(CLit::Named("kp_INT_MIN".into()));
                }
                let v = mag as i64;
                CExpr::Lit(CLit::Int(if neg { -v } else { v }))
            }
            Ty::I128 => {
                let v: i128 = if neg {
                    (mag as i128).wrapping_neg()
                } else {
                    mag as i128
                };
                if let Ok(x) = i64::try_from(v) {
                    CExpr::Cast(CType::I128, Box::new(CExpr::Lit(CLit::Int(x))))
                } else {
                    let u = v as u128;
                    CExpr::Lit(CLit::I128 {
                        hi: (u >> 64) as u64,
                        lo: u as u64,
                    })
                }
            }
            Ty::Float | Ty::F80 => {
                let s = format!("{}{mag}.0", if neg { "-" } else { "" });
                if *ty == Ty::Float {
                    CExpr::Lit(CLit::F64(s))
                } else {
                    CExpr::Lit(CLit::F80(s))
                }
            }
            _ => panic!("変換器のバグ: 整数リテラルの型 {ty}"),
        }
    }

    fn expr_inner(&mut self, cx: &mut FnCx, e: &HirExpr, ty: &Ty) -> Lowered {
        let span = self.hir.span(e.id);
        match &e.kind {
            HirExprKind::Int { mag, neg } => Self::val(self.int_lit(*mag, *neg, ty)),
            HirExprKind::Float { spelling, neg } => {
                let mut s = self.interner.resolve(*spelling).replace('_', "");
                if *neg {
                    s.insert(0, '-');
                }
                Self::val(CExpr::Lit(match ty {
                    Ty::F80 => CLit::F80(s),
                    _ => CLit::F64(s),
                }))
            }
            HirExprKind::Bool(b) => Self::val(CExpr::Lit(CLit::Bool(*b))),
            HirExprKind::Str(s) => Self::val(CExpr::Lit(CLit::Str(self.strs.get(*s).to_vec()))),
            HirExprKind::Var(s) => Self::val(CExpr::Var(self.var_name(cx, *s))),
            HirExprKind::Const { which, neg } => {
                let base = match (which, ty) {
                    (BuiltinConst::Inf, Ty::Int) => {
                        self.use_rt(RuntimeId::Inf);
                        CExpr::Lit(CLit::Named("kp_INF_i64".into()))
                    }
                    (BuiltinConst::Inf, Ty::I128) => {
                        self.use_rt(RuntimeId::Inf);
                        CExpr::Lit(CLit::Named("kp_INF_i128".into()))
                    }
                    (BuiltinConst::Inf, Ty::Float) => {
                        CExpr::Raw("std::numeric_limits<double>::infinity()".into())
                    }
                    (BuiltinConst::Inf, Ty::F80) => {
                        CExpr::Raw("std::numeric_limits<long double>::infinity()".into())
                    }
                    (BuiltinConst::IntMin, _) => CExpr::Lit(CLit::Named("kp_INT_MIN".into())),
                    (BuiltinConst::IntMax, _) => CExpr::Lit(CLit::Named("kp_INT_MAX".into())),
                    _ => panic!("変換器のバグ: INF の型 {ty}"),
                };
                Self::val(if *neg {
                    CExpr::Unary("-", Box::new(base))
                } else {
                    base
                })
            }
            HirExprKind::Paren(x) => self.expr(cx, x),
            HirExprKind::Unary { op, expr } => {
                let l = self.expr(cx, expr);
                let mut pre = l.pre;
                let Val::Expr(v) = l.val else {
                    return Lowered { pre, val: l.val };
                };
                let r = match op {
                    UnOp::Not => CExpr::Unary("!", Box::new(v)),
                    UnOp::BitNot => CExpr::Unary("~", Box::new(v)),
                    UnOp::Neg => match ty {
                        Ty::Int | Ty::I128 => {
                            let v = self.pure_or_temp(cx, v, ty, &mut pre);
                            self.use_rt(RuntimeId::Ovf);
                            CExpr::Check {
                                f: format!("kp_neg_{}", int_suffix(ty)),
                                inner: Box::new(CExpr::Unary("-", Box::new(v.clone()))),
                                args: vec![v],
                                pos: self.pos(span),
                            }
                        }
                        _ => CExpr::Unary("-", Box::new(v)),
                    },
                };
                Lowered {
                    pre,
                    val: Val::Expr(r),
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => self.binary(cx, e, *op, lhs, rhs, ty),
            HirExprKind::ChainCompare { terms, ops } => self.chain(cx, terms, ops),
            HirExprKind::Range { lo, hi, inclusive } => {
                let mut pre = Vec::new();
                let Some(vs) = self.operands(cx, &[lo, hi], &mut pre) else {
                    return Lowered {
                        pre,
                        val: Val::Never,
                    };
                };
                self.use_rt(RuntimeId::Range);
                let f = if *inclusive {
                    "kp_range_incl"
                } else {
                    "kp_range_excl"
                };
                Lowered {
                    pre,
                    val: Val::Expr(CExpr::call(f, vs)),
                }
            }
            HirExprKind::Call { callee, args } => self.call(cx, e, callee, args),
            HirExprKind::If { cond, then, els } => self.if_expr(cx, e, cond, then, els.as_deref()),
            HirExprKind::Block(b) => {
                if e.value && !matches!(ty, Ty::Unit | Ty::Never) {
                    let t = self.fresh(cx, "v");
                    let mut pre = vec![CStmt::Decl {
                        ty: ctype(ty),
                        name: t.clone(),
                        init: None,
                        konst: false,
                    }];
                    let body = self.block_assign(cx, b, &t);
                    pre.push(CStmt::Block(body));
                    Lowered {
                        pre,
                        val: Val::Expr(CExpr::Var(t)),
                    }
                } else {
                    let body = self.block_stmts(cx, b);
                    Lowered {
                        pre: vec![CStmt::Block(body)],
                        val: if *ty == Ty::Never {
                            Val::Never
                        } else {
                            Val::Unit
                        },
                    }
                }
            }
            HirExprKind::While { cond, body } => {
                let mut out = Vec::new();
                self.while_loop(cx, e.id, cond, body, &mut out);
                Lowered {
                    pre: out,
                    val: Val::Unit,
                }
            }
            HirExprKind::For { pat, iter, body } => {
                let var = match &pat.kind {
                    HirForPatKind::Bind(s) => Some(*s),
                    HirForPatKind::Wild => None,
                    HirForPatKind::Tuple(_) => unreachable!("型推論が未実装として止める"),
                };
                let mut out = Vec::new();
                self.for_loop(cx, e.id, var, iter, body, &mut out);
                Lowered {
                    pre: out,
                    val: Val::Unit,
                }
            }
            HirExprKind::Break { target, .. } => {
                let s = self.jump(cx, *target, true);
                Lowered {
                    pre: vec![s],
                    val: Val::Never,
                }
            }
            HirExprKind::Continue { target } => {
                let s = self.jump(cx, *target, false);
                Lowered {
                    pre: vec![s],
                    val: Val::Never,
                }
            }
            HirExprKind::Return(v) => {
                let mut pre = Vec::new();
                match v {
                    None => pre.push(CStmt::Return(None)),
                    Some(x) => {
                        let l = self.expr(cx, x);
                        pre.extend(l.pre);
                        match l.val {
                            Val::Expr(v) => pre.push(CStmt::Return(Some(v))),
                            Val::Unit => pre.push(CStmt::Return(None)),
                            Val::Never => {}
                        }
                    }
                }
                Lowered {
                    pre,
                    val: Val::Never,
                }
            }
            _ => unreachable!("変換器のバグ: 型推論が未実装として止めるはずの構文"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn arith(
        &mut self,
        cx: &mut FnCx,
        op: BinOp,
        node: NodeId,
        ty: &Ty,
        a: CExpr,
        b: CExpr,
        span: Span,
    ) -> CExpr {
        let pos = self.pos(span);
        let is_int = matches!(ty, Ty::Int | Ty::I128);
        let bin = |s: &'static str, a: CExpr, b: CExpr| CExpr::Binary(s, Box::new(a), Box::new(b));
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul if is_int => {
                self.use_rt(RuntimeId::Ovf);
                let (name, sym) = match op {
                    BinOp::Add => ("add", "+"),
                    BinOp::Sub => ("sub", "-"),
                    _ => ("mul", "*"),
                };
                CExpr::Check {
                    f: format!("kp_{name}_{}", int_suffix(ty)),
                    inner: Box::new(bin(sym, a.clone(), b.clone())),
                    args: vec![a, b],
                    pos,
                }
            }
            BinOp::Add => bin("+", a, b),
            BinOp::Sub => bin("-", a, b),
            BinOp::Mul => bin("*", a, b),
            BinOp::Div | BinOp::Rem | BinOp::CeilDiv => {
                match self.typed.op_marks.get(&(cx.inst, node)) {
                    Some(OpMark::IntDiv) => {
                        self.use_rt(RuntimeId::Div);
                        let f = match op {
                            BinOp::Div => "kp_floor_div",
                            BinOp::Rem => "kp_mod_floor",
                            _ => "kp_ceil_div",
                        };
                        CExpr::Call {
                            f: format!("{f}_{}", int_suffix(ty)),
                            targs: vec![],
                            args: vec![a, b],
                            pos: Some(pos),
                        }
                    }
                    _ => bin("/", a, b),
                }
            }
            BinOp::BitAnd => bin("&", a, b),
            BinOp::BitOr => bin("|", a, b),
            BinOp::BitXor => bin("^", a, b),
            BinOp::Shl | BinOp::Shr => {
                self.use_rt(RuntimeId::Ovf);
                let (name, sym) = if op == BinOp::Shl {
                    ("shl", "<<")
                } else {
                    ("shr", ">>")
                };
                CExpr::Check {
                    f: format!("kp_{name}_{}", int_suffix(ty)),
                    inner: Box::new(bin(sym, a.clone(), b.clone())),
                    args: vec![a, b],
                    pos,
                }
            }
            _ => unreachable!("算術でない演算子 {op:?}"),
        }
    }

    fn binary(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        op: BinOp,
        lhs: &HirExpr,
        rhs: &HirExpr,
        ty: &Ty,
    ) -> Lowered {
        let span = self.hir.span(e.id);
        if matches!(op, BinOp::And | BinOp::Or) {
            return self.short_circuit(cx, op, lhs, rhs);
        }
        let mut pre = Vec::new();
        let Some(mut vs) = self.operands(cx, &[lhs, rhs], &mut pre) else {
            return Lowered {
                pre,
                val: Val::Never,
            };
        };
        let b = vs.pop().unwrap();
        let a = vs.pop().unwrap();
        let v = match op {
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let lt = self.ty(cx, lhs.id);
                self.compare(op_cmp(op), &lt, a, b)
            }
            _ => {
                let checked = matches!(ty, Ty::Int | Ty::I128)
                    && matches!(
                        op,
                        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Shl | BinOp::Shr
                    );
                let (a, b) = if checked {
                    let a = self.pure_or_temp(cx, a, ty, &mut pre);
                    let b = self.pure_or_temp(cx, b, &self.ty(cx, rhs.id), &mut pre);
                    (a, b)
                } else {
                    (a, b)
                };
                self.arith(cx, op, e.id, ty, a, b, span)
            }
        };
        Lowered {
            pre,
            val: Val::Expr(v),
        }
    }

    fn compare(&mut self, op: CmpOp, lt: &Ty, a: CExpr, b: CExpr) -> CExpr {
        let sym = match op {
            CmpOp::Eq => "==",
            CmpOp::Ne => "!=",
            CmpOp::Lt => "<",
            CmpOp::Le => "<=",
            CmpOp::Gt => ">",
            CmpOp::Ge => ">=",
            CmpOp::In | CmpOp::NotIn => unreachable!(),
        };
        let (a, b) = if *lt == Ty::Char {
            let uc = |e| CExpr::Cast(CType::UChar, Box::new(e));
            (uc(a), uc(b))
        } else {
            (a, b)
        };
        CExpr::Binary(sym, Box::new(a), Box::new(b))
    }

    /// `&&` / `||`。右辺に前置きの文があれば短絡評価を保つため if 文に展開する（6.1）。
    fn short_circuit(&mut self, cx: &mut FnCx, op: BinOp, lhs: &HirExpr, rhs: &HirExpr) -> Lowered {
        let l = self.expr(cx, lhs);
        let mut pre = l.pre;
        let Val::Expr(a) = l.val else {
            return Lowered { pre, val: l.val };
        };
        let r = self.expr(cx, rhs);
        let sym = if op == BinOp::And { "&&" } else { "||" };
        match r.val {
            Val::Expr(b) if r.pre.is_empty() => Lowered {
                pre,
                val: Val::Expr(CExpr::Binary(sym, Box::new(a), Box::new(b))),
            },
            rv => {
                let t = self.fresh(cx, "v");
                pre.push(CStmt::Decl {
                    ty: CType::Bool,
                    name: t.clone(),
                    init: Some(a),
                    konst: false,
                });
                let mut then = r.pre;
                if let Val::Expr(b) = rv {
                    then.push(CStmt::Expr(CExpr::Binary(
                        "=",
                        Box::new(CExpr::var(&t)),
                        Box::new(b),
                    )));
                }
                let cond = if op == BinOp::And {
                    CExpr::var(&t)
                } else {
                    CExpr::Unary("!", Box::new(CExpr::var(&t)))
                };
                pre.push(CStmt::If {
                    cond,
                    then,
                    els: vec![],
                });
                Lowered {
                    pre,
                    val: Val::Expr(CExpr::Var(t)),
                }
            }
        }
    }

    /// 連鎖比較（6.4）：`(a < b && b <= c)`。各項は 1 回だけ評価し、3 項目以降は短絡評価する。
    /// 連鎖比較（6.1 の表）。`a < b <= c` → `(a < b) && (b <= c)`。中央の項は 2 回使うので、
    /// 安定でなければ一時変数に取る。途中の項に前置きの文があれば、短絡評価を保つため
    /// 残りを if の入れ子に展開する。
    ///
    /// 型変換：中央の項は左右で行き先の型が違いうる（`n < x < f` の x は左で int、右で
    /// float）が、型変換の表は 1 ノードに 1 つしか持てない（open-questions Q4）。そこで項は
    /// 型変換を入れずに下げ、隣り合う 2 項ごとに広い方の型へそろえる（[`Self::chain_cmp`]）。
    fn chain(&mut self, cx: &mut FnCx, terms: &[HirExpr], ops: &[CmpOp]) -> Lowered {
        let mut pre = Vec::new();
        let tys: Vec<Ty> = terms.iter().map(|t| self.ty(cx, t.id)).collect();
        // 最初の 2 項は必ず評価する。
        let Some(mut vs) = self.operands_with(cx, &[&terms[0], &terms[1]], &mut pre, true) else {
            return Lowered {
                pre,
                val: Val::Never,
            };
        };
        // 3 項目以降も先に下げておく（前置きの文は短絡評価の位置に置く）。
        let rest: Vec<Lowered> = terms[2..].iter().map(|t| self.expr_raw(cx, t)).collect();
        let impure = |l: &Lowered| match &l.val {
            Val::Expr(v) => !l.pre.is_empty() || !v.is_pure(),
            _ => true,
        };
        // later[k]：項 k より後ろに副作用のありうる項があるか。
        let mut later = vec![false; terms.len()];
        for k in (0..terms.len().saturating_sub(1)).rev() {
            later[k] = later[k + 1] || (k + 1 >= 2 && impure(&rest[k + 1 - 2]));
        }
        // 中央の項は 2 回読むので、純粋でないか、後ろの項の副作用で値が変わりうるなら
        // 一時変数に取る。
        let hold = |b: &mut Self, cx: &mut FnCx, k: usize, v: CExpr, pre: &mut Vec<CStmt>| {
            if k + 1 < terms.len() && !b.is_stable(&v, cx) && (!v.is_pure() || later[k]) {
                b.pure_or_temp_force(cx, v, &tys[k], pre)
            } else {
                v
            }
        };
        let second = vs.pop().unwrap();
        let first = vs.pop().unwrap();
        let mut prev = hold(self, cx, 1, second, &mut pre);
        let mut conj = self.chain_cmp(ops[0], &tys[0], &tys[1], first, prev.clone());
        let mut rest = rest.into_iter();
        let mut i = 2;
        while let Some(l) = rest.next() {
            match l.val {
                // 前置きの文が無く純粋なら `&&` でつなぐ。
                Val::Expr(v) if l.pre.is_empty() && v.is_pure() => {
                    let v = hold(self, cx, i, v, &mut pre);
                    let c = self.chain_cmp(ops[i - 1], &tys[i - 1], &tys[i], prev, v.clone());
                    conj = CExpr::Binary("&&", Box::new(conj), Box::new(c));
                    prev = v;
                    i += 1;
                }
                val => {
                    // 残りを if の入れ子に展開する：
                    //   bool kp_v = conj;
                    //   if (kp_v) {
                    //       <項 i の前置き>; T kp_t = 項 i; kp_v = prev op kp_t;
                    //       if (kp_v) { … 項 i+1 … }
                    //   }
                    // 一時変数は次の段で使うので、if は兄弟でなく入れ子にする。
                    let t = self.fresh(cx, "v");
                    pre.push(CStmt::Decl {
                        ty: CType::Bool,
                        name: t.clone(),
                        init: Some(conj),
                        konst: false,
                    });
                    let mut levels: Vec<Vec<CStmt>> = Vec::new();
                    let first_rest = Lowered { pre: l.pre, val };
                    for (j, lj) in (i..).zip(std::iter::once(first_rest).chain(rest)) {
                        let mut body = lj.pre;
                        let Val::Expr(vj) = lj.val else {
                            // Never：前置きの文が制御を移すので、ここで終わる。
                            levels.push(body);
                            break;
                        };
                        let vj = if j + 1 < terms.len() && !self.is_stable(&vj, cx) {
                            self.pure_or_temp_force(cx, vj, &tys[j], &mut body)
                        } else {
                            vj
                        };
                        let c = self.chain_cmp(ops[j - 1], &tys[j - 1], &tys[j], prev, vj.clone());
                        body.push(CStmt::Expr(CExpr::Binary(
                            "=",
                            Box::new(CExpr::var(&t)),
                            Box::new(c),
                        )));
                        levels.push(body);
                        prev = vj;
                    }
                    let mut nested: Option<CStmt> = None;
                    while let Some(mut body) = levels.pop() {
                        body.extend(nested.take());
                        nested = Some(CStmt::If {
                            cond: CExpr::var(&t),
                            then: body,
                            els: vec![],
                        });
                    }
                    pre.extend(nested);
                    return Lowered {
                        pre,
                        val: Val::Expr(CExpr::Var(t)),
                    };
                }
            }
        }
        Lowered {
            pre,
            val: Val::Expr(conj),
        }
    }

    /// 連鎖比較の隣り合う 2 項の比較。型が違う数値なら広い方（数値の束の上限）へそろえる。
    fn chain_cmp(&mut self, op: CmpOp, lt: &Ty, rt: &Ty, a: CExpr, b: CExpr) -> CExpr {
        if lt == rt {
            return self.compare(op, lt, a, b);
        }
        let to = num_join(lt, rt)
            .unwrap_or_else(|| panic!("変換器のバグ: 連鎖比較の項の型 {lt} と {rt}"));
        let cast = |t: &Ty, e: CExpr| {
            if *t == to {
                e
            } else {
                CExpr::Cast(ctype(&to), Box::new(e))
            }
        };
        let (a, b) = (cast(lt, a), cast(rt, b));
        self.compare(op, &to, a, b)
    }
    fn pure_or_temp_force(&self, cx: &mut FnCx, v: CExpr, ty: &Ty, pre: &mut Vec<CStmt>) -> CExpr {
        if let CExpr::Lit(_) | CExpr::Raw(_) = v {
            return v;
        }
        let t = self.fresh(cx, "t");
        pre.push(CStmt::Decl {
            ty: ctype(ty),
            name: t.clone(),
            init: Some(v),
            konst: false,
        });
        CExpr::Var(t)
    }

    fn call(&mut self, cx: &mut FnCx, e: &HirExpr, callee: &Callee, args: &[HirArg]) -> Lowered {
        match callee {
            Callee::Builtin(Builtin::Print) => self.print(cx, args),
            Callee::User(f) => {
                let target = match self.typed.callees.get(&(cx.inst, e.id)) {
                    Some(CallTarget::User { inst, .. }) => *inst,
                    _ => panic!("変換器のバグ: 呼び出し先が無い"),
                };
                let name = self.plan.inst_names[target.index()].clone().unwrap();
                let mut pre = Vec::new();
                let refs: Vec<&HirExpr> = args.iter().map(|a| &a.value).collect();
                let Some(vs) = self.operands(cx, &refs, &mut pre) else {
                    return Lowered {
                        pre,
                        val: Val::Never,
                    };
                };
                let _ = f;
                let call = CExpr::call(name, vs);
                let ret = &self.typed.instance(target).ret;
                if *ret == Ty::Unit {
                    pre.push(CStmt::Expr(call));
                    Lowered {
                        pre,
                        val: Val::Unit,
                    }
                } else {
                    Lowered {
                        pre,
                        val: Val::Expr(call),
                    }
                }
            }
            _ => unreachable!("変換器のバグ: 型推論が未実装として止めるはずの構文"),
        }
    }

    /// `print`（6.8）。実引数をすべて評価してから出力を始める。
    fn print(&mut self, cx: &mut FnCx, args: &[HirArg]) -> Lowered {
        let mut pre = Vec::new();
        let refs: Vec<&HirExpr> = args.iter().map(|a| &a.value).collect();
        let Some(mut vs) = self.operands(cx, &refs, &mut pre) else {
            return Lowered {
                pre,
                val: Val::Never,
            };
        };
        // 純粋でない実引数があれば、最後の純粋でないものまでを一時変数に取る。
        if let Some(k) = vs.iter().rposition(|v| !v.is_pure()) {
            for (i, v) in vs.iter_mut().enumerate().take(k + 1) {
                if !self.is_stable(v, cx) {
                    let t = self.fresh(cx, "t");
                    pre.push(CStmt::Decl {
                        ty: ctype(&self.ty(cx, args[i].value.id)),
                        name: t.clone(),
                        init: Some(v.clone()),
                        konst: false,
                    });
                    *v = CExpr::Var(t);
                }
            }
        }
        self.use_rt(RuntimeId::Out);
        let mut sep: Option<CExpr> = None;
        let mut end: Option<CExpr> = None;
        let mut items = Vec::new();
        for (a, v) in args.iter().zip(vs) {
            match a.name.map(|(n, _)| self.interner.resolve(n)) {
                Some("sep") => sep = Some(v),
                Some("end") => end = Some(v),
                _ => items.push((self.ty(cx, a.value.id), v)),
            }
        }
        let sep_stmt = |sep: &Option<CExpr>| match sep {
            None => CExpr::call("kp_out_char", vec![CExpr::Lit(CLit::Char(b' '))]),
            Some(s) => CExpr::call("kp_out_str", vec![s.clone()]),
        };
        for (i, (t, v)) in items.into_iter().enumerate() {
            if i > 0 {
                pre.push(CStmt::Expr(sep_stmt(&sep)));
            }
            let f = match t {
                Ty::Int => "kp_print_int",
                Ty::I128 => "kp_print_i128",
                Ty::Float => "kp_print_float",
                Ty::F80 => "kp_print_f80",
                Ty::Bool => "kp_print_bool",
                Ty::Char => "kp_print_char",
                Ty::Str => "kp_print_str",
                other => panic!("変換器のバグ（未実装）: {other} の print"),
            };
            pre.push(CStmt::Expr(CExpr::call(f, vec![v])));
        }
        pre.push(CStmt::Expr(match end {
            None => CExpr::call("kp_out_char", vec![CExpr::Lit(CLit::Char(b'\n'))]),
            Some(s) => CExpr::call("kp_out_str", vec![s]),
        }));
        if self.settings_interactive() {
            pre.push(CStmt::Expr(CExpr::call("std::cout.flush", vec![])));
        }
        Lowered {
            pre,
            val: Val::Unit,
        }
    }

    fn settings_interactive(&self) -> bool {
        self.hir.settings.interactive
    }

    // ================================================================
    // 制御（6.6）
    // ================================================================

    fn block_stmts(&mut self, cx: &mut FnCx, b: &HirBlock) -> Vec<CStmt> {
        let mut out = Vec::new();
        self.stmts(cx, &b.stmts, &mut out);
        if let Some(t) = &b.tail {
            out.push(CStmt::Line(self.hir.span(t.id)));
            let l = self.expr(cx, t);
            out.extend(l.pre);
            if let Val::Expr(v) = l.val {
                self.discard(v, &mut out);
            }
        }
        out
    }

    /// ブロックを下げ、末尾の値を `target` に代入する。
    fn block_assign(&mut self, cx: &mut FnCx, b: &HirBlock, target: &str) -> Vec<CStmt> {
        let mut out = Vec::new();
        self.stmts(cx, &b.stmts, &mut out);
        if let Some(t) = &b.tail {
            out.push(CStmt::Line(self.hir.span(t.id)));
            let l = self.expr(cx, t);
            out.extend(l.pre);
            if let Val::Expr(v) = l.val {
                out.push(CStmt::Expr(CExpr::Binary(
                    "=",
                    Box::new(CExpr::var(target)),
                    Box::new(v),
                )));
            }
        }
        out
    }

    /// 分岐の値を `target` に入れる（`else` の式は `If` か `Block`）。
    fn branch_assign(&mut self, cx: &mut FnCx, e: &HirExpr, target: &str) -> Vec<CStmt> {
        match &e.kind {
            HirExprKind::Block(b) => self.block_assign(cx, b, target),
            _ => {
                let l = self.expr(cx, e);
                let mut out = l.pre;
                if let Val::Expr(v) = l.val {
                    out.push(CStmt::Expr(CExpr::Binary(
                        "=",
                        Box::new(CExpr::var(target)),
                        Box::new(v),
                    )));
                }
                out
            }
        }
    }

    fn cond(&mut self, cx: &mut FnCx, c: &HirExpr) -> (Vec<CStmt>, Option<CExpr>) {
        let l = self.expr(cx, c);
        match l.val {
            Val::Expr(v) => {
                let v = match self.ty(cx, c.id) {
                    Ty::Vec(_) | Ty::Str => CExpr::Unary(
                        "!",
                        Box::new(CExpr::MethodCall {
                            recv: Box::new(v),
                            name: "empty".into(),
                            args: vec![],
                        }),
                    ),
                    _ => v,
                };
                (l.pre, Some(v))
            }
            _ => (l.pre, None),
        }
    }

    fn if_expr(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        cond: &HirExpr,
        then: &HirBlock,
        els: Option<&HirExpr>,
    ) -> Lowered {
        let ty = self.ty(cx, e.id);
        let (mut pre, c) = self.cond(cx, cond);
        let Some(c) = c else {
            return Lowered {
                pre,
                val: Val::Never,
            };
        };
        let as_value = e.value && !matches!(ty, Ty::Unit | Ty::Never);
        if as_value {
            let els = els.expect("値の if には else がある");
            // 両方の分岐が前置きの文なしで下がるなら `c ? a : b`。
            if then.stmts.is_empty()
                && let Some(t) = &then.tail
            {
                let mut probe = FnCx {
                    inst: cx.inst,
                    names: cx.names.clone(),
                    temp: cx.temp,
                    label: cx.label,
                    loops: cx.loops.clone(),
                    depth: cx.depth,
                };
                let lt = self.expr(&mut probe, t);
                let le = match &els.kind {
                    HirExprKind::Block(b) if b.stmts.is_empty() && b.tail.is_some() => {
                        Some(self.expr(&mut probe, b.tail.as_ref().unwrap()))
                    }
                    _ => None,
                };
                if let (
                    Val::Expr(a),
                    Some(Lowered {
                        pre: pe,
                        val: Val::Expr(b),
                    }),
                ) = (&lt.val, &le)
                    && lt.pre.is_empty()
                    && pe.is_empty()
                {
                    cx.temp = probe.temp;
                    return Lowered {
                        pre,
                        val: Val::Expr(CExpr::Cond(
                            Box::new(c),
                            Box::new(a.clone()),
                            Box::new(b.clone()),
                        )),
                    };
                }
            }
            let t = self.fresh(cx, "v");
            pre.push(CStmt::Decl {
                ty: ctype(&ty),
                name: t.clone(),
                init: None,
                konst: false,
            });
            let then_s = self.block_assign(cx, then, &t);
            let els_s = self.branch_assign(cx, els, &t);
            pre.push(CStmt::If {
                cond: c,
                then: then_s,
                els: els_s,
            });
            return Lowered {
                pre,
                val: Val::Expr(CExpr::Var(t)),
            };
        }
        let then_s = self.block_stmts(cx, then);
        let els_s = match els {
            None => Vec::new(),
            Some(x) => match &x.kind {
                HirExprKind::Block(b) => self.block_stmts(cx, b),
                _ => {
                    let l = self.expr(cx, x);
                    let mut v = l.pre;
                    if let Val::Expr(x) = l.val {
                        self.discard(x, &mut v);
                    }
                    v
                }
            },
        };
        pre.push(CStmt::If {
            cond: c,
            then: then_s,
            els: els_s,
        });
        Lowered {
            pre,
            val: if ty == Ty::Never {
                Val::Never
            } else {
                Val::Unit
            },
        }
    }

    fn jump(&mut self, cx: &mut FnCx, target: NodeId, is_break: bool) -> CStmt {
        let depth = cx.depth;
        let idx = cx
            .loops
            .iter()
            .rposition(|l| l.id == target)
            .expect("変換器のバグ: break の行き先が無い");
        let innermost = cx.loops[idx].depth == depth;
        if innermost {
            return if is_break {
                CStmt::Break
            } else {
                CStmt::Continue
            };
        }
        cx.label += 1;
        let n = cx.label;
        let lp = &mut cx.loops[idx];
        let slot = if is_break { &mut lp.brk } else { &mut lp.cont };
        let name = slot
            .get_or_insert_with(|| {
                if is_break {
                    format!("kp_brk{n}")
                } else {
                    format!("kp_cont{n}")
                }
            })
            .clone();
        CStmt::Goto(name)
    }

    /// ループの本体を下げ、`continue` のラベルが要れば `{ { 本体 } kp_cont:; }` にする。
    fn loop_body(
        &mut self,
        cx: &mut FnCx,
        id: NodeId,
        body: &HirBlock,
        head: Vec<CStmt>,
    ) -> (Vec<CStmt>, Option<String>) {
        cx.depth += 1;
        cx.loops.push(LoopCx {
            id,
            depth: cx.depth,
            brk: None,
            cont: None,
        });
        let mut b = head;
        b.extend(self.block_stmts(cx, body));
        let lp = cx.loops.pop().unwrap();
        cx.depth -= 1;
        if let Some(c) = lp.cont {
            b = vec![CStmt::Block(b), CStmt::Label(c)];
        }
        (b, lp.brk)
    }

    fn while_loop(
        &mut self,
        cx: &mut FnCx,
        id: NodeId,
        cond: &HirExpr,
        body: &HirBlock,
        out: &mut Vec<CStmt>,
    ) {
        let (cpre, c) = self.cond(cx, cond);
        let Some(c) = c else {
            out.extend(cpre);
            return;
        };
        if cpre.is_empty() {
            let (b, brk) = self.loop_body(cx, id, body, Vec::new());
            out.push(CStmt::While { cond: c, body: b });
            if let Some(l) = brk {
                out.push(CStmt::Label(l));
            }
        } else {
            // 条件に前置きの文があれば `while (true) { 前置き; if (!(c)) break; … }`。
            let mut head = cpre;
            head.push(CStmt::If {
                cond: CExpr::Unary("!", Box::new(c)),
                then: vec![CStmt::Break],
                els: vec![],
            });
            let (b, brk) = self.loop_body(cx, id, body, head);
            out.push(CStmt::While {
                cond: CExpr::Lit(CLit::Bool(true)),
                body: b,
            });
            if let Some(l) = brk {
                out.push(CStmt::Label(l));
            }
        }
    }

    fn for_loop(
        &mut self,
        cx: &mut FnCx,
        id: NodeId,
        var: Option<SymbolId>,
        iter: &HirExpr,
        body: &HirBlock,
        out: &mut Vec<CStmt>,
    ) {
        let var_name = match var {
            Some(s) => self.var_name(cx, s),
            None => self.fresh(cx, "u"),
        };
        // `for i in l..r`（6.6 の表の 1 行目）
        if let HirExprKind::Range {
            lo,
            hi,
            inclusive: false,
        } = &iter.kind
            && self.typed.coercion(cx.inst, iter.id).is_none()
        {
            let mut pre = Vec::new();
            let Some(mut vs) = self.operands(cx, &[lo, hi], &mut pre) else {
                out.extend(pre);
                return;
            };
            let h = vs.pop().unwrap();
            let mut l = vs.pop().unwrap();
            // l を先に評価する：l が安定でなければ一時変数に取る。
            if !self.is_stable(&l, cx) && !h.is_pure() {
                l = self.pure_or_temp_force(cx, l, &Ty::Int, &mut pre);
            }
            out.extend(pre);
            let e = self.fresh(cx, "e");
            let wrap = !matches!(h, CExpr::Lit(_));
            let bound = if wrap {
                out.push(CStmt::Decl {
                    ty: CType::I64,
                    name: e.clone(),
                    init: Some(h),
                    konst: true,
                });
                CExpr::var(&e)
            } else {
                h
            };
            let (b, brk) = self.loop_body(cx, id, body, Vec::new());
            out.push(CStmt::For {
                init: Box::new(CStmt::Decl {
                    ty: CType::I64,
                    name: var_name.clone(),
                    init: Some(l),
                    konst: false,
                }),
                cond: CExpr::Binary("<", Box::new(CExpr::var(&var_name)), Box::new(bound)),
                step: CExpr::Unary("++", Box::new(CExpr::var(&var_name))),
                body: b,
            });
            if let Some(lb) = brk {
                out.push(CStmt::Label(lb));
            }
            return;
        }
        match self.ty(cx, iter.id) {
            Ty::Range => {
                // 一般の範囲のループ（仕様書「一般の範囲のループ」、10.1 の例）。
                let l = self.expr(cx, iter);
                out.extend(l.pre);
                let Val::Expr(r) = l.val else { return };
                self.use_rt(RuntimeId::Range);
                let n = {
                    cx.temp += 1;
                    cx.temp
                };
                let (rn, cnt, step, cur) = (
                    format!("kp_r{n}"),
                    format!("kp_cnt{n}"),
                    format!("kp_step{n}"),
                    format!("kp_cur{n}"),
                );
                let mut blk = vec![
                    CStmt::Decl {
                        ty: CType::Range,
                        name: rn.clone(),
                        init: Some(r),
                        konst: false,
                    },
                    CStmt::Decl {
                        ty: CType::I128,
                        name: cnt.clone(),
                        init: Some(CExpr::Raw(format!("{rn}.count"))),
                        konst: false,
                    },
                    CStmt::Decl {
                        ty: CType::I128,
                        name: step.clone(),
                        init: Some(CExpr::Raw(format!("{rn}.step"))),
                        konst: false,
                    },
                    CStmt::Decl {
                        ty: CType::I64,
                        name: cur.clone(),
                        init: Some(CExpr::Raw(format!("{rn}.first"))),
                        konst: false,
                    },
                ];
                let head = vec![
                    CStmt::Decl {
                        ty: CType::I64,
                        name: var_name,
                        init: Some(CExpr::var(&cur)),
                        konst: true,
                    },
                    CStmt::If {
                        cond: CExpr::Binary(
                            ">",
                            Box::new(CExpr::Unary("--", Box::new(CExpr::var(&cnt)))),
                            Box::new(CExpr::Lit(CLit::Int(0))),
                        ),
                        then: vec![CStmt::Expr(CExpr::Binary(
                            "=",
                            Box::new(CExpr::var(&cur)),
                            Box::new(CExpr::Cast(
                                CType::I64,
                                Box::new(CExpr::Binary(
                                    "+",
                                    Box::new(CExpr::Cast(CType::I128, Box::new(CExpr::var(&cur)))),
                                    Box::new(CExpr::var(&step)),
                                )),
                            )),
                        ))],
                        els: vec![],
                    },
                ];
                let (b, brk) = self.loop_body(cx, id, body, head);
                blk.push(CStmt::While {
                    cond: CExpr::Binary(
                        ">",
                        Box::new(CExpr::var(&cnt)),
                        Box::new(CExpr::Lit(CLit::Int(0))),
                    ),
                    body: b,
                });
                out.push(CStmt::Block(blk));
                if let Some(lb) = brk {
                    out.push(CStmt::Label(lb));
                }
            }
            other => panic!("変換器のバグ（未実装）: {other} の for"),
        }
    }
}

fn int_suffix(t: &Ty) -> &'static str {
    match t {
        Ty::Int => "i64",
        Ty::I128 => "i128",
        _ => panic!("変換器のバグ: 整数でない型 {t}"),
    }
}

fn op_cmp(op: BinOp) -> CmpOp {
    match op {
        BinOp::Eq => CmpOp::Eq,
        BinOp::Ne => CmpOp::Ne,
        BinOp::Lt => CmpOp::Lt,
        BinOp::Le => CmpOp::Le,
        BinOp::Gt => CmpOp::Gt,
        BinOp::Ge => CmpOp::Ge,
        _ => unreachable!(),
    }
}

/// 数値の束（型推論 3.3）の上限。`int < i128`、`int < float < f80`、`i128 < float`。
fn num_join(a: &Ty, b: &Ty) -> Option<Ty> {
    fn rank(t: &Ty) -> Option<u8> {
        match t {
            Ty::Int => Some(0),
            Ty::I128 => Some(1),
            Ty::Float => Some(2),
            Ty::F80 => Some(3),
            _ => None,
        }
    }
    let (ra, rb) = (rank(a)?, rank(b)?);
    Some(if ra >= rb { a.clone() } else { b.clone() })
}
