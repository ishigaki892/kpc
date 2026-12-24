//! 補完のテスト（LSP 7.9）。`$0` はカーソルの印。

use kpc_lsp::analysis::analyze;
use kpc_lsp::complete;
use kpc_lsp::line_index::Encoding;
use kpc_lsp::requests::Views;
use lsp_types as lt;

fn cursor(src: &str) -> (String, lt::Position) {
    let i = src.find("$0").unwrap();
    let before = &src[..i];
    let line = before.matches('\n').count() as u32;
    let col = before.rsplit('\n').next().unwrap().encode_utf16().count() as u32;
    (src.replace("$0", ""), lt::Position::new(line, col))
}

/// 候補を「ラベル [detail]」の行にする（並びは sortText の順）。
fn items(src: &str) -> Vec<String> {
    let (text, pos) = cursor(src);
    let snap = analyze(text.as_bytes(), 1, Encoding::Utf16);
    match complete::complete(&Views::current(&snap), pos, false) {
        None => Vec::new(),
        Some(lt::CompletionResponse::List(l)) => l
            .items
            .iter()
            .map(|i| match &i.detail {
                Some(d) => format!("{} [{d}]", i.label),
                None => i.label.clone(),
            })
            .collect(),
        Some(_) => panic!(),
    }
}

fn labels(src: &str) -> Vec<String> {
    items(src)
        .into_iter()
        .map(|s| s.split(' ').next().unwrap().to_string())
        .collect()
}

#[test]
fn names_in_scope_order() {
    let v = items(
        "const N = 3\nfn f(a: int) -> int {\n    b = a * 2\n    $0\n    b\n}\nx = 1.5\nprint(f(1))\n",
    );
    // 内側（a, b）→ 最上位（N, f, x）→ 組み込み → キーワード。同じ組の中は名前の順
    let pos = |l: &str| {
        v.iter()
            .position(|s| s == l || s.starts_with(&format!("{l} ")))
            .unwrap_or(usize::MAX)
    };
    assert!(pos("a") < pos("b"), "{v:?}");
    assert!(pos("b") < pos("N"));
    assert!(pos("N") < pos("len"));
    assert!(pos("len") < pos("while"));
    assert!(v.contains(&"b [b: int]".to_string()), "{v:?}");
    assert!(v.contains(&"N [const N: int = 3]".to_string()), "{v:?}");
    assert!(v.contains(&"f [fn f(a: int) -> int]".to_string()), "{v:?}");
    assert!(v.contains(&"x [x: float]".to_string()), "{v:?}");
    // 打ちかけの名前でも同じ候補（絞り込みはクライアント）
    let w = labels("abc = 1\nprint(ab$0)\n");
    assert!(w.contains(&"abc".to_string()));
    assert!(w.contains(&"print".to_string()));
}

#[test]
fn unfinished_call_gets_closers() {
    // `f(a, ` と打っている途中でも、閉じ括弧を補って名前を出す
    let v = labels("fn f(p, q) { p + q }\nmine = 1\nprint(f(mine, $0\n");
    assert!(v.contains(&"mine".to_string()), "{v:?}");
}

#[test]
fn members() {
    let src = "struct P {\n    x: int,\n    y: float,\n}\nimpl P {\n    fn norm(self) -> float { self.y }\n    fn +(self, o: P) -> P { o }\n}\np = P(1, 0.5)\nprint(p.$0)\n";
    let v = items(src);
    assert_eq!(
        v,
        ["norm [fn P::norm(self) -> float]", "x [int]", "y [float]"]
    );
    let v = labels("a = [3, 1]\na.sort()\nprint(a.$0)\n");
    for m in ["push", "pop", "sort", "len", "sum", "map"] {
        assert!(v.contains(&m.to_string()), "{m}: {v:?}");
    }
    assert!(!v.contains(&"push_front".to_string()));
    let v = labels("s = set[1]\nprint(s.g$0)\n");
    assert!(
        v.contains(&"ge".to_string()) && v.contains(&"insert".to_string()),
        "{v:?}"
    );
    // 数のメソッド
    assert_eq!(
        labels("n = 1\nprint(n.$0)\n"),
        ["abs_diff", "bit", "max", "min"]
    );
}

