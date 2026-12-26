//! ACL の下げ（C++出力 8.4）。
//!
//! - セグ木・遅延セグ木は作った場所（AclSiteId）ごとに `op` などを名前付きの関数に切り出し、
//!   `using kp_seg_<n> = atcoder::segtree<…>;` の別名を作る
//! - 位置の引数は `(int)p`（デバッグ用は `kp_acl_int(p, 何番目, 個数, 位置)`。`int` に収まるかを調べ、
//!   ACL の assert に落ちたときのために値と位置を覚える）
//! - ACL が `int` / `std::vector<int>` を返すところは `i64` の表現へ直す
//! - グローバルのセグ木は `std::optional` に入れ、使うときに `(*u_seg)`（デバッグ用は `kp_opt_get`）

use crate::Mode;
use crate::build::{Builder, FnCx, Lowered, Val};
use crate::coll::{never, value};
use crate::ir::*;
use kpc_sema::hir::*;
use kpc_sema::ty::{OpaqueTy, Ty};
use kpc_sema::typed::{AclKind, InstanceKind, RootKind};

/// 切り出した関数と別名（9 段の 7 段目）。
#[derive(Clone, PartialEq, Debug)]
pub struct CAcl {
    /// `op` などの関数（定義順）。
    pub funcs: Vec<CFunc>,
    /// （別名, 中身）。
    pub alias: (String, String),
}

