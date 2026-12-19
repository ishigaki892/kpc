//! 型推論（型推論 詳細設計書）。
//!
//! 形は 7.3 のとおり：型変数を union-find でまとめ、同値類ごとに「確定（形あり・数値）」
//! 「未確定（下限つき）」「誤り」の状態を持つ。制約は等しい（同一化）・流入・保留の 3 種類を
//! 1 つの待ち行列で解き、最後に型を確定させて (InstanceId, NodeId) の表を書き出す（7.2）。
//!
//! 一本道（CLAUDE.md 7 章の 4）で扱う範囲：数値（int・i128・float・f80 とリテラル・INF）、
//! bool・str・range、値なし・到達しない、値の位置の if とブロックの合流、型注釈付きの関数
//! （インスタンスは関数ごとに 1 つ）、print。単相化・封印・照会・コレクションのメソッドなどは
//! 手順 6 で足す。

use crate::hir::*;
use crate::ty::{NumTy, Ty};
use crate::typed::*;
use kpc_base::{Code, Diagnostic, DiagnosticSink, Interner, Span};
use std::collections::{BTreeSet, HashMap, VecDeque};

/// 型推論のエラー（型推論 8.3）。
pub mod codes {
    use kpc_base::{Code, Stage};
    pub const MISMATCH: Code = Code::new(Stage::T, 1);
    pub const UNDETERMINED: Code = Code::new(Stage::T, 2);
    pub const NUM_CONFLICT: Code = Code::new(Stage::T, 3);
    pub const BAD_OPERATOR: Code = Code::new(Stage::T, 5);
    pub const ARITY: Code = Code::new(Stage::T, 7);
    pub const NAMED_ARG: Code = Code::new(Stage::T, 8);
    pub const NOT_ITERABLE: Code = Code::new(Stage::T, 14);
    pub const UNIT_VALUE: Code = Code::new(Stage::T, 16);
    pub const IF_WITHOUT_ELSE: Code = Code::new(Stage::T, 17);
}

pub fn infer(hir: &Hir, interner: &Interner, sink: &mut DiagnosticSink) -> TypedHir {
    let mut cx = Infer {
        hir,
        interner,
        sink,
        vars: Vec::new(),
        flows: Vec::new(),
        deferred: Vec::new(),
        ready: VecDeque::new(),
        expr_vars: HashMap::new(),
        sym_vars: HashMap::new(),
        global_vars: HashMap::new(),
        instances: Vec::new(),
        inst_ret: Vec::new(),
        inst_params: Vec::new(),
        callees: HashMap::new(),
        reported: BTreeSet::new(),
        cur: InstanceId(0),
    };
    cx.run();
    cx.finish()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
struct TyVar(u32);

#[derive(Clone, PartialEq, Debug)]
enum Shape {
    Num(NumTy),
    Bool,
    Char,
    Str,
    Unit,
    Never,
    Range,
    Tuple(Vec<TyVar>),
    Vec(TyVar),
}

/// 未確定の同値類の下限（3.2）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lower {
    None,
    IntLit,
    I128Lit,
    FloatLit,
    Num(NumTy),
}

impl Lower {
    fn num(self) -> Option<NumTy> {
        match self {
            Lower::None => None,
            Lower::IntLit => Some(NumTy::Int),
            Lower::I128Lit => Some(NumTy::I128),
            Lower::FloatLit => Some(NumTy::Float),
            Lower::Num(t) => Some(t),
        }
    }

    fn is_lit(self) -> bool {
        matches!(self, Lower::IntLit | Lower::I128Lit | Lower::FloatLit)
    }

    /// 受け取れない同値類ではリテラルの下限を `Num` に落とす（4.2）。
    fn demote(self) -> Lower {
        match self.num() {
            Some(t) if self.is_lit() => Lower::Num(t),
            _ => self,
        }
    }

    /// 下限の上限（3.2 の表）。
    fn join(self, other: Lower) -> Lower {
        match (self, other) {
            (Lower::None, x) | (x, Lower::None) => x,
            (a, b) if a.is_lit() && b.is_lit() => {
                let rank = |l: Lower| match l {
                    Lower::IntLit => 0,
                    Lower::I128Lit => 1,
                    _ => 2,
                };
                if rank(a) >= rank(b) { a } else { b }
            }
            (a, b) => {
                let t = a.num().unwrap().join(b.num().unwrap()).unwrap();
                Lower::Num(t)
            }
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum State {
    Known(Shape),
    Open(Lower),
    Error,
}

/// 型が決まらないときに報告する位置（7.2 の 3：変数の宣言 → ソースで最も早い式）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Site {
    span: Span,
    decl: bool,
}

impl Site {
    fn better(a: Option<Site>, b: Option<Site>) -> Option<Site> {
        match (a, b) {
            (None, x) | (x, None) => x,
            (Some(x), Some(y)) => {
                if (x.decl, std::cmp::Reverse(x.span.lo)) >= (y.decl, std::cmp::Reverse(y.span.lo))
                {
                    Some(x)
                } else {
                    Some(y)
                }
            }
        }
    }
}

struct VarData {
    parent: u32,
    rank: u8,
    state: State,
    /// 下流の型を受け取れるか（3.2）。
    adoptable: bool,
    /// 値なしを受け取ってよいか（合流用の型変数と ret だけ。5.3）。
    unit_ok: bool,
    /// インスタンスの戻り値か（`Never` だけなら値なしにする。7.2 の 3）。
    is_ret: bool,
    got_never: bool,
    /// 誤り型の値が流れ込んだか（決まらなくても T0002 を出さない。8.1）。
    got_error: bool,
    out_flows: Vec<u32>,
    in_flows: Vec<u32>,
    watchers: Vec<u32>,
    site: Option<Site>,
}

struct Flow {
    src: TyVar,
    dst: TyVar,
    /// 値を出した式（型変換を付ける場所）。
    node: Option<(InstanceId, NodeId)>,
    span: Span,
}

enum Deferred {
    /// 二項の数値演算（5.2）。
    Arith {
        op: BinOp,
        l: TyVar,
        r: TyVar,
        out: TyVar,
        l_node: (InstanceId, NodeId),
        r_node: (InstanceId, NodeId),
        node: (InstanceId, NodeId),
        span: Span,
    },
    /// 比較（5.2）。
    Cmp {
        l: TyVar,
        r: TyVar,
        l_node: (InstanceId, NodeId),
        r_node: (InstanceId, NodeId),
        span: Span,
    },
    /// 単項 `-`・`~`（5.2）。
    Unary {
        op: UnOp,
        e: TyVar,
        out: TyVar,
        e_node: (InstanceId, NodeId),
        span: Span,
    },
    /// 値の位置の `else` の無い `if`（5.3）。then の型が値なしか到達しないなら値なし、
    /// それ以外は T0017 で誤り型。
    IfNoElse { then: TyVar, out: TyVar, span: Span },
    /// `for` で回す値（5.6）。
    Iter { src: TyVar, elem: TyVar, span: Span },
}

enum Work {
    Flow(u32),
    Deferred(u32),
}

struct Infer<'a> {
    hir: &'a Hir,
    interner: &'a Interner,
    sink: &'a mut DiagnosticSink,
    vars: Vec<VarData>,
    flows: Vec<Flow>,
    deferred: Vec<(Deferred, bool)>,
    ready: VecDeque<Work>,
    expr_vars: HashMap<(InstanceId, NodeId), TyVar>,
    sym_vars: HashMap<(InstanceId, SymbolId), TyVar>,
    global_vars: HashMap<SymbolId, TyVar>,
    instances: Vec<Instance>,
    inst_ret: Vec<Option<TyVar>>,
    inst_params: Vec<Vec<TyVar>>,
    callees: HashMap<(InstanceId, NodeId), CallTarget>,
    /// 同じ位置・同じコードのエラーを 1 回だけ出す（8.1）。
    reported: BTreeSet<(u32, u32, Code)>,
    cur: InstanceId,
}

impl<'a> Infer<'a> {
    // ================================================================
    // 型変数の倉庫
    // ================================================================

