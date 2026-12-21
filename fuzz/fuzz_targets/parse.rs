//! 字句解析と構文解析が、どんなバイト列でもパニックせずに終わること（字句・構文 11.1）。
#![no_main]

use kpc_base::{DiagnosticSink, StrTable};
use kpc_syntax::{new_interner, parse_source};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let r = parse_source(data, &mut interner, &mut strs, &mut sink);
    assert_eq!(r.ast.spans.len(), r.ast.node_count as usize);
    // 整形の確かめ（AST・コメントが同じ、2 回かけて同じ）が失敗しない
    if let Err(kpc_syntax::fmt::FmtError::Bug(m)) = kpc_syntax::fmt::format(data) {
        panic!("{m}");
    }
});
