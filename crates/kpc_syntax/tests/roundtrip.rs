//! 往復テスト（字句・構文 11.1）：読む → 印字 → 読む で同じ AST（位置と NodeId を除く）。
//! 括弧をすべて明示した印字も読み戻し、`Paren` を外して比べる（優先順位の確認）。

mod common;

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::sexpr::SexprPrinter;
use kpc_syntax::{new_interner, parse_source, printer::print_ast};
use std::path::PathBuf;

/// (S 式, Paren を外した S 式, 印字, 全部括弧の印字)
fn parse_and_print(src: &[u8]) -> (String, String, String, String) {
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let r = parse_source(src, &mut interner, &mut strs, &mut sink);
    let file = SourceFile::new("main.kp", src.to_vec());
    assert!(!sink.has_errors(), "{}", sink.render_all(&file));
    common::check_node_ids(&r.ast);
    let sx = |strip| {
        SexprPrinter {
            interner: &interner,
            strs: &strs,
            strip_paren: strip,
            loose_semi: false,
        }
        .items(&r.ast.items)
    };
    (
        sx(false),
        sx(true),
        print_ast(&r.ast, &interner, &strs, false),
        print_ast(&r.ast, &interner, &strs, true),
    )
}

fn check_roundtrip(name: &str, src: &[u8]) {
    let (sx1, strip1, printed, full) = parse_and_print(src);
    let (sx2, _, printed2, _) = parse_and_print(printed.as_bytes());
    assert_eq!(sx1, sx2, "{name}: 往復で AST が変わった。印字:\n{printed}");
    assert_eq!(printed, printed2, "{name}: 印字が冪等でない");
    let (_, strip3, _, _) = parse_and_print(full.as_bytes());
    assert_eq!(
        strip1, strip3,
        "{name}: 括弧をすべて明示した印字で AST が変わった。印字:\n{full}"
    );
}

fn program_files() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs");
    let mut v = Vec::new();
    for dir in ["spec", "syntax"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "kp") {
                v.push(p);
            }
        }
    }
    v.sort();
    v
}

#[test]
fn roundtrip_program_files() {
    let files = program_files();
    assert!(files.len() >= 15);
    for p in files {
        let src = std::fs::read(&p).unwrap();
        check_roundtrip(&p.display().to_string(), &src);
    }
}

#[test]
fn roundtrip_snippets() {
    for src in [
        "-2 ** 2",
        "2 ** -1",
        "a & 1 == 0",
        "a - -b",
        "- -a",
        "x = a.b.c(d)[e].f",
        "x = 1 .0",
        "x = f\"{ {1} }\"",
        "x = f\"{ match a { 0 => 1, _ => 2 } }\"",
        "x = [y for (a, b) in c]",
        "if a { } else { }",
        "x = |a| |b| a + b",
    ] {
        check_roundtrip(src, src.as_bytes());
    }
}

#[test]
fn full_parens_shows_precedence() {
    let (_, _, _, full) = parse_and_print(b"x = a + b * c == d && e || f");
    assert_eq!(full, "x = ((((a + (b * c)) == d) && e) || f)\n");
    let (_, _, _, full) = parse_and_print(b"y = -2 ** 2");
    assert_eq!(full, "y = (-(2 ** 2))\n");
}

#[test]
fn sample_ast_snapshots() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs/spec");
    for name in [
        "sample_bfs",
        "sample_dfs",
        "sample_knapsack",
        "sample_ceil_div",
    ] {
        let src = std::fs::read(root.join(format!("{name}.kp"))).unwrap();
        let (sx, _, printed, _) = parse_and_print(&src);
        insta::assert_snapshot!(format!("ast_{name}"), sx);
        insta::assert_snapshot!(format!("printed_{name}"), printed);
    }
}

#[test]
fn generic_structs() {
    check_roundtrip(
        "型引数",
        b"struct P<A, B> { a: A, b: [P<A, B>] }\nimpl P<A, B> { fn f(self) -> option<A> { none } }\nx: P<int, map<int, P<int, int>>> = y\nz: option<option<int>>= w\n",
    );
}
