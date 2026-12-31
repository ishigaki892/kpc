//! 組み込み関数とメソッドの型規則（型推論 9 章）。
//!
//! 規則は受け手や引数の形が決まるまで保留し（`Builtin` / `Method`）、決まったら表の制約を作る。

use super::solve::MethodOfKey;
use super::store::{Lower, Shape, State, TyVar};
use super::{AclData, ArgV, Deferred, Infer, NumKind, codes};
use crate::hir::*;
use crate::ty::{CollTy, NumTy, OpaqueTy, Ty};
use crate::typed::{AclKind, CallTarget};
use kpc_base::Span;

/// 受け手を書き換える組み込み関数（9 章の【書】。第 1 引数は書き込みの文脈）。
pub(super) fn builtin_mutates(b: Builtin) -> bool {
    matches!(
        b,
        Builtin::Chmin | Builtin::Chmax | Builtin::Shuffle | Builtin::NextPermutation
    )
}

/// メソッドの形でも呼べる組み込み関数（9.1）。
fn method_form(name: &str) -> Option<Builtin> {
    Some(match name {
        "len" => Builtin::Len,
        "max" => Builtin::Max,
        "min" => Builtin::Min,
        "sum" => Builtin::Sum,
        "sorted" => Builtin::Sorted,
        "reversed" => Builtin::Reversed,
        "argmax" => Builtin::ArgMax,
        "argmin" => Builtin::ArgMin,
        "max_by_key" => Builtin::MaxByKey,
        "min_by_key" => Builtin::MinByKey,
        "find" => Builtin::Find,
        "fold" => Builtin::Fold,
        "all" => Builtin::All,
        "any" => Builtin::Any,
        "prefix" => Builtin::Prefix,
        "compress" => Builtin::Compress,
        "rle" => Builtin::Rle,
        _ => return None,
    })
}

/// 引数の形に依らず結果の型が決まる組み込み関数（落ち着いたかの判定で結果を数えない）。
pub(super) fn builtin_fixed_result(b: Builtin) -> bool {
    matches!(
        b,
        Builtin::Len
            | Builtin::All
            | Builtin::Any
            | Builtin::Popcount
            | Builtin::BitLength
            | Builtin::Ctz
            | Builtin::Digits
            | Builtin::FromDigits
            | Builtin::Lis
            | Builtin::ArgMax
            | Builtin::ArgMin
            | Builtin::IsPrime
            | Builtin::Primes
            | Builtin::Factorize
            | Builtin::Divisors
            | Builtin::NextPermutation
            | Builtin::Mex
            | Builtin::Rand
            | Builtin::Shuffle
            | Builtin::LowerBound
            | Builtin::UpperBound
            | Builtin::Chmin
            | Builtin::Chmax
            | Builtin::IsInf
            | Builtin::Yesno
            | Builtin::Print
            | Builtin::Dbg
            | Builtin::Utf8Chars
            | Builtin::Floor
            | Builtin::Ceil
            | Builtin::Round
            | Builtin::Bfs
            | Builtin::Toposort
            | Builtin::Dijkstra
            | Builtin::IntervalSet
            | Builtin::RollingHash
            | Builtin::Dsu
            | Builtin::Fenwick
            | Builtin::SccGraph
            | Builtin::MaxFlow
            | Builtin::McfGraph
            | Builtin::TwoSat
            | Builtin::SuffixArray
            | Builtin::LcpArray
            | Builtin::ZAlgorithm
            | Builtin::PowMod
            | Builtin::InvMod
            | Builtin::FloorSum
            | Builtin::Crt
    )
}

