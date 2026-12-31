//! HIR とシンボル表（全体 3 章・6.1、型推論 2.1）。
//!
//! AST から作り直した木で、識別子を [`SymbolId`] に置き換えてある。NodeId は AST の番号を
//! そのまま使い（落としたノードは欠番）、後の段階が作るノードは [`NodeIdGen`] から振る
//! （字句・構文 9.3）。各式には値の位置か文の位置かの印（型推論 5.3）を付ける。

use kpc_base::{Span, StrId, Sym};
pub use kpc_syntax::ast::{BinOp, CmpOp, CollKw, CompoundOp, NodeId, PassMode, RangeLit, UnOp};
pub use kpc_syntax::token::FmtSpec;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct SymbolId(pub u32);

impl SymbolId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

macro_rules! id_type {
    ($($(#[$m:meta])* $name:ident),* $(,)?) => {$(
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
        pub struct $name(pub u32);

        impl $name {
            pub fn index(self) -> usize {
                self.0 as usize
            }
        }
    )*};
}

id_type!(
    /// 関数（最上位・ネストした関数・メソッド・演算子）。
    FnId,
    /// クロージャのリテラル。
    ClosureId,
    /// `testcases` の本体。
    TcId,
    StructId,
    EnumId,
    /// 利用者の `const`。
    ConstId,
);

/// シンボルが属する本体。関数と同じスコープになるもの（関数・クロージャ・`testcases`）と、
/// プログラムの根（本体の最上位・`gen`・`brute`）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Owner {
    /// 本体の最上位（`main()` になる部分）。
    Top,
    Fn(FnId),
    Closure(ClosureId),
    Testcases(TcId),
    Gen,
    Brute,
}

