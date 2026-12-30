//! 段階 B の続き：添字・スライス・タプル・配列のリテラル・内包表記・f 文字列・場所・
//! コレクションの `for`（C++出力 6.5〜6.8）。

use crate::build::{Builder, FnCx, Lowered, Val};
use crate::ir::*;
use crate::types::by_value;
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

/// 場所 `v` を要素として持つ入れ物（`a[i].x[j]` なら `a[i].x` と `a`）を足す。
pub(crate) fn containers(v: &CExpr, out: &mut Vec<CExpr>) {
    match v {
        CExpr::Index(b, _) => {
            if b.is_pure() {
                out.push((**b).clone());
            }
            containers(b, out);
        }
        CExpr::Member(b, _) | CExpr::Get(b, _) => containers(b, out),
        _ => {}
    }
}

/// 場所の式に重なった添字の数（`a[i].x[j]` なら 2）。
fn index_depth(e: &CExpr) -> usize {
    match e {
        CExpr::Index(b, _) => 1 + index_depth(b),
        CExpr::Member(b, _) | CExpr::Get(b, _) | CExpr::Cast(_, b) => index_depth(b),
        _ => 0,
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
    /// 場所 `v` の長さを変える前の検査（X0022）。使っている途中の入れ物があるプログラムだけに入れる。
    pub(crate) fn touch(&mut self, v: &CExpr, t: &Ty, pos: Pos, out: &mut Vec<CStmt>) {
        if !self.plan.alias.touch || !v.is_pure() || !has_length(t) {
            return;
        }
        self.use_rt(RuntimeId::Lock);
        out.push(CStmt::DebugOnly(vec![CStmt::Expr(CExpr::Call {
            f: "kp_touch".into(),
            targs: vec![],
            args: vec![
                CExpr::Unary("&", Box::new(v.clone())),
                CExpr::call("sizeof", vec![v.clone()]),
            ],
            pos: Some(pos),
        })]));
    }

    /// 要素を貸している間 `ptrs` の長さを変えさせない文で、`l` の最後の呼び出しを挟む（X0022）。
    fn lock_around(
        &mut self,
        cx: &mut FnCx,
        ptrs: Vec<CExpr>,
        ty: &Ty,
        pos: Pos,
        at: usize,
        l: Lowered,
    ) -> Lowered {
        if ptrs.is_empty() || matches!(l.val, Val::Never) {
            return l;
        }
        self.use_rt(RuntimeId::Lock);
        let Lowered { mut pre, val } = l;
        pre.insert(at, CStmt::LockBegin(ptrs, pos));
        let val = match val {
            Val::Expr(v) if !v.is_pure() => Val::Expr(self.pure_or_temp_force(cx, v, ty, &mut pre)),
            v => v,
        };
        pre.push(CStmt::DebugOnly(vec![CStmt::Expr(CExpr::Call {
            f: "kp_lock_end".into(),
            targs: vec![],
            args: vec![],
            pos: Some(pos),
        })]));
        Lowered { pre, val }
    }

    /// 要素を `ref` で渡す呼び出し。`ptrs` はその要素を持つ入れ物。
    pub(crate) fn lock_refs(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        ptrs: Vec<CExpr>,
        l: Lowered,
    ) -> Lowered {
        if !self.plan.alias.ref_calls.contains(&e.id) {
            return l;
        }
        // 値の無い呼び出しは最後の文になっている
        let at = l.pre.len() - usize::from(matches!(l.val, Val::Unit));
        let (ty, pos) = (self.ty(cx, e.id), self.pos(self.span(e.id)));
        self.lock_around(cx, ptrs, &ty, pos, at, l)
    }

    /// クロージャを受け取る組み込みの呼び出し。クロージャが元のコレクションを書き換えうるときだけ、
    /// 渡した場所（受け手など）を守る。
    pub(crate) fn lock_closure_call(&mut self, cx: &mut FnCx, e: &HirExpr, l: Lowered) -> Lowered {
        if !self.plan.alias.closure_calls.contains(&e.id) {
            return l;
        }
        let mut ptrs = Vec::new();
        let at = match &l.val {
            Val::Expr(v) if !v.is_pure() => {
                given_places(v, &mut ptrs);
                l.pre.len()
            }
            // 最後のループか文がクロージャを呼ぶ
            _ => {
                let k = l
                    .pre
                    .iter()
                    .rposition(|s| matches!(s, CStmt::RangeFor { .. } | CStmt::Expr(_)));
                match k.map(|k| &l.pre[k]) {
                    Some(CStmt::RangeFor { iter, .. }) => given_places(iter, &mut ptrs),
                    Some(CStmt::Expr(x)) => given_places(x, &mut ptrs),
                    _ => {}
                }
                k.unwrap_or(l.pre.len())
            }
        };
        let (ty, pos) = (self.ty(cx, e.id), self.pos(self.span(e.id)));
        self.lock_around(cx, ptrs, &ty, pos, at, l)
    }

    /// `for mut` の本体の先頭に置く、回している入れ物 `colls` を守る文。
    fn loop_guard(&mut self, iter: &HirExpr, colls: &[&CExpr], head: &mut Vec<CStmt>) {
        if !self.plan.alias.loops.contains(&iter.id) {
            return;
        }
        let mut ps = Vec::new();
        for c in colls {
            if is_place(c) && c.is_pure() {
                ps.push((*c).clone());
            }
            containers(c, &mut ps);
        }
        if !ps.is_empty() {
            self.use_rt(RuntimeId::Lock);
            head.insert(0, CStmt::LockGuard(ps, self.pos(self.span(iter.id))));
        }
    }

    /// 範囲 for で回す入れ物。本体が書き換えうるときは、次へ進む前に確かめる（X0022）。
    fn walked(&mut self, iter: &HirExpr, t: &Ty, coll: CExpr) -> CExpr {
        if !self.plan.alias.loops.contains(&iter.id) || *t == Ty::Range || !is_place(&coll) {
            return coll;
        }
        self.use_rt(RuntimeId::Lock);
        CExpr::Check {
            f: format!("kp_walk<{}>", self.cty(t).cpp()),
            inner: Box::new(CExpr::Arg(0)),
            args: vec![coll],
            pos: self.pos(self.span(iter.id)),
        }
    }

    /// 部分式を左から右に評価する（6.1 の規則 1）。`ordered` なら C++ 側も左から右に評価する
    /// 文脈（波括弧の初期化）で、前置きの文が後ろにあるときだけ一時変数に取る。
    pub(crate) fn sequence(
        &mut self,
        cx: &mut FnCx,
        parts: Vec<(Lowered, Ty)>,
        pre: &mut Vec<CStmt>,
        ordered: bool,
    ) -> Option<Vec<CExpr>> {
        self.sequence_in(cx, parts, pre, ordered, First::Value, false)
    }

    /// [`Self::sequence`] と同じ。ただし読むだけのメソッドの受け手と組み込み関数の引数なので、
    /// コレクションと ACL の型の場所は写さない（6.1）。
    pub(crate) fn sequence_read(
        &mut self,
        cx: &mut FnCx,
        parts: Vec<(Lowered, Ty)>,
        pre: &mut Vec<CStmt>,
    ) -> Option<Vec<CExpr>> {
        self.sequence_in(cx, parts, pre, false, First::Value, true)
    }

    /// [`Self::sequence`] と同じ。ただし先頭は書き換える場所（書き換えるメソッドの受け手や
    /// `chmin` の第 1 引数）なので、守るときは値の写しでなく参照に取る（`ref` の実引数と同じ）。
    pub(crate) fn sequence_place(
        &mut self,
        cx: &mut FnCx,
        parts: Vec<(Lowered, Ty)>,
        pre: &mut Vec<CStmt>,
    ) -> Option<Vec<CExpr>> {
        self.sequence_in(cx, parts, pre, false, First::Place, true)
    }

    fn sequence_in(
        &mut self,
        cx: &mut FnCx,
        parts: Vec<(Lowered, Ty)>,
        pre: &mut Vec<CStmt>,
        ordered: bool,
        first: First,
        borrow: bool,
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
            let guard = matches!(last, Some(k) if i < k) && !self.is_stable(&v, cx);
            if guard
                && borrow
                && !(first == First::Place && i == 0)
                && is_shared(&t)
                && is_place(&v)
            {
                vals.push(self.borrowed(cx, v, &t, pre));
            } else if first == First::Place && i == 0 {
                // 変数そのもの（とそのフィールド）は、後ろの式が何をしても場所が変わらない
                if !guard || is_fixed_place(&v) {
                    vals.push(v);
                    continue;
                }
                let r = self.fresh(cx, "r");
                pre.push(CStmt::Decl {
                    ty: CType::Named(format!("{}&", self.cty(&t).cpp())),
                    name: r.clone(),
                    init: Some(v),
                    konst: false,
                });
                vals.push(CExpr::Var(r));
            } else if guard {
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

    /// 読むだけの場所を写さずに持つ。変数そのものはそのまま、添字を含む場所は参照に取る。
    pub(crate) fn borrowed(
        &mut self,
        cx: &mut FnCx,
        v: CExpr,
        t: &Ty,
        pre: &mut Vec<CStmt>,
    ) -> CExpr {
        if is_fixed_place(&v) {
            return v;
        }
        let r = self.fresh(cx, "r");
        pre.push(CStmt::Decl {
            ty: CType::Named(format!("const {}&", self.cty(t).cpp())),
            name: r.clone(),
            init: Some(v),
            konst: false,
        });
        CExpr::Var(r)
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
                    CExpr::Init { .. }
                        | CExpr::Construct { .. }
                        | CExpr::Call { .. }
                        | CExpr::Lit(_)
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

    /// 回すたびに書く入れ物の式 `g[t]` の添字（`map` ならキー）を、ループの前に決めておく。本体が `t` を
    /// 書き換えても、回す入れ物が途中で変わらないように。
    fn freeze(&mut self, cx: &mut FnCx, c: CExpr, out: &mut Vec<CStmt>) -> CExpr {
        let fix = |me: &mut Self, cx: &mut FnCx, ty: CType, i: CExpr, out: &mut Vec<CStmt>| {
            if matches!(i, CExpr::Lit(_)) {
                return i;
            }
            let v = me.fresh(cx, "x");
            out.push(CStmt::Decl {
                ty,
                name: v.clone(),
                init: Some(i),
                konst: true,
            });
            CExpr::Var(v)
        };
        match c {
            CExpr::Index(b, i) => {
                let b = self.freeze(cx, *b, out);
                let i = fix(self, cx, CType::I64, *i, out);
                CExpr::Index(Box::new(b), Box::new(i))
            }
            CExpr::Call {
                f,
                targs,
                mut args,
                pos,
            } if f == "kp_map_cref" && args.len() == 2 => {
                let key = CType::Named(format!("{}::key_type", targs[0].cpp()));
                let k = args.pop().unwrap();
                let m = self.freeze(cx, args.pop().unwrap(), out);
                let k = fix(self, cx, key, k, out);
                CExpr::Call {
                    f,
                    targs,
                    args: vec![m, k],
                    pos,
                }
            }
            CExpr::Member(b, f) => CExpr::Member(Box::new(self.freeze(cx, *b, out)), f),
            CExpr::Get(b, k) => CExpr::Get(Box::new(self.freeze(cx, *b, out)), k),
            c => c,
        }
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
                // 要素数の検査で `b` を 2 回書くので、添字の深い重なりは参照に受けて倍々にしない
                let b = if index_depth(&b) < 4 {
                    b
                } else if write {
                    let r = self.fresh(cx, "r");
                    pre.push(CStmt::Decl {
                        ty: CType::Named(format!("{}&", self.cty(&bt).cpp())),
                        name: r.clone(),
                        init: Some(b),
                        konst: false,
                    });
                    CExpr::Var(r)
                } else {
                    self.borrowed(cx, b, &bt, &mut pre)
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
                    inner: Box::new(CExpr::Arg(0)),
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
                Box::new(CExpr::Arg(0)),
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
        self.comp_level(cx, clauses, None, elem, &mut pre, &mut |_, _, x| {
            vec![CStmt::Expr(CExpr::MethodCall {
                recv: Box::new(CExpr::var(&v)),
                name: "push_back".into(),
                args: vec![x],
            })]
        });
        value(pre, CExpr::Var(v))
    }

    /// `sum(e for x in a)` など（6.7）。配列を作らず、要素を 1 つずつ一時変数へ畳む。
    /// `any`・`all` は答えが決まったところで全部のループを抜ける。
    pub(crate) fn aggregate(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        b: Builtin,
        arg: &HirExpr,
    ) -> Lowered {
        let HirExprKind::Comprehension { elem, clauses, .. } = &arg.kind else {
            unreachable!()
        };
        let pos = Some(self.pos(self.span(e.id)));
        let Ty::Vec(el) = self.ty_of(cx, arg) else {
            unreachable!()
        };
        let t = self.cty(&el);
        let decl = |ty: CType, name: &str, init: CExpr| CStmt::Decl {
            ty,
            name: name.into(),
            init: Some(init),
            konst: false,
        };
        let bool_lit = |v: bool| CExpr::Lit(CLit::Bool(v));
        let acc = self.fresh(cx, "r");
        let zero = CExpr::Init {
            ty: t.clone(),
            elems: vec![],
        };
        let call = |f: &str, targs: Vec<CType>, args: Vec<CExpr>, pos: Option<Pos>| CExpr::Call {
            f: f.into(),
            targs,
            args,
            pos,
        };
        let mut pre = Vec::new();
        match b {
            Builtin::Any | Builtin::All => {
                let all = b == Builtin::All;
                pre.push(decl(CType::Bool, &acc, bool_lit(all)));
                self.comp_level(cx, clauses, Some(e.id), elem, &mut pre, &mut |b, cx, x| {
                    let set =
                        CExpr::Binary("=", Box::new(CExpr::var(&acc)), Box::new(bool_lit(!all)));
                    vec![CStmt::If {
                        cond: if all {
                            CExpr::Unary("!", Box::new(x))
                        } else {
                            x
                        },
                        then: vec![CStmt::Expr(set), b.jump(cx, e.id, true)],
                        els: vec![],
                    }]
                });
                value(pre, CExpr::Var(acc))
            }
            Builtin::Sum => {
                self.use_rt(RuntimeId::Agg);
                pre.push(decl(t.clone(), &acc, zero));
                self.comp_level(cx, clauses, None, elem, &mut pre, &mut |_, _, x| {
                    let args = vec![CExpr::var(&acc), x];
                    vec![CStmt::Expr(call("kp_agg_sum", vec![t.clone()], args, pos))]
                });
                value(pre, CExpr::Var(acc))
            }
            _ => {
                self.use_rt(RuntimeId::Agg);
                let seen = self.fresh(cx, "s");
                pre.push(decl(t.clone(), &acc, zero));
                pre.push(decl(CType::Bool, &seen, bool_lit(false)));
                let less = CType::Named(self.less_ty(&el));
                let f = format!("kp_agg_{}", b.name());
                self.comp_level(cx, clauses, None, elem, &mut pre, &mut |_, _, x| {
                    let args = vec![CExpr::var(&acc), CExpr::var(&seen), x];
                    vec![CStmt::Expr(call(
                        &f,
                        vec![t.clone(), less.clone()],
                        args,
                        None,
                    ))]
                });
                let is_max = bool_lit(b == Builtin::Max);
                let args = vec![CExpr::Var(acc), CExpr::Var(seen), is_max];
                value(pre, call("kp_agg_got", vec![t], args, pos))
            }
        }
    }

    fn comp_level(
        &mut self,
        cx: &mut FnCx,
        clauses: &[HirCompClause],
        // 途中で抜けるときの行き先の番号（一番外のループに付ける）
        id: Option<NodeId>,
        elem: &HirExpr,
        out: &mut Vec<CStmt>,
        leaf: &mut dyn FnMut(&mut Self, &mut FnCx, CExpr) -> Vec<CStmt>,
    ) {
        let (c, rest) = clauses.split_first().expect("内包表記には節がある");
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
            if !rest.is_empty() {
                b.comp_level(cx, rest, None, elem, &mut body, leaf);
            } else {
                let l = b.expr(cx, elem);
                body.extend(l.pre);
                if let Val::Expr(x) = l.val {
                    body.extend(leaf(b, cx, x));
                }
            }
            body
        };
        self.for_each(cx, id, &c.pat, &c.iter, out, &mut body);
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
                HirFStrPart::Expr(x, spec) => {
                    let t = self.ty_of(cx, x);
                    let l = self.expr(cx, x);
                    pre.extend(l.pre);
                    match l.val {
                        Val::Expr(e) => {
                            let s = match spec {
                                Some(FmtSpec::Prec(n)) => {
                                    self.use_rt(RuntimeId::Text);
                                    CExpr::Call {
                                        f: "kp_fmt_prec".into(),
                                        targs: vec![self.cty(&t)],
                                        args: vec![e, CExpr::Lit(CLit::Int(*n as i64))],
                                        pos: None,
                                    }
                                }
                                _ => CExpr::call(self.tostr_fn(&t), vec![e]),
                            };
                            let s = match spec {
                                Some(FmtSpec::Zero(n)) => {
                                    self.use_rt(RuntimeId::Text);
                                    let n = CExpr::Lit(CLit::Int(*n as i64));
                                    CExpr::call("kp_fmt_zero", vec![s, n])
                                }
                                _ => s,
                            };
                            pre.push(append(&v, s));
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
            CollTy::OrdSet | CollTy::OrdMultiSet | CollTy::MinHeap | CollTy::MaxHeap
                if !vs.is_empty() =>
            {
                self.use_rt(RuntimeId::Coll);
                let f = if matches!(k, CollTy::OrdSet | CollTy::OrdMultiSet) {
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
        if let Some(CallTarget::Builtin(b)) = self.typed.callees.get(&(cx.inst, iter.id)).cloned()
            && b.iter_only()
        {
            let srcs: Vec<&HirExpr> = match &iter.kind {
                HirExprKind::Call { args, .. } => args.iter().map(|a| &a.value).collect(),
                HirExprKind::MethodCall { recv, .. } => vec![&**recv],
                _ => unreachable!(),
            };
            match b {
                Builtin::Combinations | Builtin::Permutations | Builtin::Subsets => {
                    self.state_loop(cx, id, pat, iter, b, &srcs, out, body)
                }
                Builtin::Adj4 | Builtin::Adj8 => self.grid_loop(cx, id, pat, b, &srcs, out, body),
                Builtin::Enumerate if !self.indexable(cx, srcs[0]) => {
                    self.count_loop(cx, id, pat, iter, srcs[0], out, body)
                }
                _ => self.index_loop(cx, id, pat, iter, b, &srcs, out, body),
            }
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
            Ty::Opaque(_) => {
                let t = Ty::Tuple(vec![Ty::Int, Ty::Int]);
                self.range_for(cx, id, pat, iter, &t, out, body)
            }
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
            // `interval_set` は `std::map<i64, i64>` の要素をそのまま回す
            Ty::Opaque(_) => CType::Named("std::pair<const i64, i64>".into()),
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
        } else if matches!(pat.kind, HirForPatKind::Bind(s) if self.copies(s, elem)) {
            (elem_cty, RefKind::Value)
        } else {
            (elem_cty, RefKind::ConstRef)
        };
        let coll = if mutable {
            self.loop_guard(iter, &[&coll], &mut head);
            coll
        } else {
            self.walked(iter, &iter_ty, coll)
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

    /// 添字で読める回す値か（配列・`deque`・`str`・範囲）。
    fn indexable(&self, cx: &FnCx, e: &HirExpr) -> bool {
        matches!(
            self.ty(cx, e.id),
            Ty::Vec(_) | Ty::Str | Ty::Range | Ty::Coll(kpc_sema::ty::CollTy::Deque, _)
        )
    }

    /// 回す値の要素の型と、その C++ の型（map は `std::pair<const K, V>`。6.6 の表）。
    fn elem_of(&mut self, t: &Ty) -> (Ty, CType) {
        use kpc_sema::ty::CollTy as K;
        match t {
            Ty::Coll(K::Map | K::HashMap, ts) => {
                let c = CType::Named(format!(
                    "std::pair<const {}, {}>",
                    self.cty(&ts[0]).cpp(),
                    self.cty(&ts[1]).cpp()
                ));
                (Ty::Tuple(vec![ts[0].clone(), ts[1].clone()]), c)
            }
            Ty::Vec(e) => ((**e).clone(), self.elem_storage(e)),
            Ty::Coll(_, ts) => (ts[0].clone(), self.cty(&ts[0])),
            Ty::Str => (Ty::Char, CType::Char),
            Ty::Range => (Ty::Int, CType::I64),
            Ty::Opaque(kpc_sema::ty::OpaqueTy::IntervalSet) => (
                Ty::Tuple(vec![Ty::Int, Ty::Int]),
                CType::Named("std::pair<const i64, i64>".into()),
            ),
            _ => panic!("変換器のバグ（型推論が通さない型）: {t} の要素"),
        }
    }

    /// 回す値を配列（`std::vector`）の式にする。配列はそのまま、ほかは要素を写す。
    fn items(&mut self, cx: &mut FnCx, e: &HirExpr, pre: &mut Vec<CStmt>) -> Option<(CExpr, Ty)> {
        let c = self.coll_operand(cx, e, pre)?;
        let t = self.ty(cx, e.id);
        self.items_of(cx, c, &t, pre)
    }

    fn items_of(
        &mut self,
        cx: &mut FnCx,
        c: CExpr,
        t: &Ty,
        pre: &mut Vec<CStmt>,
    ) -> Option<(CExpr, Ty)> {
        if let Ty::Vec(el) = t {
            return Some((c, (**el).clone()));
        }
        self.use_rt(RuntimeId::Iter);
        let (el, _) = self.elem_of(t);
        let v = if *t == Ty::Range {
            CExpr::call("kp_range_items", vec![c])
        } else {
            CExpr::Call {
                f: "kp_items".into(),
                targs: vec![self.elem_storage(&el), self.cty(t)],
                args: vec![c],
                pos: None,
            }
        };
        let name = self.fresh(cx, "c");
        pre.push(CStmt::Decl {
            ty: self.cty(&Ty::Vec(Box::new(el.clone()))),
            name: name.clone(),
            init: Some(v),
            konst: true,
        });
        Some((CExpr::Var(name), el))
    }

    /// `enumerate` を添字で読めない入れ物に使ったとき：範囲 for の先頭で数える（6.6）。
    #[allow(clippy::too_many_arguments)]
    fn count_loop(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        pat: &HirForPat,
        iter: &HirExpr,
        src: &HirExpr,
        out: &mut Vec<CStmt>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) {
        let coll = self.coll_operand(cx, src, out);
        let Some(coll) = coll else { return };
        let t = self.ty(cx, src.id);
        let (el, elc) = self.elem_of(&t);
        let k = self.fresh(cx, "k");
        let var = self.fresh(cx, "e");
        out.push(CStmt::Decl {
            ty: CType::I64,
            name: k.clone(),
            init: Some(CExpr::Lit(CLit::Int(-1))),
            konst: false,
        });
        let mut head = vec![CStmt::Expr(CExpr::Unary("++", Box::new(CExpr::var(&k))))];
        let parts = vec![
            Part {
                expr: CExpr::var(&k),
                ty: Ty::Int,
                lvalue: false,
                bool_storage: false,
            },
            Part {
                expr: CExpr::var(&var),
                ty: el,
                lvalue: true,
                bool_storage: false,
            },
        ];
        self.bind_parts(cx, pat, parts, &mut head);
        let coll = self.walked(iter, &t, coll);
        let (b, brk) = self.loop_body_with(cx, id, head, None, body);
        out.push(CStmt::RangeFor {
            ty: elc,
            kind: RefKind::ConstRef,
            var,
            iter: coll,
            body: b,
        });
        if let Some(lb) = brk {
            out.push(CStmt::Label(lb));
        }
    }

    /// `combinations`・`permutations`・`subsets`：状態の構造体の `next()` で回す。
    #[allow(clippy::too_many_arguments)]
    fn state_loop(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        pat: &HirForPat,
        iter: &HirExpr,
        b: Builtin,
        srcs: &[&HirExpr],
        out: &mut Vec<CStmt>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) {
        self.use_rt(RuntimeId::Iter);
        let pos = Some(self.pos(self.span(iter.id)));
        let mut args = Vec::new();
        let mut targs = Vec::new();
        let el = if b == Builtin::Subsets {
            Ty::Int
        } else {
            let Some((c, el)) = self.items(cx, srcs[0], out) else {
                return;
            };
            targs.push(self.elem_storage(&el));
            args.push(c);
            el
        };
        if let Some(n) = srcs.get(args.len()) {
            let Some(v) = self.operands(cx, &[n], out) else {
                return;
            };
            args.extend(v);
        }
        let sty = match targs.first() {
            Some(t) => format!("kp_{}<{}>", b.name(), t.cpp()),
            None => format!("kp_{}", b.name()),
        };
        let st = self.fresh(cx, "it");
        out.push(CStmt::Decl {
            ty: CType::Named(sty),
            name: st.clone(),
            init: Some(CExpr::Call {
                f: format!("kp_make_{}", b.name()),
                targs,
                args,
                pos: if b == Builtin::Permutations {
                    None
                } else {
                    pos
                },
            }),
            konst: false,
        });
        let mut head = Vec::new();
        let part = Part {
            expr: CExpr::Member(Box::new(CExpr::var(&st)), "cur".into()),
            ty: Ty::Vec(Box::new(el)),
            // 書き換える束縛には写しを渡す（列挙の状態を壊さない）
            lvalue: !self.pat_mutable(pat),
            bool_storage: false,
        };
        self.bind_one(cx, pat, part, &mut head);
        let (bd, brk) = self.loop_body_with(cx, id, head, None, body);
        out.push(CStmt::While {
            cond: CExpr::MethodCall {
                recv: Box::new(CExpr::var(&st)),
                name: "next".into(),
                args: vec![],
            },
            body: bd,
        });
        if let Some(lb) = brk {
            out.push(CStmt::Label(lb));
        }
    }

    /// 添字 `i` の要素。
    fn item_at(&mut self, c: &CExpr, t: &Ty, i: CExpr) -> Part {
        if *t == Ty::Range {
            return Part {
                expr: CExpr::call("kp_range_at", vec![c.clone(), i]),
                ty: Ty::Int,
                lvalue: false,
                bool_storage: false,
            };
        }
        let (el, _) = self.elem_of(t);
        Part {
            expr: CExpr::Index(Box::new(c.clone()), Box::new(i)),
            bool_storage: matches!(t, Ty::Vec(_)) && el == Ty::Bool,
            ty: el,
            lvalue: true,
        }
    }

    /// `adj4(g, i, j)`・`adj8(g, i, j)`：8 方向の表を回し（`adj4` は 1 つおき）、盤の外なら飛ばす。
    /// 盤の大きさは回るたびに読むので、本体が `g` を書き換えてもよい。
    #[allow(clippy::too_many_arguments)]
    fn grid_loop(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        pat: &HirForPat,
        b: Builtin,
        srcs: &[&HirExpr],
        out: &mut Vec<CStmt>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) {
        self.use_rt(RuntimeId::Adj);
        let bin =
            |op: &'static str, x: CExpr, y: CExpr| CExpr::Binary(op, Box::new(x), Box::new(y));
        let int = |v: i64| CExpr::Lit(CLit::Int(v));
        let decl = |name: &str, init: CExpr| CStmt::Decl {
            ty: CType::I64,
            name: name.to_string(),
            init: Some(init),
            konst: true,
        };
        let Some(g) = self.coll_operand(cx, srcs[0], out) else {
            return;
        };
        let g = self.freeze(cx, g, out);
        let Some(at) = self.operands(cx, &srcs[1..], out) else {
            return;
        };
        let k = self.fresh(cx, "k");
        let mut head = Vec::new();
        let mut parts = Vec::new();
        let mut near = vec![g];
        for (v, (from, table)) in at.into_iter().zip([("i", "kp_adj_di"), ("j", "kp_adj_dj")]) {
            let base = self.fresh(cx, from);
            out.push(decl(&base, v));
            let to = self.fresh(cx, from);
            let table = CExpr::Lit(CLit::Named(table.into()));
            let d = CExpr::Index(Box::new(table), Box::new(CExpr::var(&k)));
            head.push(decl(
                &to,
                CExpr::call("kp_adj_to", vec![CExpr::var(&base), d]),
            ));
            near.push(CExpr::var(&to));
            parts.push(Part {
                expr: CExpr::Var(to),
                ty: Ty::Int,
                lvalue: false,
                bool_storage: false,
            });
        }
        let gt = self.cty(&self.ty(cx, srcs[0].id));
        head.push(CStmt::If {
            cond: CExpr::Unary(
                "!",
                Box::new(CExpr::Call {
                    f: "kp_in_grid".into(),
                    targs: vec![gt],
                    args: near,
                    pos: None,
                }),
            ),
            then: vec![CStmt::Continue],
            els: vec![],
        });
        self.bind_parts(cx, pat, parts, &mut head);
        let (bd, brk) = self.loop_body_with(cx, id, head, None, body);
        let step = if b == Builtin::Adj4 { 2 } else { 1 };
        out.push(CStmt::For {
            init: Box::new(CStmt::Decl {
                ty: CType::I64,
                name: k.clone(),
                init: Some(int(0)),
                konst: false,
            }),
            cond: bin("<", CExpr::var(&k), int(8)),
            step: bin("+=", CExpr::var(&k), int(step)),
            body: bd,
        });
        if let Some(lb) = brk {
            out.push(CStmt::Label(lb));
        }
    }

    /// 添字のループ（`enumerate`・`zip`・`product`・`windows`・`pairwise`）。
    #[allow(clippy::too_many_arguments)]
    fn index_loop(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        pat: &HirForPat,
        iter: &HirExpr,
        b: Builtin,
        srcs: &[&HirExpr],
        out: &mut Vec<CStmt>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) {
        let bin =
            |op: &'static str, x: CExpr, y: CExpr| CExpr::Binary(op, Box::new(x), Box::new(y));
        let int = |v: i64| CExpr::Lit(CLit::Int(v));
        let mut colls = Vec::new();
        let sources = if b == Builtin::Windows { 1 } else { srcs.len() };
        for s in &srcs[..sources] {
            if self.indexable(cx, s) {
                let Some(c) = self.coll_operand(cx, s, out) else {
                    return;
                };
                let c = self.freeze(cx, c, out);
                colls.push((c, self.ty(cx, s.id)));
            } else {
                let Some((c, el)) = self.items(cx, s, out) else {
                    return;
                };
                colls.push((c, Ty::Vec(Box::new(el))));
            }
        }
        let mut lens = Vec::new();
        for (c, t) in &colls {
            lens.push(if *t == Ty::Range {
                self.use_rt(RuntimeId::Range);
                CExpr::call("kp_range_len", vec![c.clone()])
            } else {
                len_i64(c)
            });
        }
        let i = self.fresh(cx, "i");
        let n = self.fresh(cx, "n");
        let decl = |name: &str, init: CExpr| CStmt::Decl {
            ty: CType::I64,
            name: name.to_string(),
            init: Some(init),
            konst: true,
        };
        let at = CExpr::var(&i);
        let mut parts = Vec::new();
        // 本体が書き換えうるときに、回るたびに確かめる添字（入れ物の番号と組）
        let mut reads: Vec<(usize, CExpr)> = Vec::new();
        let mut single = None;
        let bound = match b {
            Builtin::Product => {
                // i 番目は (a[i / m], b[i % m])（m は b の長さ）
                let m = self.fresh(cx, "m");
                out.push(decl(&m, lens[1].clone()));
                let mv = CExpr::var(&m);
                parts.push(self.item_at(
                    &colls[0].0,
                    &colls[0].1,
                    bin("/", at.clone(), mv.clone()),
                ));
                reads.push((0, bin("/", at.clone(), mv.clone())));
                reads.push((1, bin("%", at.clone(), mv.clone())));
                parts.push(self.item_at(&colls[1].0, &colls[1].1, bin("%", at, mv.clone())));
                bin("*", lens[0].clone(), mv)
            }
            Builtin::Pairwise => {
                let (c, t) = colls[0].clone();
                reads.push((0, bin("+", at.clone(), int(1))));
                parts.push(self.item_at(&c, &t, at.clone()));
                parts.push(self.item_at(&c, &t, bin("+", at, int(1))));
                bin("-", lens[0].clone(), int(1))
            }
            Builtin::Windows => {
                self.use_rt(RuntimeId::Iter);
                let Some(mut kv) = self.operands(cx, &[srcs[1]], out) else {
                    return;
                };
                let k = self.fresh(cx, "w");
                out.push(decl(&k, kv.pop().unwrap()));
                let (mut c, mut t) = colls[0].clone();
                if !matches!(t, Ty::Vec(_) | Ty::Str) {
                    // deque・範囲は区間を写せるように配列にする
                    let Some((c2, el)) = self.items_of(cx, c, &t, out) else {
                        return;
                    };
                    c = c2;
                    t = Ty::Vec(Box::new(el));
                }
                if colls[0].0 == c {
                    reads.push((0, bin("-", bin("+", at.clone(), CExpr::var(&k)), int(1))));
                }
                let (f, targs) = match &t {
                    Ty::Vec(el) => ("kp_slice_vec", vec![self.elem_storage(el)]),
                    _ => ("kp_slice_str", vec![]),
                };
                single = Some(Part {
                    expr: CExpr::Call {
                        f: f.into(),
                        targs,
                        args: vec![c, at.clone(), bin("+", at, CExpr::var(&k))],
                        pos: None,
                    },
                    ty: t,
                    lvalue: false,
                    bool_storage: false,
                });
                CExpr::Call {
                    f: "kp_windows_count".into(),
                    targs: vec![],
                    args: vec![lens[0].clone(), CExpr::var(&k)],
                    pos: Some(self.pos(self.span(iter.id))),
                }
            }
            _ => {
                if b == Builtin::Enumerate {
                    parts.push(Part {
                        expr: at.clone(),
                        ty: Ty::Int,
                        lvalue: false,
                        bool_storage: false,
                    });
                }
                for (k, (c, t)) in colls.iter().enumerate() {
                    reads.push((k, at.clone()));
                    parts.push(self.item_at(c, t, at.clone()));
                }
                let mut ls = lens.into_iter();
                let first = ls.next().unwrap();
                ls.fold(first, |x, y| CExpr::Call {
                    f: "std::min".into(),
                    targs: vec![CType::I64],
                    args: vec![x, y],
                    pos: None,
                })
            }
        };
        out.push(decl(&n, bound));
        let mut head = Vec::new();
        match single {
            Some(p) => self.bind_one(cx, pat, p, &mut head),
            None => self.bind_parts(cx, pat, parts, &mut head),
        }
        if self.plan.alias.loops.contains(&iter.id) {
            if self.pat_mutable(pat) {
                let cs: Vec<&CExpr> = colls.iter().map(|(c, _)| c).collect();
                self.loop_guard(iter, &cs, &mut head);
            } else {
                let mut checks = Vec::new();
                for (k, at) in reads {
                    let (c, t) = &colls[k];
                    if *t != Ty::Range {
                        self.use_rt(RuntimeId::Lock);
                        checks.push(CStmt::Expr(CExpr::Call {
                            f: "kp_loop_at".into(),
                            targs: vec![],
                            args: vec![at, len_i64(c)],
                            pos: Some(self.pos(self.span(iter.id))),
                        }));
                    }
                }
                if !checks.is_empty() {
                    head.insert(0, CStmt::DebugOnly(checks));
                }
            }
        }
        let (bd, brk) = self.loop_body_with(cx, id, head, None, body);
        out.push(CStmt::For {
            init: Box::new(CStmt::Decl {
                ty: CType::I64,
                name: i.clone(),
                init: Some(int(0)),
                konst: false,
            }),
            cond: bin("<", CExpr::var(&i), CExpr::var(&n)),
            step: CExpr::Unary("++", Box::new(CExpr::var(&i))),
            body: bd,
        });
        if let Some(lb) = brk {
            out.push(CStmt::Label(lb));
        }
    }

    /// `mut` の無い `for` の変数を、要素の参照でなく写しで受けるか（6.6）。小さい値と、ループの
    /// 本体が回している変数を書き換えうるもの。
    fn copies(&self, s: SymbolId, t: &Ty) -> bool {
        by_value(t) || self.plan.alias.vars.contains(&s)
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
                let copy = !mutable && self.copies(*s, &part.ty);
                let (ty, init) = if part.bool_storage {
                    if mutable && part.lvalue {
                        cx.bool_refs.insert(*s);
                        (ref_ty(&CType::Char, true), part.expr)
                    } else {
                        (CType::Bool, CExpr::Cast(CType::Bool, Box::new(part.expr)))
                    }
                } else if part.lvalue && !copy {
                    (ref_ty(&self.cty(&part.ty), mutable), part.expr)
                } else {
                    (self.cty(&part.ty), part.expr)
                };
                head.push(CStmt::Decl {
                    ty,
                    name,
                    init: Some(init),
                    konst: (!part.lvalue || copy) && !mutable,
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

/// 添字を含まない場所（変数と、そのフィールド・タプルの要素）か。
fn is_fixed_place(v: &CExpr) -> bool {
    match v {
        CExpr::Var(_) => true,
        CExpr::Member(b, _) | CExpr::Get(b, _) | CExpr::Unary("*", b) => is_fixed_place(b),
        _ => false,
    }
}

/// 呼び出しに渡している場所（とそれを持つ入れ物）。
fn given_places(v: &CExpr, out: &mut Vec<CExpr>) {
    if is_place(v) && v.is_pure() {
        if !out.contains(v) {
            out.push(v.clone());
            containers(v, out);
        }
        return;
    }
    match v {
        CExpr::Call { args, .. } => args.iter().for_each(|a| given_places(a, out)),
        CExpr::MethodCall { recv, args, .. } => {
            given_places(recv, out);
            args.iter().for_each(|a| given_places(a, out));
        }
        CExpr::Cast(_, b) => given_places(b, out),
        _ => {}
    }
}

/// 長さの変わる入れ物を含む型か。
fn has_length(t: &Ty) -> bool {
    match t {
        Ty::Vec(_) | Ty::Str | Ty::Coll(..) | Ty::Struct(..) | Ty::Opaque(_) => true,
        Ty::Tuple(ts) => ts.iter().any(has_length),
        _ => false,
    }
}

/// [`Builder::sequence`] の先頭の部分式の扱い。
#[derive(Clone, Copy, PartialEq, Eq)]
enum First {
    Value,
    /// 書き換える場所
    Place,
}

/// 読むだけなら写さない型（コレクションと ACL の型。6.1）。
pub(crate) fn is_shared(t: &Ty) -> bool {
    matches!(t, Ty::Vec(_) | Ty::Coll(..) | Ty::Acl(_) | Ty::Opaque(_))
}

/// 変数から添字とフィールドだけでたどる場所か（一時的な値を含まない）。
pub(crate) fn is_place(v: &CExpr) -> bool {
    match v {
        CExpr::Index(b, _) => is_place(b),
        CExpr::Member(b, _) | CExpr::Get(b, _) | CExpr::Unary("*", b) => is_place(b),
        CExpr::Call { f, args, .. } => f == "kp_map_cref" && is_place(&args[0]),
        CExpr::Var(_) => true,
        _ => false,
    }
}