#[test]
fn fixed_contexts() {
    assert!(labels("enum D { U, L }\nd = D::$0\n") == ["L", "U"]);
    assert_eq!(labels("x = dmint::$0"), ["set_mod"]);
    let r = labels("read n: $0");
    assert!(r.contains(&"int1".to_string()) && r.contains(&"line".to_string()));
    assert!(!r.contains(&"bool".to_string()));
    let t = labels("struct P { x: int }\nfn f(a: $0) { a }\n");
    assert!(
        t.contains(&"P".to_string()) && t.contains(&"bool".to_string()),
        "{t:?}"
    );
    assert!(!t.contains(&"print".to_string()), "{t:?}");
    let t = labels("fn f(a: int) -> $0");
    assert!(t.contains(&"int".to_string()));
    let s = labels("@$0");
    assert!(s.contains(&"precision".to_string()) && s.contains(&"seed".to_string()));
    // 文字列とコメントの中では出さない
    assert!(labels("x = \"ab$0c\"\n").is_empty());
    assert!(labels("// ab$0c\n").is_empty());
    // 構造体リテラルの `:` の後は式の位置
    let e = labels("struct P { x: int }\nv = 1\np = P { x: $0 }\n");
    assert!(e.contains(&"v".to_string()), "{e:?}");
}

/// 候補 `label` を選んだときに入る文字列（スニペットなら `$0` 付き）。
fn insert(src: &str, label: &str, snippets: bool) -> String {
    let (text, pos) = cursor(src);
    let snap = analyze(text.as_bytes(), 1, Encoding::Utf16);
    let Some(lt::CompletionResponse::List(l)) =
        complete::complete(&Views::current(&snap), pos, snippets)
    else {
        panic!("候補が無い: {src}")
    };
    let it = l.items.iter().find(|i| i.label == label).unwrap();
    let snippet = it.insert_text_format == Some(lt::InsertTextFormat::SNIPPET);
    assert_eq!(snippet, it.insert_text.is_some());
    it.insert_text.clone().unwrap_or(it.label.clone())
}

#[test]
fn calls_insert_parens() {
    let ins = |src: &str, l: &str| insert(src, l, true);
    let f = "fn go(a: int) { print(a) }\nfn run() { print(1) }\n";
    assert_eq!(ins(&format!("{f}g$0\n"), "go"), "go($0)");
    assert_eq!(ins(&format!("{f}r$0\n"), "run"), "run()$0");
    // 組み込みの関数・変数・キーワード
    assert_eq!(ins("x = 1\ny = $0\n", "len"), "len($0)");
    assert_eq!(ins("x = 1\ny = $0\n", "x"), "x");
    assert_eq!(ins("x = 1\ny = $0\n", "if"), "if");
    // メソッド：受け手は引数に数えない
    let a = "a = [3, 1]\n";
    assert_eq!(ins(&format!("{a}a.$0\n"), "push"), "push($0)");
    assert_eq!(ins(&format!("{a}a.$0\n"), "pop"), "pop()$0");
    assert_eq!(ins(&format!("{a}a.$0\n"), "sum"), "sum()$0");
    assert_eq!(ins(&format!("{a}a.$0\n"), "fold"), "fold($0)");
    assert_eq!(ins("x = 1\nprint(x.$0)\n", "max"), "max($0)");
    let p = "struct P {\n    x: int\n}\nimpl P {\n    fn norm(self) -> int { return self.x }\n    fn add(self, d: int) -> int { return self.x + d }\n}\np = P(1)\n";
    assert_eq!(ins(&format!("{p}print(p.$0)\n"), "norm"), "norm()$0");
    assert_eq!(ins(&format!("{p}print(p.$0)\n"), "add"), "add($0)");
    assert_eq!(ins(&format!("{p}print(p.$0)\n"), "x"), "x");
    // すでに `(` があるときと、スニペットを受け取れないクライアント
    assert_eq!(ins(&format!("{a}a.pu$0(1)\n"), "push"), "push");
    assert_eq!(insert(&format!("{a}a.$0\n"), "push", false), "push");
}

#[test]
fn option_and_generic_members() {
    let v = labels("o = some(1)\nprint(o.$0)\n");
    assert_eq!(v, ["get", "is_none", "is_some"]);
    let v = labels("struct P<T> { x: T }\np = P(1)\nprint(p.$0)\n");
    assert_eq!(v, ["x"]);
}
