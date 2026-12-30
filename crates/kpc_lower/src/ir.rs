//! C++ IR（C++出力 3.3）。名前はすべて確定した C++ の識別子として持ち、文字列化は
//! 9 章の順に書き出すだけで、名前も型も決め直さない。

use kpc_base::Span;

/// 出力のモード（C++出力 9.2）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Debug,
    Submit,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CType {
    I64,
    I128,
    F64,
    F80,
    Bool,
    Char,
    /// `unsigned char`（`char` を読むところに挟む。C++出力 4.2）。
    UChar,
    Str,
    Range,
    /// `atcoder::static_modint<P>`。
    Mint(u32),
    /// `atcoder::dynamic_modint<K>`。
    Dmint(i32),
    Pair(Box<CType>, Box<CType>),
    Tuple(Vec<CType>),
    Vec(Box<CType>),
    Void,
    /// 名前で書く型（構造体・クロージャ・生成した比較の関数オブジェクトなど）。
    Named(String),
}

impl CType {
    /// C++ の型名（C++出力 4.1）。
    pub fn cpp(&self) -> String {
        match self {
            CType::I64 => "i64".into(),
            CType::I128 => "i128".into(),
            CType::F64 => "double".into(),
            CType::F80 => "long double".into(),
            CType::Bool => "bool".into(),
            CType::Char => "char".into(),
            CType::UChar => "unsigned char".into(),
            CType::Str => "std::string".into(),
            CType::Range => "kp_range".into(),
            CType::Mint(p) => format!("atcoder::static_modint<{p}>"),
            CType::Dmint(k) => format!("atcoder::dynamic_modint<{k}>"),
            CType::Pair(a, b) => format!("std::pair<{}, {}>", a.cpp(), b.cpp()),
            CType::Tuple(ts) => {
                let v: Vec<String> = ts.iter().map(CType::cpp).collect();
                format!("std::tuple<{}>", v.join(", "))
            }
            CType::Vec(e) => format!("std::vector<{}>", e.cpp()),
            CType::Void => "void".into(),
            CType::Named(n) => n.clone(),
        }
    }

