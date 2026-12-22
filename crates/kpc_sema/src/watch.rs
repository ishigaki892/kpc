//! `watch` で記録できる型と見せ方（可視化 3.1）。意味検査と下げの両方が使う。

use crate::hir::{Hir, StructId};
use crate::ty::{CollTy, OpaqueTy, Ty};
use crate::typed::TypedHir;

/// 値の見せ方。描き方は読む側（IDE）が決める。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    /// 1 つの値
    Value,
    /// 横 1 列
    List,
    /// 表
    Grid,
    /// `map`・`hashmap`
    Map,
    Graph,
    Tree,
    /// 二分木（位置 `i` の子は `2i + 1`・`2i + 2`）
    Heap,
}

impl View {
    pub fn name(self) -> &'static str {
        match self {
            View::Value => "value",
            View::List => "list",
            View::Grid => "grid",
            View::Map => "map",
            View::Graph => "graph",
            View::Tree => "tree",
            View::Heap => "heap",
        }
    }

    /// `as` の後に書ける名前。
    pub fn from_name(s: &str) -> Option<View> {
        [View::List, View::Grid, View::Graph, View::Tree, View::Heap]
            .into_iter()
            .find(|v| v.name() == s)
    }

    /// `as` を書かないときの見せ方。
    pub fn of(t: &Ty) -> View {
        match t {
            Ty::Vec(e) if matches!(**e, Ty::Vec(_) | Ty::Str) => View::Grid,
            Ty::Coll(CollTy::Map | CollTy::HashMap, _) => View::Map,
            Ty::Coll(CollTy::MinHeap | CollTy::MaxHeap, _) => View::Heap,
            Ty::Vec(_) | Ty::Coll(..) | Ty::Acl(_) | Ty::Opaque(_) => View::List,
            _ => View::Value,
        }
    }

    pub fn fits(self, t: &Ty) -> bool {
        match self {
            View::Value | View::Map => View::of(t) == self,
            View::List => matches!(
                View::of(t),
                View::List | View::Grid | View::Heap | View::Map
            ),
            View::Grid => View::of(t) == View::Grid,
            // 隣接リスト（`adj` の結果と同じ形）
            View::Graph => adjacency(t),
            // 隣接リストか、親の番号の列
            View::Tree => {
                adjacency(t)
                    || matches!(t, Ty::Vec(e) if **e == Ty::Int)
                    || *t == Ty::Opaque(OpaqueTy::Dsu)
            }
            View::Heap => matches!(View::of(t), View::Heap) || matches!(t, Ty::Vec(_)),
        }
    }

    /// 型が合わないときの直し方。
    pub fn wants(self) -> &'static str {
        match self {
            View::Graph => {
                "`graph` にできるのは隣接リスト（`adj` の結果のような `[[int]]`・`[[(int, 重み)]]`）"
            }
            View::Tree => {
                "`tree` にできるのは隣接リスト（`adj` の結果のような `[[int]]`・`[[(int, 重み)]]`）、親の番号の列 `[int]`、`dsu`"
            }
            View::Grid => "`grid` にできるのは `[[T]]` と `[str]`",
            View::Heap => "`heap` にできるのは `minheap`・`maxheap` と `[T]`",
            _ => "`as` を外すと、型に合う見せ方になる",
        }
    }
}

fn adjacency(t: &Ty) -> bool {
    let Ty::Vec(row) = t else { return false };
    let Ty::Vec(e) = &**row else { return false };
    match &**e {
        Ty::Int => true,
        Ty::Tuple(ts) => ts.first() == Some(&Ty::Int),
        _ => false,
    }
}

/// 値を JSON にできる型か。中身を外から読めないもの（クロージャ、範囲、`fenwick`、フローなど）は不可。
pub fn recordable(hir: &Hir, typed: &TypedHir, t: &Ty) -> bool {
    fn go(hir: &Hir, typed: &TypedHir, t: &Ty, seen: &mut Vec<StructId>) -> bool {
        match t {
            Ty::Closure(_) | Ty::Range | Ty::Unit | Ty::Never | Ty::Error => false,
            Ty::Opaque(o) => matches!(o, OpaqueTy::Dsu | OpaqueTy::IntervalSet),
            Ty::Tuple(ts) | Ty::Coll(_, ts) => ts.iter().all(|x| go(hir, typed, x, seen)),
            Ty::Vec(e) => go(hir, typed, e, seen),
            Ty::Acl(i) => go(hir, typed, &typed.acl_sites[*i as usize].s, seen),
            Ty::Struct(s) => {
                if seen.contains(s) {
                    return true;
                }
                seen.push(*s);
                hir.structs[s.index()]
                    .fields
                    .iter()
                    .all(|f| go(hir, typed, &Ty::from_hir(hir, &f.ty), seen))
            }
            _ => true,
        }
    }
    go(hir, typed, t, &mut Vec::new())
}
