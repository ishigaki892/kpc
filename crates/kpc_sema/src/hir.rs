//! HIR とシンボル表（全体 3 章・6.1、型推論 2.1）。
//!
//! AST から作り直した木で、識別子を [`SymbolId`] に置き換えてある。NodeId は AST の番号を
//! そのまま使い（落としたノードは欠番）、後の段階が作るノードは [`NodeIdGen`] から振る
//! （字句・構文 9.3）。各式には値の位置か文の位置かの印（型推論 5.3）を付ける。

use kpc_base::{Span, StrId, Sym};
pub use kpc_syntax::ast::{BinOp, CmpOp, NodeId, PassMode, UnOp};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct SymbolId(pub u32);

impl SymbolId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct FnId(pub u32);

impl FnId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// シンボルが属する本体（関数の中か、最上位か）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Owner {
    /// 本体の最上位（`main()` になる部分）。
    Top,
    Fn(FnId),
}

#[derive(Clone, PartialEq, Debug)]
pub enum SymbolKind {
    /// 最上位の変数。`global` は関数から参照されるか（全体 6.1 の 9）。
    TopVar {
        global: bool,
    },
    /// 関数の中のローカル変数。
    Local,
    Param {
        mode: PassMode,
        index: u32,
    },
    Fn(FnId),
    /// `for` の束縛（`mutable` は `for mut`）。
    LoopVar {
        mutable: bool,
    },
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
}

pub struct Hir {
    pub symbols: Vec<Symbol>,
    pub fns: Vec<HirFn>,
    /// 本体の最上位の文（関数の定義を除く。書かれた順）。
    pub top: Vec<HirStmt>,
    pub settings: Settings,
    /// NodeId → 位置。AST の表の続きに、後の段階が作ったノードの行を足す。
    pub spans: Vec<Span>,
    pub ids: NodeIdGen,
}

impl Hir {
    pub fn span(&self, id: NodeId) -> Span {
        self.spans[id.index()]
    }

    pub fn sym(&self, id: SymbolId) -> &Symbol {
        &self.symbols[id.index()]
    }

    pub fn func(&self, id: FnId) -> &HirFn {
        &self.fns[id.index()]
    }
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
    /// ネストした関数なら外側の関数。
    pub parent: Option<FnId>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirParam {
    pub id: NodeId,
    pub sym: SymbolId,
    pub mode: PassMode,
    pub ty: Option<HirType>,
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
    Vec(Box<HirType>),
    Tuple(Vec<HirType>),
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
    /// `x = e`・`a, b = e1, e2`・`let x = e`・`x: T = e`。`let` と型注釈付きは左辺が 1 つ。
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
    Wild,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirExpr {
    pub id: NodeId,
    pub kind: HirExprKind,
    /// 値の位置か（型推論 5.3）。false なら文の位置で、値は捨てる。
    pub value: bool,
}

/// 組み込み関数（プレリュードの名前。隠されていなければこれに解決する）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Builtin {
    Print,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum BuiltinConst {
    Inf,
    IntMin,
    IntMax,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Callee {
    User(FnId),
    Builtin(Builtin),
}

#[derive(Clone, PartialEq, Debug)]
pub struct HirArg {
    pub name: Option<(Sym, Span)>,
    pub value: HirExpr,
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
    Str(StrId),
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
        var: Option<SymbolId>,
        /// 束縛のノード（`_` のときも持つ）。
        pat_id: NodeId,
        iter: Box<HirExpr>,
        body: HirBlock,
    },
    /// `target` は抜けるループの式の NodeId。
    Break {
        target: NodeId,
    },
    Continue {
        target: NodeId,
    },
    Return(Option<Box<HirExpr>>),
}
