//! 名前解決のテスト（全体 6.1）。診断は「コード@行:列」で、キャプチャ・グローバル・定数の
//! 値は HIR を直接見て確かめる。型推論より前で止まる構文も扱える（名前解決だけを動かす）。

use kpc_base::{DiagnosticSink, Interner, SourceFile, StrTable};
use kpc_sema::hir::*;
use kpc_syntax::{new_interner, parse_source};

struct R {
    hir: Hir,
    interner: Interner,
    diags: Vec<String>,
    rendered: String,
}

fn resolve(src: &str) -> R {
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
    let res = kpc_sema::resolve::resolve(&r.ast, &interner, &strs, &mut sink);
    let diags = sink
        .sorted()
        .iter()
        .map(|d| {
            let lc = file.line_col(d.span.lo);
            format!("{}@{}:{}", d.code, lc.line, lc.col)
        })
        .collect();
    R {
        hir: res.hir,
        interner,
        diags,
        rendered: sink.render_all(&file),
    }
}

fn ok(src: &str) -> R {
    let r = resolve(src);
    assert!(r.diags.is_empty(), "入力: {src:?}\n{}", r.rendered);
    r
}

fn err(src: &str, expected: &[&str]) {
    let r = resolve(src);
    assert_eq!(r.diags, expected, "入力: {src:?}\n{}", r.rendered);
}

impl R {
    fn fn_named(&self, name: &str) -> &HirFn {
        self.hir
            .fns
            .iter()
            .find(|f| self.interner.resolve(f.name) == name)
            .unwrap_or_else(|| panic!("関数 {name} が無い"))
    }

    fn caps(&self, cs: &[Capture]) -> Vec<String> {
        cs.iter()
            .map(|c| match c {
                Capture::Var(s) => self.interner.resolve(self.hir.sym(*s).name).to_string(),
                Capture::Memo(f) => {
                    format!("memo:{}", self.interner.resolve(self.hir.func(*f).name))
                }
            })
            .collect()
    }

    fn fn_caps(&self, name: &str) -> Vec<String> {
        self.caps(&self.fn_named(name).captures)
    }

    fn sym_named(&self, name: &str) -> &Symbol {
        self.hir
            .symbols
            .iter()
            .find(|s| self.interner.resolve(s.name) == name)
            .unwrap_or_else(|| panic!("シンボル {name} が無い"))
    }

    fn is_global(&self, name: &str) -> bool {
        matches!(
            self.sym_named(name).kind,
            SymbolKind::TopVar { global: true }
        )
    }

    fn const_value(&self, name: &str) -> Option<i128> {
        self.hir
            .consts
            .iter()
            .find(|c| self.interner.resolve(c.name) == name)
            .unwrap()
            .int_value
    }
}

#[test]
fn nested_functions_capture_and_hoist() {
    // 後で代入する外側の変数も見える（巻き上げ。未決事項 23）
    let r = ok(
        "fn main() {\n    fn dfs(v: int) {\n        seen[v] = true\n        go(v)\n    }\n    fn go(v: int) {\n        print(cnt, v)\n    }\n    seen = [false; 3]\n    cnt = 0\n    dfs(0)\n}",
    );
    assert_eq!(r.fn_caps("go"), ["cnt"]);
    // 呼び出し先のキャプチャも合わせる（不動点）
    assert_eq!(r.fn_caps("dfs"), ["seen", "cnt"]);
    assert_eq!(r.fn_caps("main"), Vec::<String>::new());
}

#[test]
fn top_level_variables_become_global() {
    let r = ok("n = 3\nm = 4\nfn f() { print(n) }\nf()\nprint(m)");
    assert!(r.is_global("n"));
    assert!(!r.is_global("m"));
    // testcases の本体から参照されてもグローバル
    let r = ok("k = 1\ntestcases {\n    print(k)\n}");
    assert!(r.is_global("k"));
    // 最上位のクロージャはキャプチャで済む
    let r = ok("y = 2\nf = |x: int| x + y\nprint(f(1))");
    assert!(!r.is_global("y"));
    assert_eq!(r.caps(&r.hir.closures[0].captures), ["y"]);
}

