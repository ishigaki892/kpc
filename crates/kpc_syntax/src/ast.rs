//! AST（字句・構文 8 章）。
//!
//! 書かれたとおりの木。式・文・左辺・パターン・型・read の型・定義・仮引数・分岐・識別子の
//! どのノードにも [`NodeId`] を持たせ、位置は [`Ast::spans`] に分けて持つ（9 章）。

use crate::token::FmtSpec;
use kpc_base::{Span, StrId, Sym};

/// ノードの通し番号。構文解析が作った順に 0 から振る（9.1）。
///
/// 保証するのは一意であることと、同じ親の子どうしはソースの順に増えることだけ。
/// ソースの順を比べるときは `Span.lo` を使う。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NodeId(pub u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

pub type P<T> = Box<T>;

pub struct Ast {
    /// 最上位の項目。書かれた順。
    pub items: Vec<Item>,
    /// NodeId → 位置。
    pub spans: Vec<Span>,
    /// 次に振る NodeId（9.3）。`spans.len() == node_count`。
    pub node_count: u32,
}

impl Ast {
    pub fn span(&self, id: NodeId) -> Span {
        self.spans[id.index()]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ident {
    pub sym: Sym,
    pub id: NodeId,
}

// ---- 8.2 最上位と定義 ----

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub id: NodeId,
    pub kind: ItemKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ItemKind {
    Setting(Setting),
    Fn(FnDecl),
    Struct {
        name: Ident,
        /// 型引数の名前（`struct Node<T>`）。
        params: Vec<Ident>,
        fields: Vec<Field>,
    },
    Enum {
        name: Ident,
        variants: Vec<Ident>,
    },
    Impl {
        target: Ident,
        /// `impl Node<T>` の `T`（省ける）。
        params: Vec<Ident>,
        methods: Vec<FnDecl>,
    },
    Const {
        name: Ident,
        ty: Option<TypeExpr>,
        value: Expr,
    },
    Testcases {
        count: Option<Expr>,
        body: Block,
    },
    Sample {
        input: StrId,
        output: StrId,
    },
    Gen(Block),
    Brute(Block),
    /// 最上位の文。崩れた項目は `Stmt(Expr { expr: Error })` として残す。
    Stmt(Stmt),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Setting {
    Mod(Expr),
    Attr { name: Ident, value: Option<Lit> },
}

/// 設定 `@name` の値。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lit {
    Int(u128),
    /// 正規化した綴り（2.3）。
    Float(Sym),
    Str(StrId),
}

#[derive(Clone, PartialEq, Debug)]
pub struct FnDecl {
    pub id: NodeId,
    pub name: FnName,
    /// `impl` の中では常に `None`。
    pub memo: Option<Memo>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub body: Block,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FnName {
    Ident(Ident),
    /// 演算子の名前（`impl` の中だけ）。位置は `FnDecl` の位置。
    Op(OverloadOp),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverloadOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Lt,
}

impl OverloadOp {
    pub fn as_str(self) -> &'static str {
        match self {
            OverloadOp::Add => "+",
            OverloadOp::Sub => "-",
            OverloadOp::Mul => "*",
            OverloadOp::Div => "/",
            OverloadOp::Rem => "%",
            OverloadOp::Eq => "==",
            OverloadOp::Lt => "<",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Memo {
    /// `memo fn`（ハッシュ版）。
    Hash,
    /// `memo[N, M] fn`（配列版）。
    Array(Vec<Expr>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Param {
    pub id: NodeId,
    pub kind: ParamKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ParamKind {
    SelfParam {
        by_ref: bool,
    },
    Named {
        mode: PassMode,
        name: Ident,
        ty: Option<TypeExpr>,
        default: Option<Expr>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PassMode {
    Plain,
    Mut,
    Ref,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Field {
    pub id: NodeId,
    pub name: Ident,
    pub ty: TypeExpr,
}

// ---- 8.3 ブロックと文 ----

#[derive(Clone, PartialEq, Debug)]
pub struct Block {
    pub id: NodeId,
    pub stmts: Vec<Stmt>,
    /// ブロックの値。最後の文が `;` の付かない式文なら、その式をここに移す。
    pub tail: Option<P<Expr>>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Stmt {
    pub id: NodeId,
    pub kind: StmtKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum StmtKind {
    Let {
        name: Ident,
        ty: Option<TypeExpr>,
        value: Expr,
    },
    /// `let (a, b) = v`、`let a, b = 1, 2`。左辺は名前・`_`・それらのタプルだけで、数の扱いは
    /// `Assign` と同じ（7.7）。
    ///
    /// 型注釈は左辺全体のタプルの型（`let (a, b): (int, float) = v`）。
    LetMany {
        lhs: Vec<Place>,
        ty: Option<TypeExpr>,
        rhs: Vec<Expr>,
    },
    /// 7.7 の表のどの形かは数で分かる。
    Assign {
        lhs: Vec<Place>,
        rhs: Vec<Expr>,
    },
    AnnotAssign {
        name: Ident,
        ty: TypeExpr,
        value: Expr,
    },
    Compound {
        op: CompoundOp,
        lhs: Place,
        rhs: Expr,
    },
    Read(Vec<ReadItem>),
    Nonlocal(Vec<Ident>),
    Global(Vec<Ident>),
    /// `watch dist, g as tree`（可視化 3 章）。
    Watch(Vec<WatchItem>),
    /// ネストした関数。
    Fn(FnDecl),
    /// `semi` は `;` が付いていたか。
    Expr {
        expr: Expr,
        semi: bool,
    },
}

/// `watch` の 1 つ。`var` は変数の名前（`ExprKind::Name`）、`view` は `as` の後の見せ方。
#[derive(Clone, PartialEq, Debug)]
pub struct WatchItem {
    pub id: NodeId,
    pub var: Expr,
    pub view: Option<Ident>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompoundOp {
    Add,
    Sub,
    Mul,
    Div,
    CeilDiv,
    Rem,
    Pow,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    /// `<?=`
    Min,
    /// `>?=`
    Max,
}

impl CompoundOp {
    pub fn as_str(self) -> &'static str {
        match self {
            CompoundOp::Add => "+=",
            CompoundOp::Sub => "-=",
            CompoundOp::Mul => "*=",
            CompoundOp::Div => "/=",
            CompoundOp::CeilDiv => "/^=",
            CompoundOp::Rem => "%=",
            CompoundOp::Pow => "**=",
            CompoundOp::BitAnd => "&=",
            CompoundOp::BitOr => "|=",
            CompoundOp::BitXor => "^=",
            CompoundOp::Shl => "<<=",
            CompoundOp::Shr => ">>=",
            CompoundOp::Min => "<?=",
            CompoundOp::Max => ">?=",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct ReadItem {
    pub id: NodeId,
    pub name: Ident,
    pub ty: ReadType,
}

// ---- 8.4 左辺 ----

#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub id: NodeId,
    pub kind: PlaceKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum PlaceKind {
    Name(Ident),
    /// `a[i]`、`a[^1]`、`m[k]`。`base` は式のまま。
    Index {
        base: P<Expr>,
        index: P<Expr>,
    },
    Field {
        base: P<Expr>,
        name: Ident,
    },
    TupleIndex {
        base: P<Expr>,
        index: u32,
    },
    /// `(a, b)`。括弧の無い `a, b` は `Assign.lhs` の `Vec` で持つ。
    Tuple(Vec<Place>),
    Wild,
    /// 左辺にできなかった式（P0005・P0030）。
    Error,
}

// ---- 8.5 式 ----

#[derive(Clone, PartialEq, Debug)]
pub struct Expr {
    pub id: NodeId,
    pub kind: ExprKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ExprKind {
    Int(u128),
    Float(Sym),
    Char(u8),
    Str(StrId),
    Bool(bool),
    FStr(Vec<FStrPart>),
    Name(Ident),
    SelfValue,
    Underscore,
    /// `Dir::U`、`dmint<1>::set_mod`
    Path {
        head: PathHead,
        segs: Vec<Ident>,
    },
    /// `int`、`mint<P>`。呼び出しの callee だけ。
    TypeName {
        name: TypeKw,
        arg: Option<ConstArg>,
    },
    Unary {
        op: UnOp,
        expr: P<Expr>,
    },
    /// `**` と比較 1 つもここ。
    Binary {
        op: BinOp,
        lhs: P<Expr>,
        rhs: P<Expr>,
    },
    ChainCompare {
        terms: Vec<Expr>,
        ops: Vec<CmpOp>,
    },
    Range {
        lo: P<Expr>,
        hi: P<Expr>,
        inclusive: bool,
    },
    /// `^k`。添字とスライスの中だけ。
    FromEnd(P<Expr>),
    Index {
        base: P<Expr>,
        index: P<Expr>,
    },
    Slice {
        base: P<Expr>,
        lo: Option<P<Expr>>,
        hi: Option<P<Expr>>,
        inclusive: bool,
    },
    Field {
        base: P<Expr>,
        name: Ident,
    },
    TupleIndex {
        base: P<Expr>,
        index: u32,
    },
    MethodCall {
        recv: P<Expr>,
        name: Ident,
        args: Vec<Arg>,
    },
    Call {
        callee: P<Expr>,
        args: Vec<Arg>,
    },
    Paren(P<Expr>),
    Tuple(Vec<Expr>),
    Array(Vec<Expr>),
    Repeat {
        elem: P<Expr>,
        count: P<Expr>,
    },
    /// `[e for x in a]`。`bare` は呼び出しの引数に `[ ]` なしで書いた `sum(e for x in a)`。
    Comprehension {
        elem: P<Expr>,
        clauses: Vec<CompClause>,
        bare: bool,
    },
    Collection {
        kind: CollKw,
        args: Vec<TypeExpr>,
        elems: Vec<Expr>,
    },
    MapLit {
        kind: CollKw,
        args: Vec<TypeExpr>,
        entries: Vec<(Expr, Expr)>,
    },
    StructLit {
        name: Ident,
        fields: Vec<(Ident, Expr)>,
    },
    Closure {
        params: Vec<ClosureParam>,
        body: P<Expr>,
    },
    /// `els` は `If` か `Block`。
    If {
        cond: P<Expr>,
        then: Block,
        els: Option<P<Expr>>,
    },
    Match {
        scrut: P<Expr>,
        arms: Vec<Arm>,
    },
    Block(Block),
    Loop {
        label: Option<Ident>,
        body: Block,
    },
    While {
        label: Option<Ident>,
        cond: P<Expr>,
        body: Block,
    },
    For {
        label: Option<Ident>,
        pat: ForPat,
        iter: P<Expr>,
        body: Block,
    },
    Break {
        label: Option<Ident>,
        value: Option<P<Expr>>,
    },
    Continue {
        label: Option<Ident>,
    },
    Return(Option<P<Expr>>),
    /// 誤りを埋めた式（10 章）。
    Error,
}

#[derive(Clone, PartialEq, Debug)]
pub enum FStrPart {
    Text(StrId),
    /// 埋め込み式と桁数の指定。
    Expr(Expr, Option<FmtSpec>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PathHead {
    Name(Ident),
    Modint { name: TypeKw, arg: Option<ConstArg> },
}

#[derive(Clone, PartialEq, Debug)]
pub struct Arg {
    pub id: NodeId,
    pub name: Option<Ident>,
    pub value: Expr,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ClosureParam {
    pub id: NodeId,
    /// 名前・`_`・タプルの分解 `(i, x)`。
    pub pat: ForPat,
    pub ty: Option<TypeExpr>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Arm {
    pub id: NodeId,
    pub pat: Pat,
    pub guard: Option<Expr>,
    pub body: ArmBody,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ArmBody {
    Expr(Expr),
    /// `0 => x = 1`
    Assign {
        lhs: Place,
        rhs: Expr,
    },
    /// `0 => cnt += 1`
    Compound {
        op: CompoundOp,
        lhs: Place,
        rhs: Expr,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub struct CompClause {
    pub id: NodeId,
    pub pat: ForPat,
    pub iter: Expr,
    pub conds: Vec<Expr>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UnOp {
    Neg,
    Not,
    BitNot,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BinOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    NotIn,
    BitOr,
    BitXor,
    BitAnd,
    Shl,
    Shr,
    Add,
    Sub,
    Mul,
    Div,
    /// `/^`
    CeilDiv,
    Rem,
    Pow,
}

impl BinOp {
    pub fn as_str(self) -> &'static str {
        match self {
            BinOp::Or => "||",
            BinOp::And => "&&",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::In => "in",
            BinOp::NotIn => "not in",
            BinOp::BitOr => "|",
            BinOp::BitXor => "^",
            BinOp::BitAnd => "&",
            BinOp::Shl => "<<",
            BinOp::Shr => ">>",
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::CeilDiv => "/^",
            BinOp::Rem => "%",
            BinOp::Pow => "**",
        }
    }

    /// 比較（優先順位 3）なら対応する `CmpOp`。
    pub fn as_cmp(self) -> Option<CmpOp> {
        Some(match self {
            BinOp::Eq => CmpOp::Eq,
            BinOp::Ne => CmpOp::Ne,
            BinOp::Lt => CmpOp::Lt,
            BinOp::Le => CmpOp::Le,
            BinOp::Gt => CmpOp::Gt,
            BinOp::Ge => CmpOp::Ge,
            BinOp::In => CmpOp::In,
            BinOp::NotIn => CmpOp::NotIn,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    NotIn,
}

impl CmpOp {
    pub fn as_str(self) -> &'static str {
        self.as_binop().as_str()
    }

    pub fn as_binop(self) -> BinOp {
        match self {
            CmpOp::Eq => BinOp::Eq,
            CmpOp::Ne => BinOp::Ne,
            CmpOp::Lt => BinOp::Lt,
            CmpOp::Le => BinOp::Le,
            CmpOp::Gt => BinOp::Gt,
            CmpOp::Ge => BinOp::Ge,
            CmpOp::In => BinOp::In,
            CmpOp::NotIn => BinOp::NotIn,
        }
    }
}

/// 型名のうち、呼び出しの callee（`int(x)`、`mint<P>(3)`）とパスの頭になるもの。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeKw {
    Int,
    I128,
    Float,
    F80,
    Bool,
    Char,
    Str,
    Range,
    Mint,
    Dmint,
}

impl TypeKw {
    pub fn as_str(self) -> &'static str {
        match self {
            TypeKw::Int => "int",
            TypeKw::I128 => "i128",
            TypeKw::Float => "float",
            TypeKw::F80 => "f80",
            TypeKw::Bool => "bool",
            TypeKw::Char => "char",
            TypeKw::Str => "str",
            TypeKw::Range => "range",
            TypeKw::Mint => "mint",
            TypeKw::Dmint => "dmint",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CollKw {
    Deque,
    Set,
    Multiset,
    Ordset,
    Ordmultiset,
    Map,
    Hashmap,
    Hashset,
    Minheap,
    Maxheap,
    /// `option<T>`。予約語ではなく、名前解決がここに直す。
    Option,
}

impl CollKw {
    pub fn as_str(self) -> &'static str {
        match self {
            CollKw::Deque => "deque",
            CollKw::Set => "set",
            CollKw::Multiset => "multiset",
            CollKw::Ordset => "ordset",
            CollKw::Ordmultiset => "ordmultiset",
            CollKw::Map => "map",
            CollKw::Hashmap => "hashmap",
            CollKw::Hashset => "hashset",
            CollKw::Minheap => "minheap",
            CollKw::Maxheap => "maxheap",
            CollKw::Option => "option",
        }
    }

    /// 型引数の数（`map`・`hashmap` は 2、それ以外は 1）。
    pub fn arity(self) -> usize {
        match self {
            CollKw::Map | CollKw::Hashmap => 2,
            _ => 1,
        }
    }

    pub fn is_map(self) -> bool {
        self.arity() == 2
    }
}

// ---- 8.6 型・read の型・パターン ----

#[derive(Clone, PartialEq, Debug)]
pub struct TypeExpr {
    pub id: NodeId,
    pub kind: TypeExprKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum TypeExprKind {
    Prim(PrimTy),
    Mint(Option<ConstArg>),
    Dmint(Option<ConstArg>),
    Vec(P<TypeExpr>),
    Tuple(Vec<TypeExpr>),
    Coll {
        kind: CollKw,
        args: Vec<TypeExpr>,
    },
    /// 構造体・列挙型。
    Named(Ident),
    /// 型引数を付けた名前（`Node<int>`・`option<int>`）。
    App {
        name: Ident,
        args: Vec<TypeExpr>,
    },
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PrimTy {
    Int,
    I128,
    Float,
    F80,
    Bool,
    Char,
    Str,
    Range,
}

impl PrimTy {
    pub fn as_str(self) -> &'static str {
        match self {
            PrimTy::Int => "int",
            PrimTy::I128 => "i128",
            PrimTy::Float => "float",
            PrimTy::F80 => "f80",
            PrimTy::Bool => "bool",
            PrimTy::Char => "char",
            PrimTy::Str => "str",
            PrimTy::Range => "range",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConstArg {
    Int(u128),
    Name(Ident),
}

#[derive(Clone, PartialEq, Debug)]
pub struct ReadType {
    pub id: NodeId,
    pub kind: ReadTypeKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ReadTypeKind {
    Prim(ReadPrim),
    Mint(Option<ConstArg>),
    Dmint(Option<ConstArg>),
    Tuple(Vec<ReadType>),
    Array { elem: P<ReadType>, len: ReadLen },
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReadPrim {
    Int,
    Int1,
    I128,
    Float,
    F80,
    Str,
    Char,
    Line,
}

impl ReadPrim {
    pub fn as_str(self) -> &'static str {
        match self {
            ReadPrim::Int => "int",
            ReadPrim::Int1 => "int1",
            ReadPrim::I128 => "i128",
            ReadPrim::Float => "float",
            ReadPrim::F80 => "f80",
            ReadPrim::Str => "str",
            ReadPrim::Char => "char",
            ReadPrim::Line => "line",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum ReadLen {
    /// `[T; n]`
    Expr(Expr),
    /// `[T; *]`
    ToEof,
    /// `[T]`（長さ付き配列）
    Prefixed,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Pat {
    pub id: NodeId,
    pub kind: PatKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum PatKind {
    /// 符号を畳み込んだ値。
    Int(i128),
    Char(u8),
    Str(StrId),
    Bool(bool),
    Range {
        lo: RangeLit,
        hi: RangeLit,
        inclusive: bool,
    },
    Tuple(Vec<Pat>),
    Variant {
        enum_name: Ident,
        variant: Ident,
    },
    /// 束縛か定数かは名前解決が決める。
    Name(Ident),
    Wild,
    Or(Vec<Pat>),
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RangeLit {
    Int(i128),
    Char(u8),
}

#[derive(Clone, PartialEq, Debug)]
pub enum ForPat {
    Name { name: Ident, mutable: bool },
    Wild(NodeId),
    Tuple(NodeId, Vec<ForPat>),
    Error(NodeId),
}

impl ForPat {
    /// この `for` の変数自身の NodeId（`Name` なら名前の識別子の番号）。
    pub fn id(&self) -> NodeId {
        match self {
            ForPat::Name { name, .. } => name.id,
            ForPat::Wild(id) | ForPat::Tuple(id, _) | ForPat::Error(id) => *id,
        }
    }
}
