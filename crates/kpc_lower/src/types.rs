//! 言語の型から C++ の型を作る（C++出力 4 章）。比較・ハッシュの関数オブジェクトの名前を
//! 選び（4.3）、生成が要るものは下げる前の確かめ（[`Builder::prepare_types`]）で作っておく。

use crate::build::{Builder, ctype_basic};
use crate::ir::*;
use kpc_sema::ty::{CollTy, Ty};
use std::collections::BTreeMap;

impl Builder<'_> {
    /// C++ の型（4.1）。
    pub(crate) fn cty(&self, t: &Ty) -> CType {
        match t {
            Ty::Tuple(ts) if ts.len() == 2 => {
                CType::Pair(Box::new(self.cty(&ts[0])), Box::new(self.cty(&ts[1])))
            }
            Ty::Tuple(ts) => CType::Tuple(ts.iter().map(|x| self.cty(x)).collect()),
            Ty::Vec(e) => CType::Vec(Box::new(self.elem_storage(e))),
            Ty::Coll(k, ts) => {
                let e = self.cty(&ts[0]).cpp();
                CType::Named(match k {
                    CollTy::Vec => unreachable!(),
                    CollTy::Deque => format!("std::deque<{e}>"),
                    CollTy::Set => format!("std::set<{e}, {}>", self.less_name(&ts[0])),
                    CollTy::MultiSet => {
                        format!("std::multiset<{e}, {}>", self.less_name(&ts[0]))
                    }
                    CollTy::OrdSet => format!("kp_ordset_{}", self.mangle(&ts[0])),
                    CollTy::Map => format!(
                        "std::map<{e}, {}, {}>",
                        self.cty(&ts[1]).cpp(),
                        self.less_name(&ts[0])
                    ),
                    CollTy::HashSet => {
                        format!("std::unordered_set<{e}, {}>", self.hash_name(&ts[0]))
                    }
                    CollTy::HashMap => format!(
                        "std::unordered_map<{e}, {}, {}>",
                        self.cty(&ts[1]).cpp(),
                        self.hash_name(&ts[0])
                    ),
                    CollTy::MinHeap => format!(
                        "std::priority_queue<{e}, std::vector<{e}>, {}>",
                        self.greater_name(&ts[0])
                    ),
                    CollTy::MaxHeap => format!(
                        "std::priority_queue<{e}, std::vector<{e}>, {}>",
                        self.less_name(&ts[0])
                    ),
                })
            }
            _ => ctype_basic(t),
        }
    }

    /// 要素の型の C++ での置き場所の型（`[bool]` の要素は `char`）。
    pub(crate) fn elem_storage(&self, t: &Ty) -> CType {
        match t {
            Ty::Bool => CType::Char,
            _ => self.cty(t),
        }
    }

    pub(crate) fn mangle(&self, t: &Ty) -> String {
        t.mangle(self.hir, self.interner)
    }

    /// 生成した比較が要る型か（`char` か構造体を含む）。
    pub(crate) fn needs_gen_cmp(t: &Ty) -> bool {
        match t {
            Ty::Char | Ty::Struct(_) => true,
            Ty::Tuple(ts) | Ty::Coll(_, ts) => ts.iter().any(Self::needs_gen_cmp),
            Ty::Vec(e) => Self::needs_gen_cmp(e),
            _ => false,
        }
    }

    /// 順序の比較の関数オブジェクトの名前（4.3）。
    pub(crate) fn less_name(&self, t: &Ty) -> String {
        if *t == Ty::Char {
            "kp_less_char".into()
        } else if Self::needs_gen_cmp(t) {
            format!("kp_less_{}", self.mangle(t))
        } else {
            format!("std::less<{}>", self.cty(t).cpp())
        }
    }

    /// 逆順の比較（`minheap`）。
    pub(crate) fn greater_name(&self, t: &Ty) -> String {
        if *t == Ty::Char {
            "kp_greater_char".into()
        } else if Self::needs_gen_cmp(t) {
            format!("kp_greater_{}", self.mangle(t))
        } else {
            format!("std::greater<{}>", self.cty(t).cpp())
        }
    }

    /// ハッシュの関数オブジェクトの名前（4.3）。
    pub(crate) fn hash_name(&self, t: &Ty) -> String {
        match t {
            Ty::Int => "kp_hash_int".into(),
            Ty::I128 => "kp_hash_i128".into(),
            Ty::Char => "kp_hash_char".into(),
            Ty::Bool => "kp_hash_bool".into(),
            Ty::Str => "kp_hash_str".into(),
            _ => format!("kp_hash_{}", self.mangle(t)),
        }
    }

    /// 型表に現れるすべての型について、コレクションの比較・ハッシュ・ordset の別名を
    /// 先に生成しておく（[`Self::cty`] は名前を返すだけなので）。順番は型の名前の順。
    pub(crate) fn prepare_types(&mut self) {
        let mut all: BTreeMap<String, Ty> = BTreeMap::new();
        let add = |t: &Ty, all: &mut BTreeMap<String, Ty>| {
            if !t.is_error() && !matches!(t, Ty::Never | Ty::Unit) {
                all.entry(format!("{t:?}")).or_insert_with(|| t.clone());
            }
        };
        for t in self.typed.expr_types.values() {
            add(t, &mut all);
        }
        for t in self.typed.sym_types.values() {
            add(t, &mut all);
        }
        for t in self.typed.global_types.values() {
            add(t, &mut all);
        }
        for i in &self.typed.instances {
            for t in &i.params {
                add(t, &mut all);
            }
            add(&i.ret, &mut all);
        }
        for t in all.into_values() {
            self.prepare_ty(&t);
        }
    }

    fn prepare_ty(&mut self, t: &Ty) {
        match t {
            Ty::Tuple(ts) => {
                for x in ts {
                    self.prepare_ty(x);
                }
            }
            Ty::Vec(e) => self.prepare_ty(e),
            Ty::Coll(k, ts) => {
                for x in ts {
                    self.prepare_ty(x);
                }
                let key = &ts[0];
                match k {
                    CollTy::Set | CollTy::MultiSet | CollTy::Map | CollTy::MaxHeap => {
                        self.less_ty(key);
                    }
                    CollTy::MinHeap => {
                        self.greater_ty(key);
                    }
                    CollTy::OrdSet => {
                        let l = self.less_ty(key);
                        let name = format!("kp_ordset_{}", self.mangle(key));
                        if self.helper_names.insert(name.clone()) {
                            self.pbds = true;
                            let e = self.cty(key).cpp();
                            self.helpers.push(GenHelper {
                                name: name.clone(),
                                decl: format!(
                                    "using {name} = __gnu_pbds::tree<{e}, __gnu_pbds::null_type, {l}, __gnu_pbds::rb_tree_tag, __gnu_pbds::tree_order_statistics_node_update>;"
                                ),
                                def: String::new(),
                                functor: true,
                            });
                        }
                    }
                    CollTy::HashSet | CollTy::HashMap => {
                        self.hash_ty(key);
                    }
                    CollTy::Deque | CollTy::Vec => {}
                }
            }
            _ => {}
        }
    }
}
