//! 型推論（型推論 詳細設計書）。
//!
//! 形は 7.3 のとおり：型変数を union-find でまとめ（[`store`]）、HIR を 1 回たどって制約を作り
//! （[`walk`]）、等しい・流入・照会・保留を 1 つの待ち行列で解く（[`solve`]・[`builtins`]）。
//! 利用者の関数の呼び出しは、落ち着いたもの → 見込みを使わずに解けるもの → 見込みの順に
//! インスタンスへ結び付ける（[`calls`]）。最後に型を確定させて (InstanceId, NodeId) の表を
//! 書き出す（[`finish`]）。

mod builtins;
mod calls;
mod finish;
mod solve;
mod store;
mod walk;

use crate::hir::*;
use crate::ty::NumTy;
use crate::typed::*;
use kpc_base::{Code, DiagnosticSink, Interner, Span};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use store::{Flow, Lookup, Shape, State, TyVar, VarData};

/// 型推論のエラーと警告（型推論 8.3）。
pub mod codes {
    use kpc_base::{Code, Stage};
    pub const MISMATCH: Code = Code::new(Stage::T, 1);
    pub const UNDETERMINED: Code = Code::new(Stage::T, 2);
    pub const NUM_CONFLICT: Code = Code::new(Stage::T, 3);
    pub const INT_TO_CHAR: Code = Code::new(Stage::T, 4);
    pub const BAD_OPERATOR: Code = Code::new(Stage::T, 5);
    pub const NOT_CALLABLE: Code = Code::new(Stage::T, 6);
    pub const ARITY: Code = Code::new(Stage::T, 7);
    pub const NAMED_ARG: Code = Code::new(Stage::T, 8);
    pub const NO_METHOD: Code = Code::new(Stage::T, 9);
    pub const NO_FIELD: Code = Code::new(Stage::T, 10);
    pub const TUPLE_INDEX: Code = Code::new(Stage::T, 11);
    pub const STRUCT_LIT: Code = Code::new(Stage::T, 12);
    pub const BAD_INDEX: Code = Code::new(Stage::T, 13);
    pub const NOT_ITERABLE: Code = Code::new(Stage::T, 14);
    pub const DESTRUCTURE: Code = Code::new(Stage::T, 15);
    pub const UNIT_VALUE: Code = Code::new(Stage::T, 16);
    pub const IF_WITHOUT_ELSE: Code = Code::new(Stage::T, 17);
    pub const CLOSURE_MIX: Code = Code::new(Stage::T, 18);
    pub const ACL_MIX: Code = Code::new(Stage::T, 19);
    pub const TOO_MANY_INSTANCES: Code = Code::new(Stage::T, 20);
    pub const SPECULATIVE: Code = Code::new(Stage::T, 21);
    pub const ITER_ONLY: Code = Code::new(Stage::T, 22);
    pub const MEMO_ARRAY_KEY: Code = Code::new(Stage::T, 23);
    pub const NO_MOD: Code = Code::new(Stage::T, 24);
    pub const BAD_TYPE: Code = Code::new(Stage::T, 25);
    pub const SEALED: Code = Code::new(Stage::T, 26);
    pub const TYPE_TOO_BIG: Code = Code::new(Stage::T, 27);
    pub const UNCALLED: Code = Code::new(Stage::T, 1001);
    pub const INT_DIV_TO_FLOAT: Code = Code::new(Stage::T, 1002);
    pub const INT_MUL_TO_I128: Code = Code::new(Stage::T, 1003);
    pub const INF_TO_MODINT: Code = Code::new(Stage::T, 1004);
}

/// 1 つの関数のインスタンスの上限（6.4）。
pub const MAX_INSTANCES: usize = 64;

/// 1 つの型を木として数えた節の数の上限（6.4・7.2）。
pub const MAX_TYPE_SIZE: usize = 1024;

