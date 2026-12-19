//! 段階 B の続き：添字・スライス・タプル・配列のリテラル・内包表記・f 文字列・場所・
//! コレクションの `for`（C++出力 6.5〜6.8）。

use crate::build::{Builder, FnCx, Lowered, Val};
use crate::ir::*;
use kpc_sema::hir::*;
use kpc_sema::ty::Ty;
use kpc_sema::typed::CallTarget;

pub(crate) fn never(pre: Vec<CStmt>) -> Lowered {
    Lowered {
        pre,
        val: Val::Never,
    }
}

pub(crate) fn value(pre: Vec<CStmt>, e: CExpr) -> Lowered {
    Lowered {
        pre,
        val: Val::Expr(e),
    }
}

/// `a.size()`。
pub(crate) fn size_of(b: &CExpr) -> CExpr {
    CExpr::MethodCall {
        recv: Box::new(b.clone()),
        name: "size".into(),
        args: vec![],
    }
}

/// `(i64)a.size()`。
pub(crate) fn len_i64(b: &CExpr) -> CExpr {
    CExpr::Cast(CType::I64, Box::new(size_of(b)))
}

/// タプルの k 番目の要素（`std::pair` は `.first` / `.second`）。
pub(crate) fn tuple_member(e: CExpr, k: usize, n: usize) -> CExpr {
    if n == 2 {
        CExpr::Member(Box::new(e), if k == 0 { "first" } else { "second" }.into())
    } else {
        CExpr::Get(Box::new(e), k as u32)
    }
}

/// `const T&` / `T&` の宣言の型。
pub(crate) fn ref_ty(t: &CType, mutable: bool) -> CType {
    if mutable {
        CType::Named(format!("{}&", t.cpp()))
    } else {
        CType::Named(format!("const {}&", t.cpp()))
    }
}

/// 関数オブジェクトを一時的に作って呼ぶ `L{}(a, b)`。
pub(crate) fn functor_call(l: &str, args: Vec<CExpr>) -> CExpr {
    CExpr::call(format!("{l}{{}}"), args)
}

/// `for` の要素の 1 つ（束縛の材料）。
pub(crate) struct Part {
    pub expr: CExpr,
    pub ty: Ty,
    /// 要素への参照で受けられるか（添字の数はコピー）。
    pub lvalue: bool,
    /// `[bool]` の要素（C++ では `char`）。
    pub bool_storage: bool,
}

