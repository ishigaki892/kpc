//! 仕様書のコード例がすべて字句の診断なしで読めること（CLAUDE.md 6 章、字句・構文 11.1）。
//! サンプルプログラム 4 つはトークン列をスナップショットにする。

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::{dump_tokens, lex, new_interner};
use std::path::PathBuf;

fn spec_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs/spec")
}

fn spec_files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(spec_dir())
        .expect("tests/programs/spec")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "kp"))
        .collect();
    v.sort();
    v
}

#[test]
fn spec_examples_lex_without_diagnostics() {
    let files = spec_files();
    assert!(files.len() >= 14);
    for path in files {
        let text = std::fs::read(&path).unwrap();
        let mut interner = new_interner();
        let mut strs = StrTable::new();
        let mut sink = DiagnosticSink::new();
        lex(&text, &mut interner, &mut strs, &mut sink);
        let src = SourceFile::new("main.kp", text);
        assert!(
            sink.is_empty(),
            "{}:\n{}",
            path.display(),
            sink.render_all(&src)
        );
    }
}

#[test]
fn sample_token_snapshots() {
    for name in [
        "sample_bfs",
        "sample_dfs",
        "sample_knapsack",
        "sample_ceil_div",
    ] {
        let text = std::fs::read(spec_dir().join(format!("{name}.kp"))).unwrap();
        let mut interner = new_interner();
        let mut strs = StrTable::new();
        let mut sink = DiagnosticSink::new();
        let tokens = lex(&text, &mut interner, &mut strs, &mut sink);
        insta::assert_snapshot!(
            format!("lex_{name}"),
            dump_tokens(&tokens, &interner, &strs)
        );
    }
}