pub fn infer(hir: &Hir, interner: &Interner, sink: &mut DiagnosticSink) -> TypedHir {
    let mut cx = Infer {
        hir,
        interner,
        sink,
        vars: Vec::new(),
        flows: Vec::new(),
        lookups: Vec::new(),
        deferred: Vec::new(),
        ready: VecDeque::new(),
        expr_vars: HashMap::new(),
        sym_vars: HashMap::new(),
        global_vars: BTreeMap::new(),
        callees: HashMap::new(),
        insts: Vec::new(),
        calls: Vec::new(),
        closures: Vec::new(),
        closure_map: HashMap::new(),
        acl: Vec::new(),
        struct_fields: Vec::new(),
        ty_args: None,
        generic_ops: HashSet::new(),
        defaults: BTreeMap::new(),
        extra_spans: Vec::new(),
        next_node: hir.spans.len() as u32,
        reported: BTreeSet::new(),
        cur: InstanceId(0),
        global_ctx: false,
        ret_stack: Vec::new(),
        loops: HashMap::new(),
        write_ctx: false,
        chain_lookups: HashMap::new(),
        index_lookup: HashMap::new(),
        char_as_int: Vec::new(),
        const_muls: HashSet::new(),
        infs: Vec::new(),
        memo_clears: Vec::new(),
        reassigns: HashMap::new(),
        reassigning: None,
        modulus: hir.settings.modulus.map(|m| m as u32),
    };
    cx.run();
    cx.finish()
}

/// 型表のキー。
pub(crate) type Node = (InstanceId, NodeId);

/// 待ち行列の仕事（7.3）。
#[derive(Clone, Copy, Debug)]
enum Work {
    Flow(u32),
    Deferred(u32),
}

/// 実引数（呼び出しの規則が見るもの）。
#[derive(Clone, Copy, Debug)]
struct ArgV {
    var: TyVar,
    /// 実引数の式（型変換を付ける場所）。
    node: NodeId,
    span: Span,
    name: Option<(kpc_base::Sym, Span)>,
}

/// 分割代入の左辺の木（5.4 の `Destructure`）。
#[derive(Clone, Debug)]
enum PTree {
    Leaf(TyVar),
    Tuple(Vec<PTree>, NodeId),
}

