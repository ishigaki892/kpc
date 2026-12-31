//! 受け手の型ごとの組み込みのメソッドの名前（打ち間違いの候補に使う）。言語サーバーの説明の表と
//! 同じ中身であることは `kpc_lsp` のテストで確かめる。

use crate::ty::{CollTy, OpaqueTy, Ty};

const SEARCH: &[&str] = &["ge", "gt", "le", "lt"];

/// `t` で呼べる組み込みのメソッド。構造体・列挙型は利用者のメソッドだけなので空。
pub fn builtin_methods(t: &Ty) -> Vec<&'static str> {
    let own: &[&str] = match t {
        Ty::Vec(_) | Ty::Coll(CollTy::Vec, _) => &[
            "push",
            "pop",
            "insert",
            "remove_at",
            "index",
            "extend",
            "count",
            "sort",
            "rev",
            "dedup",
            "sort_by_key",
            "sorted_by_key",
            "sort_by_arg",
            "sorted_by_arg",
            "map",
        ],
        Ty::Coll(CollTy::Deque, _) => &["push_front", "push_back", "pop_front", "pop_back"],
        Ty::Coll(CollTy::Set, _) => &["insert", "remove"],
        Ty::Coll(CollTy::OrdSet, _) => &["insert", "remove", "kth", "rank"],
        Ty::Coll(CollTy::HashSet, _) => &["insert", "remove"],
        Ty::Coll(CollTy::MultiSet, _) => &["insert", "remove_one", "remove_all", "count"],
        Ty::Coll(CollTy::OrdMultiSet, _) => {
            &["insert", "remove_one", "remove_all", "count", "kth", "rank"]
        }
        Ty::Coll(CollTy::Map | CollTy::HashMap, _) => &["remove", "get"],
        Ty::Coll(CollTy::MinHeap | CollTy::MaxHeap, _) => &["push", "pop", "top"],
        Ty::Coll(CollTy::Option, _) => &["is_some", "is_none", "get"],
        Ty::Range => &["rev", "step"],
        Ty::Mint(_) | Ty::Dmint(_) => &["val", "inv"],
        Ty::Str => &[
            "count",
            "index",
            "starts_with",
            "ends_with",
            "split",
            "replace",
            "upper",
            "lower",
            "join",
            "rev",
        ],
        Ty::Char => &["is_digit", "is_alpha", "is_upper", "is_lower"],
        Ty::Int | Ty::I128 | Ty::Float | Ty::F80 => &["max", "min", "abs_diff", "bit"],
        Ty::Acl(_) => &[
            "set",
            "get",
            "prod",
            "all_prod",
            "apply",
            "max_right",
            "min_left",
        ],
        Ty::Opaque(o) => match o {
            OpaqueTy::Dsu => &["merge", "same", "leader", "size", "groups"],
            OpaqueTy::Fenwick => &["add", "sum"],
            OpaqueTy::SccGraph => &["add_edge", "scc"],
            OpaqueTy::MfGraph | OpaqueTy::McfGraph => &["add_edge", "flow"],
            OpaqueTy::TwoSat => &["add_clause", "satisfiable", "answer"],
            OpaqueTy::IntervalSet => &["insert", "remove", "get", "covered", "covered_len", "mex"],
            OpaqueTy::RollingHash => &["get", "lcp"],
        },
        _ => &[],
    };
    let mut out = own.to_vec();
    let sorted = matches!(
        t,
        Ty::Coll(
            CollTy::Set | CollTy::OrdSet | CollTy::MultiSet | CollTy::OrdMultiSet | CollTy::Map,
            _
        )
    );
    if sorted {
        out.extend(SEARCH);
    }
    let form: &[&str] = match t {
        Ty::Vec(_) | Ty::Coll(CollTy::Vec, _) => &[
            "len",
            "max",
            "min",
            "sum",
            "sorted",
            "reversed",
            "argmax",
            "argmin",
            "max_by_key",
            "min_by_key",
            "find",
            "fold",
            "all",
            "any",
            "enumerate",
            "prefix",
            "compress",
            "rle",
        ],
        Ty::Str => &["len", "sorted", "reversed", "rle"],
        Ty::Range => &["len", "sum"],
        _ => &[],
    };
    out.extend(form);
    if matches!(t, Ty::Coll(k, _) if !matches!(k, CollTy::Vec | CollTy::Option)) {
        out.extend([
            "len",
            "max",
            "min",
            "sum",
            "sorted",
            "reversed",
            "all",
            "any",
            "enumerate",
            "prefix",
            "compress",
            "rle",
        ]);
    }
    out
}
