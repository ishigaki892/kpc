//! 組み込み関数・型名の呼び出し・メソッドの下げ（C++出力 6.3・6.9・8.3）。

use crate::build::{Builder, FnCx, Lowered, Val};
use crate::coll::{functor_call, len_i64, never, value};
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
    /// 組み込み関数の呼び出し（8.3）。
    pub(crate) fn builtin_call(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        b: Builtin,
        args: &[&HirExpr],
    ) -> Lowered {
        if let [a] = args
            && matches!(&a.kind, HirExprKind::Comprehension { bare: true, .. })
        {
            return self.aggregate(cx, e, b, a);
        }
        let pos = Some(self.pos(self.span(e.id)));
        let ty = self.ty(cx, e.id);
        let mut pre = Vec::new();
        let atys: Vec<Ty> = args.iter().map(|a| self.ty_of(cx, a)).collect();
        // chmin(m[k], d)：map の書き込みの文脈なら kp_chmin_map（6.4）。
        if matches!(b, Builtin::Chmin | Builtin::Chmax)
            && let Some(l) = self.chmin_map(cx, b == Builtin::Chmin, args[0], args[1])
        {
            return l;
        }
        let mutates_first = matches!(
            b,
            Builtin::Chmin | Builtin::Chmax | Builtin::Shuffle | Builtin::NextPermutation
        );
        let mut parts = Vec::new();
        for (i, a) in args.iter().enumerate() {
            if i == 0 && mutates_first {
                let t = self.ty_of(cx, a);
                parts.push((self.lvalue_expr(cx, a), t));
            } else {
                parts.push(self.part(cx, a));
            }
        }
        let vs = if mutates_first {
            self.sequence_place(cx, parts, &mut pre)
        } else {
            self.sequence_read(cx, parts, &mut pre)
        };
        let Some(mut vs) = vs else {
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
                if vs.len() == 1
                    && let Ty::Coll(
                        kpc_sema::ty::CollTy::Set
                        | kpc_sema::ty::CollTy::MultiSet
                        | kpc_sema::ty::CollTy::OrdSet
                        | kpc_sema::ty::CollTy::OrdMultiSet,
                        _,
                    ) = &atys[0]
                {
                    self.use_rt(RuntimeId::Coll);
                    let f = if is_max { "kp_set_max" } else { "kp_set_min" };
                    call(f, vec![self.cty(&atys[0])], vs, pos)
                } else if vs.len() == 1 {
                    let el = match &atys[0] {
                        Ty::Vec(el) => (**el).clone(),
                        Ty::Coll(_, ts) => ts[0].clone(),
                        t => panic!("変換器のバグ（型推論が通さない型）: {t} の max / min"),
                    };
                    let el = &Box::new(el);
                    self.use_rt(RuntimeId::Builtin);
                    let c = self.cty(&atys[0]);
                    let t = self.elem_storage(el);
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
                    let t = self.cty(&ty);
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
                Ty::Coll(_, ts) => {
                    self.use_rt(RuntimeId::Builtin);
                    call(
                        "kp_sum_coll",
                        vec![self.cty(&ts[0]), self.cty(&atys[0])],
                        vs,
                        pos,
                    )
                }
                Ty::Range => {
                    self.use_rt(RuntimeId::Range);
                    call("kp_range_sum", vec![], vs, pos)
                }
                Ty::Vec(el) => {
                    self.use_rt(RuntimeId::Builtin);
                    call(
                        "kp_sum_coll",
                        vec![self.cty(el), self.cty(&atys[0])],
                        vs,
                        pos,
                    )
                }
                t => panic!("変換器のバグ（型推論が通さない型）: {t} の sum"),
            },
            Builtin::Adj => {
                self.use_rt(RuntimeId::Graph);
                let weighted = matches!(&atys[1], Ty::Vec(e) if matches!(&**e, Ty::Tuple(ts) if ts.len() == 3));
                let f = if weighted { "kp_adj_w" } else { "kp_adj_unw" };
                call(f, vec![], vs, pos)
            }
            Builtin::Bfs | Builtin::Dijkstra | Builtin::Toposort => {
                self.use_rt(RuntimeId::Graph);
                let f = match b {
                    Builtin::Bfs => "kp_bfs",
                    Builtin::Dijkstra => "kp_dijkstra",
                    _ => "kp_toposort",
                };
                call(f, vec![], vs, pos)
            }
            Builtin::Sorted => {
                let el = match &atys[0] {
                    Ty::Vec(el) => (**el).clone(),
                    Ty::Str => Ty::Char,
                    t => panic!("変換器のバグ（型推論が通さない型）: {t} の sorted"),
                };
                self.use_rt(RuntimeId::Builtin);
                let l = self.less_ty(&el);
                let f = if self.user_less(&el) {
                    "kp_stable_sorted"
                } else {
                    "kp_sorted"
                };
                call(f, vec![self.cty(&atys[0]), CType::Named(l)], vs, None)
            }
            Builtin::Reversed => {
                self.use_rt(RuntimeId::Builtin);
                call("kp_reversed", vec![self.cty(&atys[0])], vs, None)
            }
            Builtin::MaxByKey | Builtin::MinByKey | Builtin::Find | Builtin::Fold => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Builtin);
                let st = self.elem_storage(el);
                let ft = if b == Builtin::Fold {
                    &atys[2]
                } else {
                    &atys[1]
                };
                let fct = self.cty(ft);
                let r = match b {
                    Builtin::Fold => {
                        let j = self.cty(&ty);
                        call("kp_fold", vec![st, j, fct], vs, None)
                    }
                    Builtin::Find if vs.len() == 3 => {
                        if **el == Ty::Bool {
                            let d = vs.pop().unwrap();
                            vs.push(CExpr::Cast(CType::Char, Box::new(d)));
                        }
                        call("kp_find_or", vec![st, fct], vs, None)
                    }
                    Builtin::Find => call("kp_find", vec![st, fct], vs, pos),
                    _ => {
                        let Ty::Closure(c) = ft else {
                            panic!("変換器のバグ: {} の引数がクロージャでない", b.name())
                        };
                        let key = self.typed.closures[*c as usize].ret.clone();
                        let less = self.less_ty(&key);
                        let targs = vec![st, self.cty(&key), fct, CType::Named(less)];
                        call(&format!("kp_{}", b.name()), targs, vs, pos)
                    }
                };
                if b != Builtin::Fold && **el == Ty::Bool {
                    CExpr::Cast(CType::Bool, Box::new(r))
                } else {
                    r
                }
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
                call("kp_prefix", vec![self.cty(el)], vs, pos)
            }
            Builtin::Compress => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Builtin);
                let l = self.less_ty(el);
                call(
                    "kp_compress",
                    vec![self.elem_storage(el), CType::Named(l)],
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
                let eq = CType::Named(self.eq_ty(&el));
                call(
                    "kp_rle",
                    vec![self.cty(&el), self.cty(&atys[0]), eq],
                    vs,
                    None,
                )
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
                call(
                    &format!("kp_isqrt_{}", int_suffix(&atys[0])),
                    vec![],
                    vs,
                    pos,
                )
            }
            Builtin::Ctz => {
                self.use_rt(RuntimeId::Num);
                let f = format!("kp_ctz_{}", int_suffix(&atys[0]));
                call(&f, vec![], vs, None)
            }
            Builtin::Digits | Builtin::FromDigits => {
                self.use_rt(RuntimeId::Builtin);
                if vs.len() == 1 {
                    vs.push(CExpr::Lit(CLit::Int(10)));
                }
                call(&format!("kp_{}", b.name()), vec![], vs, pos)
            }
            Builtin::Lis => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Builtin);
                if vs.len() == 1 {
                    vs.push(CExpr::Lit(CLit::Bool(true)));
                }
                let l = CType::Named(self.less_ty(el));
                call("kp_lis", vec![self.elem_storage(el), l], vs, None)
            }
            Builtin::ArgMax | Builtin::ArgMin => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Builtin);
                let l = CType::Named(self.less_ty(el));
                let f = format!("kp_{}", b.name());
                call(&f, vec![self.elem_storage(el), l], vs, pos)
            }
            Builtin::Icbrt | Builtin::BitLength => {
                self.use_rt(RuntimeId::Num);
                let f = format!("kp_{}_{}", b.name(), int_suffix(&atys[0]));
                call(&f, vec![], vs, pos)
            }
            Builtin::IsPrime | Builtin::Primes => {
                self.use_rt(RuntimeId::Nt);
                call(&format!("kp_{}", b.name()), vec![], vs, None)
            }
            Builtin::Factorize | Builtin::Divisors => {
                self.use_rt(RuntimeId::Nt);
                call(&format!("kp_{}", b.name()), vec![], vs, pos)
            }
            Builtin::Comb | Builtin::Perm => {
                self.use_rt(RuntimeId::Comb);
                let m = self.cty(&ty);
                call(&format!("kp_{}", b.name()), vec![m], vs, pos)
            }
            Builtin::Mex => {
                self.use_rt(RuntimeId::Builtin);
                call("kp_mex", vec![], vs, None)
            }
            Builtin::NextPermutation => {
                let Ty::Vec(el) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Builtin);
                let l = self.less_ty(el);
                call(
                    "kp_next_permutation",
                    vec![self.elem_storage(el), CType::Named(l)],
                    vs,
                    None,
                )
            }
            Builtin::Transpose | Builtin::RotateCw | Builtin::RotateCcw | Builtin::Prefix2d => {
                let Ty::Vec(row) = &atys[0] else {
                    unreachable!()
                };
                self.use_rt(RuntimeId::Builtin);
                let targ = match (b, &**row) {
                    (Builtin::Prefix2d, Ty::Vec(el)) => self.cty(el),
                    _ => self.cty(row),
                };
                call(&format!("kp_{}", b.name()), vec![targ], vs, pos)
            }
            Builtin::Abs => match &atys[0] {
                Ty::Int | Ty::I128 => {
                    self.use_rt(RuntimeId::Num);
                    call(&format!("kp_abs_{}", int_suffix(&ty)), vec![], vs, pos)
                }
                _ => call("std::fabs", vec![], vs, None),
            },
            Builtin::AbsDiff => {
                self.use_rt(RuntimeId::Num);
                match &ty {
                    Ty::Int | Ty::I128 => {
                        let f = format!("kp_abs_diff_{}", int_suffix(&ty));
                        call(&f, vec![], vs, pos)
                    }
                    Ty::F80 => call("kp_abs_diff_f80", vec![], vs, None),
                    _ => call("kp_abs_diff_f64", vec![], vs, None),
                }
            }
            Builtin::Sqrt
            | Builtin::Pow
            | Builtin::Sin
            | Builtin::Cos
            | Builtin::Tan
            | Builtin::Asin
            | Builtin::Acos
            | Builtin::Atan
            | Builtin::Atan2
            | Builtin::Hypot
            | Builtin::Log
            | Builtin::Log2
            | Builtin::Log10
            | Builtin::Exp => {
                // 引数は型変換で結果と同じ double か long double にそろっている
                let n = b.name();
                let partial = matches!(
                    b,
                    Builtin::Sqrt
                        | Builtin::Sin
                        | Builtin::Cos
                        | Builtin::Tan
                        | Builtin::Pow
                        | Builtin::Asin
                        | Builtin::Acos
                        | Builtin::Log
                        | Builtin::Log2
                        | Builtin::Log10
                );
                let std = format!("std::{n}");
                if partial {
                    // 定義域の外はデバッグ用で実行時エラー（提出用は NaN・無限大のまま）
                    self.use_rt(RuntimeId::Math);
                    let vs: Vec<CExpr> = vs
                        .into_iter()
                        .map(|v| self.pure_or_temp(cx, v, &ty, &mut pre))
                        .collect();
                    CExpr::Check {
                        f: format!("kp_{n}<{}>", self.cty(&ty).cpp()),
                        inner: Box::new(CExpr::call(std, (0..vs.len()).map(CExpr::Arg).collect())),
                        args: vs,
                        pos: self.pos(self.span(e.id)),
                    }
                } else {
                    call(&std, vec![], vs, None)
                }
            }
            Builtin::Gcd | Builtin::Lcm => {
                self.use_rt(RuntimeId::Num);
                let n = if b == Builtin::Gcd { "gcd" } else { "lcm" };
                let pos = if b == Builtin::Lcm { pos } else { None };
                call(&format!("kp_{n}_{}", int_suffix(&ty)), vec![], vs, pos)
            }
            Builtin::Some => CExpr::Init {
                ty: self.cty(&ty),
                elems: vs,
            },
            Builtin::WrappingAdd | Builtin::WrappingSub | Builtin::WrappingMul => {
                self.use_rt(RuntimeId::Num);
                call(&format!("kp_{}", b.name()), vec![], vs, None)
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
                    vec![self.elem_storage(el)],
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
                let r = call("kp_rand_choice", vec![self.elem_storage(el)], vs, pos);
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
                call(f, vec![self.elem_storage(el), CType::Named(l)], vs, None)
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
                        vec![self.cty(t), CType::Named(l)],
                        vs,
                        None,
                    )
                } else {
                    call(n, vec![self.cty(t)], vs, None)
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
                let p = self.pos(self.span(e.id));
                self.int_checked(r, &atys[0], p)
            }
            Builtin::IntervalSet => CExpr::Init {
                ty: self.cty(&ty),
                elems: vec![],
            },
            Builtin::RollingHash => {
                self.use_rt(RuntimeId::Rhash);
                let f = if atys[0] == Ty::Str {
                    "kp_rh_of_str"
                } else {
                    "kp_rh_of_vec"
                };
                call(f, vec![], vs, None)
            }
            Builtin::Dsu
            | Builtin::Fenwick
            | Builtin::SccGraph
            | Builtin::MaxFlow
            | Builtin::McfGraph
            | Builtin::TwoSat
            | Builtin::Convolution
            | Builtin::SuffixArray
            | Builtin::LcpArray
            | Builtin::ZAlgorithm
            | Builtin::PowMod
            | Builtin::InvMod
            | Builtin::FloorSum
            | Builtin::Crt => {
                let p = self.pos(self.span(e.id));
                self.acl_builtin(cx, b, &atys, vs, &mut pre, p)
            }
            other => panic!("変換器のバグ（型推論が通さない型）: 組み込み関数 {other:?}"),
        };
        value(pre, v)
    }

    /// `chmin(m[k], d)` / `m[k] <?= d` の map の形（6.4）。左辺が map の添字でなければ None。
    pub(crate) fn chmin_map(
        &mut self,
        cx: &mut FnCx,
        is_min: bool,
        place: &HirExpr,
        rhs: &HirExpr,
    ) -> Option<Lowered> {
        let HirExprKind::Index { base, index } = &place.kind else {
            return None;
        };
        let bt = self.ty(cx, base.id);
        if !matches!(
            bt,
            Ty::Coll(kpc_sema::ty::CollTy::Map | kpc_sema::ty::CollTy::HashMap, _)
        ) {
            return None;
        }
        let mut pre = Vec::new();
        let bl = self.lvalue_expr(cx, base);
        let parts = vec![(bl, bt.clone()), self.part(cx, index), self.part(cx, rhs)];
        let vs = self.sequence_place(cx, parts, &mut pre);
        let Some(vs) = vs else {
            return Some(never(pre));
        };
        self.use_rt(RuntimeId::Coll);
        let f = if is_min {
            "kp_chmin_map"
        } else {
            "kp_chmax_map"
        };
        Some(value(
            pre,
            CExpr::Call {
                f: f.into(),
                targs: vec![self.cty(&bt), CType::Named(self.map_val_less(&bt))],
                args: vs,
                pos: None,
            },
        ))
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
            inner: Box::new(CExpr::Cast(CType::I64, Box::new(CExpr::Arg(0)))),
            args: vec![x],
            pos,
        }
    }

    /// 型名の呼び出し `int(x)` など（6.3）。
    pub(crate) fn conv_call(&mut self, cx: &mut FnCx, e: &HirExpr, args: &[HirArg]) -> Lowered {
        let pos = self.pos(self.span(e.id));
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
            (Ty::Int, Ty::Mint(_) | Ty::Dmint(_)) => {
                CExpr::Cast(CType::I64, Box::new(mcall_val(x)))
            }
            (Ty::Int | Ty::I128, Ty::Str) => {
                self.use_rt(RuntimeId::Text);
                CExpr::Call {
                    f: "kp_str_to_int".into(),
                    targs: vec![self.cty(&to)],
                    args: vec![x],
                    pos: Some(pos),
                }
            }
            (Ty::Int, _) => {
                let x = self.pure_or_temp(cx, x, &from, &mut pre);
                self.int_checked(x, &from, pos)
            }
            (Ty::I128, Ty::Float | Ty::F80) => {
                let x = self.pure_or_temp(cx, x, &from, &mut pre);
                self.use_rt(RuntimeId::Conv);
                CExpr::Check {
                    f: format!("kp_to_i128_from_{}", int_suffix(&from)),
                    inner: Box::new(CExpr::Cast(CType::I128, Box::new(CExpr::Arg(0)))),
                    args: vec![x],
                    pos,
                }
            }
            (Ty::I128 | Ty::Float | Ty::F80, Ty::Char) => {
                CExpr::Cast(self.cty(&to), Box::new(uc(x)))
            }
            (Ty::I128 | Ty::Float | Ty::F80, _) => CExpr::Cast(self.cty(&to), Box::new(x)),
            (Ty::Char, Ty::Int) => {
                let x = self.pure_or_temp(cx, x, &from, &mut pre);
                self.use_rt(RuntimeId::Conv);
                CExpr::Check {
                    f: "kp_to_char".into(),
                    inner: Box::new(CExpr::Cast(CType::Char, Box::new(CExpr::Arg(0)))),
                    args: vec![x],
                    pos,
                }
            }
            (Ty::Str, _) => {
                let f = self.tostr_fn(&from);
                CExpr::call(f, vec![x])
            }
            (Ty::Mint(_), Ty::Int | Ty::Mint(_) | Ty::Dmint(_)) => {
                let x = if matches!(from, Ty::Int) {
                    x
                } else {
                    CExpr::Cast(CType::I64, Box::new(mcall_val(x)))
                };
                self.use_rt(RuntimeId::Modint);
                CExpr::Cast(self.cty(&to), Box::new(x))
            }
            (Ty::Dmint(k), Ty::Int | Ty::Mint(_) | Ty::Dmint(_)) => {
                let x = if matches!(from, Ty::Int) {
                    x
                } else {
                    CExpr::Cast(CType::I64, Box::new(mcall_val(x)))
                };
                self.dmint_of(*k, x, Some(pos))
            }
            _ => panic!("変換器のバグ（型推論が通さない型）: {from} から {to} への変換"),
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
        use kpc_sema::ty::CollTy as K;
        let pos = Some(self.pos(self.span(e.id)));
        let (name, mutates) = match self.typed.callees.get(&(cx.inst, e.id)) {
            Some(CallTarget::Method { name, mutates }) => (*name, *mutates),
            Some(CallTarget::User { inst, .. }) => {
                // 利用者のメソッド `p.f(a)` は `u_P__f(p, a)`（6.7）。
                let inst = *inst;
                return self.user_call(cx, e, inst, Some(recv), args);
            }
            Some(CallTarget::Builtin(b)) => {
                // 組み込み関数のメソッドの形 `s.min()`（型推論 9 章）。
                let b = *b;
                let mut all = vec![recv];
                all.extend(args.iter().map(|a| &a.value));
                return self.builtin_call(cx, e, b, &all);
            }
            other => panic!("変換器のバグ（型推論が通さない型）: メソッドの呼び出し先 {other:?}"),
        };
        let rt = self.ty(cx, recv.id);
        let mut pre = Vec::new();
        // 書き換えるメソッドの受け手は書き込みの文脈（6.5）。
        let recv_l = if mutates {
            self.lvalue_expr(cx, recv)
        } else {
            self.expr(cx, recv)
        };
        if matches!(rt, Ty::Acl(_) | Ty::Opaque(kpc_sema::ty::OpaqueTy::Fenwick)) {
            let lits = args.iter().map(|a| &a.value);
            self.strict_ranges.extend(
                lits.filter(|a| matches!(a.kind, HirExprKind::Range { .. }))
                    .map(|a| a.id),
            );
        }
        let mut parts = vec![(recv_l, rt.clone())];
        parts.extend(args.iter().map(|a| self.part(cx, &a.value)));
        let vs = if mutates {
            self.sequence_place(cx, parts, &mut pre)
        } else {
            self.sequence_read(cx, parts, &mut pre)
        };
        let Some(mut vs) = vs else {
            return never(pre);
        };
        let r = vs.remove(0);
        // 長さを変えるもの。集合への `insert` は、使っている途中の要素を動かさない
        if mutates
            && !matches!(name, "sort" | "sort_by_key" | "sort_by_arg" | "rev")
            && (name != "insert" || matches!(rt, Ty::Vec(_)))
        {
            self.touch(&r, &rt, self.pos(self.span(e.id)), &mut pre);
        }
        if matches!(rt, Ty::Acl(_) | Ty::Opaque(_)) {
            let r = if mutates {
                r
            } else {
                self.acl_reader(cx, &rt, r)
            };
            return self.acl_method(cx, e, &rt, name, r, vs, args, pre);
        }
        let mcall = |r: CExpr, n: &str, args: Vec<CExpr>| CExpr::MethodCall {
            recv: Box::new(r),
            name: n.into(),
            args,
        };
        let helper = |f: &str, targs: Vec<CType>, args: Vec<CExpr>, pos: Option<Pos>| CExpr::Call {
            f: f.into(),
            targs,
            args,
            pos,
        };
        let c = self.cty(&rt);
        let unit_stmt = |mut pre: Vec<CStmt>, e: CExpr| {
            pre.push(CStmt::Expr(e));
            unit(pre)
        };
        let bool_cast = |el: &Ty, e: CExpr| {
            if *el == Ty::Bool {
                CExpr::Cast(CType::Bool, Box::new(e))
            } else {
                e
            }
        };
        match (&rt, name) {
            (Ty::Int | Ty::I128, "bit") => {
                self.use_rt(RuntimeId::Num);
                let f = format!("kp_bit_{}", int_suffix(&rt));
                vs.insert(0, r);
                value(pre, helper(&f, vec![], vs, pos))
            }
            (Ty::Vec(_), "push") => unit_stmt(pre, mcall(r, "push_back", vs)),
            (Ty::Coll(K::Deque, _), "push_front" | "push_back") => {
                unit_stmt(pre, mcall(r, name, vs))
            }
            (Ty::Coll(K::MinHeap | K::MaxHeap, _), "push") => unit_stmt(pre, mcall(r, "push", vs)),
            (
                Ty::Coll(K::Set | K::MultiSet | K::OrdSet | K::OrdMultiSet | K::HashSet, _),
                "insert",
            ) => unit_stmt(pre, mcall(r, "insert", vs)),
            (Ty::Vec(el), "index") => {
                self.use_rt(RuntimeId::Builtin);
                let eq = if **el == Ty::Bool {
                    vs[0] = CExpr::Cast(CType::Char, Box::new(vs[0].clone()));
                    "std::equal_to<char>".into()
                } else {
                    self.eq_ty(el)
                };
                let targs = vec![self.elem_storage(el), CType::Named(eq)];
                let (f, pos) = match vs.len() {
                    1 => ("kp_vec_index", pos),
                    _ => ("kp_vec_index_or", None),
                };
                vs.insert(0, r);
                value(pre, helper(f, targs, vs, pos))
            }
            (Ty::Vec(el), "insert" | "remove_at" | "extend" | "count") => {
                self.use_rt(RuntimeId::Builtin);
                let mut targs = vec![self.elem_storage(el)];
                if **el == Ty::Bool && matches!(name, "insert" | "count") {
                    let x = vs.pop().unwrap();
                    vs.push(CExpr::Cast(CType::Char, Box::new(x)));
                }
                vs.insert(0, r);
                if name == "count" {
                    targs.push(if **el == Ty::Bool {
                        CType::Named("std::equal_to<char>".into())
                    } else {
                        CType::Named(self.eq_ty(el))
                    });
                    return value(pre, helper("kp_vec_count", targs, vs, None));
                }
                if name == "remove_at" {
                    return value(
                        pre,
                        bool_cast(el, helper("kp_vec_remove_at", targs, vs, pos)),
                    );
                }
                let pos = if name == "extend" { None } else { pos };
                unit_stmt(pre, helper(&format!("kp_vec_{name}"), targs, vs, pos))
            }
            (Ty::Vec(el), "pop") => {
                self.use_rt(RuntimeId::Coll);
                let st = self.elem_storage(el);
                let v = helper("kp_vec_pop", vec![st], vec![r], pos);
                value(pre, bool_cast(el, v))
            }
            (Ty::Coll(K::Deque, ts), "pop_front" | "pop_back") => {
                self.use_rt(RuntimeId::Coll);
                let t = self.cty(&ts[0]);
                value(
                    pre,
                    helper(&format!("kp_deq_{name}"), vec![t], vec![r], pos),
                )
            }
            (Ty::Coll(K::Option, _), "is_some" | "is_none") => {
                let v = mcall(r, "has_value", vec![]);
                value(
                    pre,
                    if name == "is_none" {
                        CExpr::Unary("!", Box::new(v))
                    } else {
                        v
                    },
                )
            }
            (Ty::Coll(K::Option, ts), "get") => {
                self.use_rt(RuntimeId::Coll);
                let t = self.cty(&ts[0]);
                if vs.is_empty() {
                    value(pre, helper("kp_some_get", vec![t], vec![r], pos))
                } else {
                    vs.insert(0, r);
                    value(pre, helper("kp_some_get_or", vec![t], vs, None))
                }
            }
            (Ty::Coll(K::MinHeap | K::MaxHeap, _), "pop" | "top") => {
                self.use_rt(RuntimeId::Coll);
                value(
                    pre,
                    helper(&format!("kp_heap_{name}"), vec![c], vec![r], pos),
                )
            }
            (Ty::Vec(el), "sort") => {
                let l = self.less_ty(el);
                let mut a = begin_end(&r);
                a.push(CExpr::Init {
                    ty: CType::Named(l),
                    elems: vec![],
                });
                let f = if self.user_less(el) {
                    "std::stable_sort"
                } else {
                    "std::sort"
                };
                unit_stmt(pre, CExpr::call(f, a))
            }
            (Ty::Vec(_) | Ty::Str, "rev") => {
                unit_stmt(pre, CExpr::call("std::reverse", begin_end(&r)))
            }
            (Ty::Char, "is_digit" | "is_alpha" | "is_upper" | "is_lower") => {
                self.use_rt(RuntimeId::Text);
                value(
                    pre,
                    helper(&format!("kp_char_{name}"), vec![], vec![r], None),
                )
            }
            (Ty::Str, "count" | "index" | "starts_with" | "ends_with" | "split" | "replace") => {
                // char の引数は 1 文字の文字列にそろえる
                for (v, a) in vs.iter_mut().zip(args) {
                    if self.ty_of(cx, &a.value) == Ty::Char {
                        *v = CExpr::Construct {
                            ty: self.cty(&Ty::Str),
                            args: vec![
                                CExpr::Raw("(std::size_t)1".into()),
                                std::mem::replace(v, CExpr::Raw(String::new())),
                            ],
                        };
                    }
                }
                if matches!(name, "starts_with" | "ends_with") {
                    value(pre, mcall(r, name, vs))
                } else {
                    self.use_rt(RuntimeId::Text);
                    let f = match (name, vs.len()) {
                        ("index", 2) => "kp_str_index_or".to_string(),
                        _ => format!("kp_str_{name}"),
                    };
                    vs.insert(0, r);
                    value(pre, helper(&f, vec![], vs, pos))
                }
            }
            (Ty::Str, "upper" | "lower" | "join") => {
                self.use_rt(RuntimeId::Text);
                vs.insert(0, r);
                value(pre, helper(&format!("kp_str_{name}"), vec![], vs, None))
            }
            (Ty::Vec(el), "dedup") => {
                // 構造体を含む要素は生成した等しさで比べる（4.3）。
                let mut a = begin_end(&r);
                if Self::has_struct(el) {
                    let e = self.eq_ty(el);
                    a.push(CExpr::Init {
                        ty: CType::Named(e),
                        elems: vec![],
                    });
                }
                let uniq = CExpr::call("std::unique", a);
                let end = begin_end(&r).pop().unwrap();
                unit_stmt(pre, mcall(r, "erase", vec![uniq, end]))
            }
            (Ty::Coll(K::Set | K::OrdSet | K::HashSet, _), "remove")
            | (Ty::Coll(K::MultiSet, _), "remove_all")
            | (Ty::Coll(K::Map | K::HashMap, _), "remove") => unit_stmt(pre, mcall(r, "erase", vs)),
            (Ty::Coll(K::MultiSet, _), "remove_one") => {
                self.use_rt(RuntimeId::Coll);
                vs.insert(0, r);
                unit_stmt(pre, helper("kp_ms_remove_one", vec![c], vs, None))
            }
            (
                Ty::Coll(K::Set | K::MultiSet | K::OrdSet | K::OrdMultiSet, _),
                "ge" | "gt" | "le" | "lt",
            ) => {
                self.use_rt(RuntimeId::Coll);
                let or = vs.len() == 2;
                vs.insert(0, r);
                let f = if or {
                    format!("kp_set_{name}_or")
                } else {
                    format!("kp_set_{name}")
                };
                value(pre, helper(&f, vec![c], vs, if or { None } else { pos }))
            }
            (Ty::Coll(K::Map, _), "ge" | "gt" | "le" | "lt") => {
                self.use_rt(RuntimeId::Coll);
                let or = vs.len() == 2;
                vs.insert(0, r);
                let f = if or {
                    format!("kp_map_{name}_or")
                } else {
                    format!("kp_map_{name}")
                };
                value(pre, helper(&f, vec![c], vs, if or { None } else { pos }))
            }
            (Ty::Coll(K::Set | K::MultiSet | K::OrdSet | K::OrdMultiSet, _), "min" | "max") => {
                self.use_rt(RuntimeId::Coll);
                value(
                    pre,
                    helper(&format!("kp_set_{name}"), vec![c], vec![r], pos),
                )
            }
            (Ty::Coll(K::MultiSet, _), "count") => value(
                pre,
                CExpr::Cast(CType::I64, Box::new(mcall(r, "count", vs))),
            ),
            (Ty::Coll(K::OrdMultiSet, _), "remove_one" | "remove_all") => {
                unit_stmt(pre, mcall(r, name, vs))
            }
            (Ty::Coll(K::OrdMultiSet, _), "count" | "rank") => value(pre, mcall(r, name, vs)),
            (Ty::Coll(K::OrdSet, _), "rank") => value(
                pre,
                CExpr::Cast(CType::I64, Box::new(mcall(r, "order_of_key", vs))),
            ),
            (Ty::Coll(K::OrdSet | K::OrdMultiSet, _), "kth") => {
                self.use_rt(RuntimeId::Coll);
                vs.insert(0, r);
                value(pre, helper("kp_oset_kth", vec![c], vs, pos))
            }
            (Ty::Coll(K::Map | K::HashMap, _), "get") => {
                self.use_rt(RuntimeId::Coll);
                vs.insert(0, r);
                value(pre, helper("kp_map_get_or", vec![c], vs, None))
            }
            (Ty::Vec(el), "sort_by_arg" | "sorted_by_arg") => {
                self.use_rt(RuntimeId::Coll);
                let less = format!("kp_arg_less<{}>", self.elem_storage(el).cpp());
                if name == "sorted_by_arg" {
                    self.use_rt(RuntimeId::Builtin);
                    return value(
                        pre,
                        helper(
                            "kp_stable_sorted",
                            vec![c, CType::Named(less)],
                            vec![r],
                            None,
                        ),
                    );
                }
                let mut a = begin_end(&r);
                a.push(CExpr::Init {
                    ty: CType::Named(less),
                    elems: vec![],
                });
                unit_stmt(pre, CExpr::call("std::stable_sort", a))
            }
            (Ty::Vec(el), "sort_by_key" | "sorted_by_key") => {
                // クロージャを一時変数に置き、安定なソートにする（7.1、14 章の仮案 3）。
                self.use_rt(RuntimeId::Coll);
                let ft = self.ty(cx, args[0].value.id);
                let Ty::Closure(idx) = ft else {
                    panic!("変換器のバグ: sort_by_key の引数がクロージャでない")
                };
                let key = self.typed.closures[idx as usize].ret.clone();
                let fname = self.fresh(cx, "t");
                let fct = self.cty(&ft);
                pre.push(CStmt::Decl {
                    ty: fct.clone(),
                    name: fname.clone(),
                    init: Some(vs.remove(0)),
                    konst: true,
                });
                let less = self.less_ty(&key);
                let st = self.elem_storage(el);
                let r = if name == "sorted_by_key" {
                    let t = self.fresh(cx, "t");
                    pre.push(CStmt::Decl {
                        ty: self.cty(&rt),
                        name: t.clone(),
                        init: Some(r),
                        konst: false,
                    });
                    CExpr::Var(t)
                } else if r.is_pure() {
                    r
                } else {
                    self.pure_or_temp_force(cx, r, &rt, &mut pre)
                };
                let targs = format!("<{}, {}, {less}>", st.cpp(), fct.cpp());
                let cmp = CExpr::Check {
                    f: format!("kp_key_less_c{targs}"),
                    inner: Box::new(CExpr::Init {
                        ty: CType::Named(format!("kp_key_less{targs}")),
                        elems: vec![CExpr::Arg(0)],
                    }),
                    args: vec![CExpr::Unary("&", Box::new(CExpr::Var(fname)))],
                    pos: self.pos(self.span(e.id)),
                };
                let sort = CExpr::call(
                    "std::stable_sort",
                    vec![
                        mcall(r.clone(), "begin", vec![]),
                        mcall(r.clone(), "end", vec![]),
                        cmp,
                    ],
                );
                if name == "sorted_by_key" {
                    pre.push(CStmt::Expr(sort));
                    return value(pre, r);
                }
                unit_stmt(pre, sort)
            }
            (Ty::Vec(el), "map") => {
                // 前置きの文で展開する（7.1）。
                let ft = self.ty(cx, args[0].value.id);
                let Ty::Closure(idx) = ft else {
                    panic!("変換器のバグ: map の引数がクロージャでない")
                };
                let ret = self.typed.closures[idx as usize].ret.clone();
                let fname = self.fresh(cx, "t");
                pre.push(CStmt::Decl {
                    ty: self.cty(&ft),
                    name: fname.clone(),
                    init: Some(vs.remove(0)),
                    konst: true,
                });
                let a = if r.is_pure() {
                    r
                } else {
                    self.pure_or_temp_force(cx, r, &rt, &mut pre)
                };
                let out_ty = self.cty(&Ty::Vec(Box::new(ret.clone())));
                let cname = self.fresh(cx, "c");
                pre.push(CStmt::Decl {
                    ty: out_ty,
                    name: cname.clone(),
                    init: None,
                    konst: false,
                });
                pre.push(CStmt::Expr(mcall(
                    CExpr::Var(cname.clone()),
                    "reserve",
                    vec![mcall(a.clone(), "size", vec![])],
                )));
                let xname = self.fresh(cx, "x");
                let x = bool_cast(el, CExpr::Var(xname.clone()));
                let mut v = CExpr::Invoke {
                    callee: Box::new(CExpr::Var(fname)),
                    args: vec![x],
                };
                if ret == Ty::Bool {
                    v = CExpr::Cast(CType::Char, Box::new(v));
                }
                let (xt, kind) = if **el == Ty::Bool {
                    (CType::Char, RefKind::Value)
                } else {
                    (self.cty(el), RefKind::ConstRef)
                };
                pre.push(CStmt::RangeFor {
                    ty: xt,
                    kind,
                    var: xname,
                    iter: a,
                    body: vec![CStmt::Expr(mcall(
                        CExpr::Var(cname.clone()),
                        "push_back",
                        vec![v],
                    ))],
                });
                value(pre, CExpr::Var(cname))
            }
            (Ty::Mint(_) | Ty::Dmint(_), "val") => value(
                pre,
                CExpr::Cast(CType::I64, Box::new(mcall(r, "val", vec![]))),
            ),
            (Ty::Mint(_) | Ty::Dmint(_), "inv") => {
                self.use_rt(RuntimeId::Modint);
                let r = if r.is_pure() {
                    r
                } else {
                    self.pure_or_temp_force(cx, r, &rt, &mut pre)
                };
                let chk = CExpr::Check {
                    f: format!("kp_minv_check<{}>", c.cpp()),
                    inner: Box::new(CExpr::Arg(0)),
                    args: vec![r],
                    pos: self.pos(self.span(e.id)),
                };
                value(pre, mcall(chk, "inv", vec![]))
            }
            (Ty::Range, "rev") => {
                self.use_rt(RuntimeId::Range);
                value(pre, CExpr::call("kp_range_rev", vec![r]))
            }
            (Ty::Range, "step") => {
                self.use_rt(RuntimeId::Range);
                vs.insert(0, r);
                value(pre, helper("kp_range_step", vec![], vs, pos))
            }
            _ => panic!("変換器のバグ（型推論が通さない型）: {rt} のメソッド {name}"),
        }
    }

    /// `x in s`（6.4）。`x`・`s` は下げた式。
    pub(crate) fn contains(&mut self, st: &Ty, x: CExpr, s: CExpr) -> CExpr {
        use kpc_sema::ty::CollTy as K;
        match st {
            Ty::Vec(e) if Self::has_struct(e) => self.contains_eq(st, e, x, s),
            Ty::Coll(K::Deque, ts) if Self::has_struct(&ts[0]) => {
                let e = ts[0].clone();
                self.contains_eq(st, &e, x, s)
            }
            Ty::Vec(_) | Ty::Coll(K::Deque, _) => CExpr::call("std::ranges::contains", vec![s, x]),
            Ty::Str
            | Ty::Opaque(kpc_sema::ty::OpaqueTy::IntervalSet)
            | Ty::Coll(
                K::Set | K::MultiSet | K::OrdMultiSet | K::Map | K::HashSet | K::HashMap,
                _,
            ) => CExpr::MethodCall {
                recv: Box::new(s),
                name: "contains".into(),
                args: vec![x],
            },
            Ty::Coll(K::OrdSet, _) => {
                self.use_rt(RuntimeId::Coll);
                CExpr::Call {
                    f: "kp_oset_contains".into(),
                    targs: vec![self.cty(st)],
                    args: vec![s, x],
                    pos: None,
                }
            }
            Ty::Range => {
                self.use_rt(RuntimeId::Range);
                CExpr::call("kp_range_contains", vec![s, x])
            }
            _ => panic!("変換器のバグ（型推論が通さない型）: {st} の in"),
        }
    }

    /// `kp_contains_eq<C, E>(s, x)`（構造体を含む要素。6.4）。
    fn contains_eq(&mut self, st: &Ty, elem: &Ty, x: CExpr, s: CExpr) -> CExpr {
        self.use_rt(RuntimeId::Coll);
        let e = self.eq_ty(elem);
        CExpr::Call {
            f: "kp_contains_eq".into(),
            targs: vec![self.cty(st), CType::Named(e)],
            args: vec![s, x],
            pos: None,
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

/// modint の `x.val()`。
fn mcall_val(x: CExpr) -> CExpr {
    CExpr::MethodCall {
        recv: Box::new(x),
        name: "val".into(),
        args: vec![],
    }
}