#[test]
fn nonlocal_and_closures() {
    let r = ok(
        "fn main() {\n    i = 0\n    fn inc() {\n        nonlocal i\n        i = i + 1\n    }\n    inc()\n}",
    );
    assert_eq!(r.fn_caps("inc"), ["i"]);
    err(
        "fn main() {\n    i = 0\n    fn inc() {\n        i = 1\n    }\n}",
        &["R0002@4:9"],
    );
    err("fn f() {\n    nonlocal z\n}", &["R0009@2:14"]);
    // クロージャの本体は関数と同じスコープ
    err(
        "fn main() {\n    s = 0\n    f = |x: int| { s = x }\n}",
        &["R0002@3:20"],
    );
    let r = ok("fn main() {\n    s = 0\n    f = |x: int| { nonlocal s\n s = x }\n}");
    assert_eq!(r.caps(&r.hir.closures[0].captures), ["s"]);
}

#[test]
fn memo_containers() {
    // ブロックの中の memo fn は入れ物をキャプチャし、呼ぶ側にも伝わる
    let r = ok(
        "fn main() {\n    memo fn f(n: int) -> int { if n < 2 { n } else { f(n - 1) + f(n - 2) } }\n    fn g() -> int { f(10) }\n    print(g())\n    f.clear()\n}",
    );
    assert_eq!(r.fn_caps("f"), ["memo:f"]);
    assert_eq!(r.fn_caps("g"), ["memo:f"]);
    // 最上位の memo fn の入れ物はグローバル（キャプチャしない）
    let r = ok("memo fn h(n: int) -> int { n }\nprint(h(1))");
    assert!(r.fn_caps("h").is_empty());
    // memo[N, M] は定義より前に呼べない（呼び出し先を通しても。全体 6.1 の 7）
    err(
        "fn g() -> int { f(1) }\nprint(g())\nread N: int\nmemo[N] fn f(i: int) -> int { i }",
        &["R0012@2:7"],
    );
    err(
        "read N: int\nmemo[N] fn f(i: int) -> int { i }\nprint(f(1))",
        &[],
    );
}

#[test]
fn constants() {
    let r = ok(
        "const MOD = 10 ** 9 + 7\nconst N = 1 << 20\nconst M = -7 / 2\nconst A = N - MOD\nconst E = 1e-9",
    );
    assert_eq!(r.const_value("MOD"), Some(1_000_000_007));
    assert_eq!(r.const_value("N"), Some(1 << 20));
    assert_eq!(r.const_value("M"), Some(-4));
    assert_eq!(r.const_value("A"), Some((1 << 20) - 1_000_000_007));
    assert_eq!(r.const_value("E"), None);
    // 単項 `-` の直下のリテラルは先に符号を付ける
    let r = ok("const X = -170141183460469231731687303715884105728");
    assert_eq!(r.const_value("X"), Some(i128::MIN));
    err("const B = 1 << 127", &["R0013@1:11"]);
    err("const C = 1 / 0", &["R0013@1:11"]);
    err("const P = Q + 1\nconst Q = P", &["R0015@2:11"]);
    // mint の法と mod の範囲
    let r = ok("const P = 998244353\nx: mint<P> = 1");
    let _ = r;
    err("x: mint<0> = 1", &["R0014@1:1"]);
    err("mod 4294967296", &["R0014@1:5"]);
    err("const F = 1.5\nx: mint<F> = 1", &["R0020@2:9"]);
}

#[test]
fn defaults_and_params() {
    ok("const M = 998244353\nfn f(x: int, m = M, t = (1, [2, 3])) { }");
    err("fn f(x = 1, y: int) { }", &["R0010@1:13"]);
    err("n = 3\nfn f(x = n) { }", &["R0011@2:10"]);
    err("fn g() -> int { 1 }\nfn f(x = g()) { }", &["R0011@2:10"]);
    err("fn f(a: int, a: int) { }", &["R0006@1:14"]);
}