impl Builder<'_> {
    /// ACL の不透明な型の C++ の型。
    pub(crate) fn opaque_ty(&self, o: OpaqueTy) -> CType {
        self.use_rt(match o {
            OpaqueTy::IntervalSet => RuntimeId::Interval,
            OpaqueTy::RollingHash => RuntimeId::Rhash,
            _ => RuntimeId::Acl,
        });
        CType::Named(
            match o {
                OpaqueTy::Dsu => "atcoder::dsu",
                // デバッグ用は和のオーバーフローを見つけられるように i128 で持つ
                OpaqueTy::Fenwick if self.mode == Mode::Debug => "atcoder::fenwick_tree<i128>",
                OpaqueTy::Fenwick => "atcoder::fenwick_tree<i64>",
                OpaqueTy::SccGraph => "atcoder::scc_graph",
                OpaqueTy::MfGraph => "atcoder::mf_graph<i64>",
                OpaqueTy::McfGraph => "atcoder::mcf_graph<i64, i64>",
                OpaqueTy::TwoSat => "atcoder::two_sat",
                OpaqueTy::IntervalSet => "kp_interval_set",
                OpaqueTy::RollingHash => "kp_rolling_hash",
            }
            .into(),
        )
    }

    /// セグ木の別名。
    pub(crate) fn acl_alias(&self, idx: u32) -> CType {
        self.use_rt(RuntimeId::Acl);
        CType::Named(format!("kp_seg_{}", idx + 1))
    }

    /// グローバルに置いた ACL の変数（`std::optional` に入れる。全体 7.1 A.4）か。
    pub(crate) fn is_opt(&self, s: SymbolId) -> bool {
        self.plan.globals.contains_key(&s)
            && matches!(self.typed.global_types.get(&s), Some(Ty::Acl(_)))
    }

    /// `int` への変換（`x` は純粋）。デバッグ用は `f(x, extra…, 位置)`。
    fn to_int(&self, f: &str, x: CExpr, extra: &[i64], pos: Pos) -> CExpr {
        self.use_rt(RuntimeId::Conv);
        let mut args = vec![x];
        args.extend(extra.iter().map(|&k| CExpr::Lit(CLit::Int(k))));
        CExpr::Check {
            f: f.into(),
            inner: Box::new(CExpr::Cast(
                CType::Named("int".into()),
                Box::new(CExpr::Arg(0)),
            )),
            args,
            pos,
        }
    }

    /// 場所ごとの関数と別名を作る。
    pub fn build_acl(&mut self, idx: u32) -> CAcl {
        let site = self.typed.acl_sites[idx as usize].clone();
        let n = idx + 1;
        let s = self.cty(&site.s);
        let mut funcs = Vec::new();
        let call = self
            .acl_args
            .get(&idx)
            .cloned()
            .expect("変換器のバグ: セグ木の生成を下げていない");
        let named = |sym: Option<kpc_base::Sym>| -> HirExpr {
            call.iter()
                .find(|a| a.name.is_some_and(|(x, _)| Some(x) == sym))
                .expect("変換器のバグ: 名前付き引数が無い")
                .value
                .clone()
        };
        let (sym_e, sym_id) = (self.plan.sym_e, self.plan.sym_id);
        let op = self.closure_fn(
            &format!("kp_op_{n}"),
            site.op.expect("op がクロージャでない"),
            &[s.clone(), s.clone()],
            &s,
        );
        funcs.push(op);
        let ex = named(sym_e);
        let e = self.value_fn(&format!("kp_e_{n}"), site.inst, &ex, &s);
        funcs.push(e);
        let def = match site.kind {
            AclKind::Segtree => format!("atcoder::segtree<{}, kp_op_{n}, kp_e_{n}>", s.cpp()),
            AclKind::LazySegtree => {
                let f = self.cty(site.f.as_ref().unwrap());
                funcs.push(self.closure_fn(
                    &format!("kp_mapping_{n}"),
                    site.mapping.expect("mapping がクロージャでない"),
                    &[f.clone(), s.clone()],
                    &s,
                ));
                funcs.push(self.closure_fn(
                    &format!("kp_composition_{n}"),
                    site.composition.expect("composition がクロージャでない"),
                    &[f.clone(), f.clone()],
                    &f,
                ));
                let ix = named(sym_id);
                funcs.push(self.value_fn(&format!("kp_id_{n}"), site.inst, &ix, &f));
                format!(
                    "atcoder::lazy_segtree<{}, kp_op_{n}, kp_e_{n}, {}, kp_mapping_{n}, kp_composition_{n}, kp_id_{n}>",
                    s.cpp(),
                    f.cpp()
                )
            }
        };
        CAcl {
            funcs,
            alias: (format!("kp_seg_{n}"), def),
        }
    }

    /// クロージャの本体を値渡しの名前付きの関数にする（キャプチャは無いことを意味検査が保証）。
    fn closure_fn(&mut self, name: &str, idx: u32, ptys: &[CType], ret: &CType) -> CFunc {
        let tc = self.typed.closures[idx as usize].clone();
        let cl = self.hir.closure(tc.closure);
        let names = self.local_names(Owner::Closure(tc.closure), &[]);
        let mut cx = FnCx::new(tc.owner, names);
        let params: Vec<CParam> = cl
            .params
            .iter()
            .zip(ptys)
            .map(|(p, t)| CParam {
                ty: t.clone(),
                kind: RefKind::Value,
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
        CFunc {
            name: name.into(),
            ret: ret.clone(),
            params,
            body,
            span: self.span(cl.id),
        }
    }

    /// `e`・`id` の値の式を `return 式;` だけの関数にする。
    fn value_fn(
        &mut self,
        name: &str,
        inst: kpc_sema::typed::InstanceId,
        x: &HirExpr,
        ret: &CType,
    ) -> CFunc {
        let mut cx = FnCx::new(inst, Default::default());
        let l = self.expr(&mut cx, x);
        let mut body = l.pre;
        match l.val {
            Val::Expr(v) => body.push(CStmt::Return(Some(v))),
            _ => body.push(CStmt::Unreachable(self.pos(self.span(x.id)))),
        }
        CFunc {
            name: name.into(),
            ret: ret.clone(),
            params: Vec::new(),
            body,
            span: self.span(x.id),
        }
    }

    /// `segtree(A, op = …, e = …)` の値：`kp_seg_1{A}`。`op` などは関数に切り出したので評価しない。
    pub(crate) fn acl_new(&mut self, cx: &mut FnCx, e: &HirExpr, args: &[HirArg]) -> Lowered {
        let Ty::Acl(idx) = self.ty(cx, e.id) else {
            panic!("変換器のバグ: セグ木の型が無い")
        };
        let a = args
            .iter()
            .find(|a| a.name.is_none())
            .expect("変換器のバグ: セグ木の初期値が無い");
        self.acl_args.insert(idx, args.to_vec());
        let l = self.expr(cx, &a.value);
        let pre = l.pre;
        let Val::Expr(mut v) = l.val else {
            return never(pre);
        };
        if self.typed.acl_sites[idx as usize].s == Ty::Bool {
            v = CExpr::call("kp_v_char_to_bool", vec![v]);
        }
        value(
            pre,
            CExpr::Init {
                ty: self.acl_alias(idx),
                elems: vec![v],
            },
        )
    }

    /// ACL の組み込み関数（`dsu(n)`・`convolution` など）。`vs` は左から評価済みの実引数。
    pub(crate) fn acl_builtin(
        &mut self,
        cx: &mut FnCx,
        b: Builtin,
        atys: &[Ty],
        mut vs: Vec<CExpr>,
        pre: &mut Vec<CStmt>,
        pos: Pos,
    ) -> CExpr {
        self.use_rt(RuntimeId::Acl);
        let o = match b {
            Builtin::Dsu => Some(OpaqueTy::Dsu),
            Builtin::Fenwick => Some(OpaqueTy::Fenwick),
            Builtin::SccGraph => Some(OpaqueTy::SccGraph),
            Builtin::MaxFlow => Some(OpaqueTy::MfGraph),
            Builtin::McfGraph => Some(OpaqueTy::McfGraph),
            Builtin::TwoSat => Some(OpaqueTy::TwoSat),
            _ => None,
        };
        if let Some(o) = o {
            let n = vs.pop().unwrap();
            let n = self.pure_or_temp(cx, n, &Ty::Int, pre);
            return CExpr::Init {
                ty: self.opaque_ty(o),
                elems: vec![self.to_int("kp_acl_size", n, &[], pos)],
            };
        }
        // 位置の引数が無い関数も、ACL の assert に落ちたら行が出るようにする
        pre.push(CStmt::DebugOnly(vec![CStmt::Expr(CExpr::Call {
            f: "kp_acl_at".into(),
            targs: vec![],
            args: vec![],
            pos: Some(pos),
        })]));
        let i64v = |x: CExpr| CExpr::call("kp_v_int_to_i64", vec![x]);
        match b {
            Builtin::Convolution => match &atys[0] {
                Ty::Vec(el) if matches!(**el, Ty::Mint(_)) => CExpr::Call {
                    f: "atcoder::convolution".into(),
                    targs: vec![self.cty(el)],
                    args: vs,
                    pos: None,
                },
                _ => CExpr::call("atcoder::convolution_ll", vs),
            },
            Builtin::SuffixArray | Builtin::ZAlgorithm => {
                let f = if b == Builtin::SuffixArray {
                    "atcoder::suffix_array"
                } else {
                    "atcoder::z_algorithm"
                };
                let targs = if atys[0] == Ty::Str {
                    vec![]
                } else {
                    vec![CType::I64]
                };
                i64v(CExpr::Call {
                    f: f.into(),
                    targs,
                    args: vs,
                    pos: None,
                })
            }
            Builtin::LcpArray => {
                let sa = vs.pop().unwrap();
                vs.push(CExpr::call("kp_v_i64_to_int", vec![sa]));
                let targs = if atys[0] == Ty::Str {
                    vec![]
                } else {
                    vec![CType::I64]
                };
                i64v(CExpr::Call {
                    f: "atcoder::lcp_array".into(),
                    targs,
                    args: vs,
                    pos: None,
                })
            }
            Builtin::PowMod => {
                let m = vs.pop().unwrap();
                let m = self.pure_or_temp(cx, m, &Ty::Int, pre);
                vs.push(self.to_int("kp_acl_int", m, &[0, 1], pos));
                CExpr::call("atcoder::pow_mod", vs)
            }
            Builtin::InvMod => CExpr::call("atcoder::inv_mod", vs),
            Builtin::FloorSum => CExpr::call("atcoder::floor_sum", vs),
            Builtin::Crt => CExpr::call("atcoder::crt", vs),
            _ => unreachable!(),
        }
    }

    /// ACL の読むだけのメソッドにも `const` でないもの（`dsu::leader`・`fenwick_tree::sum`・
    /// `lazy_segtree::prod` など）がある。受け手が `const T&` かもしれない場所なら
    /// `const_cast` で外す。元の変数は `const` でないので安全。
    pub(crate) fn acl_reader(&self, cx: &FnCx, t: &Ty, r: CExpr) -> CExpr {
        if let Ty::Acl(a) = t
            && self.typed.acl_sites[*a as usize].f.is_none()
        {
            return r; // segtree の get・prod・all_prod は const
        }
        if matches!(t, Ty::Opaque(o) if !o.is_acl()) {
            return r;
        }
        if self.is_mutable_place(cx, &r) {
            return r;
        }
        CExpr::call(format!("const_cast<{}&>", self.cty(t).cpp()), vec![r])
    }

    /// C++ で `const` でないと分かる場所か（グローバルと、この関数自身のローカル変数）。
    fn is_mutable_place(&self, cx: &FnCx, v: &CExpr) -> bool {
        match v {
            CExpr::Index(b, _) | CExpr::Member(b, _) | CExpr::Get(b, _) | CExpr::Unary("*", b) => {
                self.is_mutable_place(cx, b)
            }
            CExpr::Var(n) => {
                if self.plan.globals.values().any(|g| g == n) {
                    return true;
                }
                let own = match self.typed.instance(cx.inst).kind {
                    InstanceKind::Fn(f) => Owner::Fn(f),
                    InstanceKind::Testcases(t) => Owner::Testcases(t),
                    InstanceKind::Root(RootKind::Top) => Owner::Top,
                    InstanceKind::Root(RootKind::Gen) => Owner::Gen,
                    InstanceKind::Root(RootKind::Brute) => Owner::Brute,
                };
                cx.names.iter().any(|(s, name)| {
                    let sym = self.hir.sym(*s);
                    name == n
                        && sym.owner == own
                        // クロージャの中のキャプチャは `const T*` のことがある
                        && !cx.derefs.contains(s)
                        && matches!(sym.kind, SymbolKind::Local | SymbolKind::TopVar { .. })
                })
            }
            _ => false,
        }
    }

    /// セグ木・ACL の型のメソッド（8.4）。`r` は受け手、`vs` は評価済みの実引数。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn acl_method(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        rt: &Ty,
        name: &str,
        r: CExpr,
        mut vs: Vec<CExpr>,
        args: &[HirArg],
        mut pre: Vec<CStmt>,
    ) -> Lowered {
        let pos = self.pos(self.span(e.id));
        let mcall = |r: CExpr, n: &str, args: Vec<CExpr>| CExpr::MethodCall {
            recv: Box::new(r),
            name: n.into(),
            args,
        };
        let as_i64 = |x: CExpr| CExpr::Cast(CType::I64, Box::new(x));
        let unit_stmt = |mut pre: Vec<CStmt>, x: CExpr| {
            pre.push(CStmt::Expr(x));
            Lowered {
                pre,
                val: Val::Unit,
            }
        };
        match rt {
            Ty::Acl(_) => match name {
                "set" => {
                    let a = self.acl_ints(cx, vs, &[true], &mut pre, pos);
                    unit_stmt(pre, mcall(r, "set", a))
                }
                "prod" if vs.len() == 1 => {
                    let ends = self.range_ends(cx, vs.pop().unwrap(), &mut pre, pos);
                    let a = self.acl_ints(cx, ends, &[true, true], &mut pre, pos);
                    value(pre, mcall(r, name, a))
                }
                "get" | "prod" | "all_prod" => {
                    let a = self.acl_ints(cx, vs, &[true, true], &mut pre, pos);
                    value(pre, mcall(r, name, a))
                }
                "apply" => {
                    if self.ty_of(cx, &args[0].value) == Ty::Range {
                        let f = vs.pop().unwrap();
                        vs = self.range_ends(cx, vs.pop().unwrap(), &mut pre, pos);
                        vs.push(f);
                    }
                    let k = vs.len();
                    let mut which = vec![true; k - 1];
                    which.push(false);
                    let a = self.acl_ints(cx, vs, &which, &mut pre, pos);
                    unit_stmt(pre, mcall(r, "apply", a))
                }
                "max_right" | "min_left" => {
                    let ft = self.ty(cx, args[1].value.id);
                    let fct = self.cty(&ft);
                    let f = vs.pop().unwrap();
                    let t = self.fresh(cx, "t");
                    pre.push(CStmt::Decl {
                        ty: fct.clone(),
                        name: t.clone(),
                        init: Some(f),
                        konst: true,
                    });
                    let mut a = self.acl_ints(cx, vs, &[true], &mut pre, pos);
                    a.push(CExpr::Var(t));
                    value(pre, as_i64(mcall(r, &format!("{name}<{}>", fct.cpp()), a)))
                }
                _ => panic!("変換器のバグ（型推論が通さない型）: セグ木のメソッド {name}"),
            },
            Ty::Opaque(o @ (OpaqueTy::IntervalSet | OpaqueTy::RollingHash)) => {
                let is_iv = *o == OpaqueTy::IntervalSet;
                let helper = |f: &str, args: Vec<CExpr>, pos: Option<Pos>| CExpr::Call {
                    f: f.into(),
                    targs: vec![],
                    args,
                    pos,
                };
                let mut args = match name {
                    "insert" | "remove" | "covered" => {
                        self.range_ends(cx, vs.pop().unwrap(), &mut pre, pos)
                    }
                    "get" if !is_iv => self.range_ends(cx, vs.pop().unwrap(), &mut pre, pos),
                    _ => vs,
                };
                match name {
                    "insert" | "remove" => unit_stmt(pre, mcall(r, name, args)),
                    "covered" => value(pre, mcall(r, name, args)),
                    "mex" => {
                        if args.is_empty() {
                            args.push(CExpr::Lit(CLit::Int(0)));
                        }
                        value(pre, mcall(r, name, args))
                    }
                    _ => {
                        args.insert(0, r);
                        let v = match (is_iv, name) {
                            (true, "get") if args.len() == 3 => helper("kp_iv_get_or", args, None),
                            (true, "get") => helper("kp_iv_get", args, Some(pos)),
                            (true, _) => helper("kp_iv_covered_len", args, Some(pos)),
                            (false, "get") => helper("kp_rh_get", args, Some(pos)),
                            (false, _) => helper("kp_rh_lcp", args, Some(pos)),
                        };
                        value(pre, v)
                    }
                }
            }
            Ty::Opaque(o) => {
                let all_int = |k: usize| vec![true; k];
                match (o, name) {
                    (OpaqueTy::Dsu, "merge" | "leader" | "size") => {
                        let a = self.acl_ints(cx, vs, &all_int(2), &mut pre, pos);
                        value(pre, as_i64(mcall(r, name, a)))
                    }
                    (OpaqueTy::Dsu, "same") => {
                        let a = self.acl_ints(cx, vs, &all_int(2), &mut pre, pos);
                        value(pre, mcall(r, name, a))
                    }
                    (OpaqueTy::Dsu, "groups") | (OpaqueTy::SccGraph, "scc") => value(
                        pre,
                        CExpr::call("kp_vv_int_to_i64", vec![mcall(r, name, vec![])]),
                    ),
                    (OpaqueTy::Fenwick, "add") => {
                        let a = self.acl_ints(cx, vs, &[true], &mut pre, pos);
                        unit_stmt(pre, mcall(r, "add", a))
                    }
                    (OpaqueTy::Fenwick, "sum") => {
                        if vs.len() == 1 {
                            vs = self.range_ends(cx, vs.pop().unwrap(), &mut pre, pos);
                        }
                        let a = self.acl_ints(cx, vs, &all_int(2), &mut pre, pos);

                        let inner = mcall(
                            CExpr::Arg(0),
                            "sum",
                            (1..=a.len()).map(CExpr::Arg).collect(),
                        );
                        let mut args = vec![r];
                        args.extend(a);
                        value(
                            pre,
                            CExpr::Check {
                                f: "kp_fenwick_sum".into(),
                                inner: Box::new(inner),
                                args,
                                pos,
                            },
                        )
                    }
                    (OpaqueTy::SccGraph, "add_edge") => {
                        let a = self.acl_ints(cx, vs, &all_int(2), &mut pre, pos);
                        unit_stmt(pre, mcall(r, "add_edge", a))
                    }
                    (OpaqueTy::MfGraph | OpaqueTy::McfGraph, "add_edge") => {
                        let a = self.acl_ints(cx, vs, &all_int(2), &mut pre, pos);
                        value(pre, as_i64(mcall(r, "add_edge", a)))
                    }
                    (OpaqueTy::MfGraph | OpaqueTy::McfGraph, "flow") => {
                        let a = self.acl_ints(cx, vs, &all_int(2), &mut pre, pos);
                        value(pre, mcall(r, "flow", a))
                    }
                    (OpaqueTy::TwoSat, "add_clause") => {
                        let a = self.acl_ints(cx, vs, &[true, false, true, false], &mut pre, pos);
                        unit_stmt(pre, mcall(r, "add_clause", a))
                    }
                    (OpaqueTy::TwoSat, "satisfiable") => value(pre, mcall(r, name, vec![])),
                    (OpaqueTy::TwoSat, "answer") => value(
                        pre,
                        CExpr::call("kp_v_bool_to_char", vec![mcall(r, "answer", vec![])]),
                    ),
                    _ => panic!(
                        "変換器のバグ（型推論が通さない型）: {} のメソッド {name}",
                        o.name()
                    ),
                }
            }
            _ => unreachable!(),
        }
    }

    /// 区間として渡された範囲（`prod(l..r)` など）の両端を取り出す。歩幅が 1 かは
    /// デバッグ用で確かめる。
    fn range_ends(
        &mut self,
        cx: &mut FnCx,
        range: CExpr,
        pre: &mut Vec<CStmt>,
        pos: Pos,
    ) -> Vec<CExpr> {
        self.use_rt(RuntimeId::Range);
        let t = self.fresh(cx, "r");
        pre.push(CStmt::Decl {
            ty: CType::Range,
            name: t.clone(),
            init: Some(CExpr::Call {
                f: "kp_range_contig".into(),
                targs: vec![],
                args: vec![range],
                pos: Some(pos),
            }),
            konst: true,
        });
        ["kp_range_lo", "kp_range_hi"]
            .map(|f| CExpr::call(f, vec![CExpr::var(&t)]))
            .to_vec()
    }

    /// 位置の引数（`which` が真のもの）を `int` に変換する（デバッグ用は値と位置を覚える）。
    fn acl_ints(
        &mut self,
        cx: &mut FnCx,
        xs: Vec<CExpr>,
        which: &[bool],
        pre: &mut Vec<CStmt>,
        pos: Pos,
    ) -> Vec<CExpr> {
        let n = which.iter().take(xs.len()).filter(|&&w| w).count() as i64;
        let mut k = -1;
        xs.into_iter()
            .zip(which.iter().chain(std::iter::repeat(&false)))
            .map(|(x, &w)| {
                if w {
                    k += 1;
                    let x = self.pure_or_temp(cx, x, &Ty::Int, pre);
                    self.to_int("kp_acl_int", x, &[k, n], pos)
                } else {
                    x
                }
            })
            .collect()
    }

    /// グローバルの ACL の変数を読む式（デバッグ用は構築前かを確かめる）。
    pub(crate) fn opt_read(&self, cx: &FnCx, s: SymbolId, id: NodeId) -> CExpr {
        let name = self.var_name(cx, s);
        let Some(Ty::Acl(idx)) = self.typed.global_types.get(&s) else {
            unreachable!()
        };
        self.use_rt(RuntimeId::Acl);
        CExpr::Check {
            f: format!("kp_opt_get<{}>", self.acl_alias(*idx).cpp()),
            inner: Box::new(CExpr::Unary("*", Box::new(CExpr::Arg(0)))),
            args: vec![CExpr::Var(name)],
            pos: self.pos(self.span(id)),
        }
    }
}