/// 保留の制約（4.1）。`inst` はその制約が生まれたインスタンス。
#[derive(Clone, Debug)]
enum Deferred {
    /// 二項演算（`**`・比較・`in` 以外。5.2）。
    Arith {
        op: BinOp,
        l: TyVar,
        r: TyVar,
        out: TyVar,
        l_node: NodeId,
        r_node: NodeId,
        node: NodeId,
        span: Span,
    },
    /// `**`。`l_done` は左の規則を当てたか（右は型の確定まで見張る。5.2）。
    Pow {
        l: TyVar,
        r: TyVar,
        out: TyVar,
        l_node: NodeId,
        r_node: NodeId,
        node: NodeId,
        span: Span,
        l_done: bool,
        r_float: bool,
    },
    /// 比較（5.2）。連鎖比較の項には型変換を記録しない（open-questions Q4 の回答）。
    Cmp {
        op: BinOp,
        l: TyVar,
        r: TyVar,
        l_node: NodeId,
        r_node: NodeId,
        node: NodeId,
        chain: bool,
        span: Span,
    },
    /// `in` / `not in`（5.2）。
    In {
        l: TyVar,
        r: TyVar,
        /// 型変換を付ける左の式（連鎖比較の項なら None）。
        l_node: Option<NodeId>,
        span: Span,
    },
    /// `Char` か `Str` でなければならない（5.2。型の確定時に確かめる）。
    CharOrStr {
        v: TyVar,
        span: Span,
    },
    /// 単項 `-`・`~`（5.2）。
    Unary {
        op: UnOp,
        e: TyVar,
        out: TyVar,
        e_node: NodeId,
        node: NodeId,
        span: Span,
    },
    /// 値の位置の `else` の無い `if`（5.3）。
    IfNoElse {
        then: TyVar,
        out: TyVar,
        span: Span,
    },
    /// `for`・内包表記で回す値（5.6）。
    Iter {
        src: TyVar,
        elem: TyVar,
        span: Span,
    },
    /// `windows(a, k)` の要素（`str` なら `str`、ほかは要素の配列。5.6）。
    Windows {
        src: TyVar,
        out: TyVar,
        span: Span,
    },
    /// `adj4(g, i, j)` の `g`：2 次元の配列か `[str]`（5.6）。
    Grid {
        src: TyVar,
        span: Span,
    },
    /// 添字（5.5）。`write` は書き込みの文脈か。
    Index {
        a: TyVar,
        i: TyVar,
        out: TyVar,
        i_node: NodeId,
        write: bool,
        from_end: bool,
        span: Span,
    },
    Slice {
        a: TyVar,
        out: TyVar,
        span: Span,
    },
    Field {
        e: TyVar,
        name: kpc_base::Sym,
        out: TyVar,
        span: Span,
    },
    TupleIndex {
        e: TyVar,
        index: u32,
        out: TyVar,
        span: Span,
    },
    /// メソッド呼び出し（5.5・9.3）。`chains` は受け手と実引数の中の `[]`（保留の制約の番号。
    /// 書き換えると分かったら書き込みの文脈に差し替える）。
    Method {
        recv: TyVar,
        recv_node: NodeId,
        name: kpc_base::Sym,
        name_span: Span,
        args: Vec<ArgV>,
        out: TyVar,
        node: NodeId,
        span: Span,
        chains: Vec<Vec<u32>>,
    },
    /// 変数・式の値の呼び出し（5.7）。
    CallValue {
        f: TyVar,
        args: Vec<ArgV>,
        out: TyVar,
        node: NodeId,
        span: Span,
    },
    /// 組み込み関数（9 章）。`method` はメソッドの形で書いたか。
    Builtin {
        b: Builtin,
        args: Vec<ArgV>,
        out: TyVar,
        node: NodeId,
        span: Span,
        method: bool,
    },
    /// 型名の呼び出し `int(x)` の実引数を確かめる（9.2）。
    Conv {
        target: Shape,
        arg: TyVar,
        span: Span,
    },
    /// 実引数がクロージャになったら、仮引数と戻り値を要素の型などとつなぐ（5.7・9.4）。
    ClosureArg {
        f: TyVar,
        params: Vec<TyVar>,
        /// 戻り値の行き先と、等しいにするか（false なら流入）。
        ret: Option<(TyVar, bool)>,
        span: Span,
    },
    /// 分割代入（5.4）。
    Destructure {
        rhs: TyVar,
        lhs: PTree,
        span: Span,
    },
    /// 複合代入（5.4）。`map_base` は左辺が添字 `m[k]` のときの `m`（空の map の既定。7.2）。
    Compound {
        op: BinOp,
        place: TyVar,
        rhs: TyVar,
        map_base: Option<TyVar>,
        place_node: NodeId,
        rhs_node: NodeId,
        node: NodeId,
        span: Span,
    },
    /// 照会・同型の照会の形を合わせる（4.4）。
    Look {
        id: u32,
    },
    /// `comb`・`perm` の値。どの modint かは行き先か、一緒に計算する相手から決め、
    /// どちらからも決まらなければファイルの `mod` の `mint`（9.2）。
    ModCtx {
        v: TyVar,
        b: Builtin,
        span: Span,
    },
    /// `pow` の引数が両方とも整数でないこと（型の確定時に確かめる）。None は整数リテラル。
    PowInts {
        args: [Option<TyVar>; 2],
        span: Span,
    },
    /// 数値でなければならない（`gcd` の引数など。型の確定時に確かめる）。
    NumCheck {
        v: TyVar,
        what: NumKind,
        span: Span,
    },
}