impl Infer<'_> {
    // ================================================================
    // 生成
    // ================================================================

    /// 組み込み関数の呼び出し（生成）。
    pub(super) fn builtin_call(&mut self, e: &HirExpr, b: Builtin, args: &[HirArg]) -> TyVar {
        let span = self.span(e.id);
        self.callees.insert(self.here(e.id), CallTarget::Builtin(b));
        if b.iter_only() {
            for a in args {
                self.expr(&a.value);
            }
            self.error(
                codes::ITER_ONLY,
                span,
                format!(
                    "`{}` は `for` と内包表記の回す値の位置だけで使える",
                    b.name()
                ),
                match b {
                    Builtin::Enumerate | Builtin::Zip => {
                        "`for (i, x) in enumerate(a) { ... }` のように書く"
                    }
                    _ => {
                        "`for c in combinations(a, 2) { ... }` のように書く。配列にするなら `[c for c in combinations(a, 2)]`"
                    }
                },
            );
            return self.err_var();
        }
        let allowed: &[&str] = match b {
            Builtin::Print => &["sep", "end"],
            Builtin::Digits | Builtin::FromDigits => &["base"],
            Builtin::Lis => &["strict"],
            Builtin::Segtree => &["op", "e"],
            Builtin::LazySegtree => &["op", "e", "mapping", "composition", "id"],
            _ => &[],
        };
        let mut seen: Vec<&str> = Vec::new();
        let mut argvs = Vec::new();
        for (i, a) in args.iter().enumerate() {
            self.write_ctx = i == 0 && builtin_mutates(b);
            let v = self.expr(&a.value);
            if let Some((name, nspan)) = a.name {
                let text = self.interner.resolve(name);
                if !allowed.contains(&text) || seen.contains(&text) {
                    let msg = if seen.contains(&text) {
                        format!("名前付き引数 `{text}` が 2 回ある")
                    } else {
                        format!("`{}` に名前付き引数 `{text}` は無い", b.name())
                    };
                    let help = if allowed.is_empty() {
                        format!("`{}` に名前付き引数は無い", b.name())
                    } else {
                        format!("名前付き引数は {}", allowed.join("・"))
                    };
                    self.error(codes::NAMED_ARG, nspan, msg, &help);
                    continue;
                }
                seen.push(text);
            }
            argvs.push(ArgV {
                var: v,
                node: a.value.id,
                span: self.span(a.value.id),
                name: a.name,
            });
        }
        if b == Builtin::Adj
            && let Some(a) = args.get(2)
            && !matches!(a.value.kind, HirExprKind::AdjMode { .. })
        {
            let sp = self.span(a.value.id);
            self.error(
                codes::MISMATCH,
                sp,
                "`adj` の 3 つ目の引数は `undirected` か `directed`".into(),
                "",
            );
        }
        let out = self.result_var();
        let on: Vec<TyVar> = argvs.iter().map(|a| a.var).collect();
        self.watch(
            Deferred::Builtin {
                b,
                args: argvs,
                out,
                node: e.id,
                span,
                method: false,
            },
            &on,
        );
        out
    }

    /// 型名の呼び出し `int(x)`（9.2）。
    pub(super) fn conv_call(&mut self, e: &HirExpr, t: &HirType, args: &[HirArg]) -> TyVar {
        let span = self.span(e.id);
        let target = self.ty_var(t);
        let argvs: Vec<TyVar> = args.iter().map(|a| self.expr(&a.value)).collect();
        if args.len() != 1 {
            self.error(
                codes::ARITY,
                span,
                format!("型の変換の引数は 1 つ（{} 個渡している）", args.len()),
                "",
            );
            return self.err_var();
        }
        if let Some((_, ns)) = args[0].name {
            self.error(
                codes::NAMED_ARG,
                ns,
                "型の変換に名前付き引数は無い".into(),
                "",
            );
        }
        let Some(shape) = self.shape(target) else {
            return target;
        };
        self.watch(
            Deferred::Conv {
                target: shape.clone(),
                arg: argvs[0],
                span: self.span(args[0].value.id),
            },
            &[argvs[0]],
        );
        let ty = self.shape_ty(&shape);
        self.callees
            .insert(self.here(e.id), CallTarget::TypeConv(ty));
        target
    }

    /// 型の変換の先の型（Ty）。子の無い形だけ。
    fn shape_ty(&self, s: &Shape) -> crate::ty::Ty {
        use crate::ty::Ty;
        match s {
            Shape::Num(n) => n.ty(),
            Shape::Bool => Ty::Bool,
            Shape::Char => Ty::Char,
            Shape::Str => Ty::Str,
            Shape::Range => Ty::Range,
            _ => Ty::Error,
        }
    }

    pub(super) fn try_conv(&mut self, target: &Shape, arg: TyVar, span: Span) -> bool {
        if self.is_error(arg) {
            return true;
        }
        if !self.has_shape(arg) {
            return false;
        }
        let num = self.num_of(arg);
        let s = self.shape(arg);
        let ok = match target {
            // int(x)：数値・char・bool・列挙型・数字の文字列（9.2）。
            Shape::Num(NumTy::Int) => {
                num.is_some()
                    || matches!(
                        s,
                        Some(Shape::Char | Shape::Bool | Shape::Enum(_) | Shape::Str)
                    )
            }
            // i128(s) は数字の文字列も受ける。
            Shape::Num(NumTy::I128) if s == Some(Shape::Str) => true,
            Shape::Num(t) if !t.is_modint() => {
                num.is_some_and(|n| !n.is_modint()) || s == Some(Shape::Char)
            }
            Shape::Num(_) => num.is_some_and(|n| n.is_int()),
            Shape::Char => num.is_some_and(|n| n.is_int()),
            Shape::Str => {
                num.is_some_and(|n| n.is_int()) || matches!(s, Some(Shape::Char | Shape::Str))
            }
            _ => false,
        };
        if !ok {
            let from = self.describe(arg);
            let to = self.shape_ty(target);
            self.error(
                codes::MISMATCH,
                span,
                format!("`{from}` は `{to}` に変換できない"),
                "",
            );
        }
        true
    }

    // ================================================================
    // 組み込み関数（9.2・9.4）
    // ================================================================

    fn arity(&mut self, b: Builtin, args: &[ArgV], lo: usize, hi: usize, span: Span) -> bool {
        let n = args.iter().filter(|a| a.name.is_none()).count();
        if n < lo || n > hi {
            let want = if lo == hi {
                format!("{lo} 個")
            } else if hi == usize::MAX {
                format!("{lo} 個以上")
            } else {
                format!("{lo}〜{hi} 個")
            };
            self.error(
                codes::ARITY,
                span,
                format!("`{}` の引数は {want}（{n} 個渡している）", b.name()),
                "",
            );
            return false;
        }
        true
    }

    fn flow_int(&mut self, a: &ArgV) {
        let int = self.int();
        self.flow(a.var, int, Some(self.here(a.node)), a.span);
    }

    fn set_out(&mut self, out: TyVar, s: Shape, span: Span) {
        let k = self.known(s);
        self.unify(out, k, span);
    }

    pub(super) fn vec_of(&mut self, t: TyVar) -> TyVar {
        self.known(Shape::Coll(CollTy::Vec, vec![t]))
    }

    fn vec_int(&mut self) -> TyVar {
        let i = self.int();
        self.vec_of(i)
    }

    fn builtin_bad(&mut self, b: Builtin, a: &ArgV, what: &str) {
        let t = self.describe(a.var);
        self.error(
            codes::MISMATCH,
            a.span,
            format!("`{}` には{what}を渡す（`{t}` を渡している）", b.name()),
            "",
        );
    }

    /// 要素の値の型（`T ⊑ out`）。
    fn elem_out(&mut self, t: TyVar, out: TyVar, span: Span) {
        self.flow(t, out, None, span);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_builtin(
        &mut self,
        _id: u32,
        b: Builtin,
        args: &[ArgV],
        out: TyVar,
        node: NodeId,
        span: Span,
        method: bool,
    ) -> bool {
        use Builtin as B;
        if !method {
            self.callees.insert(self.here(node), CallTarget::Builtin(b));
        }
        let pos: Vec<ArgV> = args.iter().filter(|a| a.name.is_none()).copied().collect();
        // 誤り型の実引数があれば結果も誤り型（8.1）。
        if pos.iter().any(|a| self.is_error(a.var)) {
            self.set_error(out);
            return true;
        }
        match b {
            B::Print | B::Dbg => {
                for a in args {
                    if a.name.is_some() {
                        let s = self.known(Shape::Str);
                        self.flow(a.var, s, Some(self.here(a.node)), a.span);
                    }
                }
                if b == B::Dbg && !self.arity(b, args, 1, usize::MAX, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Unit, span);
                true
            }
            B::Len => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Num(NumTy::Int), span);
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                if matches!(s, Shape::Coll(CollTy::Option, _))
                    || !matches!(
                        s,
                        Shape::Coll(..)
                            | Shape::Str
                            | Shape::Range
                            | Shape::Opaque(OpaqueTy::IntervalSet)
                    )
                {
                    self.builtin_bad(b, &pos[0], "コレクション・str・範囲");
                }
                true
            }
            B::Max | B::Min => {
                if !self.arity(b, &pos, 1, usize::MAX, span) {
                    self.set_error(out);
                    return true;
                }
                if pos.len() >= 2 {
                    // 各引数 ⊑ J（9.2）。J は受け取れない。
                    for a in &pos {
                        self.flow(a.var, out, Some(self.here(a.node)), a.span);
                    }
                    return true;
                }
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                match s {
                    Shape::Coll(
                        CollTy::Vec
                        | CollTy::Deque
                        | CollTy::Set
                        | CollTy::MultiSet
                        | CollTy::OrdSet
                        | CollTy::OrdMultiSet,
                        ts,
                    ) => self.elem_out(ts[0], out, span),
                    _ => {
                        self.builtin_bad(b, &pos[0], "配列・deque・set などのコレクション");
                        self.set_error(out);
                    }
                }
                true
            }
            B::Sum => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                match s {
                    Shape::Range => self.set_out(out, Shape::Num(NumTy::Int), span),
                    Shape::Coll(
                        CollTy::Vec
                        | CollTy::Deque
                        | CollTy::Set
                        | CollTy::MultiSet
                        | CollTy::OrdSet
                        | CollTy::OrdMultiSet
                        | CollTy::HashSet,
                        ts,
                    ) => self.elem_out(ts[0], out, span),
                    _ => {
                        self.builtin_bad(b, &pos[0], "数値のコレクションか範囲");
                        self.set_error(out);
                    }
                }
                true
            }
            B::Sorted | B::Reversed => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                match s {
                    Shape::Coll(CollTy::Vec, _) | Shape::Str => {
                        self.flow(pos[0].var, out, None, span);
                    }
                    _ => {
                        self.builtin_bad(b, &pos[0], "配列か str");
                        self.set_error(out);
                    }
                }
                true
            }
            B::MaxByKey | B::MinByKey | B::Find | B::Fold => {
                let (lo, hi) = match b {
                    B::Find => (2, 3),
                    B::Fold => (3, 3),
                    _ => (2, 2),
                };
                if !self.arity(b, &pos, lo, hi, span) {
                    self.set_error(out);
                    return true;
                }
                let t = self.open();
                let v = self.vec_of(t);
                self.unify(pos[0].var, v, pos[0].span);
                let f = if b == B::Fold { pos[2] } else { pos[1] };
                let (params, ret) = match b {
                    B::Find => {
                        if let Some(d) = pos.get(2) {
                            self.lookup(d.var, t, Some(self.here(d.node)), d.span, false);
                        }
                        self.elem_out(t, out, span);
                        let bl = self.known(Shape::Bool);
                        (vec![t], Some((bl, true)))
                    }
                    B::Fold => {
                        // 畳み込みの値の型 J は init と f の結果の上限
                        let j = self.open();
                        let init = pos[1];
                        self.flow(init.var, j, Some(self.here(init.node)), init.span);
                        self.flow(j, out, None, span);
                        (vec![j, t], Some((j, false)))
                    }
                    _ => {
                        self.elem_out(t, out, span);
                        (vec![t], None)
                    }
                };
                self.watch(
                    Deferred::ClosureArg {
                        f: f.var,
                        params,
                        ret,
                        span: f.span,
                    },
                    &[f.var],
                );
                true
            }
            B::All | B::Any => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Bool, span);
                let bl = self.known(Shape::Bool);
                let v = self.vec_of(bl);
                self.unify(pos[0].var, v, pos[0].span);
                true
            }
            B::Prefix => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                match s {
                    Shape::Coll(CollTy::Vec, ts) => {
                        let e = self.open();
                        self.flow(ts[0], e, None, span);
                        self.watch(
                            Deferred::NumCheck {
                                v: ts[0],
                                what: NumKind::NonModint,
                                span: pos[0].span,
                            },
                            &[],
                        );
                        let v = self.vec_of(e);
                        self.unify(out, v, span);
                    }
                    _ => {
                        self.builtin_bad(b, &pos[0], "数値の配列");
                        self.set_error(out);
                    }
                }
                true
            }
            B::Compress => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                match s {
                    Shape::Coll(CollTy::Vec, ts) => {
                        let e = self.open();
                        self.flow(ts[0], e, None, span);
                        let vi = self.vec_int();
                        let ve = self.vec_of(e);
                        self.set_out(out, Shape::Tuple(vec![vi, ve]), span);
                    }
                    _ => {
                        self.builtin_bad(b, &pos[0], "配列");
                        self.set_error(out);
                    }
                }
                true
            }
            B::Rle => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                let elem = match s {
                    Shape::Coll(CollTy::Vec, ts) => {
                        let e = self.open();
                        self.flow(ts[0], e, None, span);
                        e
                    }
                    Shape::Str => self.known(Shape::Char),
                    _ => {
                        self.builtin_bad(b, &pos[0], "配列か str");
                        self.set_error(out);
                        return true;
                    }
                };
                let i = self.int();
                let t = self.known(Shape::Tuple(vec![elem, i]));
                let v = self.vec_of(t);
                self.unify(out, v, span);
                true
            }
            B::Popcount | B::BitLength | B::Ctz => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Num(NumTy::Int), span);
                self.int_check(&pos[0]);
                true
            }
            // 第 2 引数は省略でき、名前付きでも書ける
            B::Digits | B::FromDigits | B::Lis => {
                if !self.arity(b, &pos, 1, 2, span) {
                    self.set_error(out);
                    return true;
                }
                if let Some((n, ns)) = args.get(2).and_then(|a| a.name) {
                    let n = self.interner.resolve(n);
                    self.error(
                        codes::NAMED_ARG,
                        ns,
                        format!("`{n}` を位置の引数と名前付き引数の両方で渡している"),
                        "どちらか 1 つにする",
                    );
                    self.set_error(out);
                    return true;
                }
                if let Some(o) = args.get(1) {
                    if b == B::Lis {
                        let bl = self.known(Shape::Bool);
                        self.flow(o.var, bl, Some(self.here(o.node)), o.span);
                    } else {
                        self.flow_int(o);
                    }
                }
                match b {
                    B::Digits => {
                        self.flow_int(&pos[0]);
                        let v = self.vec_int();
                        self.unify(out, v, span);
                    }
                    B::FromDigits => {
                        let v = self.vec_int();
                        self.flow(pos[0].var, v, Some(self.here(pos[0].node)), pos[0].span);
                        self.set_out(out, Shape::Num(NumTy::Int), span);
                    }
                    _ => {
                        let t = self.open();
                        let v = self.vec_of(t);
                        self.unify(pos[0].var, v, pos[0].span);
                        let r = self.vec_int();
                        self.unify(out, r, span);
                    }
                }
                true
            }
            B::ArgMax | B::ArgMin => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Num(NumTy::Int), span);
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                if !matches!(s, Shape::Coll(CollTy::Vec, _)) {
                    self.builtin_bad(b, &pos[0], "配列");
                }
                true
            }
            B::IsPrime | B::Primes | B::Factorize | B::Divisors => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.flow_int(&pos[0]);
                let int = self.int();
                match b {
                    B::IsPrime => self.set_out(out, Shape::Bool, span),
                    B::Factorize => {
                        let e = self.int();
                        let t = self.known(Shape::Tuple(vec![int, e]));
                        self.set_out(out, Shape::Coll(CollTy::Vec, vec![t]), span);
                    }
                    _ => self.set_out(out, Shape::Coll(CollTy::Vec, vec![int]), span),
                }
                true
            }
            B::Comb | B::Perm => {
                if !self.arity(b, &pos, 2, 2, span) {
                    self.set_error(out);
                    return true;
                }
                self.flow_int(&pos[0]);
                self.flow_int(&pos[1]);
                self.watch(Deferred::ModCtx { v: out, b, span }, &[]);
                true
            }
            B::Mex => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let int = self.int();
                let v = self.vec_of(int);
                self.unify(pos[0].var, v, pos[0].span);
                self.set_out(out, Shape::Num(NumTy::Int), span);
                true
            }
            B::NextPermutation => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let t = self.open();
                let v = self.vec_of(t);
                self.unify(pos[0].var, v, pos[0].span);
                self.set_out(out, Shape::Bool, span);
                true
            }
            B::Prefix2d => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let n = self.open();
                let row = self.vec_of(n);
                let g = self.vec_of(row);
                self.unify(pos[0].var, g, pos[0].span);
                self.watch(
                    Deferred::NumCheck {
                        v: n,
                        what: NumKind::NonModint,
                        span: pos[0].span,
                    },
                    &[],
                );
                self.unify(out, g, span);
                true
            }
            B::Transpose | B::RotateCw | B::RotateCcw => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let row = self.open();
                let g = self.vec_of(row);
                self.unify(pos[0].var, g, pos[0].span);
                match self.shape_or_wait(row) {
                    None => return false,
                    Some(Shape::Coll(CollTy::Vec, _) | Shape::Str) => self.unify(out, g, span),
                    Some(_) => {
                        self.builtin_bad(b, &pos[0], "グリッド（`[[T]]` か `[str]`）");
                        self.set_error(out);
                    }
                }
                true
            }
            B::Isqrt | B::Icbrt => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.flow(pos[0].var, out, None, span);
                self.int_check(&pos[0]);
                true
            }
            B::Abs => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.flow(pos[0].var, out, None, span);
                self.watch(
                    Deferred::NumCheck {
                        v: out,
                        what: NumKind::NonModint,
                        span: pos[0].span,
                    },
                    &[],
                );
                true
            }
            B::AbsDiff => {
                if !self.arity(b, &pos, 2, 2, span) {
                    self.set_error(out);
                    return true;
                }
                self.abs_diff(pos[0], pos[1], out, span);
                true
            }
            B::Sqrt
            | B::Sin
            | B::Cos
            | B::Tan
            | B::Asin
            | B::Acos
            | B::Atan
            | B::Log
            | B::Log2
            | B::Log10
            | B::Exp
            | B::Pow
            | B::Atan2
            | B::Hypot => {
                let n = if matches!(b, B::Pow | B::Atan2 | B::Hypot) {
                    2
                } else {
                    1
                };
                if !self.arity(b, &pos, n, n, span) {
                    self.set_error(out);
                    return true;
                }
                // 結果は float 以上：整数は float に変換して受け、f80 を渡せば f80
                let f = self.known(Shape::Num(NumTy::Float));
                self.flow(f, out, None, span);
                if b == B::Pow {
                    // 整数リテラルは行き先の float を受け取るので、流す前に見ておく
                    let args = [0, 1].map(|i| match self.state(pos[i].var) {
                        State::Open(Lower::IntLit | Lower::I128Lit) => None,
                        _ => Some(pos[i].var),
                    });
                    self.watch(Deferred::PowInts { args, span }, &[]);
                }
                for a in &pos {
                    self.flow(a.var, out, Some(self.here(a.node)), a.span);
                }
                true
            }
            B::Gcd | B::Lcm | B::FloorDiv | B::CeilDiv => {
                if !self.arity(b, &pos, 2, 2, span) {
                    self.set_error(out);
                    return true;
                }
                for a in &pos {
                    self.flow(a.var, out, Some(self.here(a.node)), a.span);
                }
                self.watch(
                    Deferred::NumCheck {
                        v: out,
                        what: NumKind::Integer,
                        span,
                    },
                    &[],
                );
                true
            }
            B::Some => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                // 配列のリテラルの要素と同じく、下流の型を受け取れる
                let t = self.new_var(State::Open(Lower::None), true);
                self.flow(pos[0].var, t, Some(self.here(pos[0].node)), pos[0].span);
                let o = self.new_var(State::Known(Shape::Coll(CollTy::Option, vec![t])), true);
                self.unify(out, o, span);
                true
            }
            B::WrappingAdd | B::WrappingSub | B::WrappingMul => {
                if !self.arity(b, &pos, 2, 2, span) {
                    self.set_error(out);
                    return true;
                }
                for a in &pos {
                    self.flow_int(a);
                }
                self.set_out(out, Shape::Num(NumTy::Int), span);
                true
            }
            B::Rand => {
                if !self.arity(b, &pos, 2, 2, span) {
                    self.set_error(out);
                    return true;
                }
                for a in &pos {
                    self.flow_int(a);
                }
                self.set_out(out, Shape::Num(NumTy::Int), span);
                true
            }
            B::Shuffle | B::RandChoice => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                if b == B::Shuffle {
                    self.set_out(out, Shape::Unit, span);
                }
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                match s {
                    Shape::Coll(CollTy::Vec, ts) => {
                        if b == B::RandChoice {
                            self.elem_out(ts[0], out, span);
                        }
                    }
                    _ => {
                        self.builtin_bad(b, &pos[0], "配列");
                        if b == B::RandChoice {
                            self.set_error(out);
                        }
                    }
                }
                true
            }
            B::LowerBound | B::UpperBound => {
                if !self.arity(b, &pos, 2, 2, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Num(NumTy::Int), span);
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                match s {
                    Shape::Coll(CollTy::Vec, ts) => {
                        self.lookup(
                            pos[1].var,
                            ts[0],
                            Some(self.here(pos[1].node)),
                            pos[1].span,
                            false,
                        );
                    }
                    _ => self.builtin_bad(b, &pos[0], "配列"),
                }
                true
            }
            B::Chmin | B::Chmax => {
                if !self.arity(b, &pos, 2, 2, span) {
                    self.set_error(out);
                    return true;
                }
                self.flow(
                    pos[1].var,
                    pos[0].var,
                    Some(self.here(pos[1].node)),
                    pos[1].span,
                );
                self.set_out(out, Shape::Bool, span);
                true
            }
            B::IsInf => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Bool, span);
                self.watch(
                    Deferred::NumCheck {
                        v: pos[0].var,
                        what: NumKind::NonModint,
                        span: pos[0].span,
                    },
                    &[],
                );
                true
            }
            B::Yesno => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let bl = self.known(Shape::Bool);
                self.flow(pos[0].var, bl, Some(self.here(pos[0].node)), pos[0].span);
                self.set_out(out, Shape::Str, span);
                true
            }
            B::Utf8Chars => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                let s = self.known(Shape::Str);
                self.flow(pos[0].var, s, Some(self.here(pos[0].node)), pos[0].span);
                let s2 = self.known(Shape::Str);
                let v = self.vec_of(s2);
                self.unify(out, v, span);
                true
            }
            B::Floor | B::Ceil | B::Round => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Num(NumTy::Int), span);
                self.watch(
                    Deferred::NumCheck {
                        v: pos[0].var,
                        what: NumKind::NonModint,
                        span: pos[0].span,
                    },
                    &[],
                );
                true
            }
            B::Adj => {
                if !self.arity(b, &pos, 3, 3, span) {
                    self.set_error(out);
                    return true;
                }
                self.flow_int(&pos[0]);
                let Some(s) = self.shape_or_wait(pos[1].var) else {
                    return false;
                };
                let n = match &s {
                    Shape::Coll(CollTy::Vec, ts) => match self.shape(ts[0]) {
                        Some(Shape::Tuple(es)) if es.len() == 2 || es.len() == 3 => Some(es),
                        None if !self.has_shape(ts[0]) => return false,
                        _ => None,
                    },
                    _ => None,
                };
                let Some(es) = n else {
                    self.builtin_bad(b, &pos[1], "辺の配列 `[(int, int)]` か `[(int, int, int)]`");
                    self.set_error(out);
                    return true;
                };
                for &e in &es {
                    let i = self.int();
                    self.unify(e, i, pos[1].span);
                }
                let inner = if es.len() == 2 {
                    self.int()
                } else {
                    let a = self.int();
                    let w = self.int();
                    self.known(Shape::Tuple(vec![a, w]))
                };
                let v = self.vec_of(inner);
                let vv = self.vec_of(v);
                self.unify(out, vv, span);
                true
            }
            B::Bfs | B::Toposort | B::Dijkstra => {
                let n = if b == B::Toposort { 1 } else { 2 };
                if !self.arity(b, &pos, n, n, span) {
                    self.set_error(out);
                    return true;
                }
                let inner = if b == B::Dijkstra {
                    let a = self.int();
                    let w = self.int();
                    self.known(Shape::Tuple(vec![a, w]))
                } else {
                    self.int()
                };
                let v = self.vec_of(inner);
                let g = self.vec_of(v);
                self.unify(pos[0].var, g, pos[0].span);
                if n == 2 {
                    self.flow_int(&pos[1]);
                }
                let r = self.vec_int();
                self.unify(out, r, span);
                true
            }
            B::Enumerate
            | B::Zip
            | B::Combinations
            | B::Permutations
            | B::Product
            | B::Subsets
            | B::Windows
            | B::Pairwise
            | B::Adj4
            | B::Adj8 => unreachable!("生成で T0022 にする"),
            B::Segtree | B::LazySegtree => self.acl_ctor(b, args, out, node, span),
            B::IntervalSet => {
                if !self.arity(b, &pos, 0, 0, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Opaque(OpaqueTy::IntervalSet), span);
                true
            }
            B::RollingHash => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.set_out(out, Shape::Opaque(OpaqueTy::RollingHash), span);
                match self.shape_or_wait(pos[0].var) {
                    None => return false,
                    Some(Shape::Str) => {}
                    Some(Shape::Coll(CollTy::Vec, _)) => {
                        let v = self.vec_int();
                        self.flow(pos[0].var, v, Some(self.here(pos[0].node)), pos[0].span);
                    }
                    Some(_) => self.builtin_bad(b, &pos[0], "str か int の配列"),
                }
                true
            }
            B::Dsu | B::Fenwick | B::SccGraph | B::MaxFlow | B::McfGraph | B::TwoSat => {
                if !self.arity(b, &pos, 1, 1, span) {
                    self.set_error(out);
                    return true;
                }
                self.flow_int(&pos[0]);
                let o = match b {
                    B::Dsu => OpaqueTy::Dsu,
                    B::Fenwick => OpaqueTy::Fenwick,
                    B::SccGraph => OpaqueTy::SccGraph,
                    B::MaxFlow => OpaqueTy::MfGraph,
                    B::McfGraph => OpaqueTy::McfGraph,
                    _ => OpaqueTy::TwoSat,
                };
                self.set_out(out, Shape::Opaque(o), span);
                true
            }
            B::Convolution => {
                if !self.arity(b, &pos, 2, 2, span) {
                    self.set_error(out);
                    return true;
                }
                let e = self.open();
                let v = self.vec_of(e);
                for a in &pos {
                    let ae = self.open();
                    let av = self.vec_of(ae);
                    self.unify(a.var, av, a.span);
                    self.flow(ae, e, None, a.span);
                }
                self.unify(out, v, span);
                self.watch(
                    Deferred::NumCheck {
                        v: e,
                        what: NumKind::IntOrMint,
                        span,
                    },
                    &[],
                );
                true
            }
            B::SuffixArray | B::ZAlgorithm | B::LcpArray => {
                let n = if b == B::LcpArray { 2 } else { 1 };
                if !self.arity(b, &pos, n, n, span) {
                    self.set_error(out);
                    return true;
                }
                let r = self.vec_int();
                self.unify(out, r, span);
                if n == 2 {
                    let sa = self.vec_int();
                    self.unify(pos[1].var, sa, pos[1].span);
                }
                let Some(s) = self.shape_or_wait(pos[0].var) else {
                    return false;
                };
                match s {
                    Shape::Str => {}
                    Shape::Coll(CollTy::Vec, ts) => {
                        let i = self.int();
                        self.unify(ts[0], i, pos[0].span);
                    }
                    _ => self.builtin_bad(b, &pos[0], "str か [int]"),
                }
                true
            }
            B::PowMod | B::InvMod | B::FloorSum => {
                let n = match b {
                    B::PowMod => 3,
                    B::InvMod => 2,
                    _ => 4,
                };
                if !self.arity(b, &pos, n, n, span) {
                    self.set_error(out);
                    return true;
                }
                for a in &pos {
                    self.flow_int(a);
                }
                self.set_out(out, Shape::Num(NumTy::Int), span);
                true
            }
            B::Crt => {
                if !self.arity(b, &pos, 2, 2, span) {
                    self.set_error(out);
                    return true;
                }
                for a in &pos {
                    let v = self.vec_int();
                    self.unify(a.var, v, a.span);
                }
                let a = self.int();
                let m = self.int();
                self.set_out(out, Shape::Tuple(vec![a, m]), span);
                true
            }
        }
    }

    /// 形が決まっていれば返す。まだなら None（保留を続ける）。
    fn shape_or_wait(&mut self, v: TyVar) -> Option<Shape> {
        match self.state(v) {
            State::Known(s) => Some(s),
            State::Open(Lower::None) => None,
            State::Open(l) => Some(Shape::Num(l.num().unwrap())),
            State::Error => None,
        }
    }

    /// `abs_diff(x, y)` と `x.abs_diff(y)`。`max(x, y)` と同じく 1 つの数値の型にそろえる。
    fn abs_diff(&mut self, x: ArgV, y: ArgV, out: TyVar, span: Span) {
        for a in [x, y] {
            self.flow(a.var, out, Some(self.here(a.node)), a.span);
        }
        self.watch(
            Deferred::NumCheck {
                v: out,
                what: NumKind::NonModint,
                span,
            },
            &[],
        );
    }

    fn int_check(&mut self, a: &ArgV) {
        self.watch(
            Deferred::NumCheck {
                v: a.var,
                what: NumKind::Integer,
                span: a.span,
            },
            &[],
        );
    }

    /// `segtree(A, op = f, e = x)`・`lazy_segtree(...)`（9.4）。
    fn acl_ctor(
        &mut self,
        b: Builtin,
        args: &[ArgV],
        out: TyVar,
        node: NodeId,
        span: Span,
    ) -> bool {
        let lazy = b == Builtin::LazySegtree;
        let named = |n: &str, me: &Infer| {
            args.iter()
                .find(|a| a.name.is_some_and(|(s, _)| me.interner.resolve(s) == n))
                .copied()
        };
        let pos: Vec<ArgV> = args.iter().filter(|a| a.name.is_none()).copied().collect();
        if !self.arity(b, &pos, 1, 1, span) {
            self.set_error(out);
            return true;
        }
        let need: &[&str] = if lazy {
            &["op", "e", "mapping", "composition", "id"]
        } else {
            &["op", "e"]
        };
        let mut missing = Vec::new();
        for n in need {
            if named(n, self).is_none() {
                missing.push(*n);
            }
        }
        if !missing.is_empty() {
            self.error(
                codes::NAMED_ARG,
                span,
                format!(
                    "`{}` に名前付き引数 {} が足りない",
                    b.name(),
                    missing.join("・")
                ),
                "`segtree(a, op = |x, y| x + y, e = 0)` のように書く",
            );
            self.set_error(out);
            return true;
        }
        let s = self.open();
        let v = self.vec_of(s);
        self.unify(pos[0].var, v, pos[0].span);
        let op = named("op", self).unwrap();
        let e = named("e", self).unwrap();
        self.watch(
            Deferred::ClosureArg {
                f: op.var,
                params: vec![s, s],
                ret: Some((s, true)),
                span: op.span,
            },
            &[op.var],
        );
        self.flow(e.var, s, Some(self.here(e.node)), e.span);
        let mut data = AclData {
            inst: self.cur,
            node,
            kind: if lazy {
                AclKind::LazySegtree
            } else {
                AclKind::Segtree
            },
            s,
            f: None,
            op: Some(op.var),
            mapping: None,
            composition: None,
        };
        if lazy {
            let f = self.open();
            let id = named("id", self).unwrap();
            let mapping = named("mapping", self).unwrap();
            let comp = named("composition", self).unwrap();
            self.flow(id.var, f, Some(self.here(id.node)), id.span);
            self.watch(
                Deferred::ClosureArg {
                    f: mapping.var,
                    params: vec![f, s],
                    ret: Some((s, true)),
                    span: mapping.span,
                },
                &[mapping.var],
            );
            self.watch(
                Deferred::ClosureArg {
                    f: comp.var,
                    params: vec![f, f],
                    ret: Some((f, true)),
                    span: comp.span,
                },
                &[comp.var],
            );
            data.f = Some(f);
            data.mapping = Some(mapping.var);
            data.composition = Some(comp.var);
        }
        let idx = self.acl.len() as u32;
        self.acl.push(data);
        self.set_out(out, Shape::Acl(idx), span);
        true
    }

    // ================================================================
    // メソッド（9.3・9.4）
    // ================================================================

    pub(super) fn try_method(&mut self, id: u32, d: Deferred) -> bool {
        let Deferred::Method {
            recv,
            recv_node,
            name,
            name_span,
            args,
            out,
            node,
            span,
            chains,
        } = d
        else {
            unreachable!()
        };
        if self.is_error(recv) {
            self.set_error(out);
            return true;
        }
        if !self.has_shape(recv) {
            return false;
        }
        // 数値の `x.max(y)`・`x.min(y)`・`x.abs_diff(y)` は `max(x, y)` などと同じ（9.1）。どの数値でも
        // 同じ規則なので、下限だけの受け手でも待たない。
        if self.num_of(recv).is_some()
            && let Some(b) = match self.interner.resolve(name) {
                "max" => Some(Builtin::Max),
                "min" => Some(Builtin::Min),
                "abs_diff" => Some(Builtin::AbsDiff),
                _ => None,
            }
        {
            if !self.method_arity(b.name(), args.len(), 1, 1, span) {
                self.set_error(out);
                return true;
            }
            let x = ArgV {
                var: recv,
                node: recv_node,
                span: self.span(recv_node),
                name: None,
            };
            if b == Builtin::AbsDiff {
                self.abs_diff(x, args[0], out, span);
            } else {
                for a in [x, args[0]] {
                    self.flow(a.var, out, Some(self.here(a.node)), a.span);
                }
            }
            self.callees.insert(self.here(node), CallTarget::Builtin(b));
            return true;
        }
        // 整数の `x.bit(i)`（9.1）。整数かは型の確定のときに確かめる。
        if self.num_of(recv).is_some_and(|t| !t.is_modint()) && self.interner.resolve(name) == "bit"
        {
            if !self.method_arity("bit", args.len(), 1, 1, span) {
                self.set_error(out);
                return true;
            }
            self.flow_int(&args[0]);
            self.set_out(out, Shape::Bool, span);
            self.watch(
                Deferred::NumCheck {
                    v: recv,
                    what: NumKind::Integer,
                    span: self.span(recv_node),
                },
                &[],
            );
            self.callees.insert(
                self.here(node),
                CallTarget::Method {
                    name: "bit",
                    mutates: false,
                },
            );
            return true;
        }
        // 数値の下限だけの受け手は、後で modint に広がるかもしれないので待つ
        // （解き終わっても下限のままなら、確定のときに T0009。finish.rs）。
        if let State::Open(l) = self.state(recv)
            && !l.num().is_some_and(|t| t.is_modint())
        {
            return false;
        }
        let text = self.interner.resolve(name).to_string();
        let rs = self.shape_or_wait(recv).unwrap();
        let recv_arg = ArgV {
            var: recv,
            node: recv_node,
            span: self.span(recv_node),
            name: None,
        };
        // 利用者の impl のメソッド（6.5）。
        let key = match rs {
            Shape::Struct(s, _) => Some(MethodOfKey::Struct(s)),
            Shape::Enum(e) => Some(MethodOfKey::Enum(e)),
            _ => None,
        };
        if let Some(key) = key {
            if let Some(f) = self.find_method(key, name) {
                let ref_self = self
                    .hir
                    .func(f)
                    .params
                    .first()
                    .is_some_and(|p| p.is_self && p.mode == PassMode::Ref);
                if ref_self {
                    self.mark_write(&chains[0]);
                }
                for (i, a) in args.iter().enumerate() {
                    if self.param_is_ref(f, i, a) {
                        self.mark_write(&chains[i + 1]);
                    }
                }
                self.user_call_solved(node, span, f, Some(recv_arg), &args, out);
                return true;
            }
            let t = self.describe(recv);
            let hint = self.typo_member(&rs, &text, true);
            self.error(
                codes::NO_METHOD,
                name_span,
                format!("`{t}` にメソッド `{text}` は無い"),
                &hint,
            );
            self.set_error(out);
            return true;
        }
        // メソッドの形の組み込み関数（9.1）。
        if let Some(b) = method_form(&text)
            && !matches!(rs, Shape::Acl(_) | Shape::Opaque(_))
            // `s.find(…)` は配列の find ではない（文字列の探索は open-questions Q15）
            && !(b == Builtin::Find && rs == Shape::Str)
            && !(matches!(
                rs,
                Shape::Coll(CollTy::Set | CollTy::MultiSet | CollTy::OrdSet | CollTy::OrdMultiSet, _)
            ) && matches!(b, Builtin::Max | Builtin::Min)
                && !args.is_empty())
        {
            let mut all = vec![recv_arg];
            all.extend(args.iter().copied());
            let done = self.try_builtin(id, b, &all, out, node, span, true);
            if done {
                self.callees.insert(self.here(node), CallTarget::Builtin(b));
            }
            return done;
        }
        let r = self.builtin_method(&rs, &text, &args, out, span, name_span);
        match r {
            MethodResult::Done(mutates) => {
                if mutates {
                    self.mark_write(&chains[0]);
                }
                let name = intern_method(&text);
                self.callees
                    .insert(self.here(node), CallTarget::Method { name, mutates });
                true
            }
            MethodResult::Missing => {
                let t = self.describe(recv);
                let hint = match (&rs, text.as_str()) {
                    (Shape::Coll(CollTy::Vec, _), "add" | "append") => "`[T]` に足すなら `push`",
                    (
                        Shape::Coll(CollTy::Set | CollTy::HashSet | CollTy::OrdSet, _),
                        "push" | "add",
                    ) => "set に足すなら `insert`",
                    (Shape::Coll(CollTy::MultiSet | CollTy::OrdMultiSet, _), "remove") => {
                        "1 つだけ消すなら `remove_one`、同じ値をすべて消すなら `remove_all`"
                    }
                    _ => &self.typo_member(&rs, &text, true),
                };
                self.error(
                    codes::NO_METHOD,
                    name_span,
                    format!("`{t}` にメソッド `{text}` は無い"),
                    hint,
                );
                self.set_error(out);
                true
            }
            MethodResult::Bad => {
                self.set_error(out);
                true
            }
        }
    }

    /// 受け手 `rs` のメソッド（`call`）かフィールドのうち、`text` の打ち間違いらしいもの。
    /// フィールドのつもりでメソッドの名前を書いたとき（とその逆）も見る。
    pub(super) fn typo_member(&self, rs: &Shape, text: &str, call: bool) -> String {
        let user = |fs: &[FnId]| -> Vec<&str> {
            let fs = fs.iter().map(|f| self.hir.func(*f));
            fs.filter(|f| f.method.is_none_or(|(_, op)| op.is_none()))
                .map(|f| self.interner.resolve(f.name))
                .collect()
        };
        let (fields, methods) = match rs {
            Shape::Struct(s, _) => {
                let st = &self.hir.structs[s.index()];
                let fs = st.fields.iter().map(|f| self.interner.resolve(f.name));
                (fs.collect(), user(&st.methods))
            }
            Shape::Enum(e) => (Vec::new(), user(&self.hir.enums[e.index()].methods)),
            _ => (Vec::new(), crate::methods::builtin_methods(&kind_of(rs))),
        };
        let own = if call { &methods } else { &fields };
        let other = if call { &fields } else { &methods };
        if let Some(c) = kpc_base::similar(text, own.iter().copied()) {
            return format!("もしかして `{c}`");
        }
        match other.contains(&text) {
            true if call => format!("`{text}` はフィールド。`()` を付けずに書く"),
            true => format!("`{text}` はメソッド。`{text}(...)` のように呼ぶ"),
            false => String::new(),
        }
    }

    /// 利用者のメソッドの i 番目の実引数（`self` を除く）が `ref` の仮引数に渡るか。
    fn param_is_ref(&self, f: FnId, i: usize, a: &ArgV) -> bool {
        let func = self.hir.func(f);
        let ps: Vec<&HirParam> = func.params.iter().filter(|p| !p.is_self).collect();
        let p = match a.name {
            Some((n, _)) => ps.iter().find(|p| self.hir.sym(p.sym).name == n).copied(),
            None => ps.get(i).copied(),
        };
        p.is_some_and(|p| p.mode == PassMode::Ref)
    }

    /// メソッドの引数の数を確かめる（T0007）。
    fn method_arity(&mut self, name: &str, n: usize, lo: usize, hi: usize, span: Span) -> bool {
        if (lo..=hi).contains(&n) {
            return true;
        }
        let want = if lo == hi {
            format!("{lo} 個")
        } else {
            format!("{lo}〜{hi} 個")
        };
        self.error(
            codes::ARITY,
            span,
            format!("メソッド `{name}` の引数は {want}（{n} 個渡している）"),
            "",
        );
        false
    }

    /// 位置の引数を取るメソッドの引数の数を確かめる（T0007）。範囲を渡していれば、
    /// `prod(l, r)` のように 2 つに分ける書き方を案内する（open-questions Q12）。
    fn pos_arity(&mut self, name: &str, args: &[ArgV], lo: usize, hi: usize, span: Span) -> bool {
        let n = args.len();
        if (lo..=hi).contains(&n) {
            return true;
        }
        if args.iter().any(|a| self.is_range_arg(a)) {
            let want = if lo == hi {
                format!("{lo} 個")
            } else {
                format!("{lo}〜{hi} 個")
            };
            self.range_arity_error(name, n, &want, span);
            return false;
        }
        self.method_arity(name, n, lo, hi, span)
    }

    fn is_range_arg(&mut self, a: &ArgV) -> bool {
        matches!(self.shape(a.var), Some(Shape::Range))
    }

    fn range_arity_error(&mut self, name: &str, n: usize, want: &str, span: Span) {
        let form = match name {
            "apply" => "apply(l, r, f)".to_string(),
            _ => format!("{name}(l, r)"),
        };
        self.error(
            codes::ARITY,
            span,
            format!("メソッド `{name}` の引数は {want}（{n} 個渡している）"),
            &format!("範囲は `{form}` のように l と r の 2 つの引数で書く（l 以上 r 未満）"),
        );
    }

    /// 組み込みの型のメソッド（9.3・9.4）。
    fn builtin_method(
        &mut self,
        rs: &Shape,
        name: &str,
        args: &[ArgV],
        out: TyVar,
        span: Span,
        name_span: Span,
    ) -> MethodResult {
        use MethodResult::*;
        for a in args {
            if let Some((_, ns)) = a.name {
                self.error(
                    codes::NAMED_ARG,
                    ns,
                    format!("メソッド `{name}` に名前付き引数は無い"),
                    "",
                );
                return Bad;
            }
        }
        let n = args.len();
        let int = |me: &mut Self| me.int();
        match rs {
            Shape::Coll(k, ts) => {
                let t = ts[0];
                match (k, name) {
                    (CollTy::Vec, "push")
                    | (CollTy::Deque, "push_front" | "push_back")
                    | (CollTy::MinHeap | CollTy::MaxHeap, "push")
                    | (
                        CollTy::Set
                        | CollTy::OrdSet
                        | CollTy::HashSet
                        | CollTy::MultiSet
                        | CollTy::OrdMultiSet,
                        "insert",
                    ) => {
                        if !self.method_arity(name, n, 1, 1, span) {
                            return Bad;
                        }
                        self.flow(args[0].var, t, Some(self.here(args[0].node)), args[0].span);
                        self.set_out(out, Shape::Unit, span);
                        Done(true)
                    }
                    (CollTy::Vec, "insert") => {
                        if !self.method_arity(name, n, 2, 2, span) {
                            return Bad;
                        }
                        self.flow_int(&args[0]);
                        self.flow(args[1].var, t, Some(self.here(args[1].node)), args[1].span);
                        self.set_out(out, Shape::Unit, span);
                        Done(true)
                    }
                    (CollTy::Vec, "remove_at") => {
                        if !self.method_arity(name, n, 1, 1, span) {
                            return Bad;
                        }
                        self.flow_int(&args[0]);
                        self.elem_out(t, out, span);
                        Done(true)
                    }
                    (CollTy::Vec, "index") => {
                        if !self.method_arity(name, n, 1, 2, span) {
                            return Bad;
                        }
                        self.lookup(
                            args[0].var,
                            t,
                            Some(self.here(args[0].node)),
                            args[0].span,
                            false,
                        );
                        if let Some(d) = args.get(1) {
                            self.flow_int(d);
                        }
                        self.set_out(out, Shape::Num(NumTy::Int), span);
                        Done(false)
                    }
                    (CollTy::Vec, "extend") => {
                        if !self.method_arity(name, n, 1, 1, span) {
                            return Bad;
                        }
                        let v = self.vec_of(t);
                        self.flow(args[0].var, v, Some(self.here(args[0].node)), args[0].span);
                        self.set_out(out, Shape::Unit, span);
                        Done(true)
                    }
                    (CollTy::Vec, "pop")
                    | (CollTy::Deque, "pop_front" | "pop_back")
                    | (CollTy::MinHeap | CollTy::MaxHeap, "pop") => {
                        if !self.method_arity(name, n, 0, 0, span) {
                            return Bad;
                        }
                        self.elem_out(t, out, span);
                        Done(true)
                    }
                    (CollTy::MinHeap | CollTy::MaxHeap, "top") => {
                        if !self.method_arity(name, n, 0, 0, span) {
                            return Bad;
                        }
                        self.elem_out(t, out, span);
                        Done(false)
                    }
                    (CollTy::Vec, "sort" | "sort_by_arg" | "rev" | "dedup") => {
                        if !self.method_arity(name, n, 0, 0, span) {
                            return Bad;
                        }
                        self.set_out(out, Shape::Unit, span);
                        Done(true)
                    }
                    // 要素の型（先頭の 2 つが int のタプル）は、型が決まった後に意味検査で確かめる
                    (CollTy::Vec, "sorted_by_arg") => {
                        if !self.method_arity(name, n, 0, 0, span) {
                            return Bad;
                        }
                        let v = self.vec_of(t);
                        self.unify(out, v, span);
                        Done(false)
                    }
                    (CollTy::Vec, "sort_by_key" | "sorted_by_key") => {
                        if !self.method_arity(name, n, 1, 1, span) {
                            return Bad;
                        }
                        self.watch(
                            Deferred::ClosureArg {
                                f: args[0].var,
                                params: vec![t],
                                ret: None,
                                span: args[0].span,
                            },
                            &[args[0].var],
                        );
                        if name == "sorted_by_key" {
                            let v = self.vec_of(t);
                            self.unify(out, v, span);
                            return Done(false);
                        }
                        self.set_out(out, Shape::Unit, span);
                        Done(true)
                    }
                    (CollTy::Vec, "map") => {
                        if !self.method_arity(name, n, 1, 1, span) {
                            return Bad;
                        }
                        let r = self.open();
                        self.watch(
                            Deferred::ClosureArg {
                                f: args[0].var,
                                params: vec![t],
                                ret: Some((r, false)),
                                span: args[0].span,
                            },
                            &[args[0].var],
                        );
                        let v = self.vec_of(r);
                        self.unify(out, v, span);
                        Done(false)
                    }
                    (CollTy::Set | CollTy::OrdSet | CollTy::HashSet, "remove")
                    | (CollTy::MultiSet | CollTy::OrdMultiSet, "remove_one" | "remove_all") => {
                        if !self.method_arity(name, n, 1, 1, span) {
                            return Bad;
                        }
                        self.lookup(
                            args[0].var,
                            t,
                            Some(self.here(args[0].node)),
                            args[0].span,
                            false,
                        );
                        self.set_out(out, Shape::Unit, span);
                        Done(true)
                    }
                    (
                        CollTy::Set | CollTy::MultiSet | CollTy::OrdSet | CollTy::OrdMultiSet,
                        "ge" | "gt" | "le" | "lt",
                    ) => {
                        if !self.method_arity(name, n, 1, 2, span) {
                            return Bad;
                        }
                        for a in args {
                            self.lookup(a.var, t, Some(self.here(a.node)), a.span, false);
                        }
                        self.elem_out(t, out, span);
                        Done(false)
                    }
                    (
                        CollTy::Set | CollTy::MultiSet | CollTy::OrdSet | CollTy::OrdMultiSet,
                        "min" | "max",
                    ) => {
                        if !self.method_arity(name, n, 0, 0, span) {
                            return Bad;
                        }
                        self.elem_out(t, out, span);
                        Done(false)
                    }
                    (CollTy::MultiSet | CollTy::OrdMultiSet | CollTy::Vec, "count")
                    | (CollTy::OrdSet | CollTy::OrdMultiSet, "rank") => {
                        if !self.method_arity(name, n, 1, 1, span) {
                            return Bad;
                        }
                        self.lookup(
                            args[0].var,
                            t,
                            Some(self.here(args[0].node)),
                            args[0].span,
                            false,
                        );
                        self.set_out(out, Shape::Num(NumTy::Int), span);
                        Done(false)
                    }
                    (CollTy::OrdSet | CollTy::OrdMultiSet, "kth") => {
                        if !self.method_arity(name, n, 1, 1, span) {
                            return Bad;
                        }
                        self.flow_int(&args[0]);
                        self.elem_out(t, out, span);
                        Done(false)
                    }
                    (CollTy::Option, "is_some" | "is_none") => {
                        if !self.method_arity(name, n, 0, 0, span) {
                            return Bad;
                        }
                        self.set_out(out, Shape::Bool, span);
                        Done(false)
                    }
                    (CollTy::Option, "get") => {
                        if !self.method_arity(name, n, 0, 1, span) {
                            return Bad;
                        }
                        if let Some(d) = args.first() {
                            self.lookup(d.var, t, Some(self.here(d.node)), d.span, false);
                        }
                        self.elem_out(t, out, span);
                        Done(false)
                    }
                    (CollTy::Map | CollTy::HashMap, "get") => {
                        if !self.method_arity(name, n, 2, 2, span) {
                            return Bad;
                        }
                        self.lookup(
                            args[0].var,
                            ts[0],
                            Some(self.here(args[0].node)),
                            args[0].span,
                            false,
                        );
                        self.lookup(
                            args[1].var,
                            ts[1],
                            Some(self.here(args[1].node)),
                            args[1].span,
                            false,
                        );
                        self.elem_out(ts[1], out, span);
                        Done(false)
                    }
                    (CollTy::Map | CollTy::HashMap, "remove") => {
                        if !self.method_arity(name, n, 1, 1, span) {
                            return Bad;
                        }
                        self.lookup(
                            args[0].var,
                            ts[0],
                            Some(self.here(args[0].node)),
                            args[0].span,
                            false,
                        );
                        self.set_out(out, Shape::Unit, span);
                        Done(true)
                    }
                    (CollTy::Map, "ge" | "gt" | "le" | "lt") => {
                        if !self.method_arity(name, n, 1, 2, span) {
                            return Bad;
                        }
                        self.lookup(
                            args[0].var,
                            ts[0],
                            Some(self.here(args[0].node)),
                            args[0].span,
                            false,
                        );
                        let kv = self.known(Shape::Tuple(vec![ts[0], ts[1]]));
                        if n == 2 {
                            self.lookup(
                                args[1].var,
                                kv,
                                Some(self.here(args[1].node)),
                                args[1].span,
                                false,
                            );
                        }
                        self.flow(kv, out, None, span);
                        Done(false)
                    }
                    _ => Missing,
                }
            }
            // 文字列の `rev()` はその場で逆順にし、値を返さない（配列と同じ。open-questions Q12）
            Shape::Str => match name {
                "rev" => {
                    if !self.method_arity(name, n, 0, 0, span) {
                        return Bad;
                    }
                    self.set_out(out, Shape::Unit, span);
                    Done(true)
                }
                // 探す文字列は str でも char でもよい（char は 1 文字の文字列として扱う）
                "count" | "starts_with" | "ends_with" | "split" | "replace" => {
                    let want = if name == "replace" { 2 } else { 1 };
                    if !self.method_arity(name, n, want, want, span) {
                        return Bad;
                    }
                    for a in args {
                        self.watch(
                            Deferred::CharOrStr {
                                v: a.var,
                                span: a.span,
                            },
                            &[],
                        );
                    }
                    match name {
                        "count" => self.set_out(out, Shape::Num(NumTy::Int), span),
                        "replace" => self.set_out(out, Shape::Str, span),
                        "split" => {
                            let s = self.known(Shape::Str);
                            let v = self.vec_of(s);
                            self.unify(out, v, span);
                        }
                        _ => self.set_out(out, Shape::Bool, span),
                    }
                    Done(false)
                }
                "index" => {
                    if !self.method_arity(name, n, 1, 2, span) {
                        return Bad;
                    }
                    self.watch(
                        Deferred::CharOrStr {
                            v: args[0].var,
                            span: args[0].span,
                        },
                        &[],
                    );
                    if let Some(d) = args.get(1) {
                        self.flow_int(d);
                    }
                    self.set_out(out, Shape::Num(NumTy::Int), span);
                    Done(false)
                }
                "upper" | "lower" => {
                    if !self.method_arity(name, n, 0, 0, span) {
                        return Bad;
                    }
                    self.set_out(out, Shape::Str, span);
                    Done(false)
                }
                "join" => {
                    if !self.method_arity(name, n, 1, 1, span) {
                        return Bad;
                    }
                    let s = self.known(Shape::Str);
                    let v = self.vec_of(s);
                    self.unify(args[0].var, v, args[0].span);
                    self.set_out(out, Shape::Str, span);
                    Done(false)
                }
                _ => Missing,
            },
            Shape::Char => match name {
                "is_digit" | "is_alpha" | "is_upper" | "is_lower" => {
                    if !self.method_arity(name, n, 0, 0, span) {
                        return Bad;
                    }
                    self.set_out(out, Shape::Bool, span);
                    Done(false)
                }
                _ => Missing,
            },
            Shape::Range => match name {
                "rev" => {
                    if !self.method_arity(name, n, 0, 0, span) {
                        return Bad;
                    }
                    self.set_out(out, Shape::Range, span);
                    Done(false)
                }
                "step" => {
                    if !self.method_arity(name, n, 1, 1, span) {
                        return Bad;
                    }
                    self.flow_int(&args[0]);
                    self.set_out(out, Shape::Range, span);
                    Done(false)
                }
                _ => Missing,
            },
            Shape::Num(t) if t.is_modint() => match name {
                "val" => {
                    if !self.method_arity(name, n, 0, 0, span) {
                        return Bad;
                    }
                    self.set_out(out, Shape::Num(NumTy::Int), span);
                    Done(false)
                }
                "inv" => {
                    if !self.method_arity(name, n, 0, 0, span) {
                        return Bad;
                    }
                    self.set_out(out, Shape::Num(*t), span);
                    Done(false)
                }
                _ => Missing,
            },
            Shape::Acl(a) => {
                let (s, f) = {
                    let d = &self.acl[*a as usize];
                    (d.s, d.f)
                };
                match name {
                    "set" => {
                        if !self.method_arity(name, n, 2, 2, span) {
                            return Bad;
                        }
                        self.flow_int(&args[0]);
                        self.flow(args[1].var, s, Some(self.here(args[1].node)), args[1].span);
                        self.set_out(out, Shape::Unit, span);
                        Done(true)
                    }
                    // `prod(l..r)` は `prod(l, r)` と同じ（歩幅が 1 かは実行時に確かめる）
                    "prod" if n == 1 && self.num_of(args[0].var).is_none() => {
                        let r = self.known(Shape::Range);
                        self.flow(args[0].var, r, Some(self.here(args[0].node)), args[0].span);
                        self.elem_out(s, out, span);
                        Done(false)
                    }
                    "get" | "prod" | "all_prod" => {
                        let want = match name {
                            "get" => 1,
                            "prod" => 2,
                            _ => 0,
                        };
                        if !self.pos_arity(name, args, want, want, span) {
                            return Bad;
                        }
                        for a in args {
                            self.flow_int(a);
                        }
                        self.elem_out(s, out, span);
                        Done(false)
                    }
                    "apply" if f.is_some() => {
                        if !self.pos_arity(name, args, 2, 3, span) {
                            return Bad;
                        }
                        // `apply(l..r, f)` は `apply(l, r, f)` と同じ
                        if n == 2 && self.is_range_arg(&args[0]) {
                            let r = self.known(Shape::Range);
                            self.flow(args[0].var, r, Some(self.here(args[0].node)), args[0].span);
                        } else {
                            for a in &args[..n - 1] {
                                self.flow_int(a);
                            }
                        }
                        let last = args[n - 1];
                        self.flow(last.var, f.unwrap(), Some(self.here(last.node)), last.span);
                        self.set_out(out, Shape::Unit, span);
                        Done(true)
                    }
                    "max_right" | "min_left" => {
                        if !self.method_arity(name, n, 2, 2, span) {
                            return Bad;
                        }
                        self.flow_int(&args[0]);
                        let bl = self.known(Shape::Bool);
                        self.watch(
                            Deferred::ClosureArg {
                                f: args[1].var,
                                params: vec![s],
                                ret: Some((bl, true)),
                                span: args[1].span,
                            },
                            &[args[1].var],
                        );
                        self.set_out(out, Shape::Num(NumTy::Int), span);
                        Done(false)
                    }
                    _ => Missing,
                }
            }
            // `sum(l..r)` は `sum(l, r)` と同じ
            Shape::Opaque(OpaqueTy::Fenwick)
                if name == "sum" && n == 1 && self.num_of(args[0].var).is_none() =>
            {
                let r = self.known(Shape::Range);
                self.flow(args[0].var, r, Some(self.here(args[0].node)), args[0].span);
                self.set_out(out, Shape::Num(NumTy::Int), span);
                Done(false)
            }
            Shape::Opaque(o @ (OpaqueTy::IntervalSet | OpaqueTy::RollingHash)) => {
                let range = |me: &mut Self, a: &ArgV| {
                    let r = me.known(Shape::Range);
                    me.flow(a.var, r, Some(me.here(a.node)), a.span);
                };
                let (lo, hi) = match (o, name) {
                    (OpaqueTy::IntervalSet, "insert" | "remove" | "covered")
                    | (OpaqueTy::RollingHash, "get") => (1, 1),
                    (OpaqueTy::IntervalSet, "get") => (1, 2),
                    (OpaqueTy::IntervalSet, "mex") => (0, 1),
                    (OpaqueTy::IntervalSet, "covered_len") => (0, 0),
                    (OpaqueTy::RollingHash, "lcp") => (2, 2),
                    _ => return Missing,
                };
                if !self.method_arity(name, n, lo, hi, span) {
                    return Bad;
                }
                match (o, name) {
                    (OpaqueTy::IntervalSet, "get") => {
                        self.flow_int(&args[0]);
                        let (a, b) = (int(self), int(self));
                        let t = self.known(Shape::Tuple(vec![a, b]));
                        if let Some(d) = args.get(1) {
                            self.flow(d.var, t, Some(self.here(d.node)), d.span);
                        }
                        self.unify(out, t, span);
                    }
                    (OpaqueTy::IntervalSet, "insert" | "remove") => {
                        range(self, &args[0]);
                        self.set_out(out, Shape::Unit, span);
                        return Done(true);
                    }
                    (OpaqueTy::IntervalSet, "covered") => {
                        range(self, &args[0]);
                        self.set_out(out, Shape::Bool, span);
                    }
                    (OpaqueTy::RollingHash, "get") => {
                        range(self, &args[0]);
                        self.set_out(out, Shape::Num(NumTy::Int), span);
                    }
                    _ => {
                        for a in args {
                            self.flow_int(a);
                        }
                        self.set_out(out, Shape::Num(NumTy::Int), span);
                    }
                }
                Done(false)
            }
            Shape::Opaque(o) => {
                let (want, mutates, result): (usize, bool, Option<Shape>) = match (o, name) {
                    (OpaqueTy::Dsu, "merge") => (2, true, Some(Shape::Num(NumTy::Int))),
                    (OpaqueTy::Dsu, "same") => (2, false, Some(Shape::Bool)),
                    (OpaqueTy::Dsu, "leader" | "size") => (1, false, Some(Shape::Num(NumTy::Int))),
                    (OpaqueTy::Dsu, "groups") | (OpaqueTy::SccGraph, "scc") => (0, false, None),
                    (OpaqueTy::Fenwick, "add") => (2, true, Some(Shape::Unit)),
                    (OpaqueTy::Fenwick, "sum") => (2, false, Some(Shape::Num(NumTy::Int))),
                    (OpaqueTy::SccGraph, "add_edge") => (2, true, Some(Shape::Unit)),
                    (OpaqueTy::MfGraph, "add_edge") => (3, true, Some(Shape::Num(NumTy::Int))),
                    (OpaqueTy::MfGraph, "flow") => (2, true, Some(Shape::Num(NumTy::Int))),
                    (OpaqueTy::McfGraph, "add_edge") => (4, true, Some(Shape::Num(NumTy::Int))),
                    (OpaqueTy::McfGraph, "flow") => (2, true, None),
                    (OpaqueTy::TwoSat, "add_clause") => (4, true, Some(Shape::Unit)),
                    (OpaqueTy::TwoSat, "satisfiable") => (0, false, Some(Shape::Bool)),
                    (OpaqueTy::TwoSat, "answer") => (0, false, None),
                    _ => return Missing,
                };
                if !self.pos_arity(name, args, want, want, span) {
                    return Bad;
                }
                for (i, a) in args.iter().enumerate() {
                    if *o == OpaqueTy::TwoSat && name == "add_clause" && (i == 1 || i == 3) {
                        let bl = self.known(Shape::Bool);
                        self.flow(a.var, bl, Some(self.here(a.node)), a.span);
                    } else {
                        self.flow_int(a);
                    }
                }
                match result {
                    Some(s) => self.set_out(out, s, span),
                    None => {
                        let r = match (o, name) {
                            (OpaqueTy::McfGraph, _) => {
                                let a = int(self);
                                let b = int(self);
                                self.known(Shape::Tuple(vec![a, b]))
                            }
                            (OpaqueTy::TwoSat, _) => {
                                let bl = self.known(Shape::Bool);
                                self.vec_of(bl)
                            }
                            _ => {
                                let vi = self.vec_int();
                                self.vec_of(vi)
                            }
                        };
                        self.unify(out, r, span);
                    }
                }
                let _ = name_span;
                Done(mutates)
            }
            _ => Missing,
        }
    }
}