    fn new_var(&mut self, state: State, adoptable: bool) -> TyVar {
        let id = self.vars.len() as u32;
        self.vars.push(VarData {
            parent: id,
            rank: 0,
            state,
            adoptable,
            unit_ok: false,
            is_ret: false,
            got_never: false,
            got_error: false,
            out_flows: Vec::new(),
            in_flows: Vec::new(),
            watchers: Vec::new(),
            site: None,
        });
        TyVar(id)
    }

    fn open(&mut self) -> TyVar {
        self.new_var(State::Open(Lower::None), false)
    }

    fn known(&mut self, s: Shape) -> TyVar {
        let unit = s == Shape::Unit;
        let v = self.new_var(State::Known(s), false);
        self.vars[v.0 as usize].unit_ok = unit;
        v
    }

    /// 合流用の型変数（受け取れる。値なしも受け取る）。
    fn join_var(&mut self) -> TyVar {
        let v = self.new_var(State::Open(Lower::None), true);
        self.vars[v.0 as usize].unit_ok = true;
        v
    }

    fn find(&mut self, v: TyVar) -> TyVar {
        let mut x = v.0;
        while self.vars[x as usize].parent != x {
            let p = self.vars[x as usize].parent;
            self.vars[x as usize].parent = self.vars[p as usize].parent;
            x = p;
        }
        TyVar(x)
    }

    fn data(&mut self, v: TyVar) -> &mut VarData {
        let r = self.find(v);
        &mut self.vars[r.0 as usize]
    }

    fn state(&mut self, v: TyVar) -> State {
        self.data(v).state.clone()
    }

    fn set_site(&mut self, v: TyVar, span: Span, decl: bool) {
        let d = self.data(v);
        d.site = Site::better(d.site, Some(Site { span, decl }));
    }

    /// 同値類の状態が変わったので、関わる制約を待ち行列に戻す。
    fn notify(&mut self, v: TyVar) {
        let r = self.find(v);
        let d = &self.vars[r.0 as usize];
        let mut work: Vec<Work> = Vec::new();
        work.extend(d.out_flows.iter().map(|&f| Work::Flow(f)));
        work.extend(d.in_flows.iter().map(|&f| Work::Flow(f)));
        work.extend(d.watchers.iter().map(|&w| Work::Deferred(w)));
        self.ready.extend(work);
    }

    fn set_state(&mut self, v: TyVar, s: State) {
        let changed = {
            let d = self.data(v);
            if d.state != s {
                d.state = s;
                true
            } else {
                false
            }
        };
        if changed {
            self.notify(v);
        }
    }

    fn set_error(&mut self, v: TyVar) {
        self.set_state(v, State::Error);
    }

    // ================================================================
    // 診断
    // ================================================================

    fn report(&mut self, code: Code, span: Span, msg: String) -> Option<Diagnostic> {
        if self.reported.insert((span.lo, span.hi, code)) {
            Some(Diagnostic::new(code, span, msg))
        } else {
            None
        }
    }

    /// まだ扱えない構文。「未実装」を 1 回出して誤り型にする。
    fn todo(&mut self, span: Span, what: &str) -> TyVar {
        let d = self.report(
            kpc_base::Code::TODO,
            span,
            format!("{what}はまだ変換器が扱えない（開発中）"),
        );
        self.emit(d);
        self.new_var(State::Error, false)
    }

    fn emit(&mut self, d: Option<Diagnostic>) {
        if let Some(d) = d {
            self.sink.push(d);
        }
    }

    /// 型変数の今の型を、メッセージ用に文字列にする。
    fn describe(&mut self, v: TyVar) -> String {
        match self.state(v) {
            State::Error => "<誤り>".into(),
            State::Open(l) => match l.num() {
                Some(t) => t.ty().to_string(),
                None => "?".into(),
            },
            State::Known(s) => match s {
                Shape::Num(t) => t.ty().to_string(),
                Shape::Bool => "bool".into(),
                Shape::Char => "char".into(),
                Shape::Str => "str".into(),
                Shape::Unit => "値なし".into(),
                Shape::Never => "到達しない".into(),
                Shape::Range => "range".into(),
                Shape::Tuple(ts) => {
                    let parts: Vec<String> = ts.iter().map(|t| self.describe(*t)).collect();
                    format!("({})", parts.join(", "))
                }
                Shape::Vec(t) => format!("[{}]", self.describe(t)),
            },
        }
    }

    // ================================================================
    // 制約
    // ================================================================

    /// 流入 `src ⊑ dst`（4.2）。
    fn flow(&mut self, src: TyVar, dst: TyVar, node: Option<(InstanceId, NodeId)>, span: Span) {
        let id = self.flows.len() as u32;
        self.flows.push(Flow {
            src,
            dst,
            node,
            span,
        });
        self.data(src).out_flows.push(id);
        self.data(dst).in_flows.push(id);
        self.ready.push_back(Work::Flow(id));
    }

