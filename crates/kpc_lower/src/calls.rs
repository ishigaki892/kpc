//! 組み込み関数・型名の呼び出し・メソッドの下げ（C++出力 6.3・6.9・8.3）。

use crate::build::{Builder, FnCx, Lowered, Val, ctype};
use crate::coll::{elem_storage, functor_call, len_i64, never, value};
use crate::ir::*;
use kpc_sema::hir::*;
use kpc_sema::ty::Ty;
use kpc_sema::typed::CallTarget;

fn unit(pre: Vec<CStmt>) -> Lowered {
    Lowered {
        pre,
        val: Val::Unit,
    }
}

fn int_suffix(t: &Ty) -> &'static str {
    match t {
        Ty::Int => "i64",
        Ty::I128 => "i128",
        Ty::Float => "f64",
        Ty::F80 => "f80",
        _ => panic!("変換器のバグ: 数値でない型 {t}"),
    }
}

fn begin_end(c: &CExpr) -> Vec<CExpr> {
    ["begin", "end"]
        .iter()
        .map(|m| CExpr::MethodCall {
            recv: Box::new(c.clone()),
            name: (*m).into(),
            args: vec![],
        })
        .collect()
}

impl Builder<'_> {
    /// 実引数をすべて左から右に評価する。
    fn args_vals(
        &mut self,
        cx: &mut FnCx,
        args: &[HirArg],
        pre: &mut Vec<CStmt>,
    ) -> Option<Vec<CExpr>> {
        let parts = args.iter().map(|a| self.part(cx, &a.value)).collect();
        self.sequence(cx, parts, pre, false)
    }

    /// 組み込み関数の呼び出し（8.3）。
    pub(crate) fn builtin_call(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        b: Builtin,
        args: &[HirArg],
    ) -> Lowered {
        let pos = Some(self.pos(self.hir.span(e.id)));
        let ty = self.ty(cx, e.id);
        let mut pre = Vec::new();
        let atys: Vec<Ty> = args.iter().map(|a| self.ty_of(cx, &a.value)).collect();
        let Some(mut vs) = self.args_vals(cx, args, &mut pre) else {
            return never(pre);
        };
        let call = |f: &str, targs: Vec<CType>, args: Vec<CExpr>, pos: Option<Pos>| CExpr::Call {
            f: f.into(),
            targs,
            args,
            pos,
        };
        let v = match b {
            Builtin::Len => match &atys[0] {
                Ty::Range => {
                    self.use_rt(RuntimeId::Range);
                    call("kp_range_len", vec![], vs, pos)
                }
                _ => len_i64(&vs[0]),
            },
            Builtin::Max | Builtin::Min => {
                let is_max = b == Builtin::Max;
                if vs.len() == 1 {
                    let Ty::Vec(el) = &atys[0] else {
                        panic!("変換器のバグ（未実装）: {} の max / min", atys[0])
                    };
                    self.use_rt(RuntimeId::Builtin);
                    let c = ctype(&atys[0]);
                    let t = elem_storage(el);
                    let name = if is_max { "kp_max" } else { "kp_min" };
                    let r = if Self::has_char(el) {
                        let l = self.less_ty(el);
                        call(&format!("{name}_by"), vec![t, c, CType::Named(l)], vs, pos)
                    } else {
                        call(&format!("{name}_vec"), vec![t, c], vs, pos)
                    };
                    if **el == Ty::Bool {
                        CExpr::Cast(CType::Bool, Box::new(r))
                    } else {
                        r
                    }
                } else {
                    let t = ctype(&ty);
                    let f = if is_max { "std::max" } else { "std::min" };
                    let cmp = if Self::has_char(&ty) {
                        Some(self.less_ty(&ty))
                    } else {
                        None
                    };
                    let mut it = vs.into_iter();
                    let mut acc = it.next().unwrap();
                    for x in it {
                        acc = match &cmp {
                            Some(l) => call(
                                f,
                                vec![t.clone(), CType::Named(l.clone())],
                                vec![
                                    acc,
                                    x,
                                    CExpr::Init {
                                        ty: CType::Named(l.clone()),
                                        elems: vec![],
                                    },
                                ],
                                None,
                            ),
                            None => call(f, vec![t.clone()], vec![acc, x], None),
                        };
                    }
                    acc
                }
            }
            Builtin::Sum => match &atys[0] {
                Ty::Range => {
                    self.use_rt(RuntimeId::Range);
                    call("kp_range_sum", vec![], vs, pos)
                }
                Ty::Vec(el) => {
                    self.use_rt(RuntimeId::Builtin);
                    call("kp_sum_coll", vec![ctype(el), ctype(&atys[0])], vs, pos)
                }
                t => panic!("変換器のバグ（未実装）: {t} の sum"),
            },
            Builtin::Sorted => {
                let el = match &atys[0] {
                    Ty::Vec(el) => (**el).clone(),
                    Ty::Str => Ty::Char,
                    t => panic!("変換器のバグ（未実装）: {t} の sorted"),
                };
                self.use_rt(RuntimeId::Builtin);
                let l = self.less_ty(&el);
                call(
                    "kp_sorted",
                    vec![ctype(&atys[0]), CType::Named(l)],
                    vs,
                    None,
                )
            }
            Builtin::All | Builtin::Any => {
                self.use_rt(RuntimeId::Builtin);
                let f = if b == Builtin::All {
                    "kp_all_vec_bool"
                } else {
                    "kp_any_vec_bool"
                };
                call(f, vec![], vs, None)
            }
            Builtin::Prefix => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Builtin);
                call("kp_prefix", vec![ctype(el)], vs, None)
            }
            Builtin::Compress => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Builtin);
                let l = self.less_ty(el);
                call(
                    "kp_compress",
                    vec![elem_storage(el), CType::Named(l)],
                    vs,
                    None,
                )
            }
            Builtin::Rle => {
                let el = match &atys[0] {
                    Ty::Vec(el) => (**el).clone(),
                    Ty::Str => Ty::Char,
                    t => panic!("変換器のバグ: {t} の rle"),
                };
                self.use_rt(RuntimeId::Builtin);
                call("kp_rle", vec![ctype(&el), ctype(&atys[0])], vs, None)
            }
            Builtin::Popcount => {
                self.use_rt(RuntimeId::Num);
                call(
                    &format!("kp_popcount_{}", int_suffix(&atys[0])),
                    vec![],
                    vs,
                    None,
                )
            }
            Builtin::Isqrt => {
                self.use_rt(RuntimeId::Num);
                if atys[0] != Ty::Int {
                    panic!("変換器のバグ（未実装）: {} の isqrt", atys[0]);
                }
                call("kp_isqrt_i64", vec![], vs, pos)
            }
            Builtin::Gcd | Builtin::Lcm => {
                self.use_rt(RuntimeId::Num);
                let n = if b == Builtin::Gcd { "gcd" } else { "lcm" };
                call(&format!("kp_{n}_{}", int_suffix(&ty)), vec![], vs, None)
            }
            Builtin::FloorDiv | Builtin::CeilDiv => {
                self.use_rt(RuntimeId::Div);
                let n = if b == Builtin::FloorDiv {
                    "floor_div"
                } else {
                    "ceil_div"
                };
                call(&format!("kp_{n}_{}", int_suffix(&ty)), vec![], vs, pos)
            }
            Builtin::Rand => {
                self.use_rt(RuntimeId::Rng);
                call("kp_rand", vec![], vs, pos)
            }
            Builtin::Shuffle => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Rng);
                pre.push(CStmt::Expr(call(
                    "kp_shuffle",
                    vec![elem_storage(el)],
                    vs,
                    None,
                )));
                return unit(pre);
            }
            Builtin::RandChoice => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Rng);
                let r = call("kp_rand_choice", vec![elem_storage(el)], vs, pos);
                if **el == Ty::Bool {
                    CExpr::Cast(CType::Bool, Box::new(r))
                } else {
                    r
                }
            }
            Builtin::LowerBound | Builtin::UpperBound => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Builtin);
                let l = self.less_ty(el);
                let f = if b == Builtin::LowerBound {
                    "kp_lower_bound"
                } else {
                    "kp_upper_bound"
                };
                if **el == Ty::Bool {
                    let x = vs.pop().unwrap();
                    vs.push(CExpr::Cast(CType::Char, Box::new(x)));
                }
                call(f, vec![elem_storage(el), CType::Named(l)], vs, None)
            }
            Builtin::Chmin | Builtin::Chmax => {
                self.use_rt(RuntimeId::Coll);
                let t = &atys[0];
                let n = if b == Builtin::Chmin {
                    "kp_chmin"
                } else {
                    "kp_chmax"
                };
                if Self::has_char(t) {
                    let l = self.less_ty(t);
                    call(
                        &format!("{n}_by"),
                        vec![ctype(t), CType::Named(l)],
                        vs,
                        None,
                    )
                } else {
                    call(n, vec![ctype(t)], vs, None)
                }
            }
            Builtin::IsInf => {
                self.use_rt(RuntimeId::Inf);
                call(
                    &format!("kp_is_inf_{}", int_suffix(&atys[0])),
                    vec![],
                    vs,
                    None,
                )
            }
            Builtin::Yesno => {
                self.use_rt(RuntimeId::Builtin);
                call("kp_yesno", vec![], vs, None)
            }
            Builtin::Utf8Chars => {
                self.use_rt(RuntimeId::Builtin);
                call("kp_utf8_chars", vec![], vs, None)
            }
            Builtin::Floor | Builtin::Ceil | Builtin::Round => {
                let f = match b {
                    Builtin::Floor => "std::floor",
                    Builtin::Ceil => "std::ceil",
                    _ => "std::round",
                };
                let x = vs.pop().unwrap();
                let r = call(f, vec![], vec![x], None);
                let r = self.pure_or_temp(cx, r, &atys[0], &mut pre);
                let p = self.pos(self.hir.span(e.id));
                self.int_checked(r, &atys[0], p)
            }
            other => panic!("変換器のバグ（未実装）: 組み込み関数 {other:?}"),
        };
        value(pre, v)
    }

    /// 浮動小数点・i128 を int に変換する（範囲の検査付き。`x` は純粋）。
    fn int_checked(&mut self, x: CExpr, from: &Ty, pos: Pos) -> CExpr {
        let f = match from {
            Ty::Float => "kp_to_i64_from_f64",
            Ty::F80 => "kp_to_i64_from_f80",
            Ty::I128 => "kp_to_i64_from_i128",
            _ => return CExpr::Cast(CType::I64, Box::new(x)),
        };
        self.use_rt(RuntimeId::Conv);
        CExpr::Check {
            f: f.into(),
            inner: Box::new(CExpr::Cast(CType::I64, Box::new(x.clone()))),
            args: vec![x],
            pos,
        }
    }

    /// 型名の呼び出し `int(x)` など（6.3）。
    pub(crate) fn conv_call(&mut self, cx: &mut FnCx, e: &HirExpr, args: &[HirArg]) -> Lowered {
        let pos = self.pos(self.hir.span(e.id));
        let to = match self.typed.callees.get(&(cx.inst, e.id)) {
            Some(CallTarget::TypeConv(t)) => t.clone(),
            _ => panic!("変換器のバグ: 型の変換の先が無い"),
        };
        let from = self.ty_of(cx, &args[0].value);
        let l = self.expr(cx, &args[0].value);
        let mut pre = l.pre;
        let Val::Expr(x) = l.val else {
            return never(pre);
        };
        let uc = |x: CExpr| CExpr::Cast(CType::UChar, Box::new(x));
        let v = match (&to, &from) {
            (a, b) if a == b => x,
            (Ty::Int, Ty::Char) => CExpr::Cast(CType::I64, Box::new(uc(x))),
            (Ty::Int, Ty::Bool | Ty::Enum(_)) => CExpr::Cast(CType::I64, Box::new(x)),
            (Ty::Int, _) => {
                let x = self.pure_or_temp(cx, x, &from, &mut pre);
                self.int_checked(x, &from, pos)
            }
            (Ty::I128, Ty::Float | Ty::F80) => {
                let x = self.pure_or_temp(cx, x, &from, &mut pre);
                self.use_rt(RuntimeId::Conv);
                CExpr::Check {
                    f: format!("kp_to_i128_from_{}", int_suffix(&from)),
                    inner: Box::new(CExpr::Cast(CType::I128, Box::new(x.clone()))),
                    args: vec![x],
                    pos,
                }
            }
            (Ty::I128 | Ty::Float | Ty::F80, Ty::Char) => CExpr::Cast(ctype(&to), Box::new(uc(x))),
            (Ty::I128 | Ty::Float | Ty::F80, _) => CExpr::Cast(ctype(&to), Box::new(x)),
            (Ty::Char, Ty::Int) => {
                let x = self.pure_or_temp(cx, x, &from, &mut pre);
                self.use_rt(RuntimeId::Conv);
                CExpr::Check {
                    f: "kp_to_char".into(),
                    inner: Box::new(CExpr::Cast(CType::Char, Box::new(x.clone()))),
                    args: vec![x],
                    pos,
                }
            }
            (Ty::Str, _) => {
                let f = self.tostr_fn(&from);
                CExpr::call(f, vec![x])
            }
            _ => panic!("変換器のバグ（未実装）: {from} から {to} への変換"),
        };
        value(pre, v)
    }

    /// メソッド呼び出し（8.3）。
    pub(crate) fn method_call(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        recv: &HirExpr,
        args: &[HirArg],
    ) -> Lowered {
        let pos = Some(self.pos(self.hir.span(e.id)));
        let name = match self.typed.callees.get(&(cx.inst, e.id)) {
            Some(CallTarget::Method { name, .. }) => *name,
            other => panic!("変換器のバグ（未実装）: メソッドの呼び出し先 {other:?}"),
        };
        let rt = self.ty(cx, recv.id);
        let mut pre = Vec::new();
        let mut parts = vec![self.part(cx, recv)];
        parts.extend(args.iter().map(|a| self.part(cx, &a.value)));
        let Some(mut vs) = self.sequence(cx, parts, &mut pre, false) else {
            return never(pre);
        };
        let r = vs.remove(0);
        let mcall = |r: CExpr, n: &str, args: Vec<CExpr>| CExpr::MethodCall {
            recv: Box::new(r),
            name: n.into(),
            args,
        };
        let stmt = |pre: &mut Vec<CStmt>, e: CExpr| {
            pre.push(CStmt::Expr(e));
        };
        match (&rt, name) {
            (Ty::Vec(_), "push") => {
                stmt(&mut pre, mcall(r, "push_back", vs));
                unit(pre)
            }
            (Ty::Vec(el), "pop") => {
                self.use_rt(RuntimeId::Coll);
                let c = CExpr::Call {
                    f: "kp_vec_pop".into(),
                    targs: vec![elem_storage(el)],
                    args: vec![r],
                    pos,
                };
                let c = if **el == Ty::Bool {
                    CExpr::Cast(CType::Bool, Box::new(c))
                } else {
                    c
                };
                if e.value {
                    value(pre, c)
                } else {
                    stmt(&mut pre, c);
                    unit(pre)
                }
            }
            (Ty::Vec(el), "sort") => {
                let l = self.less_ty(el);
                let mut a = begin_end(&r);
                a.push(CExpr::Init {
                    ty: CType::Named(l),
                    elems: vec![],
                });
                stmt(&mut pre, CExpr::call("std::sort", a));
                unit(pre)
            }
            (Ty::Vec(_), "rev") => {
                stmt(&mut pre, CExpr::call("std::reverse", begin_end(&r)));
                unit(pre)
            }
            (Ty::Vec(_), "dedup") => {
                let uniq = CExpr::call("std::unique", begin_end(&r));
                let end = begin_end(&r).pop().unwrap();
                stmt(&mut pre, mcall(r, "erase", vec![uniq, end]));
                unit(pre)
            }
            (Ty::Range, "rev") => {
                self.use_rt(RuntimeId::Range);
                value(pre, CExpr::call("kp_range_rev", vec![r]))
            }
            (Ty::Range, "step") => {
                self.use_rt(RuntimeId::Range);
                vs.insert(0, r);
                value(
                    pre,
                    CExpr::Call {
                        f: "kp_range_step".into(),
                        targs: vec![],
                        args: vs,
                        pos,
                    },
                )
            }
            _ => panic!("変換器のバグ（未実装）: {rt} のメソッド {name}"),
        }
    }

    /// `x in s`（6.4）。`x`・`s` は下げた式。
    pub(crate) fn contains(&mut self, st: &Ty, x: CExpr, s: CExpr) -> CExpr {
        match st {
            Ty::Vec(_) => CExpr::call("std::ranges::contains", vec![s, x]),
            Ty::Str => CExpr::MethodCall {
                recv: Box::new(s),
                name: "contains".into(),
                args: vec![x],
            },
            Ty::Range => {
                self.use_rt(RuntimeId::Range);
                CExpr::call("kp_range_contains", vec![s, x])
            }
            _ => panic!("変換器のバグ（未実装）: {st} の in"),
        }
    }

    /// 順序の比較を生成した比較で行う（4.3）。
    pub(crate) fn ordered_cmp(&mut self, op: CmpOp, t: &Ty, a: CExpr, b: CExpr) -> CExpr {
        let l = self.less_ty(t);
        let not = |e| CExpr::Unary("!", Box::new(e));
        match op {
            CmpOp::Lt => functor_call(&l, vec![a, b]),
            CmpOp::Gt => functor_call(&l, vec![b, a]),
            CmpOp::Le => not(functor_call(&l, vec![b, a])),
            CmpOp::Ge => not(functor_call(&l, vec![a, b])),
            _ => unreachable!(),
        }
    }
}