/// メソッドの表を引くための型。要素の型は見ない。
fn kind_of(s: &Shape) -> Ty {
    let any = || Ty::Int;
    match s {
        Shape::Num(t) => t.ty(),
        Shape::Char => Ty::Char,
        Shape::Str => Ty::Str,
        Shape::Range => Ty::Range,
        Shape::Coll(CollTy::Vec, _) => Ty::Vec(Box::new(any())),
        Shape::Coll(k, ts) => Ty::Coll(*k, ts.iter().map(|_| any()).collect()),
        Shape::Acl(a) => Ty::Acl(*a),
        Shape::Opaque(o) => Ty::Opaque(*o),
        _ => Ty::Unit,
    }
}

/// メソッドの解決の結果。
enum MethodResult {
    /// 解けた（受け手を書き換えるか）。
    Done(bool),
    /// その型にそのメソッドは無い（T0009）。
    Missing,
    /// エラーを出した。
    Bad,
}

/// 呼び出し先の表に入れる組み込みのメソッドの名前（`&'static str` にする）。
fn intern_method(name: &str) -> &'static str {
    METHOD_NAMES
        .iter()
        .find(|n| **n == name)
        .copied()
        .unwrap_or_else(|| panic!("変換器のバグ: メソッド {name} が METHOD_NAMES に無い"))
}