    fn watch(&mut self, d: Deferred, on: &[TyVar]) {
        let id = self.deferred.len() as u32;
        self.deferred.push((d, false));
        for &v in on {
            self.data(v).watchers.push(id);
        }
        self.ready.push_back(Work::Deferred(id));
    }

    fn solve(&mut self) {
        while let Some(w) = self.ready.pop_front() {
            match w {
                Work::Flow(f) => self.solve_flow(f),
                Work::Deferred(d) => self.solve_deferred(d),
            }
        }
    }

    fn solve_flow(&mut self, f: u32) {
        let (src, dst, span) = {
            let fl = &self.flows[f as usize];
            (fl.src, fl.dst, fl.span)
        };
        let a = self.find(src);
        let b = self.find(dst);
        if a == b {
            return;
        }
        let sa = self.state(a);
        let sb = self.state(b);
        match (&sa, &sb) {
            (State::Error, _) => {
                self.data(b).got_error = true;
            }
            (_, State::Error) => {}
            (State::Known(Shape::Never), _) => {
                if !self.data(b).got_never {
                    self.data(b).got_never = true;
                    self.notify(b);
                }
            }
            (State::Known(Shape::Unit), _) => {
                if self.data(b).unit_ok {
                    self.unify(a, b, span);
                } else {
                    let d = self
                        .report(
                            codes::UNIT_VALUE,
                            span,
                            "値を返さない式を値として使っている".into(),
                        )
                        .map(|d| d.help("値を作る式にする（関数なら値を返すようにする）"));
                    self.emit(d);
                    self.set_error(b);
                }
            }
            (State::Known(Shape::Num(t)), State::Known(Shape::Num(u))) => {
                if !t.widens_to(*u) {
                    self.mismatch(span, &t.ty().to_string(), &u.ty().to_string(), b);
                }
            }
            (State::Known(Shape::Num(t)), State::Open(l)) => {
                let nl = l.join(Lower::Num(*t));
                self.set_state(b, State::Open(nl));
            }
            (State::Open(l), State::Known(Shape::Num(u))) => {
                if let Some(t) = l.num()
                    && !t.widens_to(*u)
                {
                    self.mismatch(span, &t.ty().to_string(), &u.ty().to_string(), b);
                }
            }
            (State::Open(Lower::None), _) => {}
            (State::Open(l), State::Open(m)) => {
                let both = self.data(a).adoptable && self.data(b).adoptable;
                let l = if both { *l } else { l.demote() };
                let nl = m.join(l);
                self.set_state(b, State::Open(nl));
            }
            (State::Known(_), _) | (_, State::Known(_)) => {
                // 形のある型は広げないので同一化（4.2）。
                self.unify(a, b, span);
            }
        }
    }

    fn mismatch(&mut self, span: Span, got: &str, want: &str, dst: TyVar) {
        let d = self
            .report(
                codes::MISMATCH,
                span,
                format!("型が合わない：`{want}` の場所に `{got}` の値を入れようとしている"),
            )
            .map(|d| d.help(format!("`{want}` の値にする")));
        self.emit(d);
        self.set_error(dst);
    }

    /// 等しい `a ≡ b`（4.3）。
    fn unify(&mut self, a: TyVar, b: TyVar, span: Span) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        let sa = self.state(ra);
        let sb = self.state(rb);
        let mut children: Vec<(TyVar, TyVar)> = Vec::new();
        let merged: Result<State, ()> = match (&sa, &sb) {
            (State::Error, _) | (_, State::Error) => Ok(State::Error),
            (State::Known(Shape::Never), other) | (other, State::Known(Shape::Never)) => {
                Ok(other.clone())
            }
            (State::Known(x), State::Known(y)) => match (x, y) {
                (Shape::Num(t), Shape::Num(u)) if t == u => Ok(sa.clone()),
                (Shape::Tuple(xs), Shape::Tuple(ys)) if xs.len() == ys.len() => {
                    children.extend(xs.iter().copied().zip(ys.iter().copied()));
                    Ok(sa.clone())
                }
                (Shape::Vec(x), Shape::Vec(y)) => {
                    children.push((*x, *y));
                    Ok(sa.clone())
                }
                (x, y)
                    if std::mem::discriminant(x) == std::mem::discriminant(y)
                        && !matches!(x, Shape::Num(_) | Shape::Tuple(_) | Shape::Vec(_)) =>
                {
                    Ok(sa.clone())
                }
                _ => Err(()),
            },
            (State::Known(Shape::Num(t)), State::Open(l))
            | (State::Open(l), State::Known(Shape::Num(t))) => match l.num() {
                None => Ok(State::Known(Shape::Num(*t))),
                Some(u) if u.widens_to(*t) => Ok(State::Known(Shape::Num(*t))),
                Some(_) => Err(()),
            },
            (State::Known(s), State::Open(Lower::None))
            | (State::Open(Lower::None), State::Known(s)) => Ok(State::Known(s.clone())),
            (State::Known(_), State::Open(_)) | (State::Open(_), State::Known(_)) => Err(()),
            (State::Open(l), State::Open(m)) => Ok(State::Open(l.join(*m))),
        };
        let merged = match merged {
            Ok(s) => s,
            Err(()) => {
                let x = self.describe(ra);
                let y = self.describe(rb);
                let d = self
                    .report(
                        codes::MISMATCH,
                        span,
                        format!("型が合わない：`{x}` と `{y}` は同じ型にできない"),
                    )
                    .map(|d| d.help("どちらかの型にそろえる"));
                self.emit(d);
                State::Error
            }
        };
        // union by rank
        let (root, child) = if self.vars[ra.0 as usize].rank >= self.vars[rb.0 as usize].rank {
            (ra, rb)
        } else {
            (rb, ra)
        };
        if self.vars[root.0 as usize].rank == self.vars[child.0 as usize].rank {
            self.vars[root.0 as usize].rank += 1;
        }
        self.vars[child.0 as usize].parent = root.0;
        let c = std::mem::replace(
            &mut self.vars[child.0 as usize],
            VarData {
                parent: root.0,
                rank: 0,
                state: State::Error,
                adoptable: false,
                unit_ok: false,
                is_ret: false,
                got_never: false,
                got_error: false,
                out_flows: Vec::new(),
                in_flows: Vec::new(),
                watchers: Vec::new(),
                site: None,
            },
        );
        {
            let r = &mut self.vars[root.0 as usize];
            r.adoptable = r.adoptable && c.adoptable;
            r.unit_ok = r.unit_ok && c.unit_ok;
            r.is_ret = r.is_ret || c.is_ret;
            r.got_never = r.got_never || c.got_never;
            r.got_error = r.got_error || c.got_error;
            r.out_flows.extend(c.out_flows);
            r.in_flows.extend(c.in_flows);
            r.watchers.extend(c.watchers);
            r.site = Site::better(r.site, c.site);
            r.state = match merged {
                State::Open(l) if !r.adoptable => State::Open(l.demote()),
                s => s,
            };
        }
        self.notify(root);
        for (x, y) in children {
            self.unify(x, y, span);
        }
    }

