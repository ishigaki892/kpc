//! 印の無い引数と `for` の変数の写し（C++出力 3.1 の 10）。値が変わらないことは
//! `tests/programs/run/alias.kp` で確かめ、ここでは要らない写しを作らないことを確かめる。

use kpc::{Mode, Options, RootKind};

/// 本体の C++（先頭コメントとランタイムを除く）。
fn body(src: &str) -> String {
    let o = kpc::convert(
        src.as_bytes(),
        &Options {
            mode: Mode::Submit,
            root: RootKind::Top,
            line_directives: true,
            profile: false,
            trace: false,
            src_name: "main.kp".into(),
            out_name: "main.cpp".into(),
        },
    );
    let cpp = o
        .emitted
        .unwrap_or_else(|| panic!("{}{:?}", o.diagnostics, o.internal))
        .cpp;
    cpp.lines()
        .filter(|l| !l.starts_with("//") && l.contains("u_"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[track_caller]
fn copies(src: &str, yes: bool) {
    let b = body(src);
    assert_eq!(b.contains("> kp_t"), yes, "{b}");
}

#[test]
fn copies_only_when_written() {
    // 呼び出し先が書き換える
    copies("a = [1]\nfn f(b) { a.push(1); len(b) }\nprint(f(a))", true);
    copies(
        "a = [1]\nfn f(b, ref c) { c.push(1); len(b) }\nprint(f(a, a))",
        true,
    );
    // 別の変数
    copies(
        "a = [1]\nc = [2]\nfn f(b) { a.push(1); len(b) }\nprint(f(c))",
        false,
    );
    copies(
        "a = [1]\nc = [2]\nfn f(b, ref c) { c.push(1); len(b) }\nprint(f(a, c), f(c, a))",
        false,
    );
    // 再帰に渡す自分のローカル変数と、向きを入れ替えて渡す ref
    copies(
        "fn f(p, d) {\n    if d == 0 { return len(p) }\n    q = p\n    q.push(d)\n    f(q, d - 1)\n}\nprint(f([0], 3))",
        false,
    );
    copies(
        "fn g(ref a, b) { a[0] = b[0] }\nfn f(ref a, ref b, d) {\n    g(a, b)\n    if d > 0 { f(b, a, d - 1); }\n}\nx = [1]\ny = [2]\nf(x, y, 3)\nprint(x, y)",
        false,
    );
    // 典型的な DFS
    copies(
        "g = [[1], [0]]\nseen = [false; 2]\nfn dfs(g, v, ref seen) {\n    seen[v] = true\n    for u in g[v] { if !seen[u] { dfs(g, u, seen) } }\n}\ndfs(g, 0, seen)\nprint(seen)",
        false,
    );
}

/// 数値などは値で受け、配列の要素の参照は書き換えるときだけ写す。
#[test]
fn loop_variables() {
    let b = body("a = [[1], [2]]\nfor r in a { print(len(r)) }\nfor x in a[0] { print(x) }");
    assert!(b.contains("for (const std::vector<i64>& u_r : u_a)"), "{b}");
    assert!(b.contains("for (i64 u_x : u_a[0LL])"), "{b}");
    let b = body("a = [[1], [2]]\nfor r in a { a[1] = r }");
    assert!(b.contains("for (std::vector<i64> u_r : u_a)"), "{b}");
}

/// 検査ノードが引数の写しを持たない（持つと、式の重なり 1 段ごとに木が 2 倍になって終わらない）。
#[test]
fn long_expressions_stay_linear() {
    let n = 2000;
    let sum = vec!["a"; n].join(" + ");
    let deep = format!("{}a{}", "(a - ".repeat(100), ")".repeat(100));
    let neg = format!("{}a{}", "-(".repeat(50), ")".repeat(50));
    let div = format!("{}m{}", "m / (".repeat(100), ")".repeat(100));
    let shl = vec!["a"; 100].join(" << ");
    let src =
        format!("mod 998244353\na = 1\nm: mint = 2\nprint({sum}, {deep}, {neg}, {div}, {shl})");
    // kpc と同じ大きさのスタックで動かす
    let b = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || body(&src))
        .unwrap()
        .join()
        .unwrap();
    // 値の数と、宣言の 1 つ。引き算・シフトの入れ子も写さない
    assert_eq!(b.matches("u_a").count(), n + 101 + 1 + 100 + 1);
    assert_eq!(b.matches("u_m").count(), 101 + 1);
}
