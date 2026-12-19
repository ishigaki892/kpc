//! 型付き HIR（型推論 2.2）。HIR は書き換えず、(InstanceId, NodeId) をキーにした表を横に持つ。

use crate::hir::{Builtin, ClosureId, FnId, Hir, HirExpr, NodeId, StructId, SymbolId, TcId};
use crate::ty::Ty;
use kpc_base::Span;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct InstanceId(pub u32);

impl InstanceId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// プログラムの根（型推論 6.6）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum RootKind {
    /// 本体の最上位。
    Top,
    Gen,
    Brute,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InstanceKind {
    Root(RootKind),
    /// 利用者の関数（メソッド・演算子・memo fn を含む。種類は HirFn から分かる）。
    Fn(FnId),
    /// `testcases` の本体。
    Testcases(TcId),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Instance {
    pub kind: InstanceKind,
    /// ネストした関数・`testcases` の本体の親のインスタンス。最上位の関数と根は None。
    pub parent: Option<InstanceId>,
    /// 型注釈の無い仮引数の型の列（6.1）。
    pub key: Vec<Ty>,
    /// 同じ関数・同じ親・同じキーの中の通し番号（まとめられなかったもの。0 が最初。6.3）。
    pub serial: u32,
    pub params: Vec<Ty>,
    pub ret: Ty,
}

/// 呼び出し先（型推論 2.2）。
#[derive(Clone, PartialEq, Debug)]
pub enum CallTarget {
    /// 利用者の関数・メソッド・演算子のインスタンス。`ref_self` は `ref self` のメソッドか。
    User { inst: InstanceId, ref_self: bool },
    /// クロージャの値の呼び出し（型付きのクロージャの表の番号）。
    Closure(u32),
    /// 組み込み関数。
    Builtin(Builtin),
    /// 組み込みのメソッド（`a.push(x)`、メソッドの形の `a.sum()` も）。`mutates` は受け手を
    /// 書き換えるか（9 章の【書】）。
    Method { name: &'static str, mutates: bool },
    /// 構造体の生成 `P(a, b)`。
    Struct(StructId),
    /// 型名の呼び出し `int(x)`・`mint(x)`。
    TypeConv(Ty),
    /// `dmint<K>::set_mod(m)`。
    SetMod(i32),
    /// `f.clear()` が消すメモ（全体を解き終えた時点の `f` のインスタンスすべて。6.5）。
    MemoClear(Vec<InstanceId>),
}

/// 演算子の印（型推論 7.2 の 7）。下げが補助関数を選ぶのに使う。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpMark {
    /// 整数の床の割り算・剰余・天井の割り算。
    IntDiv,
    /// 浮動小数点の普通の割り算。
    FloatDiv,
    /// modint の割り算（逆元を掛ける）。
    ModDiv,
    /// `**`：整数の繰り返し二乗。
    IntPow,
    /// `**`：浮動小数点の `pow`。
    FloatPow,
    /// `**`：modint の `.pow`。
    ModPow,
}

/// クロージャの表（型推論 2.2）。リテラルと持ち主のインスタンスの組ごとに 1 つ。
#[derive(Clone, PartialEq, Debug)]
pub struct TypedClosure {
    pub closure: ClosureId,
    pub owner: InstanceId,
    pub params: Vec<Ty>,
    pub ret: Ty,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AclKind {
    Segtree,
    LazySegtree,
}

/// ACL の型の表（型推論 2.2・9.4）。作った場所（インスタンスと NodeId）ごとに 1 つ。
#[derive(Clone, PartialEq, Debug)]
pub struct AclSite {
    pub inst: InstanceId,
    pub node: NodeId,
    pub kind: AclKind,
    /// 要素の型 `S`。
    pub s: Ty,
    /// 作用素の型 `F`（遅延セグ木だけ）。
    pub f: Option<Ty>,
    /// `op`・`mapping`・`composition` のクロージャ（型付きのクロージャの表の番号。
    /// クロージャでなければ None）。
    pub op: Option<u32>,
    pub mapping: Option<u32>,
    pub composition: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct TypedHir {
    pub instances: Vec<Instance>,
    /// 式・左辺・パターンの型。
    pub expr_types: HashMap<(InstanceId, NodeId), Ty>,
    /// ローカル変数・引数の型。
    pub sym_types: HashMap<(InstanceId, SymbolId), Ty>,
    /// 最上位の変数と定数の型（どのインスタンスからも同じ）。
    pub global_types: HashMap<SymbolId, Ty>,
    /// 暗黙の型変換（元の型、先の型）。値を出す側の式に付ける。
    pub coercions: HashMap<(InstanceId, NodeId), (Ty, Ty)>,
    pub callees: HashMap<(InstanceId, NodeId), CallTarget>,
    pub op_marks: HashMap<(InstanceId, NodeId), OpMark>,
    /// 省略された既定値の写し（呼び出し側のインスタンス、呼び出しの NodeId、仮引数の番号）
    /// → 写した式。写しの各ノードは新しい NodeId を持ち、型表は普通の式と同じに引く（6.5）。
    pub defaults: BTreeMap<(InstanceId, NodeId, u32), HirExpr>,
    /// 写しのノードの位置。NodeId が `hir.spans.len()` 以上のノードはここで引く。
    pub extra_spans: Vec<Span>,
    pub closures: Vec<TypedClosure>,
    pub acl_sites: Vec<AclSite>,
    /// 本体の根のインスタンス。
    pub root: Option<InstanceId>,
    pub gen_root: Option<InstanceId>,
    pub brute_root: Option<InstanceId>,
}

impl TypedHir {
    pub fn instance(&self, id: InstanceId) -> &Instance {
        &self.instances[id.index()]
    }

    pub fn expr_ty(&self, inst: InstanceId, id: NodeId) -> &Ty {
        self.expr_types
            .get(&(inst, id))
            .unwrap_or_else(|| panic!("変換器のバグ: 型表に無い式 {inst:?} {id:?}"))
    }

    pub fn sym_ty(&self, inst: InstanceId, sym: SymbolId) -> &Ty {
        if let Some(t) = self.global_types.get(&sym) {
            return t;
        }
        self.sym_types
            .get(&(inst, sym))
            .unwrap_or_else(|| panic!("変換器のバグ: 型表に無いシンボル {inst:?} {sym:?}"))
    }

    pub fn coercion(&self, inst: InstanceId, id: NodeId) -> Option<&(Ty, Ty)> {
        self.coercions.get(&(inst, id))
    }

    /// 関数の最初のインスタンスを探す。
    pub fn instance_of_fn(&self, f: FnId) -> Option<InstanceId> {
        self.instances
            .iter()
            .position(|i| i.kind == InstanceKind::Fn(f))
            .map(|i| InstanceId(i as u32))
    }

    /// 写しのノードも含めた位置。
    pub fn span(&self, hir: &Hir, id: NodeId) -> Span {
        let base = hir.spans.len();
        if id.index() < base {
            hir.span(id)
        } else {
            self.extra_spans[id.index() - base]
        }
    }
}