    /// 形が決まったか（4.1：確定か、下限を持つ）。
    fn has_shape(&mut self, v: TyVar) -> bool {
        !matches!(self.state(v), State::Open(Lower::None))
    }

    fn is_numeric_like(&mut self, v: TyVar) -> bool {
        match self.state(v) {
            State::Known(Shape::Num(_)) | State::Known(Shape::Never) => true,
            State::Open(l) => l != Lower::None,
            _ => false,
        }
    }

    fn solve_deferred(&mut self, id: u32) {
        if self.deferred[id as usize].1 {
            return;
        }
        // 借用を避けるため、必要な値を写す。
        let d = match &self.deferred[id as usize].0 {
            Deferred::Arith {
                op,
                l,
                r,
                out,
                l_node,
                r_node,
                node,
                span,
            } => Deferred::Arith {
                op: *op,
                l: *l,
                r: *r,
                out: *out,
                l_node: *l_node,
                r_node: *r_node,
                node: *node,
                span: *span,
            },
            Deferred::Cmp {
                l,
                r,
                l_node,
                r_node,
                span,
            } => Deferred::Cmp {
                l: *l,
                r: *r,
                l_node: *l_node,
                r_node: *r_node,
                span: *span,
            },
            Deferred::Unary {
                op,
                e,
                out,
                e_node,
                span,
            } => Deferred::Unary {
                op: *op,
                e: *e,
                out: *out,
                e_node: *e_node,
                span: *span,
            },
            Deferred::Iter { src, elem, span } => Deferred::Iter {
                src: *src,
                elem: *elem,
                span: *span,
            },
            Deferred::IfNoElse { then, out, span } => Deferred::IfNoElse {
                then: *then,
                out: *out,
                span: *span,
            },
        };
        match d {
            Deferred::Arith {
                op,
                l,
                r,
                out,
                l_node,
                r_node,
                span,
                ..
            } => {
                let shift = matches!(op, BinOp::Shl | BinOp::Shr);
                let ready = if shift {
                    self.has_shape(l)
                } else {
                    self.has_shape(l) || self.has_shape(r)
                };
                if !ready {
                    return;
                }
                self.deferred[id as usize].1 = true;
                if matches!(self.state(l), State::Error) || matches!(self.state(r), State::Error) {
                    self.set_error(out);
                    return;
                }
                let ln = self.is_numeric_like(l) || !self.has_shape(l);
                let rn = self.is_numeric_like(r) || !self.has_shape(r);
                if !(ln && rn) {
                    let bad = if ln { r } else { l };
                    let t = self.describe(bad);
                    let d = self.report(
                        codes::BAD_OPERATOR,
                        span,
                        format!("演算子 `{}` は `{t}` に使えない", op.as_str()),
                    );
                    self.emit(d);
                    self.set_error(out);
                    return;
                }
                let lspan = self.hir.span(l_node.1);
                let rspan = self.hir.span(r_node.1);
                self.flow(l, out, Some(l_node), lspan);
                if shift {
                    let int = self.known(Shape::Num(NumTy::Int));
                    self.flow(r, int, Some(r_node), rspan);
                } else {
                    self.flow(r, out, Some(r_node), rspan);
                }
            }
            Deferred::Cmp {
                l,
                r,
                l_node,
                r_node,
                span,
            } => {
                if !(self.has_shape(l) || self.has_shape(r)) {
                    return;
                }
                self.deferred[id as usize].1 = true;
                let ln = self.is_numeric_like(l);
                let rn = self.is_numeric_like(r);
                if ln || rn {
                    let c = self.open();
                    let lspan = self.hir.span(l_node.1);
                    let rspan = self.hir.span(r_node.1);
                    self.flow(l, c, Some(l_node), lspan);
                    self.flow(r, c, Some(r_node), rspan);
                } else {
                    // 数値以外は同型の照会（4.4）。一本道では同一化で近似する（手順 6 で照会にする）。
                    self.unify(l, r, span);
                }
            }
            Deferred::Unary {
                op,
                e,
                out,
                e_node,
                span,
            } => {
                if !self.has_shape(e) {
                    return;
                }
                self.deferred[id as usize].1 = true;
                if matches!(self.state(e), State::Error) {
                    self.set_error(out);
                    return;
                }
                if !self.is_numeric_like(e) {
                    let t = self.describe(e);
                    let sym = match op {
                        UnOp::Neg => "-",
                        UnOp::BitNot => "~",
                        UnOp::Not => "!",
                    };
                    let d = self.report(
                        codes::BAD_OPERATOR,
                        span,
                        format!("単項演算子 `{sym}` は `{t}` に使えない"),
                    );
                    self.emit(d);
                    self.set_error(out);
                    return;
                }
                let espan = self.hir.span(e_node.1);
                self.flow(e, out, Some(e_node), espan);
            }
            Deferred::IfNoElse { then, out, span } => {
                let s = self.state(then);
                let only_never = self.data(then).got_never && s == State::Open(Lower::None);
                match s {
                    State::Open(Lower::None) if !only_never => {}
                    State::Error => {
                        self.deferred[id as usize].1 = true;
                        self.set_error(out);
                    }
                    State::Known(Shape::Unit) | State::Known(Shape::Never) | State::Open(_)
                        if only_never || matches!(s, State::Known(_)) =>
                    {
                        self.deferred[id as usize].1 = true;
                        let u = self.known(Shape::Unit);
                        self.unify(out, u, span);
                    }
                    _ => {
                        self.deferred[id as usize].1 = true;
                        let d = self
                            .report(
                                codes::IF_WITHOUT_ELSE,
                                span,
                                "値として使う `if` には `else` が要る".into(),
                            )
                            .map(|d| d.help("`else` を書くか、値を捨てるなら末尾に `;` を付ける"));
                        self.emit(d);
                        self.set_error(out);
                    }
                }
            }
            Deferred::Iter { src, elem, span } => {
                let s = self.state(src);
                match s {
                    State::Open(Lower::None) => {}
                    State::Error => {
                        self.deferred[id as usize].1 = true;
                        self.set_error(elem);
                    }
                    State::Known(Shape::Range) => {
                        self.deferred[id as usize].1 = true;
                        let int = self.known(Shape::Num(NumTy::Int));
                        self.unify(elem, int, span);
                    }
                    State::Known(Shape::Vec(t)) => {
                        self.deferred[id as usize].1 = true;
                        self.unify(elem, t, span);
                    }
                    State::Known(Shape::Str) => {
                        self.deferred[id as usize].1 = true;
                        let c = self.known(Shape::Char);
                        self.unify(elem, c, span);
                    }
                    _ => {
                        self.deferred[id as usize].1 = true;
                        let t = self.describe(src);
                        let d = self.report(
                            codes::NOT_ITERABLE,
                            span,
                            format!("`{t}` は `for` で回せない"),
                        );
                        self.emit(d);
                        self.set_error(elem);
                    }
                }
            }
        }
    }