/// [`Deferred::NumCheck`] が求める数値の種類。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NumKind {
    /// `Int`・`I128`（9.1 の `Z`）。
    Integer,
    /// modint を除く数値。
    NonModint,
    /// `Int` か `Mint`（`convolution`）。
    IntOrMint,
}

struct DEntry {
    d: Deferred,
    inst: InstanceId,
    done: bool,
}

/// インスタンスのキーの型（6.1）。形の決まらない部分は呼び出し側の型変数を共有する。
#[derive(Clone, Debug)]
enum KeyTy {
    Known(Shape, Vec<KeyTy>),
    /// 値渡しの数値の下限をその型に決めたもの。
    Lit(NumTy),
    Shared(TyVar),
}

/// インスタンス（7.3）。
struct Inst {
    kind: InstanceKind,
    parent: Option<InstanceId>,
    /// 未確定のインスタンスを作った呼び出し元（封印の子孫の判定。7.3）。
    creator: Option<InstanceId>,
    /// 型注釈の無い仮引数のキー（関数のインスタンスだけ）。
    key: Vec<KeyTy>,
    provisional: bool,
    params: Vec<TyVar>,
    ret: TyVar,
    body_owner: Owner,
    /// メソッドの `self` の型（型引数の名前を引く）。
    self_ty: Option<TyVar>,
}

/// 利用者の関数の呼び出し（6 章）。
struct CallSite {
    caller: InstanceId,
    node: NodeId,
    span: Span,
    func: FnId,
    /// 仮引数ごとの実引数（既定値の写しを含む）。
    args: Vec<ArgV>,
    out: TyVar,
    order: (u32, u32),
    done: bool,
}

/// 型付きのクロージャ（5.7）。
struct TClos {
    closure: ClosureId,
    owner: InstanceId,
    params: Vec<TyVar>,
    ret: TyVar,
}

/// ACL の型（9.4）。
struct AclData {
    inst: InstanceId,
    node: NodeId,
    kind: AclKind,
    s: TyVar,
    f: Option<TyVar>,
    op: Option<TyVar>,
    mapping: Option<TyVar>,
    composition: Option<TyVar>,
}

/// ループの合流（5.3）。
struct LoopInfo {
    join: Option<TyVar>,
    breaks: u32,
}

struct Infer<'a> {
    hir: &'a Hir,
    interner: &'a Interner,
    sink: &'a mut DiagnosticSink,
    vars: Vec<VarData>,
    flows: Vec<Flow>,
    lookups: Vec<Lookup>,
    deferred: Vec<DEntry>,
    ready: VecDeque<Work>,
    expr_vars: HashMap<Node, TyVar>,
    sym_vars: HashMap<(InstanceId, SymbolId), TyVar>,
    global_vars: BTreeMap<SymbolId, TyVar>,
    callees: HashMap<Node, CallTarget>,
    insts: Vec<Inst>,
    calls: Vec<CallSite>,
    closures: Vec<TClos>,
    closure_map: HashMap<(ClosureId, InstanceId), u32>,
    acl: Vec<AclData>,
    /// 構造体のフィールドの型（StructId ごと、宣言順）。
    struct_fields: Vec<Vec<TyVar>>,
    /// 型引数のある構造体のフィールドの型を作っている間の、型引数の指す型。
    ty_args: Option<Vec<TyVar>>,
    /// `fn ==` / `fn <` の版を作り終えた、型引数のある構造体の型（型変数の番号）。
    generic_ops: HashSet<TyVar>,
    defaults: BTreeMap<(InstanceId, NodeId, u32), HirExpr>,
    extra_spans: Vec<Span>,
    next_node: u32,
    /// 同じ位置・同じコードのエラーを 1 回だけ出す（8.1）。
    reported: BTreeSet<(u32, u32, Code)>,
    /// 制約を作っている・解いているインスタンス。
    cur: InstanceId,
    /// グローバルの型変数を作っているところか（owner を Global にする）。
    global_ctx: bool,
    /// `return` の行き先（インスタンスかクロージャの戻り値）。
    ret_stack: Vec<TyVar>,
    loops: HashMap<Node, LoopInfo>,
    /// 書き込みの文脈で式を読んでいるか（5.5）。
    write_ctx: bool,
    /// 式（受け手）の中の `[]`（保留の制約 `Index` の番号）。
    chain_lookups: HashMap<Node, Vec<u32>>,
    /// map の `[]` の保留の制約が作った照会（読み取りの文脈のとき）。
    index_lookup: HashMap<u32, u32>,
    /// 演算で `Char` を `Int` として扱った式（7.2 の 6）。
    char_as_int: Vec<Node>,
    /// 両辺が定数の掛け算（T1003 を出さない）。
    const_muls: HashSet<NodeId>,
    /// `INF` を書いた位置（T1004）。
    infs: Vec<(Node, TyVar, Span)>,
    memo_clears: Vec<(Node, FnId)>,
    /// 前からある変数への代入。(変数の型変数, 右辺の位置) → 変数と `let` の書き方（T0001 の説明用）。
    reassigns: HashMap<(TyVar, u32, u32), (SymbolId, Option<String>)>,
    /// いま解いている流入が、前からある変数への代入ならその説明。
    reassigning: Option<Reassign>,
    modulus: Option<u32>,
}

