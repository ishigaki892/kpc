//! デバッグ用の `#line`（C++出力 9.3）。同じ元の行の宣言が続くときも、宣言ごとに
//! 元の行を指す `#line` を入れ直すことを確かめる。g++ は使わない。

use kpc::{Mode, Options, convert};

fn debug_cpp(src: &str) -> String {
    let o = convert(
        src.as_bytes(),
        &Options {
            mode: Mode::Debug,
            root: kpc::RootKind::Top,
            line_directives: true,
            profile: false,
            trace: false,
            src_name: "main.kp".into(),
            out_name: "main.cpp".into(),
        },
    );
    match o.emitted {
        Some(e) => e.cpp,
        None => panic!("変換できない:\n{}", o.diagnostics),
    }
}

/// `needle` の行の直前の行。
fn line_before<'a>(cpp: &'a str, needle: &str) -> &'a str {
    let lines: Vec<&str> = cpp.lines().collect();
    let i = lines
        .iter()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("{needle} が無い:\n{cpp}"));
    lines[i - 1]
}

#[test]
fn same_source_line_gets_its_own_directive() {
    // 1 つの read 文から 2 つの宣言が出る。2 つ目の宣言の前にも元の行 1 を入れ直す
    let cpp = debug_cpp("read N: int, A: [int; N]\nprint(A[0])\n");
    assert_eq!(
        line_before(&cpp, "u_A = kp_read_vec_int_c"),
        "#line 1 \"main.kp\""
    );
    assert_eq!(
        line_before(&cpp, "u_N = kp_read_int_c"),
        "#line 1 \"main.kp\""
    );
    // 次の文は元の 2 行目を指す
    assert_eq!(
        line_before(&cpp, "kp_print_int(u_A["),
        "#line 2 \"main.kp\""
    );
}

#[test]
fn submit_output_has_no_directives() {
    let o = convert(
        b"read N: int, A: [int; N]\nprint(A[0])\n",
        &Options {
            mode: Mode::Submit,
            root: kpc::RootKind::Top,
            line_directives: true,
            profile: false,
            trace: false,
            src_name: "main.kp".into(),
            out_name: "main.cpp".into(),
        },
    );
    let cpp = o.emitted.expect("変換できる").cpp;
    assert!(!cpp.contains("#line"));
}