#[test]
fn values_and_calls() {
    // 関数は値にできない（未決事項 8）
    err("fn f() { }\ng = f", &["R0008@2:5"]);
    err("const K = 3\nK(1)", &["R0016@2:1"]);
    err("struct P { x: int }\nq = P", &["R0016@2:5"]);
    ok("struct P { x: int, y: int }\np = P(1, 2)\nq = P { x: 1, y: 2 }\nprint(int(p.x))");
    ok("enum Dir { U, D }\nd = Dir::U");
    err("enum Dir { U, D }\nd = Dir::L", &["R0001@2:10"]);
    ok("dmint<1>::set_mod(7)");
    // adj の引数の directed / undirected
    let r = ok("read N: int\ng = adj(N, [(0, 1)], directed)");
    let _ = r;
}

#[test]
fn control_positions() {
    err("while true { break 1 }", &["R0017@1:20"]);
    ok("x = loop { break 1 }");
    err("print(self)", &["R0018@1:7"]);
    ok(
        "struct P { x: int }\nimpl P {\n    fn get(self) -> int { self.x }\n    fn +(self, o: P) -> P { P(self.x + o.x) }\n}",
    );
    err(
        "struct P { x: int }\nimpl P {\n    fn get(self) { }\n    fn get(self) { }\n}",
        &["R0006@4:8"],
    );
    // testcases の中の return は使える
    ok("testcases {\n    return\n}");
}

#[test]
fn patterns() {
    ok(
        "x = 3\nmatch x {\n    0 | 1 => print(0),\n    n if n < 0 => print(n),\n    _ => print(x),\n}",
    );
    ok("t = (1, 2)\nmatch t {\n    (0, y) | (y, 0) => print(y),\n    _ => {}\n}");
    err(
        "t = (1, 2)\nmatch t {\n    (0, y) | (z, 0) => print(1),\n    _ => {}\n}",
        &["R0019@3:15"],
    );
    // 分岐の代入はブロックに畳む
    ok("x = 3\ncnt = 0\nmatch x {\n    0 => cnt += 1,\n    _ => cnt = 5,\n}");
}

#[test]
fn roots() {
    // gen / brute は最上位の変数を共有しない
    err("n = 3\ngen {\n    print(n)\n}", &["R0001@3:11"]);
    ok("fn f() -> int { 1 }\ngen {\n    print(f())\n}\nbrute {\n    read x: int\n}");
    err("gen { }\ngen { }", &["R0021@2:1"]);
}

#[test]
fn settings() {
    ok("@precision 12\n@yes \"YES\"\n@no \"NO\"\n@stack 512\n@seed 7\n@eps 1e-6\nprint(1)");
    // 知らない設定と、値の形が違う設定
    err("@precison 10\nprint(1)", &["R0022@1:2"]);
    err("@yes 1\nprint(1)", &["R0022@1:2"]);
}

/// 仕様書のサンプルプログラム 4 つが名前解決のエラーなしで読める。DFS の `seen` と `g` は
/// 関数から参照されるのでグローバルになる。
#[test]
fn spec_samples_resolve() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/programs/spec");
    for name in ["bfs", "dfs", "knapsack", "ceil_div"] {
        let src = std::fs::read_to_string(format!("{dir}/sample_{name}.kp")).unwrap();
        let r = resolve(&src);
        assert!(r.diags.is_empty(), "{name}:\n{}", r.rendered);
        if name == "dfs" {
            assert!(r.is_global("seen") && r.is_global("g"));
            assert!(!r.is_global("edges"));
        }
    }
}

/// 型引数の数（R0023）と、際限なく大きくなる型引数（R0024）。
#[test]
fn generic_structs() {
    err("struct A<T, T> { x: T }", &["R0006@1:13"]);
    err("struct B<T> { x: T }\nb: B = B(1)", &["R0023@2:4"]);
    err(
        "struct B<T> { x: T }\nb: B<int, int> = B(1)",
        &["R0023@2:4"],
    );
    err("struct B<T> { x: T }\nimpl B<T, U> {}", &["R0023@2:6"]);
    err("o: option = none", &["R0023@1:4"]);
    err("struct B<T> { x: T }\na: T = 1", &["R0001@2:4"]);
    err("struct P<T> { x: [P<[T]>] }", &["R0024@1:19"]);
    ok("struct P<T, U> { x: [P<U, T>], y: [P<int, [int]>] }");
    // `option`・`some`・`none` は予約語でない
    ok("option = 1\nsome = 2\nnone = 3\nprint(option + some + none)");
    ok("struct option { x: int }\no: option = option(1)");
}
