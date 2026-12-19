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
        RuntimeId::Range => (include_str!("../runtime/range.both.cpp"), ""),
        RuntimeId::In => (
            include_str!("../runtime/in.both.cpp"),
            include_str!("../runtime/in.debug.cpp"),
        ),
        RuntimeId::Out => (include_str!("../runtime/out.both.cpp"), ""),
    }
}