impl Owner {
    /// プログラムの根（最上位・gen・brute）か。
    pub fn is_root(self) -> bool {
        matches!(self, Owner::Top | Owner::Gen | Owner::Brute)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum SymbolKind {
    /// 本体の最上位の（ブロックの中でない）変数。`global` は関数・`testcases` から
    /// 参照されるか（全体 6.1 の 9）。
    TopVar {
        global: bool,
    },
    /// ローカル変数（関数・クロージャ・`testcases`・ブロック・gen/brute の中、
    /// match の束縛、内包表記の束縛を含む）。
    Local,
    /// 仮引数（関数・メソッドの `self`・クロージャ）。
    Param {
        mode: PassMode,
        index: u32,
    },
    Fn(FnId),
    /// `for` の束縛（`mutable` は `for mut`）。
    LoopVar {
        mutable: bool,
    },
    Const(ConstId),
    Struct(StructId),
    Enum(EnumId),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Symbol {
    pub name: Sym,
    pub kind: SymbolKind,
    /// 宣言の位置（最初に代入した名前の位置）。
    pub decl: Span,
    pub owner: Owner,
}

/// 名前解決の後の新しい NodeId を振る（字句・構文 9.3）。
#[derive(Clone, Debug)]
pub struct NodeIdGen {
    next: u32,
}

impl NodeIdGen {
    pub fn new(next: u32) -> NodeIdGen {
        NodeIdGen { next }
    }

    pub fn fresh(&mut self, spans: &mut Vec<Span>, span: Span) -> NodeId {
        let id = NodeId(self.next);
        self.next += 1;
        spans.push(span);
        debug_assert_eq!(spans.len(), self.next as usize);
        id
    }

    pub fn peek(&self) -> u32 {
        self.next
    }
}

/// ファイル先頭の設定（仕様書「ファイル先頭の設定」）。
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Settings {
    pub precision: Option<u32>,
    pub yes: Option<Vec<u8>>,
    pub no: Option<Vec<u8>>,
    pub interactive: bool,
    /// `mod` の値（1〜2^31−1 を確かめた後）。
    pub modulus: Option<i128>,
    /// `@stack` の MiB。
    pub stack: Option<u32>,
    /// `@seed` の値。
    pub seed: Option<u64>,
}

pub struct Hir {
    pub symbols: Vec<Symbol>,
    /// 変換器が作った、ソースに名前の無い仮引数（`|(i, x)|`・`a.map(f)`）。エディタには出さない。
    pub hidden: std::collections::BTreeSet<SymbolId>,
    pub fns: Vec<HirFn>,
    pub closures: Vec<HirClosure>,
    pub testcases: Vec<HirTestcases>,
    pub structs: Vec<HirStruct>,
    pub enums: Vec<HirEnum>,
    pub consts: Vec<HirConst>,
    /// 本体の最上位の文（関数などの定義を除く。書かれた順。`testcases` と `const` の
    /// 位置も文として入る）。
    pub top: Vec<HirStmt>,
    /// `gen` / `brute` の本体（無ければ None）。
    pub gen_body: Option<HirBlock>,
    pub brute_body: Option<HirBlock>,
    /// 利用者の `fn main`（最上位の関数）。
    pub user_main: Option<FnId>,
    pub settings: Settings,
    /// NodeId → 位置。AST の表の続きに、後の段階が作ったノードの行を足す。
    pub spans: Vec<Span>,
    pub ids: NodeIdGen,
}

impl Hir {
    /// 単相化のキーに入る仮引数か。`self` は、型引数のある構造体のメソッドのときだけ入る。
    pub fn is_key_param(&self, f: &HirFn, p: &HirParam) -> bool {
        if !p.is_self {
            return p.ty.is_none();
        }
        matches!(f.method, Some((MethodOf::Struct(s), _))
            if !self.structs[s.index()].params.is_empty())
    }

    pub fn span(&self, id: NodeId) -> Span {
        self.spans[id.index()]
    }

    pub fn sym(&self, id: SymbolId) -> &Symbol {
        &self.symbols[id.index()]
    }

    pub fn func(&self, id: FnId) -> &HirFn {
        &self.fns[id.index()]
    }

    pub fn closure(&self, id: ClosureId) -> &HirClosure {
        &self.closures[id.index()]
    }
}

/// ネストした関数・クロージャが外側から使うもの（全体 6.1 の 6）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Capture {
    Var(SymbolId),
    /// ブロックの中の memo fn のメモの入れ物（呼び出しと `f.clear()` が使う）。
    Memo(FnId),
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirMemo {
    /// ハッシュ版 `memo fn`。
    Hash,
    /// 配列版 `memo[N, M] fn`。大きさの式は定義に到達したときに評価する。
    Array(Vec<HirExpr>),
}

/// メソッド・演算子の印（impl の中の関数）。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MethodOf {
    Struct(StructId),
    Enum(EnumId),
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirFn {
    pub id: NodeId,
    pub sym: SymbolId,
    pub name: Sym,
    /// 名前の位置。
    pub name_span: Span,
    pub params: Vec<HirParam>,
    pub ret: Option<HirType>,
    pub body: HirBlock,
    /// ネストした関数なら、定義した本体（関数・クロージャ・testcases・最上位のブロック）。
    /// 最上位の関数・メソッドは None。
    pub parent: Option<Owner>,
    pub memo: Option<HirMemo>,
    /// impl の中の関数なら型と、演算子なら演算子（`neg` は単項の `-`）。
    pub method: Option<(MethodOf, Option<OverloadOp>)>,
    /// 外側から使うもの（呼び出し先のキャプチャも合わせた不動点。SymbolId の順）。
    pub captures: Vec<Capture>,
}

/// 演算子オーバーロード（仕様書「構造体・列挙型・演算子オーバーロード」）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum OverloadOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Lt,
    Neg,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirClosure {
    pub id: NodeId,
    pub params: Vec<HirParam>,
    pub body: Box<HirExpr>,
    /// クロージャのリテラルを書いた本体。
    pub parent: Owner,
    pub captures: Vec<Capture>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirTestcases {
    pub id: NodeId,
    /// `testcases(n)` の n。無ければ入力から T を読む。
    pub count: Option<HirExpr>,
    pub body: HirBlock,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirStruct {
    pub id: NodeId,
    pub sym: SymbolId,
    pub name: Sym,
    /// 型引数の名前（`struct Node<T>`）。
    pub params: Vec<Sym>,
    pub fields: Vec<HirField>,
    /// impl のメソッドと演算子（書かれた順）。
    pub methods: Vec<FnId>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirField {
    pub id: NodeId,
    pub name: Sym,
    pub ty: HirType,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirEnum {
    pub id: NodeId,
    pub sym: SymbolId,
    pub name: Sym,
    /// 列挙子の名前と位置（宣言順。番号は添字）。
    pub variants: Vec<(Sym, Span)>,
    pub methods: Vec<FnId>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirConst {
    pub id: NodeId,
    pub sym: SymbolId,
    pub name: Sym,
    pub ty: Option<HirType>,
    pub value: HirExpr,
    /// 整数の定数なら評価した値（符号付き 128bit。全体 6.1 の 10）。
    pub int_value: Option<i128>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirParam {
    pub id: NodeId,
    pub sym: SymbolId,
    pub mode: PassMode,
    pub ty: Option<HirType>,
    /// 既定値の式（変数を参照しないことを確かめてある。未決事項 11）。
    pub default: Option<HirExpr>,
    /// メソッドの `self`。
    pub is_self: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirType {
    pub id: NodeId,
    pub kind: HirTypeKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirTypeKind {
    Int,
    I128,
    Float,
    F80,
    Bool,
    Char,
    Str,
    Range,
    /// `mint<P>`。P は評価した値（省略は None で `mod` の値）。
    Mint(Option<i128>),
    /// `dmint<K>`。K は評価した値（省略は None で K = 0）。
    Dmint(Option<i128>),
    Vec(Box<HirType>),
    Tuple(Vec<HirType>),
    Coll {
        kind: CollKw,
        args: Vec<HirType>,
    },
    /// 構造体と型引数。
    Struct(StructId, Vec<HirType>),
    Enum(EnumId),
    /// 型引数の名前（構造体の何番目の型引数か）。フィールドと `impl` の中だけに現れる。
    Param(u32, Sym),
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirBlock {
    pub id: NodeId,
    pub stmts: Vec<HirStmt>,
    pub tail: Option<Box<HirExpr>>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirStmt {
    pub id: NodeId,
    pub kind: HirStmtKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirStmtKind {
    /// `x = e`・`a, b = e1, e2`・`let x = e`・`x: T = e`。型注釈は左辺全体の型
    /// （左辺が 2 つ以上ならタプル。`let a, b: (int, float) = 1, 2`）。
    Assign {
        lhs: Vec<HirPlace>,
        ty: Option<HirType>,
        rhs: Vec<HirExpr>,
    },
    Compound {
        op: kpc_syntax::ast::CompoundOp,
        lhs: HirPlace,
        rhs: HirExpr,
    },
    Read(Vec<HirReadItem>),
    Expr(HirExpr),
    /// `testcases` の位置（本体の最上位だけ）。
    Testcases(TcId),
    /// 利用者の `const` の定義の位置（本体の最上位だけ）。
    Const(ConstId),
    /// ネストした関数の定義の位置（memo の入れ物を作る・作り直す位置）。
    Fn(FnId),
    Watch(Vec<HirWatch>),
}

/// `watch x as tree` の 1 つ。`var` は意味検査を通れば必ず変数（`HirExprKind::Var`）。
#[derive(Clone, PartialEq, Debug)]
pub struct HirWatch {
    pub var: HirExpr,
    /// `as` の後の名前と位置。
    pub view: Option<(Sym, NodeId)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirReadItem {
    pub id: NodeId,
    pub place: HirPlace,
    pub ty: HirReadType,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirReadType {
    pub id: NodeId,
    pub kind: HirReadTypeKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirReadTypeKind {
    Int,
    Int1,
    I128,
    Float,
    F80,
    Str,
    Char,
    Line,
    Mint(Option<i128>),
    Dmint(Option<i128>),
    Tuple(Vec<HirReadType>),
    Array {
        elem: Box<HirReadType>,
        len: HirReadLen,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirReadLen {
    Expr(Box<HirExpr>),
    /// `[T; ..]`：入力の終わりまで。
    ToEof,
    /// `[T]`：先頭に長さが書いてある。
    Prefixed,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirPlace {
    pub id: NodeId,
    pub kind: HirPlaceKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirPlaceKind {
    /// `decl` はここで新しく宣言するか（全体 6.1 の 3）。
    Name {
        sym: SymbolId,
        decl: bool,
    },
    Index {
        base: Box<HirExpr>,
        index: Box<HirExpr>,
    },
    Field {
        base: Box<HirExpr>,
        name: Sym,
        name_span: Span,
    },
    TupleIndex {
        base: Box<HirExpr>,
        index: u32,
    },
    Tuple(Vec<HirPlace>),
    Wild,
}

/// 組み込み関数（プレリュードの名前。隠されていなければこれに解決する。型推論 9.2）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Builtin {
    Len,
    Max,
    Min,
    Sum,
    Sorted,
    Reversed,
    ArgMax,
    ArgMin,
    MaxByKey,
    MinByKey,
    Find,
    Fold,
    All,
    Any,
    Prefix,
    Compress,
    Rle,
    Popcount,
    Isqrt,
    BitLength,
    Ctz,
    Digits,
    FromDigits,
    Lis,
    Icbrt,
    IsPrime,
    Primes,
    Factorize,
    Divisors,
    NextPermutation,
    Comb,
    Perm,
    Mex,
    Transpose,
    RotateCw,
    RotateCcw,
    Prefix2d,
    Gcd,
    Lcm,
    /// `some(x)`：値の有る `option<T>`。
    Some,
    WrappingAdd,
    WrappingSub,
    WrappingMul,
    FloorDiv,
    CeilDiv,
    Rand,
    Shuffle,
    RandChoice,
    LowerBound,
    UpperBound,
    Chmin,
    Chmax,
    IsInf,
    Yesno,
    Print,
    Dbg,
    Utf8Chars,
    Floor,
    Ceil,
    Round,
    Abs,
    AbsDiff,
    Sqrt,
    Pow,
    Sin,
    Cos,
    Atan2,
    Log,
    Log2,
    Log10,
    Exp,
    Tan,
    Asin,
    Acos,
    Atan,
    Hypot,
    Adj,
    Bfs,
    Toposort,
    Dijkstra,
    Enumerate,
    Zip,
    Combinations,
    Permutations,
    Product,
    Subsets,
    Windows,
    Pairwise,
    /// `adj4(g, i, j)`・`adj8(g, i, j)`：グリッドの隣のマス。
    Adj4,
    Adj8,
    Segtree,
    LazySegtree,
    IntervalSet,
    RollingHash,
    Dsu,
    Fenwick,
    SccGraph,
    MaxFlow,
    McfGraph,
    TwoSat,
    Convolution,
    SuffixArray,
    LcpArray,
    ZAlgorithm,
    PowMod,
    InvMod,
    FloorSum,
    Crt,
}

impl Builtin {
    pub const ALL: &[(&str, Builtin)] = &[
        ("len", Builtin::Len),
        ("max", Builtin::Max),
        ("min", Builtin::Min),
        ("sum", Builtin::Sum),
        ("sorted", Builtin::Sorted),
        ("reversed", Builtin::Reversed),
        ("argmax", Builtin::ArgMax),
        ("argmin", Builtin::ArgMin),
        ("max_by_key", Builtin::MaxByKey),
        ("min_by_key", Builtin::MinByKey),
        ("find", Builtin::Find),
        ("fold", Builtin::Fold),
        ("all", Builtin::All),
        ("any", Builtin::Any),
        ("prefix", Builtin::Prefix),
        ("compress", Builtin::Compress),
        ("rle", Builtin::Rle),
        ("popcount", Builtin::Popcount),
        ("isqrt", Builtin::Isqrt),
        ("bit_length", Builtin::BitLength),
        ("ctz", Builtin::Ctz),
        ("digits", Builtin::Digits),
        ("from_digits", Builtin::FromDigits),
        ("lis", Builtin::Lis),
        ("icbrt", Builtin::Icbrt),
        ("is_prime", Builtin::IsPrime),
        ("primes", Builtin::Primes),
        ("factorize", Builtin::Factorize),
        ("divisors", Builtin::Divisors),
        ("next_permutation", Builtin::NextPermutation),
        ("mex", Builtin::Mex),
        ("comb", Builtin::Comb),
        ("perm", Builtin::Perm),
        ("transpose", Builtin::Transpose),
        ("rotate_cw", Builtin::RotateCw),
        ("rotate_ccw", Builtin::RotateCcw),
        ("prefix2d", Builtin::Prefix2d),
        ("gcd", Builtin::Gcd),
        ("lcm", Builtin::Lcm),
        ("some", Builtin::Some),
        ("wrapping_add", Builtin::WrappingAdd),
        ("wrapping_sub", Builtin::WrappingSub),
        ("wrapping_mul", Builtin::WrappingMul),
        ("floor_div", Builtin::FloorDiv),
        ("ceil_div", Builtin::CeilDiv),
        ("rand", Builtin::Rand),
        ("shuffle", Builtin::Shuffle),
        ("rand_choice", Builtin::RandChoice),
        ("lower_bound", Builtin::LowerBound),
        ("upper_bound", Builtin::UpperBound),
        ("chmin", Builtin::Chmin),
        ("chmax", Builtin::Chmax),
        ("is_inf", Builtin::IsInf),
        ("yesno", Builtin::Yesno),
        ("print", Builtin::Print),
        ("dbg", Builtin::Dbg),
        ("utf8_chars", Builtin::Utf8Chars),
        ("floor", Builtin::Floor),
        ("ceil", Builtin::Ceil),
        ("round", Builtin::Round),
        ("abs", Builtin::Abs),
        ("abs_diff", Builtin::AbsDiff),
        ("sqrt", Builtin::Sqrt),
        ("pow", Builtin::Pow),
        ("sin", Builtin::Sin),
        ("cos", Builtin::Cos),
        ("atan2", Builtin::Atan2),
        ("log", Builtin::Log),
        ("log2", Builtin::Log2),
        ("log10", Builtin::Log10),
        ("exp", Builtin::Exp),
        ("tan", Builtin::Tan),
        ("asin", Builtin::Asin),
        ("acos", Builtin::Acos),
        ("atan", Builtin::Atan),
        ("hypot", Builtin::Hypot),
        ("adj", Builtin::Adj),
        ("bfs", Builtin::Bfs),
        ("toposort", Builtin::Toposort),
        ("dijkstra", Builtin::Dijkstra),
        ("enumerate", Builtin::Enumerate),
        ("zip", Builtin::Zip),
        ("combinations", Builtin::Combinations),
        ("permutations", Builtin::Permutations),
        ("product", Builtin::Product),
        ("subsets", Builtin::Subsets),
        ("windows", Builtin::Windows),
        ("pairwise", Builtin::Pairwise),
        ("adj4", Builtin::Adj4),
        ("adj8", Builtin::Adj8),
        ("segtree", Builtin::Segtree),
        ("lazy_segtree", Builtin::LazySegtree),
        ("interval_set", Builtin::IntervalSet),
        ("rolling_hash", Builtin::RollingHash),
        ("dsu", Builtin::Dsu),
        ("fenwick", Builtin::Fenwick),
        ("scc_graph", Builtin::SccGraph),
        ("max_flow", Builtin::MaxFlow),
        ("mcf_graph", Builtin::McfGraph),
        ("two_sat", Builtin::TwoSat),
        ("convolution", Builtin::Convolution),
        ("suffix_array", Builtin::SuffixArray),
        ("lcp_array", Builtin::LcpArray),
        ("z_algorithm", Builtin::ZAlgorithm),
        ("pow_mod", Builtin::PowMod),
        ("inv_mod", Builtin::InvMod),
        ("floor_sum", Builtin::FloorSum),
        ("crt", Builtin::Crt),
    ];

    pub fn from_name(s: &str) -> Option<Builtin> {
        Builtin::ALL.iter().find(|(n, _)| *n == s).map(|(_, b)| *b)
    }

    /// `sum(e for x in a)` のように、`[ ]` の無い内包表記を受け取れるか（要素を順に見て 1 つの値にする）。
    pub fn folds(self) -> bool {
        matches!(
            self,
            Builtin::Sum | Builtin::Max | Builtin::Min | Builtin::Any | Builtin::All
        )
    }

    /// `for` と内包表記の回す値の位置だけで使えるもの（型推論 5.6）。
    pub fn iter_only(self) -> bool {
        matches!(
            self,
            Builtin::Enumerate
                | Builtin::Zip
                | Builtin::Combinations
                | Builtin::Permutations
                | Builtin::Product
                | Builtin::Subsets
                | Builtin::Windows
                | Builtin::Pairwise
                | Builtin::Adj4
                | Builtin::Adj8
        )
    }

    pub fn name(self) -> &'static str {
        Builtin::ALL.iter().find(|(_, b)| *b == self).unwrap().0
    }
}

/// 組み込みのメソッドの名前（型推論 9.3・9.4。メソッドの形で呼べる組み込み関数は含まない）。
pub const METHOD_NAMES: &[&str] = &[
    "push",
    "pop",
    "top",
    "sort",
    "rev",
    "dedup",
    "sort_by_key",
    "sorted_by_key",
    "sort_by_arg",
    "sorted_by_arg",
    "is_some",
    "is_none",
    "map",
    "push_front",
    "push_back",
    "pop_front",
    "pop_back",
    "insert",
    "remove",
    "remove_one",
    "remove_all",
    "ge",
    "gt",
    "le",
    "lt",
    "min",
    "max",
    "count",
    "rank",
    "kth",
    "get",
    "step",
    "val",
    "inv",
    "set",
    "prod",
    "all_prod",
    "apply",
    "max_right",
    "min_left",
    "covered",
    "covered_len",
    "mex",
    "lcp",
    "merge",
    "same",
    "leader",
    "size",
    "groups",
    "add",
    "sum",
    "add_edge",
    "scc",
    "flow",
    "add_clause",
    "satisfiable",
    "answer",
    "starts_with",
    "ends_with",
    "split",
    "replace",
    "upper",
    "lower",
    "join",
    "is_digit",
    "is_alpha",
    "is_upper",
    "is_lower",
    "remove_at",
    "index",
    "extend",
    "bit",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum BuiltinConst {
    Inf,
    IntMin,
    IntMax,
    I128Min,
    I128Max,
    /// 円周率（`float` か `f80`）。
    Pi,
    /// ネイピア数（`float` か `f80`）。
    E,
    /// 4 方向の差（上から時計回り）。`[(int, int)]`。
    Dir4,
    /// 8 方向の差（上から時計回り）。`[(int, int)]`。
    Dir8,
    /// 値の無い `option<T>`。
    Nothing,
}

impl BuiltinConst {
    /// 名前と定数の一覧（補完などで使う）。
    pub const ALL: &[(&str, BuiltinConst)] = &[
        ("INF", BuiltinConst::Inf),
        ("INT_MIN", BuiltinConst::IntMin),
        ("INT_MAX", BuiltinConst::IntMax),
        ("I128_MIN", BuiltinConst::I128Min),
        ("I128_MAX", BuiltinConst::I128Max),
        ("PI", BuiltinConst::Pi),
        ("E", BuiltinConst::E),
        ("DIR4", BuiltinConst::Dir4),
        ("DIR8", BuiltinConst::Dir8),
        ("none", BuiltinConst::Nothing),
    ];

    pub fn from_name(s: &str) -> Option<BuiltinConst> {
        Self::ALL.iter().find(|(n, _)| *n == s).map(|(_, c)| *c)
    }

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(_, c)| *c == self).unwrap().0
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Callee {
    User(FnId),
    Builtin(Builtin),
    /// 構造体の生成 `P(1, 2)`（フィールド順）。
    Struct(StructId),
    /// 型名の呼び出し `int(x)`・`mint(x)`・`mint<P>(x)`。
    TypeConv(HirType),
    /// 変数に入ったクロージャの呼び出し。
    Var(SymbolId),
    /// `dmint<K>::set_mod(m)`。
    SetMod(Option<i128>),
    /// 式の値の呼び出し（クロージャの配列の要素 `fs[i](x)` など）。
    Expr(Box<HirExpr>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirArg {
    pub name: Option<(Sym, Span)>,
    pub value: HirExpr,
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirFStrPart {
    Text(StrId),
    Expr(HirExpr, Option<FmtSpec>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirPat {
    pub id: NodeId,
    pub kind: HirPatKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirPatKind {
    Int(i128),
    Char(u8),
    Str(StrId),
    Bool(bool),
    Range {
        lo: RangeLit,
        hi: RangeLit,
        inclusive: bool,
    },
    Tuple(Vec<HirPat>),
    Variant {
        enum_id: EnumId,
        index: u32,
    },
    /// 変数への束縛（`|` の各候補で同じシンボルを使う）。
    Bind(SymbolId),
    Wild,
    Or(Vec<HirPat>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirArm {
    pub id: NodeId,
    pub pat: HirPat,
    pub guard: Option<HirExpr>,
    /// 分岐の本体。代入と複合代入はここでブロックに畳む（全体 6.1）。
    pub body: HirExpr,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirForPat {
    pub id: NodeId,
    pub kind: HirForPatKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirForPatKind {
    Bind(SymbolId),
    Wild,
    Tuple(Vec<HirForPat>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirCompClause {
    pub id: NodeId,
    pub pat: HirForPat,
    pub iter: HirExpr,
    pub conds: Vec<HirExpr>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirExpr {
    pub id: NodeId,
    pub kind: HirExprKind,
    /// 値の位置か（型推論 5.3）。false なら文の位置で、値は捨てる。
    pub value: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum HirExprKind {
    /// 整数リテラル。単項 `-` の直下のリテラルは畳み込んで `neg` にする（型推論 5.1）。
    Int {
        mag: u128,
        neg: bool,
    },
    /// 浮動小数点リテラル（綴りのまま）。単項 `-` の直下は畳み込む。
    Float {
        spelling: Sym,
        neg: bool,
    },
    Bool(bool),
    Char(u8),
    Str(StrId),
    FStr(Vec<HirFStrPart>),
    Var(SymbolId),
    /// 組み込み定数。`-INF` は畳み込んで `neg` にする。
    Const {
        which: BuiltinConst,
        neg: bool,
    },
    Unary {
        op: UnOp,
        expr: Box<HirExpr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<HirExpr>,
        rhs: Box<HirExpr>,
    },
    ChainCompare {
        terms: Vec<HirExpr>,
        ops: Vec<CmpOp>,
    },
    Range {
        lo: Box<HirExpr>,
        hi: Box<HirExpr>,
        inclusive: bool,
    },
    Call {
        callee: Callee,
        args: Vec<HirArg>,
    },
    Paren(Box<HirExpr>),
    If {
        cond: Box<HirExpr>,
        then: HirBlock,
        els: Option<Box<HirExpr>>,
    },
    Block(HirBlock),
    While {
        cond: Box<HirExpr>,
        body: HirBlock,
    },
    For {
        pat: HirForPat,
        iter: Box<HirExpr>,
        body: HirBlock,
    },
    /// `target` は抜けるループの式の NodeId。値は `loop` だけ。
    Break {
        target: NodeId,
        value: Option<Box<HirExpr>>,
    },
    Continue {
        target: NodeId,
    },
    Return(Option<Box<HirExpr>>),
    Loop {
        body: HirBlock,
    },
    Match {
        scrut: Box<HirExpr>,
        arms: Vec<HirArm>,
    },
    /// 列挙子 `Dir::U`。
    Variant {
        enum_id: EnumId,
        index: u32,
    },
    /// 添字の中の `^k`（末尾から k 番目）。
    FromEnd(Box<HirExpr>),
    Index {
        base: Box<HirExpr>,
        index: Box<HirExpr>,
    },
    Slice {
        base: Box<HirExpr>,
        lo: Option<Box<HirExpr>>,
        hi: Option<Box<HirExpr>>,
        inclusive: bool,
    },
    Field {
        base: Box<HirExpr>,
        name: Sym,
        name_span: Span,
    },
    TupleIndex {
        base: Box<HirExpr>,
        index: u32,
    },
    /// メソッド呼び出し。受け手の型が要るので型推論が解く（型推論 2.1）。
    MethodCall {
        recv: Box<HirExpr>,
        name: Sym,
        name_span: Span,
        args: Vec<HirArg>,
    },
    /// memo fn のメモを消す `f.clear()`。
    MemoClear(FnId),
    Tuple(Vec<HirExpr>),
    Array(Vec<HirExpr>),
    Repeat {
        elem: Box<HirExpr>,
        count: Box<HirExpr>,
    },
    Comprehension {
        elem: Box<HirExpr>,
        clauses: Vec<HirCompClause>,
        /// `sum(e for x in a)` のように `[ ]` なしで書いたか。配列を作らずに集計する。
        bare: bool,
    },
    Collection {
        kind: CollKw,
        args: Vec<HirType>,
        elems: Vec<HirExpr>,
    },
    MapLit {
        kind: CollKw,
        args: Vec<HirType>,
        entries: Vec<(HirExpr, HirExpr)>,
    },
    /// `P { x: 1, y: 2 }`。フィールドは書かれた順。
    StructLit {
        struct_id: StructId,
        fields: Vec<(Sym, Span, HirExpr)>,
    },
    Closure(ClosureId),
    /// 組み込みの `adj` の引数に書いた `directed` / `undirected`（全体 6.1 の 2）。
    AdjMode {
        directed: bool,
    },
}