impl Builder<'_> {
    /// 部分式を左から右に評価する（6.1 の規則 1）。`ordered` なら C++ 側も左から右に評価する
    /// 文脈（波括弧の初期化）で、前置きの文が後ろにあるときだけ一時変数に取る。
    pub(crate) fn sequence(
        &mut self,
        cx: &mut FnCx,
        parts: Vec<(Lowered, Ty)>,
        pre: &mut Vec<CStmt>,
        ordered: bool,
    ) -> Option<Vec<CExpr>> {
        let mut done: Vec<(Vec<CStmt>, CExpr, bool, bool, Ty)> = Vec::new();
        for (l, t) in parts {
            match l.val {
                Val::Expr(v) => {
                    let has_pre = !l.pre.is_empty();
                    let impure = has_pre || !v.is_pure();
                    done.push((l.pre, v, impure, has_pre, t));
                }
                Val::Unit => unreachable!("値なしの部分式は型推論が止める"),
                Val::Never => {
                    for (p, v, impure, _, _) in done {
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
        let last = if ordered {
            done.iter().rposition(|d| d.3)
        } else {
            done.iter().rposition(|d| d.2)
        };
        let mut vals = Vec::new();
        for (i, (p, v, _, _, t)) in done.into_iter().enumerate() {
            pre.extend(p);
            if matches!(last, Some(k) if i < k) && !self.is_stable(&v, cx) {
                let tmp = self.fresh(cx, "t");
                pre.push(CStmt::Decl {
                    ty: self.cty(&t),
                    name: tmp.clone(),
                    init: Some(v),
                    konst: false,
                });
                vals.push(CExpr::Var(tmp));
            } else {
                vals.push(v);
            }
        }
        Some(vals)
    }

    /// 式を下げ、型と組にする。
    pub(crate) fn part(&mut self, cx: &mut FnCx, e: &HirExpr) -> (Lowered, Ty) {
        let t = self.ty_of(cx, e);
        (self.expr(cx, e), t)
    }

    /// 型変換の後の式の型（型変換があれば行き先）。
    pub(crate) fn ty_of(&self, cx: &FnCx, e: &HirExpr) -> Ty {
        match self.typed.coercion(cx.inst, e.id) {
            Some((_, to)) => to.clone(),
            None => self.ty(cx, e.id),
        }
    }

    /// コレクションの式を、何度読んでもよい純粋な式に下げる（右辺値なら値の一時変数に取る）。
    pub(crate) fn coll_operand(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        pre: &mut Vec<CStmt>,
    ) -> Option<CExpr> {
        let l = self.expr(cx, e);
        pre.extend(l.pre);
        let Val::Expr(v) = l.val else { return None };
        let is_ref_call = matches!(&v, CExpr::Call { f, .. } if f == "kp_map_cref");
        if v.is_pure()
            && (is_ref_call
                || !matches!(
                    v,
                    CExpr::Init { .. } | CExpr::Construct { .. } | CExpr::Call { .. }
                ))
        {
            return Some(v);
        }
        let t = self.fresh(cx, "c");
        pre.push(CStmt::Decl {
            ty: self.cty(&self.ty(cx, e.id)),
            name: t.clone(),
            init: Some(v),
            konst: false,
        });
        Some(CExpr::Var(t))
    }

    /// 添字の位置の式（`^k` は `(i64)a.size() - k`）。
    fn idx_part(&mut self, cx: &mut FnCx, e: &HirExpr, base: &CExpr) -> Lowered {
        if let HirExprKind::FromEnd(k) = &e.kind {
            let l = self.expr(cx, k);
            match l.val {
                Val::Expr(v) => value(
                    l.pre,
                    CExpr::Binary("-", Box::new(len_i64(base)), Box::new(v)),
                ),
                other => Lowered {
                    pre: l.pre,
                    val: other,
                },
            }
        } else {
            self.expr(cx, e)
        }
    }

    /// 添字 `a[i]`（6.5）。`[bool]` の要素の `(bool)` は付けない（場所としても使うため）。
    pub(crate) fn index(
        &mut self,
        cx: &mut FnCx,
        id: NodeId,
        base: &HirExpr,
        index: &HirExpr,
        write: bool,
    ) -> Lowered {
        let pos = self.pos(self.span(id));
        let bt = self.ty(cx, base.id);
        if self.ty(cx, index.id) == Ty::Range && !matches!(index.kind, HirExprKind::FromEnd(_)) {
            // 範囲の値でのスライス `a[r]`。
            let mut pre = Vec::new();
            let Some(b) = self.coll_operand(cx, base, &mut pre) else {
                return never(pre);
            };
            let l = self.expr(cx, index);
            pre.extend(l.pre);
            let Val::Expr(r) = l.val else {
                return never(pre);
            };
            self.use_rt(RuntimeId::Idx);
            let (f, targs) = match &bt {
                Ty::Str => ("kp_slice_str_range", vec![]),
                Ty::Vec(e) => ("kp_slice_vec_range", vec![self.elem_storage(e)]),
                _ => panic!("変換器のバグ: {bt} のスライス"),
            };
            return value(
                pre,
                CExpr::Call {
                    f: f.into(),
                    targs,
                    args: vec![b, r],
                    pos: Some(pos),
                },
            );
        }
        match &bt {
            Ty::Coll(kpc_sema::ty::CollTy::Map | kpc_sema::ty::CollTy::HashMap, _) => {
                let mut pre = Vec::new();
                let b = if write {
                    let l = self.lvalue_expr(cx, base);
                    pre.extend(l.pre);
                    let Val::Expr(b) = l.val else {
                        return never(pre);
                    };
                    b
                } else {
                    let Some(b) = self.coll_operand(cx, base, &mut pre) else {
                        return never(pre);
                    };
                    b
                };
                let kt = self.ty_of(cx, index);
                let l = self.expr(cx, index);
                pre.extend(l.pre);
                let Val::Expr(k) = l.val else {
                    return never(pre);
                };
                if write {
                    // 書き込みの文脈は `m[k]`（既定値で追加する）。場所は 2 回読みうるので
                    // キーは純粋にしておく。
                    let k = self.pure_or_temp(cx, k, &kt, &mut pre);
                    value(pre, CExpr::Index(Box::new(b), Box::new(k)))
                } else {
                    self.use_rt(RuntimeId::Coll);
                    let m = self.cty(&bt);
                    value(
                        pre,
                        CExpr::Call {
                            f: "kp_map_cref".into(),
                            targs: vec![m],
                            args: vec![b, k],
                            pos: None,
                        },
                    )
                }
            }
            Ty::Vec(_) | Ty::Str | Ty::Coll(kpc_sema::ty::CollTy::Deque, _) => {
                let mut pre = Vec::new();
                let b = if write {
                    let l = self.lvalue_expr(cx, base);
                    pre.extend(l.pre);
                    let Val::Expr(b) = l.val else {
                        return never(pre);
                    };
                    if b.is_pure() {
                        b
                    } else {
                        self.pure_or_temp_force(cx, b, &bt, &mut pre)
                    }
                } else {
                    let Some(b) = self.coll_operand(cx, base, &mut pre) else {
                        return never(pre);
                    };
                    b
                };
                let l = self.idx_part(cx, index, &b);
                pre.extend(l.pre);
                let Val::Expr(i) = l.val else {
                    return never(pre);
                };
                let i = self.pure_or_temp(cx, i, &Ty::Int, &mut pre);
                self.use_rt(RuntimeId::Idx);
                let chk = CExpr::Check {
                    f: "kp_idx".into(),
                    inner: Box::new(i.clone()),
                    args: vec![i, size_of(&b)],
                    pos,
                };
                value(pre, CExpr::Index(Box::new(b), Box::new(chk)))
            }
            Ty::Range => {
                let mut pre = Vec::new();
                let Some(r) = self.coll_operand(cx, base, &mut pre) else {
                    return never(pre);
                };
                let l = self.expr(cx, index);
                pre.extend(l.pre);
                let Val::Expr(i) = l.val else {
                    return never(pre);
                };
                self.use_rt(RuntimeId::Range);
                value(
                    pre,
                    CExpr::Call {
                        f: "kp_range_at".into(),
                        targs: vec![],
                        args: vec![r, i],
                        pos: Some(pos),
                    },
                )
            }
            _ => panic!("変換器のバグ（型推論が通さない型）: {bt} の添字"),
        }
    }

    /// スライス `a[l..r]`（6.5）。
    pub(crate) fn slice(
        &mut self,
        cx: &mut FnCx,
        id: NodeId,
        base: &HirExpr,
        lo: Option<&HirExpr>,
        hi: Option<&HirExpr>,
        inclusive: bool,
    ) -> Lowered {
        let pos = self.pos(self.span(id));
        let bt = self.ty(cx, base.id);
        let mut pre = Vec::new();
        let Some(b) = self.coll_operand(cx, base, &mut pre) else {
            return never(pre);
        };
        let lo_l = match lo {
            Some(e) => self.idx_part(cx, e, &b),
            None => value(vec![], CExpr::Lit(CLit::Int(0))),
        };
        let hi_l = match hi {
            Some(e) => self.idx_part(cx, e, &b),
            None => value(vec![], len_i64(&b)),
        };
        let Some(mut vs) =
            self.sequence(cx, vec![(lo_l, Ty::Int), (hi_l, Ty::Int)], &mut pre, false)
        else {
            return never(pre);
        };
        let h = vs.pop().unwrap();
        let l = vs.pop().unwrap();
        self.use_rt(RuntimeId::Idx);
        let suffix = if inclusive { "_incl" } else { "" };
        let (f, targs) = match &bt {
            Ty::Str => (format!("kp_slice_str{suffix}"), vec![]),
            Ty::Vec(e) => (format!("kp_slice_vec{suffix}"), vec![self.elem_storage(e)]),
            _ => panic!("変換器のバグ（型推論が通さない型）: {bt} のスライス"),
        };
        value(
            pre,
            CExpr::Call {
                f,
                targs,
                args: vec![b, l, h],
                pos: Some(pos),
            },
        )
    }

    /// タプル・配列のリテラル（6.7）。波括弧の初期化は左から右に評価される。
    pub(crate) fn braced(&mut self, cx: &mut FnCx, ty: &Ty, elems: &[HirExpr]) -> Lowered {
        let mut pre = Vec::new();
        let parts: Vec<(Lowered, Ty)> = elems.iter().map(|e| self.part(cx, e)).collect();
        let Some(vs) = self.sequence(cx, parts, &mut pre, true) else {
            return never(pre);
        };
        value(
            pre,
            CExpr::Init {
                ty: self.cty(ty),
                elems: vs,
            },
        )
    }

    /// `[x; n]`（6.7）。
    pub(crate) fn repeat(
        &mut self,
        cx: &mut FnCx,
        id: NodeId,
        ty: &Ty,
        elem: &HirExpr,
        count: &HirExpr,
    ) -> Lowered {
        let pos = self.pos(self.span(id));
        let mut pre = Vec::new();
        let parts = vec![self.part(cx, elem), self.part(cx, count)];
        let Some(mut vs) = self.sequence(cx, parts, &mut pre, false) else {
            return never(pre);
        };
        let n = vs.pop().unwrap();
        let x = vs.pop().unwrap();
        let n = self.pure_or_temp(cx, n, &Ty::Int, &mut pre);
        self.use_rt(RuntimeId::Conv);
        let len = CExpr::Check {
            f: "kp_len".into(),
            inner: Box::new(CExpr::Cast(
                CType::Named("std::size_t".into()),
                Box::new(n.clone()),
            )),
            args: vec![n],
            pos,
        };
        value(
            pre,
            CExpr::Construct {
                ty: self.cty(ty),
                args: vec![len, x],
            },
        )
    }

    /// 内包表記（6.7）。
    pub(crate) fn comprehension(
        &mut self,
        cx: &mut FnCx,
        ty: &Ty,
        elem: &HirExpr,
        clauses: &[HirCompClause],
    ) -> Lowered {
        let v = self.fresh(cx, "c");
        let mut pre = vec![CStmt::Decl {
            ty: self.cty(ty),
            name: v.clone(),
            init: None,
            konst: false,
        }];
        self.comp_level(cx, clauses, 0, elem, &v, &mut pre);
        value(pre, CExpr::Var(v))
    }

    fn comp_level(
        &mut self,
        cx: &mut FnCx,
        clauses: &[HirCompClause],
        k: usize,
        elem: &HirExpr,
        v: &str,
        out: &mut Vec<CStmt>,
    ) {
        let c = &clauses[k];
        let mut body = |b: &mut Self, cx: &mut FnCx| -> Vec<CStmt> {
            let mut body = Vec::new();
            for cond in &c.conds {
                let (p, cv) = b.cond(cx, cond);
                body.extend(p);
                let Some(cv) = cv else { return body };
                body.push(CStmt::If {
                    cond: CExpr::Unary("!", Box::new(cv)),
                    then: vec![CStmt::Continue],
                    els: vec![],
                });
            }
            if k + 1 < clauses.len() {
                b.comp_level(cx, clauses, k + 1, elem, v, &mut body);
            } else {
                let l = b.expr(cx, elem);
                body.extend(l.pre);
                if let Val::Expr(x) = l.val {
                    body.push(CStmt::Expr(CExpr::MethodCall {
                        recv: Box::new(CExpr::var(v)),
                        name: "push_back".into(),
                        args: vec![x],
                    }));
                }
            }
            body
        };
        self.for_each(cx, None, &c.pat, &c.iter, out, &mut body);
    }

    /// f 文字列（6.8）：前置きの文で文字列を組み立てる。
    pub(crate) fn fstr(&mut self, cx: &mut FnCx, parts: &[HirFStrPart]) -> Lowered {
        let v = self.fresh(cx, "f");
        let mut pre = vec![CStmt::Decl {
            ty: CType::Str,
            name: v.clone(),
            init: None,
            konst: false,
        }];
        let append = |v: &str, x: CExpr| {
            CStmt::Expr(CExpr::Binary("+=", Box::new(CExpr::var(v)), Box::new(x)))
        };
        for p in parts {
            match p {
                HirFStrPart::Text(s) => {
                    pre.push(append(
                        &v,
                        CExpr::Lit(CLit::Str(self.strs.get(*s).to_vec())),
                    ));
                }
                HirFStrPart::Expr(x) => {
                    let t = self.ty_of(cx, x);
                    let l = self.expr(cx, x);
                    pre.extend(l.pre);
                    match l.val {
                        Val::Expr(e) => {
                            let f = self.tostr_fn(&t);
                            pre.push(append(&v, CExpr::call(f, vec![e])));
                        }
                        Val::Unit => unreachable!(),
                        Val::Never => return never(pre),
                    }
                }
            }
        }
        value(pre, CExpr::Var(v))
    }

    // ================================================================
    // 場所
    // ================================================================

    /// 左辺の場所を、C++ の左辺値の式に下げる。
    pub(crate) fn place_lvalue(
        &mut self,
        cx: &mut FnCx,
        p: &HirPlace,
        pre: &mut Vec<CStmt>,
    ) -> Option<CExpr> {
        match &p.kind {
            HirPlaceKind::Name { sym, .. } => Some(self.var_expr(cx, *sym)),
            HirPlaceKind::Index { base, index } => {
                let l = self.index(cx, p.id, base, index, true);
                pre.extend(l.pre);
                match l.val {
                    Val::Expr(v) => Some(v),
                    _ => None,
                }
            }
            HirPlaceKind::TupleIndex { base, index } => {
                let n = match self.ty(cx, base.id) {
                    Ty::Tuple(ts) => ts.len(),
                    t => panic!("変換器のバグ: タプルでない {t} の添字"),
                };
                let l = self.lvalue_expr(cx, base);
                pre.extend(l.pre);
                match l.val {
                    Val::Expr(v) => Some(tuple_member(v, *index as usize, n)),
                    _ => None,
                }
            }
            HirPlaceKind::Field { base, name, .. } => {
                let l = self.lvalue_expr(cx, base);
                pre.extend(l.pre);
                match l.val {
                    Val::Expr(v) => Some(CExpr::Member(
                        Box::new(v),
                        crate::build::user_name(self.interner.resolve(*name)),
                    )),
                    _ => None,
                }
            }
            HirPlaceKind::Tuple(_) | HirPlaceKind::Wild => {
                panic!("変換器のバグ: 分割代入と _ は assign が扱う")
            }
        }
    }

    /// 書き込みの文脈で式を下げる（6.5 の「書き込みの文脈の伝わり方」）：map の `[]` は
    /// 既定値で追加する `m[k]` にし、添字・タプルの添字をたどって左側に伝える。
    pub(crate) fn lvalue_expr(&mut self, cx: &mut FnCx, e: &HirExpr) -> Lowered {
        match &e.kind {
            HirExprKind::Paren(x) => self.lvalue_expr(cx, x),
            HirExprKind::Index { base, index } if self.ty(cx, index.id) != Ty::Range => {
                self.index(cx, e.id, base, index, true)
            }
            HirExprKind::TupleIndex { base, index } => {
                let n = match self.ty(cx, base.id) {
                    Ty::Tuple(ts) => ts.len(),
                    t => panic!("変換器のバグ: タプルでない {t} の添字"),
                };
                let l = self.lvalue_expr(cx, base);
                match l.val {
                    Val::Expr(v) => value(l.pre, tuple_member(v, *index as usize, n)),
                    _ => l,
                }
            }
            HirExprKind::Field { base, name, .. } => {
                let l = self.lvalue_expr(cx, base);
                match l.val {
                    Val::Expr(v) => value(
                        l.pre,
                        CExpr::Member(
                            Box::new(v),
                            crate::build::user_name(self.interner.resolve(*name)),
                        ),
                    ),
                    _ => l,
                }
            }
            _ => self.expr(cx, e),
        }
    }

    /// `set[…]`・`deque[…]` などのコレクションのリテラル（6.7）。
    pub(crate) fn coll_lit(&mut self, cx: &mut FnCx, ty: &Ty, elems: &[HirExpr]) -> Lowered {
        use kpc_sema::ty::CollTy;
        let Ty::Coll(k, ts) = ty else {
            panic!("変換器のバグ: コレクションでない {ty} のリテラル")
        };
        let mut pre = Vec::new();
        let parts: Vec<(Lowered, Ty)> = elems.iter().map(|e| self.part(cx, e)).collect();
        let Some(vs) = self.sequence(cx, parts, &mut pre, true) else {
            return never(pre);
        };
        let c = self.cty(ty);
        let v = match k {
            CollTy::OrdSet | CollTy::MinHeap | CollTy::MaxHeap if !vs.is_empty() => {
                self.use_rt(RuntimeId::Coll);
                let f = if *k == CollTy::OrdSet {
                    "kp_ordset_of"
                } else {
                    "kp_heap_of"
                };
                let list =
                    CType::Named(format!("std::initializer_list<{}>", self.cty(&ts[0]).cpp()));
                CExpr::Call {
                    f: f.into(),
                    targs: vec![c],
                    args: vec![CExpr::Init {
                        ty: list,
                        elems: vs,
                    }],
                    pos: None,
                }
            }
            _ => CExpr::Init { ty: c, elems: vs },
        };
        value(pre, v)
    }

    /// `map[k: v, …]`（6.7）。同じキーは後の値を残す。
    pub(crate) fn map_lit(
        &mut self,
        cx: &mut FnCx,
        ty: &Ty,
        entries: &[(HirExpr, HirExpr)],
    ) -> Lowered {
        let Ty::Coll(_, ts) = ty else {
            panic!("変換器のバグ: map でない {ty} のリテラル")
        };
        let c = self.cty(ty);
        if entries.is_empty() {
            return value(
                vec![],
                CExpr::Init {
                    ty: c,
                    elems: vec![],
                },
            );
        }
        let mut pre = Vec::new();
        let mut parts = Vec::new();
        for (k, v) in entries {
            parts.push(self.part(cx, k));
            parts.push(self.part(cx, v));
        }
        let Some(vs) = self.sequence(cx, parts, &mut pre, true) else {
            return never(pre);
        };
        let pair = self.cty(&Ty::Tuple(vec![ts[0].clone(), ts[1].clone()]));
        let elems = vs
            .chunks(2)
            .map(|kv| CExpr::Init {
                ty: pair.clone(),
                elems: kv.to_vec(),
            })
            .collect();
        self.use_rt(RuntimeId::Coll);
        value(
            pre,
            CExpr::Call {
                f: "kp_map_of".into(),
                targs: vec![c],
                args: vec![CExpr::Init {
                    ty: CType::Named(format!("std::initializer_list<{}>", pair.cpp())),
                    elems,
                }],
                pos: None,
            },
        )
    }

    /// 場所の型（`[bool]` の要素なら `bool`）。
    pub(crate) fn place_ty(&self, cx: &FnCx, p: &HirPlace) -> Ty {
        match &p.kind {
            HirPlaceKind::Name { sym, .. } => self.sym_ty(cx, *sym),
            _ => self.ty(cx, p.id),
        }
    }

    /// 場所が `[bool]` の要素か（C++ の型は `char`）。
    pub(crate) fn place_is_bool_elem(&self, cx: &FnCx, p: &HirPlace) -> bool {
        match &p.kind {
            HirPlaceKind::Index { base, .. } => {
                matches!(self.ty(cx, base.id), Ty::Vec(e) if *e == Ty::Bool)
            }
            HirPlaceKind::Name { sym, .. } => cx.bool_refs.contains(sym),
            _ => false,
        }
    }

    // ================================================================
    // for（6.6）
    // ================================================================

    /// `for` の 1 段を下げる。`id` は言語のループ（`break`・`continue` の行き先）で、
    /// 内包表記が作るループは None。本体は `body` が作る。
    pub(crate) fn for_each(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        pat: &HirForPat,
        iter: &HirExpr,
        out: &mut Vec<CStmt>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) {
        // enumerate / zip（6.6 の表）
        if let Some(CallTarget::Builtin(b @ (Builtin::Enumerate | Builtin::Zip))) =
            self.typed.callees.get(&(cx.inst, iter.id)).cloned()
        {
            let srcs: Vec<&HirExpr> = match &iter.kind {
                HirExprKind::Call { args, .. } => args.iter().map(|a| &a.value).collect(),
                HirExprKind::MethodCall { recv, .. } => vec![&**recv],
                _ => unreachable!(),
            };
            self.index_loop(cx, id, pat, b == Builtin::Enumerate, &srcs, out, body);
            return;
        }
        let simple_var = match &pat.kind {
            HirForPatKind::Bind(s) => Some(Some(*s)),
            HirForPatKind::Wild => Some(None),
            HirForPatKind::Tuple(_) => None,
        };
        // `for i in l..r`
        if let (
            HirExprKind::Range {
                lo,
                hi,
                inclusive: false,
            },
            Some(var),
        ) = (&iter.kind, simple_var)
            && self.typed.coercion(cx.inst, iter.id).is_none()
        {
            self.simple_range(cx, id, var, lo, hi, out, body);
            return;
        }
        match self.ty(cx, iter.id) {
            Ty::Range => {
                let var = simple_var.expect("範囲の要素は整数");
                self.general_range(cx, id, var, iter, out, body);
            }
            Ty::Vec(e) => self.range_for(cx, id, pat, iter, &e, out, body),
            Ty::Str => self.range_for(cx, id, pat, iter, &Ty::Char, out, body),
            Ty::Coll(kpc_sema::ty::CollTy::Map | kpc_sema::ty::CollTy::HashMap, ts) => {
                let t = Ty::Tuple(vec![ts[0].clone(), ts[1].clone()]);
                self.range_for(cx, id, pat, iter, &t, out, body)
            }
            Ty::Coll(_, ts) => self.range_for(cx, id, pat, iter, &ts[0], out, body),
            other => panic!("変換器のバグ（型推論が通さない型）: {other} の for"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn simple_range(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        var: Option<SymbolId>,
        lo: &HirExpr,
        hi: &HirExpr,
        out: &mut Vec<CStmt>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) {
        let var_name = match var {
            Some(s) => self.var_name(cx, s),
            None => self.fresh(cx, "u"),
        };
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
        let bound = if matches!(h, CExpr::Lit(_)) {
            h
        } else {
            out.push(CStmt::Decl {
                ty: CType::I64,
                name: e.clone(),
                init: Some(h),
                konst: true,
            });
            CExpr::var(&e)
        };
        let (b, brk) = self.loop_body_with(cx, id, Vec::new(), None, body);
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
    }

    /// 一般の範囲のループ（仕様書「一般の範囲のループ」、10.1 の例）。
    fn general_range(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        var: Option<SymbolId>,
        iter: &HirExpr,
        out: &mut Vec<CStmt>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) {
        let var_name = match var {
            Some(s) => self.var_name(cx, s),
            None => self.fresh(cx, "u"),
        };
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
        let decl = |ty: CType, name: &str, init: CExpr| CStmt::Decl {
            ty,
            name: name.to_string(),
            init: Some(init),
            konst: false,
        };
        let mut blk = vec![
            decl(CType::Range, &rn, r),
            decl(CType::I128, &cnt, CExpr::Raw(format!("{rn}.count"))),
            decl(CType::I128, &step, CExpr::Raw(format!("{rn}.step"))),
            decl(CType::I64, &cur, CExpr::Raw(format!("{rn}.first"))),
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
        let (b, brk) = self.loop_body_with(cx, id, head, None, body);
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

    /// 配列・文字列の範囲 for。
    #[allow(clippy::too_many_arguments)]
    fn range_for(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        pat: &HirForPat,
        iter: &HirExpr,
        elem: &Ty,
        out: &mut Vec<CStmt>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) {
        let mut pre = Vec::new();
        let Some(coll) = self.coll_operand(cx, iter, &mut pre) else {
            out.extend(pre);
            return;
        };
        out.extend(pre);
        let iter_ty = self.ty(cx, iter.id);
        let is_vec_bool = matches!(iter_ty, Ty::Vec(ref e) if **e == Ty::Bool);
        // map の要素は `std::pair<const K, V>`（6.6 の表）。
        let elem_cty = match &iter_ty {
            Ty::Coll(kpc_sema::ty::CollTy::Map | kpc_sema::ty::CollTy::HashMap, ts) => {
                CType::Named(format!(
                    "std::pair<const {}, {}>",
                    self.cty(&ts[0]).cpp(),
                    self.cty(&ts[1]).cpp()
                ))
            }
            _ => self.cty(elem),
        };
        let mutable = self.pat_mutable(pat);
        let (var, mut head) = match &pat.kind {
            HirForPatKind::Bind(s) => (self.var_name(cx, *s), Vec::new()),
            HirForPatKind::Wild => (self.fresh(cx, "u"), Vec::new()),
            HirForPatKind::Tuple(_) => {
                let v = self.fresh(cx, "e");
                (v, Vec::new())
            }
        };
        if let HirForPatKind::Tuple(_) = &pat.kind {
            let part = Part {
                expr: CExpr::var(&var),
                ty: elem.clone(),
                lvalue: true,
                bool_storage: false,
            };
            self.bind_one(cx, pat, part, &mut head);
        }
        let (ty, kind) = if is_vec_bool {
            if mutable {
                if let HirForPatKind::Bind(s) = pat.kind {
                    cx.bool_refs.insert(s);
                }
                (CType::Char, RefKind::Ref)
            } else {
                (CType::Bool, RefKind::Value)
            }
        } else if mutable {
            (elem_cty, RefKind::Ref)
        } else {
            (elem_cty, RefKind::ConstRef)
        };
        let (b, brk) = self.loop_body_with(cx, id, head, None, body);
        out.push(CStmt::RangeFor {
            ty,
            kind,
            var,
            iter: coll,
            body: b,
        });
        if let Some(lb) = brk {
            out.push(CStmt::Label(lb));
        }
    }

    /// `enumerate` / `zip` の添字のループ。
    #[allow(clippy::too_many_arguments)]
    fn index_loop(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        pat: &HirForPat,
        enumerate: bool,
        srcs: &[&HirExpr],
        out: &mut Vec<CStmt>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) {
        let mut pre = Vec::new();
        let mut colls = Vec::new();
        for s in srcs {
            let Some(c) = self.coll_operand(cx, s, &mut pre) else {
                out.extend(pre);
                return;
            };
            colls.push((c, self.ty(cx, s.id)));
        }
        out.extend(pre);
        let len_of = |b: &mut Self, c: &CExpr, t: &Ty| -> CExpr {
            match t {
                Ty::Vec(_) | Ty::Str => len_i64(c),
                Ty::Range => {
                    b.use_rt(RuntimeId::Range);
                    CExpr::call("kp_range_len", vec![c.clone()])
                }
                _ => panic!("変換器のバグ（型推論が通さない型）: {t} の enumerate / zip"),
            }
        };
        let i = self.fresh(cx, "i");
        let n = self.fresh(cx, "n");
        let mut bound = len_of(self, &colls[0].0, &colls[0].1);
        for (c, t) in &colls[1..] {
            let l = len_of(self, c, t);
            bound = CExpr::Call {
                f: "std::min".into(),
                targs: vec![CType::I64],
                args: vec![bound, l],
                pos: None,
            };
        }
        out.push(CStmt::Decl {
            ty: CType::I64,
            name: n.clone(),
            init: Some(bound),
            konst: true,
        });
        let mut parts = Vec::new();
        if enumerate {
            parts.push(Part {
                expr: CExpr::var(&i),
                ty: Ty::Int,
                lvalue: false,
                bool_storage: false,
            });
        }
        for (c, t) in &colls {
            parts.push(match t {
                Ty::Vec(e) => Part {
                    expr: CExpr::Index(Box::new(c.clone()), Box::new(CExpr::var(&i))),
                    ty: (**e).clone(),
                    lvalue: true,
                    bool_storage: **e == Ty::Bool,
                },
                Ty::Str => Part {
                    expr: CExpr::Index(Box::new(c.clone()), Box::new(CExpr::var(&i))),
                    ty: Ty::Char,
                    lvalue: true,
                    bool_storage: false,
                },
                _ => Part {
                    expr: CExpr::call("kp_range_at", vec![c.clone(), CExpr::var(&i)]),
                    ty: Ty::Int,
                    lvalue: false,
                    bool_storage: false,
                },
            });
        }
        let mut head = Vec::new();
        self.bind_parts(cx, pat, parts, &mut head);
        let (b, brk) = self.loop_body_with(cx, id, head, None, body);
        out.push(CStmt::For {
            init: Box::new(CStmt::Decl {
                ty: CType::I64,
                name: i.clone(),
                init: Some(CExpr::Lit(CLit::Int(0))),
                konst: false,
            }),
            cond: CExpr::Binary("<", Box::new(CExpr::var(&i)), Box::new(CExpr::var(&n))),
            step: CExpr::Unary("++", Box::new(CExpr::var(&i))),
            body: b,
        });
        if let Some(lb) = brk {
            out.push(CStmt::Label(lb));
        }
    }

    fn pat_mutable(&self, pat: &HirForPat) -> bool {
        match &pat.kind {
            HirForPatKind::Bind(s) => {
                matches!(self.hir.sym(*s).kind, SymbolKind::LoopVar { mutable: true })
            }
            HirForPatKind::Wild => false,
            HirForPatKind::Tuple(ps) => ps.iter().any(|p| self.pat_mutable(p)),
        }
    }

    /// 要素の列をパターンに束縛する（パターンがタプルなら要素ごと、名前ならタプルを作る）。
    fn bind_parts(
        &mut self,
        cx: &mut FnCx,
        pat: &HirForPat,
        parts: Vec<Part>,
        head: &mut Vec<CStmt>,
    ) {
        match &pat.kind {
            HirForPatKind::Tuple(ps) if ps.len() == parts.len() => {
                for (p, part) in ps.iter().zip(parts) {
                    self.bind_one(cx, p, part, head);
                }
            }
            HirForPatKind::Wild => {}
            _ => {
                let ty = Ty::Tuple(parts.iter().map(|p| p.ty.clone()).collect());
                let elems = parts
                    .into_iter()
                    .map(|p| {
                        if p.bool_storage {
                            CExpr::Cast(CType::Bool, Box::new(p.expr))
                        } else {
                            p.expr
                        }
                    })
                    .collect();
                let part = Part {
                    expr: CExpr::Init {
                        ty: self.cty(&ty),
                        elems,
                    },
                    ty,
                    lvalue: false,
                    bool_storage: false,
                };
                self.bind_one(cx, pat, part, head);
            }
        }
    }

    fn bind_one(&mut self, cx: &mut FnCx, pat: &HirForPat, part: Part, head: &mut Vec<CStmt>) {
        match &pat.kind {
            HirForPatKind::Wild => {}
            HirForPatKind::Bind(s) => {
                let name = self.var_name(cx, *s);
                let mutable = self.pat_mutable(pat);
                let (ty, init) = if part.bool_storage {
                    if mutable && part.lvalue {
                        cx.bool_refs.insert(*s);
                        (ref_ty(&CType::Char, true), part.expr)
                    } else {
                        (CType::Bool, CExpr::Cast(CType::Bool, Box::new(part.expr)))
                    }
                } else if part.lvalue {
                    (ref_ty(&self.cty(&part.ty), mutable), part.expr)
                } else {
                    (self.cty(&part.ty), part.expr)
                };
                head.push(CStmt::Decl {
                    ty,
                    name,
                    init: Some(init),
                    konst: !part.lvalue && !mutable,
                });
            }
            HirForPatKind::Tuple(ps) => {
                let Ty::Tuple(ts) = &part.ty else {
                    panic!("変換器のバグ: タプルでない要素のタプルのパターン")
                };
                if part.lvalue {
                    for (k, p) in ps.iter().enumerate() {
                        let sub = Part {
                            expr: tuple_member(part.expr.clone(), k, ts.len()),
                            ty: ts[k].clone(),
                            lvalue: true,
                            bool_storage: false,
                        };
                        self.bind_one(cx, p, sub, head);
                    }
                } else {
                    // 値（作ったタプル）は一度変数に受けてから分ける。
                    let t = self.fresh(cx, "e");
                    head.push(CStmt::Decl {
                        ty: self.cty(&part.ty),
                        name: t.clone(),
                        init: Some(part.expr),
                        konst: true,
                    });
                    for (k, p) in ps.iter().enumerate() {
                        let sub = Part {
                            expr: tuple_member(CExpr::var(&t), k, ts.len()),
                            ty: ts[k].clone(),
                            lvalue: true,
                            bool_storage: false,
                        };
                        self.bind_one(cx, p, sub, head);
                    }
                }
            }
        }
    }
}
