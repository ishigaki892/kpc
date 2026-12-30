//! 名前解決・型推論・意味検査のテスト（CLAUDE.md 6 章）。
//! 診断は「コード@行:列」の一覧で、型はダンプのスナップショットで比べる。

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::{new_interner, parse_source};

struct Out {
    diags: Vec<String>,
    rendered: String,
    dump: Option<String>,
}

fn run(src: &str) -> Out {
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let r = parse_source(src.as_bytes(), &mut interner, &mut strs, &mut sink);
    let file = SourceFile::new("main.kp", src.as_bytes().to_vec());
    assert!(
        !sink.has_errors(),
        "構文エラー:\n{}",
        sink.render_all(&file)
    );
    let a = kpc_sema::analyze(&r.ast, &interner, &strs, &mut sink);
    let diags = sink
        .sorted()
        .iter()
        .map(|d| {
            let lc = file.line_col(d.span.lo);
            format!("{}@{}:{}", d.code, lc.line, lc.col)
        })
        // 短い断片ではほとんどの入力に付く。`check.rs` の `s1002_unused_vars` で見る
        .filter(|d| !d.starts_with("S1002@"))
        .collect();
    let dump = a
        .typed
        .as_ref()
        .map(|t| kpc_sema::dump_types(&a.hir, t, &interner, &file));
    Out {
        diags,
        rendered: sink.render_all(&file),
        dump,
    }
}

fn ok(src: &str) -> String {
    let o = run(src);
    assert!(o.diags.is_empty(), "入力: {src:?}\n{}", o.rendered);
    o.dump.unwrap()
}

fn err(src: &str, expected: &[&str]) {
    let o = run(src);
    assert_eq!(o.diags, expected, "入力: {src:?}\n{}", o.rendered);
}

/// ダンプの中に行があるか。
fn has(dump: &str, line: &str) {
    assert!(dump.lines().any(|l| l == line), "{line:?} が無い:\n{dump}");
}

#[test]
fn literal_destinations_3_3() {
    let d = ok("x: float = 0");
    has(&d, "1:12 0: float");
    has(&d, "1:1 x: float");
    // 演算の結果は受け取らないので整数の割り算のまま、変換する（3.3）。警告 T1002 も出る
    let o = run("x: float = 7 / 2");
    assert_eq!(o.diags, ["T1002@1:12"], "{}", o.rendered);
    let d = o.dump.unwrap();
    has(&d, "1:12 7 / 2: int (int -> float)");
    has(&d, "1:12 7: int");
    let d = ok("x: float = -INF");
    has(&d, "1:12 -INF: float");
    let d = ok("x: i128 = INF");
    has(&d, "1:11 INF: i128");
    let d = ok("x = 0\ny: float = x");
    has(&d, "1:1 x: int");
    has(&d, "2:12 x: int (int -> float)");
    let d = ok("x: f80 = 0.1");
    has(&d, "1:10 0.1: f80");
    let d = ok("c = true\nx: float = if c { 0 } else { INF }");
    has(&d, "2:19 0: float");
    has(&d, "2:30 INF: float");
    let d = ok("x: int = -9223372036854775808");
    has(&d, "1:10 -9223372036854775808: int");
}

#[test]
fn widening_and_meet() {
    let d = ok("x = 1\nx = 2.5");
    has(&d, "1:1 x: float");
    has(&d, "1:5 1: float");
    // 連鎖比較の中央の INF は狭い方（7.2 の 2）
    let d = ok("n = 1\nd = 0.5\nb = n < INF < d");
    // 中央の項は狭い方の int に決まる。連鎖比較の項には型変換を記録しない（open-questions Q4）
    has(&d, "3:9 INF: int");
    has(&d, "3:15 d: float");
    let d = ok("a = 3000000000000000000000\nb = a + 1");
    has(&d, "1:1 a: i128");
    has(&d, "2:9 1: i128");
}

#[test]
fn functions_and_returns() {
    let src = "fn f(n: int) -> int {\n    if n == 0 { return 1 }\n    n * f(n - 1)\n}\nprint(f(5))";
    let d = ok(src);
    has(&d, "== f(int) -> int");
    has(&d, "3:9 f(n - 1): int");
    let d = ok("fn g(x: float) { print(x) }\ng(1)\ng(2.5)");
    has(&d, "3:3 2.5: float");
    has(&d, "2:3 1: float");
    has(&d, "== g(float) -> 値なし");
}

