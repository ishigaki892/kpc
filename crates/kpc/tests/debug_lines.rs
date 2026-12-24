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

/// C++ の各行が指す元の行。g++ と同じく、`#line` の後は 1 行ごとに 1 つ進める。
fn mapped(cpp: &str) -> Vec<(usize, String)> {
    let mut at: Option<usize> = None;
    let mut out = Vec::new();
    for l in cpp.lines() {
        if let Some(rest) = l.strip_prefix("#line ") {
            let (n, name) = rest.split_once(' ').unwrap();
            at = (name == "\"main.kp\"").then(|| n.parse().unwrap());
        } else if let Some(n) = &mut at {
            out.push((*n, l.trim().to_string()));
            *n += 1;
        }
    }
    out
}

/// `needle` を含む行が指す元の行（複数あれば全部）。
fn lines_of(map: &[(usize, String)], needle: &str) -> Vec<usize> {
    let v: Vec<usize> = map
        .iter()
        .filter(|(_, t)| t.contains(needle))
        .map(|(n, _)| *n)
        .collect();
    assert!(!v.is_empty(), "{needle} が無い:\n{map:#?}");
    v
}

#[test]
fn loop_scaffolding_stays_on_its_own_line() {
    // `for i in 0..=2` は C++ では 10 行ほどになる。どの行も 2 行目を指し、後の文の行に重ならない
    let src = "\
fn main() {
    for i in 0..=2 {
        print(i)
    }
    a = [1]
    a.push(2)
    b = 3
    a.push(b)
    print(a[0])
}
";
    let map = mapped(&debug_cpp(src));
    for s in [
        "kp_range_incl",
        "while (kp_cnt",
        "= kp_cur1;",
        "--kp_cnt",
        "kp_cur1 = (i64)",
    ] {
        assert_eq!(lines_of(&map, s), [2], "{s}");
    }
    assert_eq!(lines_of(&map, "kp_print_int(u_i"), [3]);
    assert_eq!(lines_of(&map, "u_a = "), [5]);
    assert_eq!(lines_of(&map, "u_b = "), [7]);
    assert!(map.iter().all(|(n, _)| *n <= 9), "{map:#?}");
}

#[test]
fn else_if_points_at_its_own_line() {
    let src = "\
read n: int
if n < 0 {
    print(1)
    // 注釈

} else if n < 5 {
    print(2)
} else {
    print(3)
}
print(4)
";
    let cpp = debug_cpp(src);
    let map = mapped(&cpp);
    assert_eq!(lines_of(&map, "if (u_n < 0LL)"), [2]);
    assert_eq!(lines_of(&map, "} else if (u_n < 5LL)"), [6]);
    assert_eq!(lines_of(&map, "kp_print_int(2LL)"), [7]);
    assert_eq!(lines_of(&map, "kp_print_int(4LL)"), [11]);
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
