//! 型付き HIR（型推論 2.2）。HIR は書き換えず、(InstanceId, NodeId) をキーにした表を横に持つ。

use crate::hir::{Builtin, FnId, NodeId, SymbolId};
use crate::ty::Ty;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct InstanceId(pub u32);

impl InstanceId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InstanceKind {
    /// 本体の根（最上位の文）。
    Root,
    /// 利用者の関数。
    Fn(FnId),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Instance {
    pub kind: InstanceKind,
    /// ネストした関数の親のインスタンス。最上位の関数と根は None。
    pub parent: Option<InstanceId>,
    /// 型注釈の無い仮引数の型の列（6.1）。
    pub key: Vec<Ty>,
    /// 同じキーの中の通し番号（まとめられなかったもの。0 が最初）。
    pub serial: u32,
    pub params: Vec<Ty>,
    pub ret: Ty,
}

/// 呼び出し先（型推論 2.2）。
#[derive(Clone, PartialEq, Debug)]
pub enum CallTarget {
    User(InstanceId),
    Builtin(Builtin),
}

/// 演算子の印（型推論 7.2 の 7）。下げが補助関数を選ぶのに使う。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpMark {
    /// 整数の床の割り算・剰余・天井の割り算。
    IntDiv,
    /// 浮動小数点の普通の割り算。
    FloatDiv,
}

#[derive(Clone, Debug, Default)]
pub struct TypedHir {
    pub instances: Vec<Instance>,
    /// 式・左辺・パターンの型。
    pub expr_types: HashMap<(InstanceId, NodeId), Ty>,
    /// ローカル変数・引数の型。
    pub sym_types: HashMap<(InstanceId, SymbolId), Ty>,
    /// 最上位の変数の型（どのインスタンスからも同じ）。
    pub global_types: HashMap<SymbolId, Ty>,
    /// 暗黙の型変換（元の型、先の型）。値を出す側の式に付ける。
    pub coercions: HashMap<(InstanceId, NodeId), (Ty, Ty)>,
    pub callees: HashMap<(InstanceId, NodeId), CallTarget>,
    pub op_marks: HashMap<(InstanceId, NodeId), OpMark>,
    /// 根のインスタンス。
    pub root: Option<InstanceId>,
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

    /// 関数のインスタンスを探す（一本道ではキーが空なので関数ごとに 1 つ）。
    pub fn instance_of_fn(&self, f: FnId) -> Option<InstanceId> {
        self.instances
            .iter()
            .position(|i| i.kind == InstanceKind::Fn(f))
            .map(|i| InstanceId(i as u32))
    }
}
