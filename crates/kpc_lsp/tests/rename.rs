//! 名前の変更のテスト（LSP 7.5）。`$0` はカーソルの印。

use kpc_lsp::analysis::analyze;
use kpc_lsp::line_index::Encoding;
use kpc_lsp::rename;
use lsp_types as lt;

fn cursor(src: &str) -> (String, lt::Position) {
    let i = src.find("$0").unwrap();
    let before = &src[..i];
    let line = before.matches('\n').count() as u32;
    let col = before.rsplit('\n').next().unwrap().encode_utf16().count() as u32;
    (src.replace("$0", ""), lt::Position::new(line, col))
}

/// 名前を変えた本文か、断ったメッセージ。
fn run(src: &str, new: &str) -> Result<String, String> {
    let (text, pos) = cursor(src);
    let snap = analyze(text.as_bytes(), 1, Encoding::Utf16);
    let uri: lt::Uri = "file:///main.kp".parse().unwrap();
    let e = rename::rename(&snap, &uri, pos, new)?;
    let mut edits = e.changes.map(|c| c[&uri].clone()).unwrap_or_default();
    edits.sort_by_key(|e| std::cmp::Reverse((e.range.start.line, e.range.start.character)));
    let mut out = text.clone();
    for ed in edits {
        let lo = snap.index.offset(ed.range.start) as usize;
        let hi = snap.index.offset(ed.range.end) as usize;
        out.replace_range(lo..hi, &ed.new_text);
    }
    Ok(out)
}

#[test]
fn renames_everywhere() {
    // 変数（宣言・読み・書き・nonlocal）
    assert_eq!(
        run("fn f() {\n    c$0nt = 0\n    fn g() {\n        nonlocal cnt\n        cnt += 1\n    }\n    g()\n    cnt\n}\nprint(f())\n", "n"),
        Ok("fn f() {\n    n = 0\n    fn g() {\n        nonlocal n\n        n += 1\n    }\n    g()\n    n\n}\nprint(f())\n".into())
    );
    // 仮引数は名前付き引数も
    assert_eq!(
        run("fn f(a, k$0 = 1) { a + k }\nprint(f(1, k = 2))\n", "step"),
        Ok("fn f(a, step = 1) { a + step }\nprint(f(1, step = 2))\n".into())
    );
    // 構造体・フィールド（型注釈、impl、構造体リテラル、生成の名前付き引数も）
    let p = "struct P$0 { x: int }\nimpl P {\n    fn get(self) -> int { self.x }\n}\nfn mk(v: int) -> P { P { x: v } }\nq: P = P(x = 1)\nprint(mk(2).get(), q.x)\n";
    assert_eq!(
        run(p, "Pt"),
        Ok("struct Pt { x: int }\nimpl Pt {\n    fn get(self) -> int { self.x }\n}\nfn mk(v: int) -> Pt { Pt { x: v } }\nq: Pt = Pt(x = 1)\nprint(mk(2).get(), q.x)\n".into())
    );
    let f = p.replace("struct P$0 { x: int }", "struct P { x$0: int }");
    assert_eq!(
        run(&f, "val"),
        Ok("struct P { val: int }\nimpl P {\n    fn get(self) -> int { self.val }\n}\nfn mk(v: int) -> P { P { val: v } }\nq: P = P(val = 1)\nprint(mk(2).get(), q.val)\n".into())
    );
    // メソッド
    let m = p
        .replace("fn get(self)", "fn g$0et(self)")
        .replace("struct P$0", "struct P");
    assert!(run(&m, "value").unwrap().contains("mk(2).value()"));
    // 列挙子とラベル（`'` を付けても外しても）
    assert_eq!(
        run("enum D { U$0, L }\nd = D::U\nprint(d == D::U)\n", "Up"),
        Ok("enum D { Up, L }\nd = D::Up\nprint(d == D::Up)\n".into())
    );
    let l = "'ou$0ter: for i in 0..3 {\n    if i == 1 { break 'outer }\n}\n";
    assert_eq!(
        run(l, "'done"),
        Ok("'done: for i in 0..3 {\n    if i == 1 { break 'done }\n}\n".into())
    );
    assert_eq!(
        run(l, "done"),
        Ok("'done: for i in 0..3 {\n    if i == 1 { break 'done }\n}\n".into())
    );
}

#[test]
fn refusals() {
    let err = |src: &str, new: &str| run(src, new).unwrap_err();
    assert!(err("print$0(1)\n", "p").contains("組み込み"));
    assert!(
        err(
            "struct P { x: int }\nimpl P {\n    fn get(se$0lf) -> int { self.x }\n}\n",
            "s"
        )
        .contains("self")
    );
    assert!(err("fn ma$0in() {\n    print(1)\n}\n", "start").contains("main"));
    assert!(
        err(
            "struct P { x: int }\nimpl P {\n    fn +$0(self, o: P) -> P { o }\n}\n",
            "add"
        )
        .contains("演算子")
    );
    assert!(err("x$0 = 1\nprint(x)\n", "if").contains("予約語"));
    assert!(err("x$0 = 1\nprint(x)\n", "a b").contains("識別子"));
    assert!(err("fn f$0() { 1 }\nprint(f())\n", "main").contains("main"));
    // 別の名前を隠す・隠される
    assert!(err("a$0 = 1\nb = 2\nprint(a, b)\n", "b").contains("意味が変わる"));
    assert!(err("x = 1\nfn f(y$0) { x + y }\nprint(f(2))\n", "x").contains("意味が変わる"));
    // 組み込みの名前を隠す
    assert!(err("fn f$0(a) { a }\nprint(f(1), len([1]))\n", "len").contains("意味が変わる"));
    // 多相の関数の中の a.x は 2 つのフィールドを指す
    let poly = "struct A { x: int }\nstruct B { x: float }\nfn get(a) { a.x$0 }\nprint(get(A(1)), get(B(0.5)))\n";
    assert!(err(poly, "y").contains("複数"));
    // 呼ばれない関数の中の同じ綴りの .x は指す先が分からない
    let un = "struct A { x$0: int }\nfn unused(a) { a.x }\nprint(A(1).x)\n";
    assert!(err(un, "y").contains("指す先が分からない"));
    // 構文エラーのある版では変えない
    assert!(err("x$0 = (\n", "y").contains("構文エラー"));
}

#[test]
fn prepare_range() {
    let (text, pos) = cursor("'ou$0ter: loop { break 'outer }\n");
    let snap = analyze(text.as_bytes(), 1, Encoding::Utf16);
    let r = rename::prepare(&snap, pos).unwrap();
    let lt::PrepareRenameResponse::RangeWithPlaceholder { range, placeholder } = r else {
        panic!()
    };
    assert_eq!(placeholder, "outer");
    assert_eq!((range.start.character, range.end.character), (1, 6));
}