/// 前からある変数への代入（T0001 の説明用）。型は同一化で書き換わる前の表記。
#[derive(Clone, Debug)]
struct Reassign {
    sym: SymbolId,
    var_ty: String,
    value_ty: String,
    /// 新しい変数にする書き方（`let (t, s) = …`）。左辺に要素やフィールドがあれば None。
    new_var: Option<String>,
}

impl<'a> Infer<'a> {
    fn run(&mut self) {
        let hir = self.hir;
        self.init_structs();
        // 根（6.6）。本体の最上位。
        let top = self.new_root(RootKind::Top);
        self.cur = top;
        self.ret_stack = vec![self.insts[top.index()].ret];
        self.gen_consts();
        for s in &hir.top {
            self.stmt(s);
        }
        // gen / brute。
        for (kind, body) in [
            (RootKind::Gen, &hir.gen_body),
            (RootKind::Brute, &hir.brute_body),
        ] {
            if let Some(b) = body {
                let r = self.new_root(kind);
                self.cur = r;
                self.ret_stack = vec![self.insts[r.index()].ret];
                self.block(b, false);
            }
        }
        // 仮引数がすべて型注釈付きの最上位の関数（メソッドを含む）。
        for (i, f) in hir.fns.iter().enumerate() {
            if f.parent.is_none() && !self.has_key_params(f) {
                self.cur = top;
                self.instance_for(FnId(i as u32), None, Vec::new(), None, false, None);
            }
        }
        // 構造体の `fn ==` / `fn <` は、生成する比較の関数オブジェクト（C++出力 4.3・8.2）から
        // 呼ぶので、直接の比較が無くても `(P, P)` の版を作る（比較の両辺は同じ型。5.2）。
        for (i, f) in hir.fns.iter().enumerate() {
            if f.parent.is_none()
                && let Some((MethodOf::Struct(sid), Some(OverloadOp::Eq | OverloadOp::Lt))) =
                    f.method
                && hir.structs[sid.index()].params.is_empty()
                && self.has_key_params(f)
            {
                self.cur = top;
                let key: Vec<KeyTy> = self
                    .key_params(FnId(i as u32))
                    .into_iter()
                    .map(|_| KeyTy::Known(Shape::Struct(sid, Vec::new()), Vec::new()))
                    .collect();
                self.instance_for(FnId(i as u32), None, key, None, false, None);
            }
        }
        loop {
            self.solve();
            if self.resolve_settled_call() {
                continue;
            }
            if self.default_modint() {
                continue;
            }
            if self.resolve_stuck_call() {
                continue;
            }
            if self.replace_lookup() {
                continue;
            }
            if self.default_stuck() {
                continue;
            }
            if self.generic_struct_ops() {
                continue;
            }
            break;
        }
    }