    // ================================================================
    // 型注釈
    // ================================================================

    fn ty_var(&mut self, t: &HirType) -> TyVar {
        let s = match &t.kind {
            HirTypeKind::Int => Shape::Num(NumTy::Int),
            HirTypeKind::I128 => Shape::Num(NumTy::I128),
            HirTypeKind::Float => Shape::Num(NumTy::Float),
            HirTypeKind::F80 => Shape::Num(NumTy::F80),
            HirTypeKind::Bool => Shape::Bool,
            HirTypeKind::Char => Shape::Char,
            HirTypeKind::Str => Shape::Str,
            HirTypeKind::Range => Shape::Range,
            HirTypeKind::Vec(e) => Shape::Vec(self.ty_var(e)),
            HirTypeKind::Tuple(ts) => Shape::Tuple(ts.iter().map(|t| self.ty_var(t)).collect()),
            _ => return self.todo(self.hir.span(t.id), "この型注釈"),
        };
        self.known(s)
    }

    // ================================================================
    // インスタンスと制約の生成（5 章）
    // ================================================================

    fn run(&mut self) {
        let hir = self.hir;
        // 根（本体）のインスタンス（6.6）。
        let root = self.new_instance(InstanceKind::Root);
        // 仮引数がすべて型注釈付きの関数のインスタンス（一本道では全部）。
        let mut fn_insts = Vec::new();
        for (i, f) in hir.fns.iter().enumerate() {
            let inst = self.new_instance(InstanceKind::Fn(FnId(i as u32)));
            let mut params = Vec::new();
            for p in &f.params {
                let v = match &p.ty {
                    Some(t) => self.ty_var(t),
                    None => self.open(),
                };
                self.set_site(v, hir.sym(p.sym).decl, true);
                self.sym_vars.insert((inst, p.sym), v);
                params.push(v);
            }
            let ret = match &f.ret {
                Some(t) => self.ty_var(t),
                None => self.open(),
            };
            {
                let d = self.data(ret);
                d.unit_ok = true;
                d.is_ret = true;
            }
            self.inst_params[inst.index()] = params;
            self.inst_ret[inst.index()] = Some(ret);
            fn_insts.push(inst);
        }
        // 本体の制約。
        self.cur = root;
        for s in &hir.top {
            self.stmt(s);
        }
        for (i, f) in hir.fns.iter().enumerate() {
            let inst = fn_insts[i];
            self.cur = inst;
            let ret = self.inst_ret[inst.index()].unwrap();
            let bv = self.block(&f.body, true);
            let span = match &f.body.tail {
                Some(t) => hir.span(t.id),
                None => hir.span(f.body.id),
            };
            let node = f.body.tail.as_ref().map(|t| (inst, t.id));
            self.flow(bv, ret, node, span);
        }
        self.solve();
    }

    fn new_instance(&mut self, kind: InstanceKind) -> InstanceId {
        let id = InstanceId(self.instances.len() as u32);
        self.instances.push(Instance {
            kind,
            parent: None,
            key: Vec::new(),
            serial: 0,
            params: Vec::new(),
            ret: Ty::Unit,
        });
        self.inst_ret.push(None);
        self.inst_params.push(Vec::new());
        id
    }

    fn sym_var(&mut self, sym: SymbolId) -> TyVar {
        let hir = self.hir;
        let s = hir.sym(sym);
        if let SymbolKind::TopVar { .. } = s.kind {
            if let Some(&v) = self.global_vars.get(&sym) {
                return v;
            }
            let v = self.open();
            self.set_site(v, s.decl, true);
            self.global_vars.insert(sym, v);
            return v;
        }
        let key = (self.cur, sym);
        if let Some(&v) = self.sym_vars.get(&key) {
            return v;
        }
        let v = self.open();
        self.set_site(v, s.decl, true);
        self.sym_vars.insert(key, v);
        v
    }

    fn record(&mut self, id: NodeId, v: TyVar) {
        self.expr_vars.insert((self.cur, id), v);
    }

    fn here(&self, id: NodeId) -> (InstanceId, NodeId) {
        (self.cur, id)
    }

