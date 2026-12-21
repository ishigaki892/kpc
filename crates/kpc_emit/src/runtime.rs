//! 固定のランタイム断片（C++出力 8.1）。断片ごとに「両モード」と「デバッグ用だけ」の本文を持つ。

use kpc_lower::ir::RuntimeId;

pub fn fragment(r: RuntimeId) -> (&'static str, &'static str) {
    match r {
        RuntimeId::Core => (include_str!("../runtime/core.both.cpp"), ""),
        RuntimeId::Fail => (include_str!("../runtime/fail.both.cpp"), ""),
        RuntimeId::Inf => (include_str!("../runtime/inf.both.cpp"), ""),
        RuntimeId::Div => (
            include_str!("../runtime/div.both.cpp"),
            include_str!("../runtime/div.debug.cpp"),
        ),
        RuntimeId::Ovf => ("", include_str!("../runtime/ovf.debug.cpp")),
        RuntimeId::Range => (
            include_str!("../runtime/range.both.cpp"),
            include_str!("../runtime/range.debug.cpp"),
        ),
        RuntimeId::In => (
            include_str!("../runtime/in.both.cpp"),
            include_str!("../runtime/in.debug.cpp"),
        ),
        RuntimeId::Out => (include_str!("../runtime/out.both.cpp"), ""),
        RuntimeId::Pow => (
            include_str!("../runtime/pow.both.cpp"),
            include_str!("../runtime/pow.debug.cpp"),
        ),
        RuntimeId::Conv => ("", include_str!("../runtime/conv.debug.cpp")),
        RuntimeId::Dir => (include_str!("../runtime/dir.both.cpp"), ""),
        RuntimeId::Math => ("", include_str!("../runtime/math.debug.cpp")),
        RuntimeId::Num => (
            include_str!("../runtime/num.both.cpp"),
            include_str!("../runtime/num.debug.cpp"),
        ),
        RuntimeId::Nt => (
            include_str!("../runtime/nt.both.cpp"),
            include_str!("../runtime/nt.debug.cpp"),
        ),
        RuntimeId::Idx => (
            include_str!("../runtime/idx.both.cpp"),
            include_str!("../runtime/idx.debug.cpp"),
        ),
        RuntimeId::Coll => (
            include_str!("../runtime/coll.both.cpp"),
            include_str!("../runtime/coll.debug.cpp"),
        ),
        RuntimeId::Ordmset => (include_str!("../runtime/ordmset.both.cpp"), ""),
        RuntimeId::Builtin => (
            include_str!("../runtime/builtin.both.cpp"),
            include_str!("../runtime/builtin.debug.cpp"),
        ),
        RuntimeId::Text => (
            include_str!("../runtime/text.both.cpp"),
            include_str!("../runtime/text.debug.cpp"),
        ),
        RuntimeId::Hash => (include_str!("../runtime/hash.both.cpp"), ""),
        RuntimeId::Memo => (
            include_str!("../runtime/memo.both.cpp"),
            include_str!("../runtime/memo.debug.cpp"),
        ),
        RuntimeId::Clos => ("", include_str!("../runtime/clos.debug.cpp")),
        RuntimeId::Dbg => ("", include_str!("../runtime/dbg.debug.cpp")),
        RuntimeId::Depth => ("", include_str!("../runtime/depth.debug.cpp")),
        RuntimeId::Stack => (include_str!("../runtime/stack.both.cpp"), ""),
        RuntimeId::Acl => (
            include_str!("../runtime/acl.both.cpp"),
            include_str!("../runtime/acl.debug.cpp"),
        ),
        RuntimeId::Modint => (
            include_str!("../runtime/modint.both.cpp"),
            include_str!("../runtime/modint.debug.cpp"),
        ),
        RuntimeId::Iter => (
            include_str!("../runtime/iter.both.cpp"),
            include_str!("../runtime/iter.debug.cpp"),
        ),
        RuntimeId::Comb => (
            include_str!("../runtime/comb.both.cpp"),
            include_str!("../runtime/comb.debug.cpp"),
        ),
        RuntimeId::Graph => (
            include_str!("../runtime/graph.both.cpp"),
            include_str!("../runtime/graph.debug.cpp"),
        ),
        RuntimeId::Rng => (
            include_str!("../runtime/rng.both.cpp"),
            include_str!("../runtime/rng.debug.cpp"),
        ),
    }
}