    /// キーに入る仮引数（型注釈が無く、`self` でなく、配列版 memo fn でない）があるか。
    fn has_key_params(&self, f: &HirFn) -> bool {
        if matches!(f.memo, Some(HirMemo::Array(_))) {
            return false;
        }
        f.params.iter().any(|p| self.is_key_param(f, p))
    }

    /// キーに入る仮引数か。
    fn is_key_param(&self, f: &HirFn, p: &HirParam) -> bool {
        self.hir.is_key_param(f, p)
    }

    /// 型引数の名前の指す型。フィールドなら作っている構造体の、本体なら囲むメソッドの `self` の
    /// 型引数。
    fn type_param(&mut self, i: u32) -> TyVar {
        if let Some(a) = &self.ty_args {
            return a[i as usize];
        }
        let mut at = Some(self.cur);
        while let Some(id) = at {
            let inst = &self.insts[id.index()];
            if let InstanceKind::Fn(f) = inst.kind
                && self.hir.func(f).method.is_some()
            {
                let v = inst.self_ty;
                if let Some(v) = v
                    && let Some(Shape::Struct(_, args)) = self.shape(v)
                {
                    return args[i as usize];
                }
                break;
            }
            at = inst.parent;
        }
        self.err_var()
    }

    /// 型引数のある構造体の `fn ==` / `fn <` / `fn hash`：使われた型引数の組ごとに 版を作る
    /// （生成する比較とハッシュの関数オブジェクトから呼ぶため。型引数の無い構造体は最初に作る）。
    /// 新しく作ったら true。
    fn generic_struct_ops(&mut self) -> bool {
        let hir = self.hir;
        let top = InstanceId(0);
        for i in 0..self.vars.len() {
            if self.vars[i].parent != i as u32 {
                continue;
            }
            let State::Known(Shape::Struct(sid, args)) = self.vars[i].state.clone() else {
                continue;
            };
            let v = TyVar(i as u32);
            if args.is_empty() || !self.generic_ops.insert(v) {
                continue;
            }
            let mut made = false;
            for &f in &hir.structs[sid.index()].methods {
                let m = hir.func(f);
                let hash =
                    m.params.len() == 1 && self.interner.resolve(hir.sym(m.sym).name) == "hash";
                let cmp = matches!(m.method, Some((_, Some(OverloadOp::Eq | OverloadOp::Lt))));
                if !cmp && !hash {
                    continue;
                }
                let span = hir.func(f).name_span;
                self.cur = top;
                made |= self.op_instance(f, v, span);
            }
            if made {
                return true;
            }
        }
        false
    }

    fn init_structs(&mut self) {
        let hir = self.hir;
        self.global_ctx = true;
        for st in &hir.structs {
            // 型引数のある構造体は、使う所ごとに作る（`field_vars`）。
            let fs: Vec<TyVar> = if st.params.is_empty() {
                st.fields.iter().map(|f| self.ty_var(&f.ty)).collect()
            } else {
                Vec::new()
            };
            self.struct_fields.push(fs);
        }
        self.global_ctx = false;
    }

    fn new_root(&mut self, kind: RootKind) -> InstanceId {
        let id = InstanceId(self.insts.len() as u32);
        let owner = match kind {
            RootKind::Top => Owner::Top,
            RootKind::Gen => Owner::Gen,
            RootKind::Brute => Owner::Brute,
        };
        self.cur = id;
        self.insts.push(Inst {
            kind: InstanceKind::Root(kind),
            parent: None,
            creator: None,
            key: Vec::new(),
            provisional: false,
            params: Vec::new(),
            ret: TyVar(0),
            body_owner: owner,
            self_ty: None,
        });
        let ret = self.known(Shape::Unit);
        self.insts[id.index()].ret = ret;
        id
    }