    /// 値でコピーしてよい小さな型か（C++出力 6.1 の一時変数の型）。
    pub fn is_small(&self) -> bool {
        match self {
            CType::I64
            | CType::I128
            | CType::F64
            | CType::F80
            | CType::Bool
            | CType::Char
            | CType::Mint(_)
            | CType::Dmint(_)
            | CType::Range => true,
            CType::Pair(a, b) => a.is_small() && b.is_small(),
            CType::Tuple(ts) => ts.iter().all(CType::is_small),
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum CLit {
    Int(i64),
    /// 64bit に収まらない i128。`kp_i128(hi, lo)` で書く。
    I128 {
        hi: u64,
        lo: u64,
    },
    /// 浮動小数点は綴りのまま。
    F64(String),
    F80(String),
    Bool(bool),
    Char(u8),
    Str(Vec<u8>),
    /// `kp_INF_i64` などの名前の定数。
    Named(String),
}

/// 実行時エラーの位置（`kp_span{行, 列}`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub enum CExpr {
    Lit(CLit),
    Var(String),
    /// `std::get<i>(e)`・`e.first` など。
    Get(Box<CExpr>, u32),
    Index(Box<CExpr>, Box<CExpr>),
    Unary(&'static str, Box<CExpr>),
    Binary(&'static str, Box<CExpr>, Box<CExpr>),
    Cond(Box<CExpr>, Box<CExpr>, Box<CExpr>),
    Cast(CType, Box<CExpr>),
    /// 関数の呼び出し。`pos` があれば両モードにある補助関数で、デバッグ用は名前に `_c` を付けて
    /// 最後の引数に位置を渡す（C++出力 3.4 の「補助関数の名前」）。段階 C が `None` にする。
    Call {
        f: String,
        targs: Vec<CType>,
        args: Vec<CExpr>,
        pos: Option<Pos>,
    },
    /// 式の検査ノード：デバッグ用は `f(args..., 位置)`、提出用は `inner`。`args` は純粋な式だけ。
    /// `inner` は `args` の式を [`CExpr::Arg`] で指す（写しを持つと、入れ子のたびに木が 2 倍になる）。
    Check {
        f: String,
        inner: Box<CExpr>,
        args: Vec<CExpr>,
        pos: Pos,
    },
    /// 検査ノードの `inner` の中だけに置く、`args` の i 番目の式。同じ番号は 1 回だけ使う。
    /// 段階 C が中身に置き換える。
    Arg(usize),
    /// `recv.name(args)`
    MethodCall {
        recv: Box<CExpr>,
        name: String,
        args: Vec<CExpr>,
    },
    /// `std::numeric_limits<double>::infinity()` のような名前をそのまま書く式。
    Raw(String),
    /// 波括弧の初期化 `T{a, b}`（要素は左から右に評価される）。
    Init {
        ty: CType,
        elems: Vec<CExpr>,
    },
    /// 丸括弧の構築 `T(a, b)`（`std::vector<T>(n, x)` など）。
    Construct {
        ty: CType,
        args: Vec<CExpr>,
    },
    /// メンバー `e.first`・`e.u_x`。
    Member(Box<CExpr>, String),
    /// クロージャの値を作る `kp_clos_1{&u_k, &u_cnt, true}`（7.1）。最後の `true`（`kp_init`）は
    /// デバッグ用だけ文字列化が足す。
    ClosureNew {
        ty: CType,
        ptrs: Vec<CExpr>,
    },
    /// 関数オブジェクトの呼び出し `u_f(x)`（クロージャの値の呼び出し。6.9）。
    Invoke {
        callee: Box<CExpr>,
        args: Vec<CExpr>,
    },
}

impl CExpr {
    pub fn var(s: impl Into<String>) -> CExpr {
        CExpr::Var(s.into())
    }

    pub fn call(f: impl Into<String>, args: Vec<CExpr>) -> CExpr {
        CExpr::Call {
            f: f.into(),
            targs: Vec::new(),
            args,
            pos: None,
        }
    }

    /// 純粋か（副作用が無く、何回評価しても結果が同じか。C++出力 3.3）。
    /// 検査ノードは失敗したら止まるだけなので純粋として扱う。
    pub fn is_pure(&self) -> bool {
        match self {
            CExpr::Lit(_) | CExpr::Var(_) | CExpr::Raw(_) | CExpr::Arg(_) => true,
            CExpr::Get(e, _) | CExpr::Unary(_, e) | CExpr::Cast(_, e) | CExpr::Member(e, _) => {
                e.is_pure()
            }
            CExpr::Init { elems, .. } => elems.iter().all(CExpr::is_pure),
            CExpr::Construct { args, .. } => args.iter().all(CExpr::is_pure),
            CExpr::ClosureNew { ptrs, .. } => ptrs.iter().all(CExpr::is_pure),
            CExpr::Invoke { .. } => false,
            CExpr::Index(a, b) | CExpr::Binary(_, a, b) => a.is_pure() && b.is_pure(),
            CExpr::Cond(a, b, c) => a.is_pure() && b.is_pure() && c.is_pure(),
            CExpr::Check { args, inner, .. } => args.iter().all(CExpr::is_pure) && inner.is_pure(),
            CExpr::Call { f, args, .. } => {
                PURE_HELPERS.iter().any(|p| f.starts_with(p)) && args.iter().all(CExpr::is_pure)
            }
            CExpr::MethodCall { recv, name, args } => {
                PURE_METHODS.contains(&name.as_str())
                    && recv.is_pure()
                    && args.iter().all(CExpr::is_pure)
            }
        }
    }
}

/// 純粋な補助関数（数値の計算だけをするもの）の名前の接頭辞。
const PURE_HELPERS: &[&str] = &[
    "const_cast<",
    "kp_idx",
    "kp_len",
    "kp_to_",
    "kp_ipow_",
    "kp_floor_div_",
    "kp_ceil_div_",
    "kp_mod_floor_",
    "kp_range_excl",
    "kp_range_incl",
    "kp_range_rev",
    "kp_range_step",
    "kp_range_contains",
    "kp_range_len",
    "kp_range_lo",
    "kp_range_hi",
    "kp_range_at",
    "kp_range_sum",
    "kp_is_inf_",
    "kp_gcd_",
    "kp_lcm_",
    "kp_popcount_",
    "kp_abs_",
    "kp_char_is_",
    "kp_isqrt_",
    "kp_icbrt_",
    "kp_bit_",
    "kp_ctz_",
    "kp_is_prime",
    "kp_map_cref",
    "kp_i128",
];

/// 純粋なメソッド。
const PURE_METHODS: &[&str] = &["empty", "size", "back", "front"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RefKind {
    Value,
    ConstRef,
    Ref,
}

#[derive(Clone, PartialEq, Debug)]
pub enum CStmt {
    Decl {
        ty: CType,
        name: String,
        init: Option<CExpr>,
        /// `const` を付けるか。
        konst: bool,
    },
    Expr(CExpr),
    If {
        cond: CExpr,
        then: Vec<CStmt>,
        els: Vec<CStmt>,
    },
    While {
        cond: CExpr,
        body: Vec<CStmt>,
    },
    /// 範囲 for `for (const T& x : iter) { body }`（型は明示する）。
    RangeFor {
        ty: CType,
        kind: RefKind,
        var: String,
        iter: CExpr,
        body: Vec<CStmt>,
    },
    /// `for (init; cond; step) { body }`
    For {
        init: Box<CStmt>,
        cond: CExpr,
        step: CExpr,
        body: Vec<CStmt>,
    },
    Block(Vec<CStmt>),
    Break,
    Continue,
    Goto(String),
    /// `label:;`
    Label(String),
    Return(Option<CExpr>),
    /// 値を返す関数の末尾に届かない位置（デバッグ用は `kp_unreachable(位置)`、提出用は
    /// `__builtin_unreachable()`）。
    Unreachable(Pos),
    /// 元の位置（文字列化がデバッグ用のときだけ `#line` にする。C++出力 3.2）。
    Line(Span),
    /// `else if` の元の位置。文ではないので、`Line` と違って実行回数や変数の移り変わりには数えない。
    ElseIfAt(Span),
    /// 文の検査ノード（`dbg` など）：デバッグ用は中の文をブロックにして出し、段階 C が空にする。
    DebugOnly(Vec<CStmt>),
    /// 関数の先頭の再帰の深さの検査 `kp_depth_guard kp_dg(位置);`（文の検査ノード。段階 C が消す）。
    DepthGuard(Pos),
    /// このブロックの終わりまで、番地の入れ物の長さを変えさせない（デバッグ用だけ）。
    LockGuard(Vec<CExpr>, Pos),
    /// `kp_lock_end` まで、番地の入れ物の長さを変えさせない（デバッグ用だけ）。
    LockBegin(Vec<CExpr>, Pos),
}

#[derive(Clone, PartialEq, Debug)]
pub struct CParam {
    pub ty: CType,
    pub kind: RefKind,
    pub name: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct CFunc {
    pub name: String,
    pub ret: CType,
    pub params: Vec<CParam>,
    pub body: Vec<CStmt>,
    /// 定義の元の位置（`#line` 用）。
    pub span: Span,
}

/// 構造体の定義（フィールドだけ。3.1 の A.2）。
#[derive(Clone, PartialEq, Debug)]
pub struct CStruct {
    pub name: String,
    pub fields: Vec<(CType, String)>,
}

/// 列挙型の定義（`enum class … : int`）。
#[derive(Clone, PartialEq, Debug)]
pub struct CEnum {
    pub name: String,
    pub variants: Vec<String>,
}

/// クロージャの構造体（7.1）：キャプチャごとのポインタのメンバーと `operator()`。
/// `op.name` は `kp_clos_1::operator()` の形。`kp_init` はデバッグ用だけ文字列化が足す。
#[derive(Clone, PartialEq, Debug)]
pub struct CClosure {
    pub name: String,
    /// （ポインタの型, 名前）。
    pub members: Vec<(CType, String)>,
    pub op: CFunc,
}

/// 定数（9 段目。7.5）。`init` が無ければ既定値で宣言し、`main()` の定義の位置で代入する。
#[derive(Clone, PartialEq, Debug)]
pub struct CConst {
    pub ty: CType,
    pub name: String,
    pub init: Option<CExpr>,
    /// 整数の定数（`constexpr`）。
    pub constexpr: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct CGlobal {
    pub ty: CType,
    pub name: String,
}

/// 固定のランタイム断片の ID（C++出力 8.1）。並びが出力の順の基準（依存される方が先）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum RuntimeId {
    Core,
    Fail,
    Inf,
    Div,
    Ovf,
    Pow,
    Conv,
    Num,
    Math,
    Dir,
    Nt,
    Range,
    Idx,
    Coll,
    Ordmset,
    Builtin,
    Agg,
    Text,
    Rng,
    Hash,
    Interval,
    Rhash,
    Memo,
    Clos,
    Lock,
    Less,
    Nan,
    Graph,
    In,
    Out,
    Iter,
    Adj,
    Modint,
    Comb,
    Acl,
    Dbg,
    Depth,
    Stack,
}

impl RuntimeId {
    pub const ALL: [RuntimeId; 38] = [
        RuntimeId::Core,
        RuntimeId::Fail,
        RuntimeId::Inf,
        RuntimeId::Div,
        RuntimeId::Ovf,
        RuntimeId::Pow,
        RuntimeId::Conv,
        RuntimeId::Num,
        RuntimeId::Math,
        RuntimeId::Dir,
        RuntimeId::Nt,
        RuntimeId::Range,
        RuntimeId::Idx,
        RuntimeId::Coll,
        RuntimeId::Ordmset,
        RuntimeId::Builtin,
        RuntimeId::Agg,
        RuntimeId::Text,
        RuntimeId::Rng,
        RuntimeId::Hash,
        RuntimeId::Interval,
        RuntimeId::Rhash,
        RuntimeId::Memo,
        RuntimeId::Clos,
        RuntimeId::Lock,
        RuntimeId::Less,
        RuntimeId::Nan,
        RuntimeId::Graph,
        RuntimeId::In,
        RuntimeId::Out,
        RuntimeId::Iter,
        RuntimeId::Adj,
        RuntimeId::Modint,
        RuntimeId::Comb,
        RuntimeId::Acl,
        RuntimeId::Dbg,
        RuntimeId::Depth,
        RuntimeId::Stack,
    ];

    /// 依存（両方の本体の依存、デバッグ用の本体だけの依存）。8.1 の表。
    pub fn deps(self) -> (&'static [RuntimeId], &'static [RuntimeId]) {
        use RuntimeId::*;
        match self {
            Core => (&[], &[]),
            Ordmset => (&[Core], &[]),
            Fail => (&[Core], &[]),
            Inf => (&[Core], &[]),
            Div => (&[Core], &[Fail]),
            Ovf => (&[Fail], &[]),
            Pow => (&[Core], &[Fail]),
            Conv => (&[Fail], &[]),
            Num => (&[Core], &[Fail]),
            Math => (&[Fail], &[]),
            Dir => (&[Core], &[]),
            Nt => (&[Core], &[Fail]),
            Range => (&[Core], &[Fail]),
            Idx => (&[Range], &[Fail]),
            Coll => (&[Core], &[Fail]),
            Builtin => (&[Coll], &[Fail]),
            Agg => (&[Core], &[Builtin]),
            Text => (&[Core], &[Fail]),
            Rng => (&[Core], &[Fail]),
            Hash => (&[Core], &[]),
            Interval => (&[Core], &[Fail]),
            Rhash => (&[Core, Hash], &[Fail]),
            Memo => (&[Core], &[Fail]),
            Clos => (&[Fail], &[]),
            Lock => (&[Fail], &[]),
            Less => (&[Fail], &[]),
            Nan => (&[Fail], &[]),
            Graph => (&[Coll, Inf], &[Fail]),
            In => (&[Core], &[Fail]),
            Out => (&[Core], &[]),
            Iter => (&[Range, Idx], &[Fail]),
            Adj => (&[Core], &[]),
            Modint => (&[Out, In], &[Fail]),
            Comb => (&[Modint], &[Fail]),
            Acl => (&[Core], &[Fail, Conv]),
            Dbg => (&[Fail, Out], &[]),
            Depth => (&[Fail], &[]),
            Stack => (&[Core], &[]),
        }
    }

    /// デバッグ用だけの断片か（提出用では呼ばれないので出さない）。
    pub fn debug_only(self) -> bool {
        matches!(
            self,
            RuntimeId::Ovf
                | RuntimeId::Conv
                | RuntimeId::Math
                | RuntimeId::Clos
                | RuntimeId::Lock
                | RuntimeId::Less
                | RuntimeId::Nan
                | RuntimeId::Dbg
                | RuntimeId::Depth
        )
    }
}

/// ファイル先頭の設定の定数（9.1 の 2 段目）。
#[derive(Clone, PartialEq, Debug)]
pub struct CSettings {
    pub precision: u32,
    pub yes: Vec<u8>,
    pub no: Vec<u8>,
    pub interactive: bool,
    /// `@seed` の値（無ければ None で実行時刻から）。
    pub seed: Option<u64>,
    /// `@stack` の MiB（あれば最上位の文を `kp_main_body()` に出す）。
    pub stack: Option<u32>,
}

/// 型ごとに生成した補助関数（C++出力 8.2）。宣言と本体の C++ を持つ。
#[derive(Clone, PartialEq, Debug)]
pub struct GenHelper {
    pub name: String,
    /// 10 段目の宣言（関数オブジェクトなら 5 段目の構造体の定義）。
    pub decl: String,
    /// 11 段目の本体。
    pub def: String,
    /// デバッグ用の本体が違うとき（検査付きの比較）の本体。段階 C が消す。
    pub debug_def: Option<String>,
    /// 関数オブジェクト（5 段目）か。
    pub functor: bool,
    /// デバッグ用だけに出すか（`dbg` の補助関数。段階 C が消す）。
    pub debug: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct CppProgram {
    pub mode: Mode,
    pub settings: CSettings,
    /// 列挙型（定義順）。
    pub enums: Vec<CEnum>,
    /// 構造体（トポロジカル順。9.1 の 6 段目）。
    pub structs: Vec<CStruct>,
    /// 出力する断片（D で依存を閉じたもの。並びは出力の順）。
    pub runtime: Vec<RuntimeId>,
    /// 定数（定義順）。
    pub consts: Vec<CConst>,
    pub globals: Vec<CGlobal>,
    /// 型ごとに生成した補助関数（要求された順）。
    pub helpers: Vec<GenHelper>,
    /// pb_ds（`ordset`・`ordmultiset`）の include が要るか。
    pub pbds: bool,
    /// gen のプログラムか（`main(argc, argv)` で kpc stress のシードを受け取る）。
    pub is_gen: bool,
    /// `#include <atcoder/all>` を出すか（ACL の型か関数を使ったときだけ）。
    pub acl: bool,
    pub funcs: Vec<CFunc>,
    /// クロージャの構造体（型付きのクロージャの表の順）。
    pub closures: Vec<CClosure>,
    /// セグ木の切り出した関数と別名（場所の順）。
    pub acls: Vec<crate::acl::CAcl>,
    /// `main()` の最上位の文（前置きは文字列化が足す）。
    pub main: Vec<CStmt>,
}
