//! シグネチャヘルプのテスト（LSP 7.10）。`$0` はカーソルの印。

use kpc_lsp::analysis::analyze;
use kpc_lsp::line_index::Encoding;
use kpc_lsp::requests::Views;
use kpc_lsp::sighelp;
use lsp_types as lt;

fn cursor(src: &str) -> (String, lt::Position) {
    let i = src.find("$0").unwrap();
    let before = &src[..i];
    let line = before.matches('\n').count() as u32;
    let col = before.rsplit('\n').next().unwrap().encode_utf16().count() as u32;
    (src.replace("$0", ""), lt::Position::new(line, col))
}

/// 「型 @今の引数」の列。
fn sigs(src: &str) -> Vec<String> {
    let (text, pos) = cursor(src);
    let snap = analyze(text.as_bytes(), 1, Encoding::Utf16);
    match sighelp::signature_help(&Views::current(&snap), pos) {
        None => Vec::new(),
        Some(h) => h
            .signatures
            .iter()
            .map(|s| format!("{} @{}", s.label, s.active_parameter.unwrap()))
            .collect(),
    }
}

#[test]
fn user_functions() {
    let f = "fn f(a: int, ref b: [int], k = 1) -> int {\n    b.push(a)\n    k\n}\nv = [0]\nprint(f(1, v))\n";
    assert_eq!(
        sigs(&format!("{f}x = f($0)\n")),
        ["fn f(a: int, ref b: [int], k: int = 1) -> int @0"]
    );
    assert_eq!(
        sigs(&format!("{f}x = f(1, [2, 3], $0)\n")),
        ["fn f(a: int, ref b: [int], k: int = 1) -> int @2"]
    );
    // 名前付き引数はその仮引数
    assert_eq!(
        sigs(&format!("{f}x = f(1, v, k = 2$0)\n")),
        ["fn f(a: int, ref b: [int], k: int = 1) -> int @2"]
    );
    // 配列の中は外側の呼び出しの引数として数える
    assert_eq!(
        sigs(&format!("{f}x = f(1, [2, $0\n")),
        ["fn f(a: int, ref b: [int], k: int = 1) -> int @1"]
    );
    // 打ちかけの行（構文エラー）でも、閉じ括弧を補って引く
    assert_eq!(
        sigs(&format!("{f}x = f(1, $0\n")),
        ["fn f(a: int, ref b: [int], k: int = 1) -> int @1"]
    );
    // 推論した型はすべてのインスタンスで同じときだけ
    let g = "fn g(a, b) { a + b }\nprint(g(1, 2), g(1, 0.5))\n";
    assert_eq!(
        sigs(&format!("{g}y = g(3, $0)\n")),
        ["fn g(a: int, b) -> int @1"]
    );
}

#[test]
fn methods_structs_builtins() {
    let p = "struct P {\n    x: int,\n    y: float,\n}\nimpl P {\n    fn scale(self, k: float) -> float { self.y * k }\n}\n";
    assert_eq!(sigs(&format!("{p}q = P($0)\n")), ["P(x: int, y: float) @0"]);
    assert_eq!(
        sigs(&format!("{p}q = P(1, 0.5)\nprint(q.scale($0))\n")),
        ["fn P::scale(k: float) -> float @0"]
    );
    // 組み込み関数（可変長は最後の仮引数のまま）
    assert_eq!(
        sigs("print(1, 2, $0)\n"),
        ["print(...: any, sep: str = \" \", end: str = \"\\n\") @0"]
    );
    assert_eq!(
        sigs("print(1, sep = $0)\n"),
        ["print(...: any, sep: str = \" \", end: str = \"\\n\") @1"]
    );
    // 多重定義は全部
    assert_eq!(sigs("x = max($0)\n").len(), 2);
    // 組み込みのメソッド
    assert_eq!(sigs("a = [1]\na.push($0)\n"), ["a.push(x: T) @0"]);
    assert_eq!(
        sigs("seg = segtree([1], op = |a, b| a + b, e = 0)\nprint(seg.prod(0, $0))\n"),
        [
            "seg.prod(l: int, r: int) -> S @1",
            "seg.prod(r: range) -> S @1"
        ]
    );
    // 型の変換
    assert_eq!(
        sigs("x = int($0)\n"),
        ["int(x: N | char | bool | enum) -> int @0"]
    );
    assert_eq!(
        sigs("mod 7\nx = mint<7>($0)\n"),
        ["mint(x: int | i128) -> mint @0"]
    );
    // クロージャを持つ変数
    assert_eq!(
        sigs("h = |p, q| p * q + 0.5\nprint(h(1, 2))\nprint(h(1, $0))\n"),
        ["h(p: int, q: int) -> float @1"]
    );
}

#[test]
fn not_a_call() {
    // `(` が前のトークンと別の行
    assert!(sigs("x = 1\n(2 + $0)\n").is_empty());
    // ブロックの中
    assert!(sigs("fn f(a) {\n    $0\n}\n").is_empty());
}