    /// ブロックの型変数を返す（5.3）。
    fn block(&mut self, b: &HirBlock, value: bool) -> TyVar {
        let mut last_never = false;
        for s in &b.stmts {
            last_never = self.stmt(s);
        }
        let v = match &b.tail {
            Some(t) => {
                let tv = self.expr(t);
                if value {
                    let j = self.join_var();
                    let sp = self.hir.span(t.id);
                    self.flow(tv, j, Some(self.here(t.id)), sp);
                    j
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
    fn stmt(&mut self, s: &HirStmt) -> bool {
        match &s.kind {
            HirStmtKind::Assign { lhs, ty, rhs } => {
                let rvs: Vec<TyVar> = rhs.iter().map(|e| self.expr(e)).collect();
                for (i, (p, rv)) in lhs.iter().zip(rvs).enumerate() {
                    let pv = self.place(p);
                    if i == 0
                        && let Some(t) = ty
                    {
                        let tv = self.ty_var(t);
                        let sp = self.hir.span(t.id);
                        self.unify(pv, tv, sp);
                    }
                    let e = &rhs[i];
                    let sp = self.hir.span(e.id);
                    self.flow(rv, pv, Some(self.here(e.id)), sp);
                }
                false
            }
            HirStmtKind::Compound { op, lhs, rhs } => {
                use kpc_syntax::ast::CompoundOp as C;
                let rv = self.expr(rhs);
                let pv = self.place(lhs);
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
                    C::Min | C::Max => unreachable!("名前解決が未実装として止める"),
                };
                // `x op= e` は `x = x op e` と同じ制約（5.4）。結果は文の NodeId に記録する。
                let out = self.open();
                let span = self.hir.span(s.id);
                self.record(s.id, out);
                let d = Deferred::Arith {
                    op: bop,
                    l: pv,
                    r: rv,
                    out,
                    l_node: self.here(lhs.id),
                    r_node: self.here(rhs.id),
                    node: self.here(s.id),
                    span,
                };
                self.watch(d, &[pv, rv]);
                self.flow(out, pv, Some(self.here(s.id)), span);
                false
            }
            HirStmtKind::Read(items) => {
                for it in items {
                    let t = match it.ty.kind {
                        HirReadTypeKind::Int | HirReadTypeKind::Int1 => Shape::Num(NumTy::Int),
                        HirReadTypeKind::I128 => Shape::Num(NumTy::I128),
                        HirReadTypeKind::Float => Shape::Num(NumTy::Float),
                        HirReadTypeKind::F80 => Shape::Num(NumTy::F80),
                        HirReadTypeKind::Str | HirReadTypeKind::Line => Shape::Str,
                        HirReadTypeKind::Char => Shape::Char,
                        _ => {
                            self.todo(self.hir.span(it.ty.id), "この read の型");
                            continue;
                        }
                    };
                    let tv = self.known(t);
                    self.record(it.ty.id, tv);
                    let pv = self.place(&it.place);
                    let sp = self.hir.span(it.id);
                    self.flow(tv, pv, Some(self.here(it.ty.id)), sp);
                }
                false
            }
            HirStmtKind::Expr(e) => {
                let v = self.expr(e);
                matches!(self.state(v), State::Known(Shape::Never))
            }
            HirStmtKind::Testcases(_) => {
                self.todo(self.hir.span(s.id), "testcases");
                false
            }
            HirStmtKind::Const(_) => {
                self.todo(self.hir.span(s.id), "const");
                false
            }
            HirStmtKind::Fn(_) => {
                self.todo(self.hir.span(s.id), "ネストした関数");
                false
            }
        }
    }

    fn place(&mut self, p: &HirPlace) -> TyVar {
        let v = match &p.kind {
            HirPlaceKind::Name { sym, .. } => self.sym_var(*sym),
            HirPlaceKind::Wild => self.open(),
            _ => self.todo(self.hir.span(p.id), "この左辺"),
        };
        self.record(p.id, v);
        v
    }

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
            let d = self
                .report(
                    codes::MISMATCH,
                    span,
                    "整数が i128 に収まらない（2^127 は `-` を付けたときだけ書ける）".into(),
                )
                .map(|d| d.help("I128_MIN を使うか、値を小さくする"));
            self.emit(d);
            None
        }
    }

    fn expr(&mut self, e: &HirExpr) -> TyVar {
        let span = self.hir.span(e.id);
        let v = match &e.kind {
            HirExprKind::Int { mag, neg } => match self.int_lit_lower(*mag, *neg, span) {
                Some(l) => self.new_var(State::Open(l), true),
                None => self.new_var(State::Error, false),
            },
            HirExprKind::Float { .. } => self.new_var(State::Open(Lower::FloatLit), true),
            HirExprKind::Bool(_) => self.known(Shape::Bool),
            HirExprKind::Str(_) => self.known(Shape::Str),
            HirExprKind::Var(s) => self.sym_var(*s),
            HirExprKind::Const { which, .. } => match which {
                BuiltinConst::Inf => self.new_var(State::Open(Lower::IntLit), true),
                BuiltinConst::IntMin | BuiltinConst::IntMax => self.known(Shape::Num(NumTy::Int)),
                BuiltinConst::I128Min | BuiltinConst::I128Max => {
                    self.known(Shape::Num(NumTy::I128))
                }
            },
            HirExprKind::Unary { op, expr } => {
                let ev = self.expr(expr);
                match op {
                    UnOp::Not => self.known(Shape::Bool),
                    _ => {
                        let out = self.open();
                        let d = Deferred::Unary {
                            op: *op,
                            e: ev,
                            out,
                            e_node: self.here(expr.id),
                            span,
                        };
                        self.watch(d, &[ev]);
                        out
                    }
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => {
                let lv = self.expr(lhs);
                let rv = self.expr(rhs);
                match op {
                    BinOp::And | BinOp::Or => self.known(Shape::Bool),
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        let d = Deferred::Cmp {
                            l: lv,
                            r: rv,
                            l_node: self.here(lhs.id),
                            r_node: self.here(rhs.id),
                            span,
                        };
                        self.watch(d, &[lv, rv]);
                        self.known(Shape::Bool)
                    }
                    BinOp::In | BinOp::NotIn | BinOp::Pow => {
                        unreachable!("名前解決が未実装として止める")
                    }
                    _ => {
                        let out = self.open();
                        let d = Deferred::Arith {
                            op: *op,
                            l: lv,
                            r: rv,
                            out,
                            l_node: self.here(lhs.id),
                            r_node: self.here(rhs.id),
                            node: self.here(e.id),
                            span,
                        };
                        self.watch(d, &[lv, rv]);
                        out
                    }
                }
            }
            HirExprKind::ChainCompare { terms, .. } => {
                let vs: Vec<TyVar> = terms.iter().map(|t| self.expr(t)).collect();
                for i in 0..terms.len() - 1 {
                    let d = Deferred::Cmp {
                        l: vs[i],
                        r: vs[i + 1],
                        l_node: self.here(terms[i].id),
                        r_node: self.here(terms[i + 1].id),
                        span,
                    };
                    self.watch(d, &[vs[i], vs[i + 1]]);
                }
                self.known(Shape::Bool)
            }
            HirExprKind::Range { lo, hi, .. } => {
                for x in [lo, hi] {
                    let xv = self.expr(x);
                    let int = self.known(Shape::Num(NumTy::Int));
                    let sp = self.hir.span(x.id);
                    self.flow(xv, int, Some(self.here(x.id)), sp);
                }
                self.known(Shape::Range)
            }
            HirExprKind::Call { callee, args } => self.call(e, callee, args),
            HirExprKind::Paren(x) => {
                let xv = self.expr(x);
                if e.value {
                    let j = self.join_var();
                    let sp = self.hir.span(x.id);
                    self.flow(xv, j, Some(self.here(x.id)), sp);
                    j
                } else {
                    xv
                }
            }
            HirExprKind::If { cond, then, els } => {
                self.expr(cond);
                match els {
                    Some(els) => {
                        let tv = self.block(then, e.value);
                        let ev = self.expr(els);
                        if e.value {
                            let j = self.join_var();
                            let tsp = self.hir.span(then.id);
                            let esp = self.hir.span(els.id);
                            self.flow(tv, j, None, tsp);
                            self.flow(ev, j, None, esp);
                            j
                        } else {
                            self.known(Shape::Unit)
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
            HirExprKind::Block(b) => self.block(b, e.value),
            HirExprKind::While { cond, body } => {
                self.expr(cond);
                self.block(body, false);
                self.known(Shape::Unit)
            }
            HirExprKind::For { pat, iter, body } => {
                let iv = self.expr(iter);
                let elem = match &pat.kind {
                    HirForPatKind::Bind(s) => self.sym_var(*s),
                    HirForPatKind::Wild => self.open(),
                    HirForPatKind::Tuple(_) => {
                        self.todo(self.hir.span(pat.id), "タプルの for の束縛")
                    }
                };
                self.record(pat.id, elem);
                let sp = self.hir.span(iter.id);
                self.watch(
                    Deferred::Iter {
                        src: iv,
                        elem,
                        span: sp,
                    },
                    &[iv],
                );
                self.block(body, false);
                self.known(Shape::Unit)
            }
            HirExprKind::Break { value: Some(_), .. } => self.todo(span, "`break 値`"),
            HirExprKind::Break { .. } | HirExprKind::Continue { .. } => self.known(Shape::Never),
            HirExprKind::Return(v) => {
                let ret = self.inst_ret[self.cur.index()].expect("関数の中の return");
                match v {
                    Some(x) => {
                        let xv = self.expr(x);
                        let sp = self.hir.span(x.id);
                        self.flow(xv, ret, Some(self.here(x.id)), sp);
                    }
                    None => {
                        let u = self.known(Shape::Unit);
                        self.flow(u, ret, None, span);
                    }
                }
                self.known(Shape::Never)
            }
            HirExprKind::Char(_) => self.todo(span, "文字リテラル"),
            _ => self.todo(span, "この式"),
        };
        if !matches!(e.kind, HirExprKind::Var(_)) {
            self.set_site(v, span, false);
        }
        self.record(e.id, v);
        v
    }

    fn call(&mut self, e: &HirExpr, callee: &Callee, args: &[HirArg]) -> TyVar {
        let span = self.hir.span(e.id);
        match callee {
            Callee::Builtin(Builtin::Print) => {
                let mut seen: Vec<&str> = Vec::new();
                for a in args {
                    let av = self.expr(&a.value);
                    if let Some((name, nspan)) = a.name {
                        let text = self.interner.resolve(name);
                        if (text == "sep" || text == "end") && !seen.contains(&text) {
                            seen.push(text);
                            let s = self.known(Shape::Str);
                            let sp = self.hir.span(a.value.id);
                            self.flow(av, s, Some(self.here(a.value.id)), sp);
                        } else {
                            let msg = if seen.contains(&text) {
                                format!("名前付き引数 `{text}` が 2 回ある")
                            } else {
                                format!("`print` に名前付き引数 `{text}` は無い")
                            };
                            let d = self
                                .report(codes::NAMED_ARG, nspan, msg)
                                .map(|d| d.help("`print` の名前付き引数は `sep` と `end` だけ"));
                            self.emit(d);
                        }
                    }
                }
                self.callees
                    .insert(self.here(e.id), CallTarget::Builtin(Builtin::Print));
                self.known(Shape::Unit)
            }
            Callee::User(f) => {
                let hir = self.hir;
                let func = hir.func(*f);
                let inst = InstanceId(1 + f.0);
                let params = self.inst_params[inst.index()].clone();
                let avs: Vec<TyVar> = args.iter().map(|a| self.expr(&a.value)).collect();
                if args.len() != params.len() {
                    let name = self.interner.resolve(func.name).to_string();
                    let d = self
                        .report(
                            codes::ARITY,
                            span,
                            format!(
                                "`{name}` の引数は {} 個なのに {} 個渡している",
                                params.len(),
                                args.len()
                            ),
                        )
                        .map(|d| d.label(func.name_span, "定義"));
                    self.emit(d);
                    return self.new_var(State::Error, false);
                }
                for ((a, av), (p, pv)) in args.iter().zip(avs).zip(func.params.iter().zip(params)) {
                    let sp = self.hir.span(a.value.id);
                    if p.mode == PassMode::Ref {
                        self.unify(av, pv, sp);
                    } else {
                        self.flow(av, pv, Some(self.here(a.value.id)), sp);
                    }
                }
                self.callees.insert(self.here(e.id), CallTarget::User(inst));
                let ret = self.inst_ret[inst.index()].unwrap();
                // 呼び出しの結果は値なしも受け取り、値なしが変数へ流れたところで T0016 にする。
                let r = self.open();
                self.data(r).unit_ok = true;
                self.flow(ret, r, None, span);
                r
            }
            _ => {
                for a in args {
                    self.expr(&a.value);
                }
                self.todo(span, "この呼び出し")
            }
        }
    }

    // ================================================================
    // 型の確定（7.2）
    // ================================================================

    fn finish(mut self) -> TypedHir {
        let mut memo: HashMap<u32, Ty> = HashMap::new();
        let mut visiting: BTreeSet<u32> = BTreeSet::new();

        let mut out = TypedHir {
            root: Some(InstanceId(0)),
            ..TypedHir::default()
        };

        // 式とシンボルの型（ソースの位置の順に確定させ、エラーの順番を決定的にする）。
        let mut keys: Vec<((InstanceId, NodeId), TyVar)> =
            self.expr_vars.iter().map(|(k, v)| (*k, *v)).collect();
        keys.sort_by_key(|((i, n), _)| (self.hir.span(*n).lo, *i, *n));
        let mut syms: Vec<((InstanceId, SymbolId), TyVar)> =
            self.sym_vars.iter().map(|(k, v)| (*k, *v)).collect();
        syms.sort_by_key(|(k, _)| *k);
        let mut globals: Vec<(SymbolId, TyVar)> =
            self.global_vars.iter().map(|(k, v)| (*k, *v)).collect();
        globals.sort_by_key(|(k, _)| *k);

        for &(s, v) in &globals {
            let t = self.resolve(v, &mut memo, &mut visiting);
            out.global_types.insert(s, t);
        }
        for &(k, v) in &syms {
            let t = self.resolve(v, &mut memo, &mut visiting);
            out.sym_types.insert(k, t);
        }
        for &(k, v) in &keys {
            let t = self.resolve(v, &mut memo, &mut visiting);
            out.expr_types.insert(k, t);
        }

        // 型変換の位置（7.2 の 6）。
        for i in 0..self.flows.len() {
            let (src, dst, node) = {
                let f = &self.flows[i];
                (f.src, f.dst, f.node)
            };
            let Some(node) = node else { continue };
            let st = self.resolve(src, &mut memo, &mut visiting);
            let dt = self.resolve(dst, &mut memo, &mut visiting);
            if let (Some(a), Some(b)) = (st.num(), dt.num())
                && a != b
            {
                out.coercions.insert(node, (st, dt));
            }
        }

        // 演算子を確かめ直して印を付ける（7.2 の 7）。
        for i in 0..self.deferred.len() {
            let (op, out_v, node, span) = match &self.deferred[i].0 {
                Deferred::Arith {
                    op,
                    out,
                    node,
                    span,
                    ..
                } => (Some(*op), *out, *node, *span),
                Deferred::Unary {
                    op: UnOp::BitNot,
                    out,
                    e_node,
                    span,
                    ..
                } => (None, *out, *e_node, *span),
                _ => continue,
            };
            let t = self.resolve(out_v, &mut memo, &mut visiting);
            let Some(n) = t.num() else { continue };
            let int_only = match op {
                None => true,
                Some(op) => matches!(
                    op,
                    BinOp::Rem
                        | BinOp::CeilDiv
                        | BinOp::BitAnd
                        | BinOp::BitOr
                        | BinOp::BitXor
                        | BinOp::Shl
                        | BinOp::Shr
                ),
            };
            if int_only && !n.is_int() {
                let sym = op.map(|o| o.as_str()).unwrap_or("~");
                let d = self.report(
                    codes::BAD_OPERATOR,
                    span,
                    format!("演算子 `{sym}` は `{t}` に使えない（整数だけ）"),
                );
                self.emit(d);
                continue;
            }
            if let Some(op) = op
                && matches!(op, BinOp::Div | BinOp::Rem | BinOp::CeilDiv)
            {
                let mark = if n.is_int() {
                    OpMark::IntDiv
                } else {
                    OpMark::FloatDiv
                };
                out.op_marks.insert(node, mark);
            }
        }

        // インスタンスの表。
        for i in 0..self.instances.len() {
            let params: Vec<TyVar> = self.inst_params[i].clone();
            let mut pts = Vec::new();
            for p in params {
                pts.push(self.resolve(p, &mut memo, &mut visiting));
            }
            let ret = match self.inst_ret[i] {
                Some(r) => self.resolve(r, &mut memo, &mut visiting),
                None => Ty::Unit,
            };
            let mut inst = self.instances[i].clone();
            inst.params = pts;
            inst.ret = ret;
            out.instances.push(inst);
        }
        out.callees = self.callees;
        out
    }

    /// 同値類を確定した型にする（7.2 の 2・3）。
    fn resolve(
        &mut self,
        v: TyVar,
        memo: &mut HashMap<u32, Ty>,
        visiting: &mut BTreeSet<u32>,
    ) -> Ty {
        let r = self.find(v);
        if let Some(t) = memo.get(&r.0) {
            return t.clone();
        }
        if !visiting.insert(r.0) {
            // 受け取れる同値類どうしの循環（起きないはず）。既定の型にする。
            return Ty::Error;
        }
        let st = self.state(r);
        let t = match st {
            State::Error => Ty::Error,
            State::Known(s) => match s {
                Shape::Num(n) => n.ty(),
                Shape::Bool => Ty::Bool,
                Shape::Char => Ty::Char,
                Shape::Str => Ty::Str,
                Shape::Unit => Ty::Unit,
                Shape::Never => Ty::Never,
                Shape::Range => Ty::Range,
                Shape::Tuple(ts) => Ty::Tuple(
                    ts.iter()
                        .map(|t| self.resolve(*t, memo, visiting))
                        .collect(),
                ),
                Shape::Vec(t) => Ty::Vec(Box::new(self.resolve(t, memo, visiting))),
            },
            State::Open(Lower::Num(n)) => n.ty(),
            State::Open(l) if l.is_lit() => {
                let default = l.num().unwrap();
                let adoptable = self.vars[r.0 as usize].adoptable;
                if !adoptable {
                    default.ty()
                } else {
                    // 行き先（出ていく流入の辺の先）の確定した型の meet。
                    let outs = self.vars[r.0 as usize].out_flows.clone();
                    let mut m: Option<NumTy> = None;
                    for f in outs {
                        let (src, dst) = (self.flows[f as usize].src, self.flows[f as usize].dst);
                        if self.find(src) != r {
                            continue;
                        }
                        let dt = self.resolve(dst, memo, visiting);
                        if let Some(n) = dt.num() {
                            m = Some(match m {
                                None => n,
                                Some(x) => x.meet(n),
                            });
                        }
                    }
                    let accepts = |t: NumTy| match l {
                        Lower::IntLit => {
                            matches!(t, NumTy::Float | NumTy::F80 | NumTy::I128)
                        }
                        Lower::I128Lit => matches!(t, NumTy::Float | NumTy::F80),
                        Lower::FloatLit => t == NumTy::F80,
                        _ => false,
                    };
                    match m {
                        Some(t) if accepts(t) => t.ty(),
                        _ => default.ty(),
                    }
                }
            }
            State::Open(_) => {
                let d = &self.vars[r.0 as usize];
                if d.got_error {
                    Ty::Error
                } else if d.got_never {
                    if d.is_ret { Ty::Unit } else { Ty::Never }
                } else if d.is_ret {
                    Ty::Unit
                } else {
                    let site = d.site;
                    if let Some(site) = site {
                        let dg = self
                            .report(codes::UNDETERMINED, site.span, "型が決まらない".into())
                            .map(|d| d.help("型注釈を付ける（`a: [int] = []` など）"));
                        self.emit(dg);
                    }
                    Ty::Error
                }
            }
        };
        visiting.remove(&r.0);
        memo.insert(r.0, t.clone());
        t
    }
}