#[test]
fn name_errors() {
    err("print(x)", &["R0001@1:7"]);
    err("x = 1\nfn f() { x = 2 }", &["R0002@2:10"]);
    err("x = 1\nfn f() { global x\n x = 2 }", &[]);
    err("fn f() { global y }", &["R0007@1:17"]);
    err("break", &["R0003@1:1"]);
    err("while true { break 'a }", &["R0004@1:20"]);
    err("return 1", &["R0005@1:1"]);
    err("fn f() { }\nfn f() { }", &["R0006@2:4"]);
    // 外側の変数の読み取りと複合代入は宣言なしで書ける
    err("x = 1\nfn f() { x += 1\n print(x) }", &[]);
    // let は常に新しい変数
    err("x = 1\nfn f() { let x = 2\n x = 3 }", &[]);
}

#[test]
fn type_errors() {
    err("x: int = true", &["T0001@1:10"]);
    err("x: int = 1.5", &["T0001@1:10"]);
    err("x = print(1)", &["T0016@1:5"]);
    err("c = true\nx = if c { 1 }", &["T0017@2:5"]);
    err("x = 1.5 % 2", &["T0005@1:5"]);
    err("x = true + 1", &["T0005@1:5"]);
    err("fn f(a: int) { }\nf(1, 2)", &["T0007@2:1"]);
    err("print(1, sepp = \" \")", &["T0008@1:10"]);
    err(
        "x = 170141183460469231731687303715884105728",
        &["T0001@1:5"],
    );
    err("x = -170141183460469231731687303715884105728", &[]);
}

#[test]
fn semantic_errors() {
    err("if 1 { }", &["S0001@1:4"]);
    err("x = 1\nwhile x { x -= 1 }", &["S0001@2:7"]);
    err("b = !3", &["S0001@1:6"]);
    // 文字列も条件に書けない（Q24）
    err("s = \"a\"\nif s { }", &["S0001@2:4"]);
    err("s = \"a\"\nwhile s { }", &["S0001@2:7"]);
    err("s = \"a\"\nb = !s", &["S0001@2:6"]);
    err("s = \"a\"\nb = s && true", &["S0001@2:5"]);
    err("a = [s for s in [\"a\"] if s]", &["S0001@1:26"]);
    err("fn f(a: int) { a = 2 }", &["S0002@1:16"]);
    err("fn f(mut a: int) { a = 2 }", &[]);
    err("for i in 0..3 { i += 1 }", &["S0002@1:17"]);
    err("print(0..3)", &["S0003@1:7"]);
    err("fn main() { }\nprint(1)", &["S0004@2:1"]);
}

#[test]
fn one_error_per_mistake() {
    // 誤った変数を何度使っても型推論のエラーは 1 つ（14 章）
    let src = "x: int = true\ny = x + 1\nz = x * 2\nprint(x)";
    err(src, &["T0001@1:10"]);
}

#[test]
fn deterministic() {
    let src = "read N: int\ns = 0\nfor i in 0..N {\n    s += i * 2\n}\nx: float = s\nprint(s, x)";
    let a = ok(src);
    let b = ok(src);
    assert_eq!(a, b);
    insta::assert_snapshot!("dump_sum", a);
}

/// `int` の掛け算を `i128` の場所へ（T1003）と、`INF` を modint の場所へ（T1004）。
#[test]
fn t1003_t1004_warnings() {
    err("a = 3\nx: i128 = a * a\nprint(x)", &["T1003@2:11"]);
    err(
        "a = 3\ns: i128 = 0\ns += a * a\nt = s + a * 2\nprint(s, t)",
        &["T1003@3:6", "T1003@4:9"],
    );
    ok("const N = 5\na = 3\nx: i128 = N * 2\ny = i128(a) * a\nprint(x, y, a * a)");
    err("mod 7\nx: mint = INF\nprint(x)", &["T1004@2:11"]);
    err("mod 7\nd: [mint] = [INF; 2]\nprint(d)", &["T1004@2:14"]);
    ok("d = [INF; 2]\nx: i128 = INF\ny: float = -INF\nprint(d, x, y)");
}

/// 関数の名前は、クロージャを受け取る所にだけ書ける（R0008）。
#[test]
fn fn_names_as_closures() {
    ok("fn f(x) { x + 1 }\nfn g(a, b) { a + b }\nprint([1].map(f), fold([1], 0, g))");
    err("fn f(x) { x + 1 }\ng = f", &["R0008@2:5"]);
    err("fn f(x) { x + 1 }\nprint(f)", &["R0008@2:7"]);
    err("fn f(ref x) { x += 1 }\nprint([1].map(f))", &["R0008@2:15"]);
}