    /// 新しい NodeId を振る（既定値の写し。2.2）。
    fn fresh_node(&mut self, span: Span) -> NodeId {
        let id = NodeId(self.next_node);
        self.next_node += 1;
        self.extra_spans.push(span);
        id
    }

    fn span(&self, id: NodeId) -> Span {
        let base = self.hir.spans.len();
        if id.index() < base {
            self.hir.span(id)
        } else {
            self.extra_spans[id.index() - base]
        }
    }

    fn here(&self, id: NodeId) -> Node {
        (self.cur, id)
    }

    fn record(&mut self, id: NodeId, v: TyVar) {
        self.expr_vars.insert((self.cur, id), v);
    }

    fn watch(&mut self, d: Deferred, on: &[TyVar]) -> u32 {
        let id = self.deferred.len() as u32;
        self.deferred.push(DEntry {
            d,
            inst: self.cur,
            done: false,
        });
        for &v in on {
            self.data(v).watchers.push(id);
        }
        self.ready.push_back(Work::Deferred(id));
        id
    }

    fn solve(&mut self) {
        while let Some(w) = self.ready.pop_front() {
            match w {
                Work::Flow(f) => self.solve_flow(f),
                Work::Deferred(d) => self.solve_deferred(d),
            }
        }
    }

    /// `mint` の法（`mod` が無ければ T0024）。
    fn mint_modulus(&mut self, p: Option<i128>, span: Span) -> Option<u32> {
        match p {
            Some(v) => Some(v as u32),
            None => match self.modulus {
                Some(m) => Some(m),
                None => {
                    self.error(
                        codes::NO_MOD,
                        span,
                        "`mod` を書かずに `mint` を使っている".into(),
                        "ファイルの先頭に `mod 998244353` のように法を書く",
                    );
                    None
                }
            },
        }
    }

    /// 型注釈を型変数にする（3.5）。
    fn ty_var(&mut self, t: &HirType) -> TyVar {
        let span = self.span(t.id);
        let s = match &t.kind {
            HirTypeKind::Int => Shape::Num(NumTy::Int),
            HirTypeKind::I128 => Shape::Num(NumTy::I128),
            HirTypeKind::Float => Shape::Num(NumTy::Float),
            HirTypeKind::F80 => Shape::Num(NumTy::F80),
            HirTypeKind::Bool => Shape::Bool,
            HirTypeKind::Char => Shape::Char,
            HirTypeKind::Str => Shape::Str,
            HirTypeKind::Range => Shape::Range,
            HirTypeKind::Mint(p) => match self.mint_modulus(*p, span) {
                Some(m) => Shape::Num(NumTy::Mint(m)),
                None => return self.err_var(),
            },
            HirTypeKind::Dmint(k) => Shape::Num(NumTy::Dmint(k.unwrap_or(0) as i32)),
            HirTypeKind::Vec(e) => Shape::Coll(crate::ty::CollTy::Vec, vec![self.ty_var(e)]),
            HirTypeKind::Tuple(ts) => Shape::Tuple(ts.iter().map(|t| self.ty_var(t)).collect()),
            HirTypeKind::Coll { kind, args } => {
                let k = crate::ty::CollTy::from_kw(*kind);
                if args.len() != k.arity() {
                    self.error(
                        codes::BAD_TYPE,
                        span,
                        format!(
                            "`{}` の型引数は {} 個（{} 個書いている）",
                            k.name(),
                            k.arity(),
                            args.len()
                        ),
                        "",
                    );
                    return self.err_var();
                }
                Shape::Coll(k, args.iter().map(|t| self.ty_var(t)).collect())
            }
            HirTypeKind::Struct(s, args) => {
                Shape::Struct(*s, args.iter().map(|t| self.ty_var(t)).collect())
            }
            HirTypeKind::Param(i, _) => return self.type_param(*i),
            HirTypeKind::Enum(e) => Shape::Enum(*e),
        };
        let v = self.known(s);
        self.data(v).origin = Some(span);
        v
    }
}
