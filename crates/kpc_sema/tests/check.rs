//! 意味検査のテスト（全体 6.3、型推論 8.4、docs/errors.md の S の表）。
//! 診断は「コード@行:列」の一覧で比べる。1 つの誤りから 1 つだけ出ることも確かめる。

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::{new_interner, parse_source};

/// 使わない変数の警告（S1002）は、短い断片ではほとんどの入力に付くので外す（`s1002_unused_vars` で見る）。
fn run(src: &str) -> (Vec<String>, String) {
    let (mut d, r) = run_all(src);
    d.retain(|x| !x.starts_with("S1002@"));
    (d, r)
}

fn run_all(src: &str) -> (Vec<String>, String) {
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
    kpc_sema::analyze(&r.ast, &interner, &strs, &mut sink);
    let diags = sink
        .sorted()
        .iter()
        .map(|d| {
            let lc = file.line_col(d.span.lo);
            format!("{}@{}:{}", d.code, lc.line, lc.col)
        })
        .collect();
    (diags, sink.render_all(&file))
}

#[track_caller]
fn err(src: &str, expected: &[&str]) {
    let (d, r) = run(src);
    assert_eq!(d, expected, "入力: {src:?}\n{r}");
}

#[track_caller]
fn ok(src: &str) {
    err(src, &[]);
}

#[test]
fn s0002_read_only() {
    // 要素・フィールドを通した書き換え、書き換えるメソッド、ref への受け渡し
    err("fn f(a: [int]) { a[0] = 1 }", &["S0002@1:18"]);
    err("fn f(a) { a.push(1) }\nb = [0]\nf(b)", &["S0002@1:11"]);
    err("const N = 5\nN += 1", &["S0002@2:1"]);
    err(
        "struct P { x: int }\nimpl P { fn f(self) { self.x = 1 } }\np = P(1)\np.f()",
        &["S0002@2:23"],
    );
    err(
        "fn g(ref a) { a += 1 }\nfn f(a: int) { g(a) }",
        &["S0002@2:18"],
    );
    err("for x in [[1]] { x.push(2) }", &["S0002@1:18"]);
    err(
        "fn f(a: [int]) { for mut x in a { x += 1 } }",
        &["S0002@1:31"],
    );
    err("fn f(a: int) { chmin(a, 0) }", &["S0002@1:22"]);
    // ネストした関数・クロージャの中からの書き換え
    err(
        "fn f(a: [int]) {\n    fn g() { a.push(1) }\n    g()\n}",
        &["S0002@2:14"],
    );
    err(
        "fn f(a: [int]) {\n    h = || a.push(1)\n    h()\n}",
        &["S0002@2:12"],
    );
    ok("fn f(ref a) { a.push(1) }\nb = [0]\nf(b)");
    ok("fn f(mut a) { a.push(1) }\nf([0])");
    ok("struct P { x: int }\nimpl P { fn f(ref self) { self.x = 1 } }\np = P(1)\np.f()");
    // 別のインスタンスでも同じ誤りは 1 つ
    err("fn f(a) { a.push(1) }\nf([0])\nf([0.5])", &["S0002@1:11"]);
}

#[test]
fn s0005_s0006_match() {
    err(
        "enum D { U, L }\nd = D::U\nmatch d { D::U => print(1) }",
        &["S0005@3:1"],
    );
    // ガード付きの分岐は数えない
    err(
        "enum D { U, L }\nd = D::U\nmatch d { D::U => print(1), D::L if true => print(2) }",
        &["S0005@3:1"],
    );
    ok("enum D { U, L }\nd = D::U\nmatch d { D::U => print(1), _ => print(2) }");
    ok("enum D { U, L }\nd = D::U\nmatch d { D::U | D::L => print(1) }");
    err(
        "x = 3\ny = match x { 0 => 1, 1 => 2 }\nprint(y)",
        &["S0006@2:5"],
    );
    ok("x = 3\ny = match x { 0 => 1, n => n }\nprint(y)");
    ok("x = 3\nmatch x { 0 => print(0) }");
    ok("b = true\ny = match b { true => 1, false => 0 }\nprint(y)");
}

#[test]
fn s0007_s0008_comparison_and_hash() {
    let eq_only = "struct P { x: int }\nimpl P { fn ==(self, o: P) { self.x == o.x } }\n";
    err(
        &format!("{eq_only}p = P(1)\nq = P(2)\nprint(p < q)"),
        &["S0007@5:7"],
    );
    ok(&format!(
        "{eq_only}p = P(1)\nq = P(2)\nprint(p == q, p != q)"
    ));
    err(&format!("{eq_only}s = set[P(1)]"), &["S0007@3:1"]);
    // フィールドの型も見る
    err(
        &format!("{eq_only}struct Q {{ s: set<P> }}"),
        &["S0007@3:12"],
    );
    err(
        &format!("{eq_only}a = [P(1)]\nb = sorted(a)"),
        &["S0007@4:5"],
    );
    err(
        "mod 998244353\na: mint = 1\nb: mint = 2\nprint(a < b)",
        &["S0007@4:7"],
    );
    ok("struct P { x: int }\np = P(1)\nq = P(2)\nprint(p < q)");
    let lt_only = "struct P { x: int }\nimpl P { fn <(self, o: P) { self.x < o.x } }\n";
    err(
        &format!("{lt_only}s: hashset<P> = hashset[]\ns.insert(P(1))"),
        &["S0008@3:1"],
    );
    ok(
        "struct P { x: int }\nimpl P {\n    fn <(self, o: P) { self.x < o.x }\n    fn hash(self) -> int { self.x }\n}\ns: hashset<P> = hashset[]\ns.insert(P(1))",
    );
    ok("struct P { x: int }\ns: hashset<P> = hashset[]\ns.insert(P(1))");
}

#[test]
fn s0009_ref_args() {
    err("fn f(ref x) { x += 1 }\nf(1)", &["S0009@2:3"]);
    err(
        "fn f(ref x) { x = true }\na = [false]\nf(a[0])",
        &["S0009@3:3"],
    );
    err(
        "fn f(ref x) { x = true }\na = [false]\nfor mut b in a { f(b) }",
        &["S0009@3:20"],
    );
    err("x = 1\nchmin(x + 0, 3)", &["S0009@2:7"]);
    ok("fn f(ref x) { x += 1 }\na = [1]\nf(a[0])");
}

#[test]
fn s0010_s0011_closures_in_acl_and_globals() {
    err(
        "y = 5\na = [1, 2]\ns = segtree(a, op=|p, q| p + q + y, e=0)",
        &["S0010@3:19"],
    );
    err(
        "y = 0\na = [1]\ns = segtree(a, op=|p, q| p + q, e=y)",
        &["S0010@3:35"],
    );
    ok("a = [1, 2]\ns = segtree(a, op=|p, q| p + q, e=0)");
    // 定数の参照は通す（open-questions Q8.10 の回答）
    ok("const B = 10\na = [1, 2]\ns = segtree(a, op=|p, q| (p + q) % B, e=B - B)");
    err("y = 1\nf = |x| x + y\nfn g() { f(1) }\ng()", &["S0011@2:1"]);
}

#[test]
fn s0012_memo_shape() {
    err(
        "memo fn f(ref x) { x }\na = 1\nprint(f(a))",
        &["S0012@1:11"],
    );
    err("memo fn f(x) { print(x) }\nf(1)", &["S0012@1:9"]);
    err(
        "memo[2, 2, 2, 2] fn f(a, b, c, d) { 0 }\nprint(f(0, 0, 0, 0))",
        &["S0012@1:21"],
    );
}

#[test]
fn s0013_s0014_closure_escape() {
    err(
        "fn mk(y) { |x| x + y }\nf = mk(1)\nprint(f(2))",
        &["S0013@1:12"],
    );
    ok("fn mk() { |x| x + 1 }\nf = mk()\nprint(f(2))");
    err(
        "fs = []\nfor i in 0..3 {\n    fs.push(|x| x + i)\n}\nprint(fs[0](1))",
        &["S0014@3:13"],
    );
    err(
        "p = []\nfor i in 0..3 {\n    f = |x: int| x + i\n    p.push((f, 1))\n}\nprint(p[0].1)",
        &["S0014@4:12"],
    );
    ok("for i in 0..3 {\n    f = |x| x + i\n    print(f(1))\n}");
    ok("y = 1\nfs = []\nfs.push(|x| x + y)\nprint(fs[0](1))");
}

#[test]
fn s0015_struct_cycle() {
    err("struct A { b: B }\nstruct B { a: A }", &["S0015@1:8"]);
    err("struct A { s: set<A> }", &["S0015@1:8"]);
    ok("struct A { c: [A] }");
}

#[test]
fn s0016_memo_key() {
    err("memo fn f(x) { 0 }\nprint(f(1.5))", &["S0016@1:9"]);
    ok("memo fn f(x, s) { 0 }\nprint(f((1, 'a'), \"s\"))");
}

#[test]
fn s0017_gen_touches_top() {
    err(
        "x = 1\nfn f() { x }\nprint(f())\ngen {\n    print(f())\n}",
        &["S0017@5:11"],
    );
    ok("fn f() { 1 }\nprint(f())\ngen {\n    print(f())\n}");
}

#[test]
fn s0018_float_range() {
    err("x = 1.0e400", &["S0018@1:5"]);
    ok("x: f80 = 1.0e400");
    ok("x = 1.7e308");
}

/// 誤りが 1 つだけで、その直し方に `want` が入っていることを確かめる。
#[track_caller]
fn help(src: &str, code: &str, want: &str) {
    let (d, r) = run(src);
    assert_eq!(d.len(), 1, "入力: {src:?}\n{r}");
    assert!(d[0].starts_with(code), "入力: {src:?}\n{r}");
    assert!(r.contains(want), "入力: {src:?}\n{r}");
}

#[test]
fn helps_fit_the_case() {
    // modint の大小（open-questions Q12）
    let m = "mod 998244353\na: mint = 1\nb: mint = 2\n";
    help(
        &format!("{m}print(a < b)"),
        "S0007",
        "modint は大小を比べられない。比べるなら `a.val() < b.val()`",
    );
    help(
        &format!("{m}c = sorted([a, b])"),
        "S0007",
        "modint は大小を比べられない",
    );
    help(
        &format!("{m}s = set[a]"),
        "S0007",
        "modint は大小を比べられない",
    );
    // 構造体のときは今までどおり
    let eq_only = "struct P { x: int }\nimpl P { fn ==(self, o: P) { self.x == o.x } }\n";
    help(
        &format!("{eq_only}p = P(1)\nq = P(2)\nprint(p < q)"),
        "S0007",
        "構造体なら",
    );
    // `型名::名前` の呼び出し
    help(
        "struct P { x: int }\np = P::new(3)",
        "R0016",
        "構造体は `P(…)` か `P { x: … }` で作る。関数が要るなら最上位に `fn` を書く",
    );
    help(
        "enum Dir { U, D }\nd = Dir::U(1)",
        "R0016",
        "列挙子は `Dir::U` のように値として書く",
    );
    // 区間を取るメソッドは範囲も受ける（prod・apply・sum）
    let seg = "a = [1, 2, 3]\nseg = segtree(a, op = |x, y| x + y, e = 0)\n";
    ok(&format!(
        "{seg}x: int = seg.prod(0..2)\nr = 0..=1\nprint(x, seg.prod(r))"
    ));
    err(&format!("{seg}print(seg.prod(2))"), &["T0007@3:7"]);
    err(&format!("{seg}print(seg.prod(\"a\"))"), &["T0001@3:16"]);
    ok("f = fenwick(3)\nx: int = f.sum(0..2)\nr = 0..=1\nprint(x, f.sum(r))");
    err("f = fenwick(3)\nprint(f.sum(2))", &["T0007@2:7"]);
    let lz = "a = [1, 2, 3]\nseg = lazy_segtree(a, op = |x, y| x + y, e = 0, mapping = |f, x| f + x, composition = |f, g| f + g, id = 0)\n";
    ok(&format!(
        "{lz}seg.apply(0..2, 1)\nr = 0..=1\nseg.apply(r, 2)\nseg.apply(1, 2)"
    ));
    err(&format!("{lz}seg.apply(0..2)"), &["T0007@3:1"]);
    err("f = fenwick(3)\nf.add(0..2, 1)", &["T0001@2:7"]);
}

#[test]
fn search_and_digit_builtins() {
    ok(
        "a = [1, 2]\nx: int = a.index(2)\ny = a.index(3, -1)\nz: int = a.remove_at(0)\na.remove_at(0)\nprint(x, y, z)",
    );
    ok(
        "s = \"abc\"\nprint(s.index(\"b\"), s.index('c', -1), a_max([1, 2]))\nfn a_max(a) { return argmax(a) + a.argmin() }",
    );
    ok(
        "x: [int] = digits(10, 2) + digits(5, base = 3)\ny: int = from_digits(x, base = 2)\nz: [int] = lis([1.5, 2.5], strict = false)\nprint(y, z, ctz(y))",
    );
    ok(
        "for (dx, dy) in DIR4 { print(dx + dy) }\nd: [(int, int)] = DIR8\nd.push((0, 0))\nDIR4 = 3\nprint(DIR4 + 1)",
    );
    err("DIR4[0] = (1, 1)", &["S0002@1:1"]);
    err("DIR4.push((1, 1))", &["S0002@1:1"]);
    err("for mut d in DIR4 { d.0 = 1 }", &["S0002@1:14"]);
    err("print(digits(5, 2, base = 3))", &["T0008@1:20"]);
    err("print(digits(5, bas = 3))", &["T0008@1:17"]);
    err("print([1].index(\"a\"))", &["T0001@1:17"]);
    err("print(argmax(set[1]))", &["T0001@1:14"]);
    ok("struct P { x: int }\nprint(argmax([P(1)]))");
    err("mod 998244353\nprint(argmax([mint(1)]))", &["S0007@2:7"]);
    err("mod 998244353\nprint(lis([mint(1)]))", &["S0007@2:7"]);
}

#[test]
fn let_tuple_annotation() {
    ok("let (a, b): (int, float) = (1, 2)\nlet c, d: (float, [int]) = 1, []\nprint(a, b, c, d)");
    err(
        "let (a, b): (int, int) = (1, 2.5)\nprint(a, b)",
        &["T0001@1:26"],
    );
    err("let (a, b): int = (1, 2)", &["T0001@1:19"]);
    err("let (a, b): (int, int, int) = (1, 2, 3)", &["T0015@1:31"]);
    err("let a, b: (int, [int]) = 1, 2", &["T0001@1:29"]);
}

#[test]
fn str_rev_is_a_writing_method() {
    ok("s = \"abc\"\ns.rev()\nprint(s)");
    err("const S = \"ab\"\nS.rev()", &["S0002@2:1"]);
    err("fn f(s: str) { s.rev() }", &["S0002@1:16"]);
    ok("fn f(mut s: str) { s.rev(); print(s) }\nf(\"ab\")");
    err("s = \"abc\"\nt = s.rev()\nprint(t)", &["T0016@2:5"]);
}

#[test]
fn builtin_constants_in_each_context() {
    // INF は文脈の型（int・i128・float・f80）に合わせ、INT_* は int、I128_* は i128
    ok("x: int = INF\ny: i128 = -INF\nz: float = INF\nw: f80 = -INF");
    ok("a: i128 = INT_MAX\nb: float = INT_MIN\nc: f80 = I128_MAX\nd = I128_MIN");
    // 狭い型・別の種類の型には入らない
    err("x: int = I128_MAX", &["T0001@1:10"]);
    err("x: int = -I128_MIN", &["T0001@1:10"]);
    err("c: char = INF", &["T0004@1:11"]);
    err("c: char = INT_MAX", &["T0004@1:11"]);
    err("b: bool = INF", &["T0001@1:11"]);
}

#[test]
fn math_builtins() {
    ok(
        "x = abs(-3)\ny = abs(2.5)\nz = sqrt(2)\nw: f80 = sqrt(f80(2))\nv = pow(2, 0.5) + sin(PI) + cos(E) + atan2(1, 2) + log(3) + exp(1)",
    );
    // E・PI は同じ名前の変数で隠せる
    ok("read N: int, E: int\nprint(N + E)\nPI = 3\nprint(PI)");
    err("x: int = sqrt(4)", &["T0001@1:10"]);
    err("mod 998244353\nm: mint = 2\nprint(abs(m))", &["T0001@3:11"]);
    err("print(pow(2))", &["T0007@1:7"]);
    ok(
        "x = tan(1) + asin(0.5) + acos(0) + atan(1) + hypot(3, 4) + log2(8) + log10(100)\ny: f80 = hypot(f80(3), 4)\nprint(x, y)",
    );
    // 両方が整数の pow は `**` を案内する
    help("print(pow(2, 10))", "T0001", "整数の累乗は `x ** y` と書く");
    err("n = 3\nprint(pow(n, 2))", &["T0001@2:7"]);
    err("n: i128 = 3\nprint(pow(2, n))", &["T0001@2:7"]);
    ok("n = 3\nm = 2\nm = 0.5\nprint(pow(n, 0.5), pow(2.0, n), pow(n, m), pow(float(n), 2))");
    err("x: int = PI", &["T0001@1:10"]);
}

#[test]
fn string_and_char_methods() {
    ok(
        "s = \"ab\"\na: [str] = s.split(',')\nn: int = s.count(\"a\")\nt: str = \",\".join(a)\nprint(n, t, s.upper(), s[0].is_digit(), s.replace('a', \"b\"))",
    );
    ok("s = \"ab\"\nt = reversed(s)\na = reversed([1, 2])\nprint(t, a, a.reversed())");
    // 読み取り専用の引数にも呼べる（書き換えない）
    ok("fn f(s: str) -> str { return s.upper() }\nprint(f(\"a\"))");
    err("s = \"ab\"\nprint(s.count(1))", &["T0001@2:15"]);
    err("print(\",\".join([1, 2]))", &["T0001@1:16"]);
    err("print(\"ab\".is_digit())", &["T0009@1:12"]);
    err("print(\"ab\".upper(1))", &["T0007@1:7"]);
    err("print(reversed(3))", &["T0001@1:16"]);
}

#[test]
fn array_functions() {
    ok(
        "a = [3, 1]\na.insert(0, 2)\na.remove_at(0)\na.extend([4])\na += [5]\nb = a + a\nn: int = b.count(1)\nx: int = find(a, |x| x > 1, 0)\ny: float = fold(a, 0.0, |s, x| s + x)\nprint(b, n, x, y)",
    );
    // 書き換えるのは insert・remove_at・extend・+=
    err("fn f(a: [int]) { a.insert(0, 1) }", &["S0002@1:18"]);
    err("fn f(a: [int]) { a.remove_at(0) }", &["S0002@1:18"]);
    err("fn f(a: [int]) { a += [1] }", &["S0002@1:18"]);
    ok("fn f(a: [int]) -> [int] { return a + [1] }\nprint(f([2]))");
    // 要素の型は同じ
    err("a = [1]\nb = [\"x\"]\nc = a + b", &["T0001@3:5"]);
    err("a = [1]\nb = a + 1", &["T0001@2:5"]);
    err("a = [1]\nb = a - a", &["T0005@2:5"]);
    // キーは大小を比べられる型。等しさが無い型は数えられない
    err(
        "mod 7\na = [1, 2]\nprint(max_by_key(a, |x| mint(x)))",
        &["S0007@3:7"],
    );
    err(
        "mod 7\na = [1, 2]\na.sort_by_key(|x| mint(x))",
        &["S0007@3:1"],
    );
    err("a = [1]\nprint(find(a, |x| x))", &["T0001@2:19"]);
    err("s = \"ab\"\nprint(s.find(\"a\"))", &["T0009@2:9"]);
    // 連結でも、外側の変数をキャプチャしたクロージャは長く残る配列に入れられない
    err(
        "fs = []\nfor i in 0..3 {\n    k = i\n    fs += [|x: int| x + k]\n}",
        &["S0014@4:11"],
    );
}

/// 偏角で並べる要素は `(int, int, …)`（S0021）。
#[test]
fn sort_by_arg_elements() {
    ok("a = [(1, 2)]\na.sort_by_arg()\nb: [(int, int)] = a.sorted_by_arg()\nprint(b)");
    ok("a = [(1, 2, \"x\")]\na.sort_by_arg()\nprint(a[0].2)");
    ok("a = []\na.push((1, 2))\na.sort_by_arg()\nprint(a)");
    err("a = [1, 2]\na.sort_by_arg()", &["S0021@2:1"]);
    err("a = [(1, 1.5)]\nprint(a.sorted_by_arg())", &["S0021@2:7"]);
    err("fn f(a: [(int, int)]) { a.sort_by_arg() }", &["S0002@1:25"]);
    err("a = [(1, 2)]\na.sort_by_arg(1)", &["T0007@2:1"]);
}

#[test]
fn number_max_min_methods() {
    ok("x = 3\ny: int = x.max(5)\nz: float = x.min(1.5)\nw: i128 = i128(2).max(x)\nprint(y, z, w)");
    err("x = 3\nprint(x.max())", &["T0007@2:7"]);
    ok(
        "x = 3\ny: int = x.abs_diff(5)\nz: float = abs_diff(x, 1.5)\nw: i128 = i128(2).abs_diff(x)\nprint(y, z, w)",
    );
    ok("fn f(a, b) { return a.abs_diff(b) }\nprint(f(1, 2), f(1.5, 2))");
    err("x = 3\nprint(x.abs_diff())", &["T0007@2:7"]);
    err("print(abs_diff(1))", &["T0007@1:7"]);
    err("mod 7\nx = mint(3)\nprint(x.abs_diff(2))", &["T0001@3:7"]);
    err("print(\"a\".abs_diff(\"b\"))", &["T0009@1:11"]);
    err("x = 3\nprint(x.max(1, 2))", &["T0007@2:7"]);
    err("x = 3\nprint(x.max(\"a\"))", &["T0001@2:13"]);
    err("mod 7\nx = mint(3)\nprint(x.max(2))", &["S0007@3:7"]);
    err("x = 3\nprint(x.abs())", &["T0009@2:9"]);
}

#[test]
fn number_theory_and_grid_functions() {
    ok(
        "a: bool = is_prime(7)\nb: [int] = primes(10) + divisors(6)\nc: [(int, int)] = factorize(12)\nd: int = mex([0]) + bit_length(5) + icbrt(9)\ne: bool = 5.bit(1)\nprint(a, b, len(c), d, e)",
    );
    ok(
        "g = [[1, 2]]\nh: [[int]] = transpose(g)\ns: [str] = rotate_cw([\"ab\"])\np: [[int]] = prefix2d(g)\nprint(h, s, p)",
    );
    ok("mod 7\nx: mint = comb(3, 1)\ny: mint<5> = perm(3, 1)\nprint(x, y)");
    // 相手の型で法が決まる（mod は無くてよい）
    ok(
        "dmint::set_mod(7)\nx = dmint(2)\nprint(x * comb(3, 1) + perm(3, 2))\nif comb(3, 1) == x { print(1) }",
    );
    err("print(comb(3, 1))", &["T0024@1:7"]);
    err("mod 7\nx: int = comb(3, 1)\nprint(x)", &["T0001@2:10"]);
    err("fn f(a: [int]) { next_permutation(a) }", &["S0002@1:35"]);
    err(
        "mod 7\na = [mint(1)]\nprint(next_permutation(a))",
        &["S0007@3:7"],
    );
    err("print(transpose([1, 2]))", &["T0001@1:17"]);
    err("print((1.5).bit(0))", &["T0001@1:7"]);
    err("print(bit_length(1.5))", &["T0001@1:18"]);
}

#[test]
fn enumeration_loops() {
    ok(
        "for c in combinations([1, 2], 2) { x: [int] = c\nprint(x) }\nfor (x, y) in product([1], \"a\") { z: char = y\nprint(x, z) }\nw: [str] = [s for s in windows(\"abc\", 2)]\nv: [[int]] = [s for s in windows([1, 2], 1)]\nprint(w, v)",
    );
    // `for` と内包表記の回す値の位置だけ
    err("a = combinations([1, 2], 2)", &["T0022@1:5"]);
    err("print(len(subsets(3)))", &["T0022@1:11"]);
    err(
        "for c in combinations([1, 2]) { print(c) }",
        &["T0007@1:10"],
    );
    err("for c in combinations(3, 2) { print(c) }", &["T0014@1:23"]);
    err(
        "for c in combinations([1], \"a\") { print(c) }",
        &["T0001@1:28"],
    );
    err("for w in windows(5, 2) { print(w) }", &["T0014@1:18"]);
    // 同名の宣言で隠せる
    ok("fn product(a: [int]) -> int { return a[0] }\nprint(product([1, 2]))");
}

#[test]
fn ordmultiset() {
    err("s = ordmultiset[1]\ns.remove(1)", &["T0009@2:3"]);
    err("s = ordmultiset[1]\nprint(s == s)", &["S0007@2:7"]);
    err(
        "mod 7\ns: ordmultiset<mint> = ordmultiset[]\nprint(len(s))",
        &["S0007@2:1"],
    );
}

#[test]
fn interval_set_and_rolling_hash() {
    ok(
        "s = interval_set()\ns.insert(1..3)\ns.remove(2..=2)\nprint(1 in s, len(s), s.get(1), s.get(9, (0, 0)), s.mex(), s.mex(3))",
    );
    ok(
        "for (l, r) in interval_set() { print(l, r) }\nh = rolling_hash([1, 2])\nprint(h.get(0..1), h.lcp(0, 1))",
    );
    err("s = interval_set(3)", &["T0007@1:5"]);
    err("s = interval_set()\ns.insert(3)", &["T0001@2:10"]);
    err("s = interval_set()\nprint(s)", &["S0003@2:7"]);
    err("s = interval_set()\nprint(s == s)", &["S0007@2:7"]);
    err("s = interval_set()\ns.foo()", &["T0009@2:3"]);
    err("s = interval_set()\ns.mex(1)", &["S1001@2:1"]);
    err(
        "fn f(s) { s.insert(1..2) }\ns = interval_set()\nf(s)",
        &["S0002@1:11"],
    );
    err("h = rolling_hash(5)", &["T0001@1:18"]);
    err("h = rolling_hash([1.5])", &["T0001@1:18"]);
    err("h = rolling_hash(\"a\")\nprint(len(h))", &["T0001@2:11"]);
}

#[test]
fn s1001_unused_value() {
    err("a = [2, 1]\nsorted(a)\nprint(a)", &["S1001@2:1"]);
    err("yesno(true)", &["S1001@1:1"]);
    err("a = [2, 1]\n(a.sum())\nlen(a)", &["S1001@2:1", "S1001@3:1"]);
    err(
        "s = \"ab\"\ns.upper()\nmax(1, 2)\nfind([1], |x| x == 1)",
        &["S1001@2:1", "S1001@3:1", "S1001@4:1"],
    );
    // ブロックの中でも、`;` を付けた最後の式でも出す。インスタンスごとには重ねない
    err(
        "fn f(a) { reversed(a); print(1) }\nf([1])\nf([true])",
        &["S1001@1:11"],
    );
    err("if true { len([1]); }", &["S1001@1:11"]);
    // ブロックの最後の式、書き換えるもの、出力、乱数、利用者の関数は対象外
    ok("fn f(a: [int]) -> int { len(a) }\nf([1])\nif true { len([1]) }");
    ok(
        "a = [1, 2]\na.pop()\nshuffle(a)\nnext_permutation(a)\nchmin(a[0], 1)\nrand(1, 2)\nprint(a)\nh = minheap[1]\nh.pop()\nd = dsu(2)\nd.merge(0, 1)",
    );
}

#[test]
fn s0019_watch() {
    ok(
        "g = [[1], [0]]\np = [0, 0]\nh = minheap[3, 1]\nd = dsu(3)\ng2 = [[(1, 2.5)]]\n\
        watch g, g as graph, g as tree, g as grid, p as tree, p as heap, h, h as list, d as tree, g2 as graph",
    );
    err("x = 1\nwatch x as list", &["S0019@2:12"]);
    err("g = [1.5]\nwatch g as graph", &["S0019@2:12"]);
    err("g = [1]\nwatch g as foo", &["S0019@2:12"]);
    err("const N = 3\nwatch N", &["S0019@2:7"]);
    err("f = |x: int| x\nwatch f", &["S0019@2:7"]);
    err("f = fenwick(3)\nwatch f", &["S0019@2:7"]);
    err("r = 0..3\nwatch r", &["S0019@2:7"]);
    // 実行文なので、`fn main` があれば最上位には書けない
    err("x = 1\nwatch x\nfn main() { }", &["S0004@2:1"]);
}

#[test]
fn s0003_dbg_and_fstr() {
    ok("struct P { a: int }\ns = set[1]\nm = map[1: P(1)]\ndbg(s, m, 0..3, interval_set())");
    err("f = |x: int| x\ndbg(f)", &["S0003@2:5"]);
    err("d = dsu(3)\ndbg(d)", &["S0003@2:5"]);
    err("s = set[1]\nprint(f\"{s}\")", &["S0003@2:10"]);
    ok("a = [[(1, 2)]]\nprint(f\"{a}\")");
}

/// f 文字列の桁数の指定と値の型（S0020）。
#[test]
fn s0020_format_spec() {
    err("print(f\"{1:.2}\")", &["S0020@1:10"]);
    err("print(f\"{1.5:03}\")", &["S0020@1:10"]);
    err("print(f\"{\"a\":03}\")", &["S0020@1:10"]);
    ok("x: i128 = 1\ny: f80 = 1\nprint(f\"{1:02}{x:03}{1.5:.0}{y:.3}\")");
}

/// `option<T>` は条件にも `print` にも使えない。型引数を通した値の循環も見つける。
#[test]
fn options_and_generics() {
    err("o = some(1)\nif o { print(1) }", &["S0001@2:4"]);
    err("o = some(1)\nprint(o)", &["S0003@2:7"]);
    err("struct P<T> { x: T }\nstruct Q { p: P<Q> }", &["S0015@2:8"]);
    err("struct Q { p: option<Q> }", &["S0015@1:8"]);
    ok("struct P<T> { x: [T] }\nstruct Q { p: P<Q> }");
    ok("struct P<T> { x: T }\ns = set[P(1)]\nh = hashset[some(P((1, 2)))]\no: option<int> = none");
}

#[test]
fn s1002_unused_vars() {
    #[track_caller]
    fn t(src: &str, expected: &[&str]) {
        let (d, r) = run_all(src);
        assert_eq!(d, expected, "入力: {src:?}\n{r}");
    }
    let typo = "ans = 0\nfor x in [1] {\n    asn = ans + x\n}\nprint(ans)";
    t(typo, &["S1002@3:5"]);
    let r = run_all(typo).1;
    assert!(r.contains("`ans` の打ち間違いなら直す"), "{r}");
    // 代入と複合代入だけでは使ったことにならない。何度代入しても 1 回だけ
    t("c = 0\nc += 1\nc = 2", &["S1002@1:1"]);
    t("let c = 1", &["S1002@1:5"]);
    // 呼ばれない関数の中、クロージャの中も見る。インスタンスごとには重ねない
    t(
        "fn f(k) { z = 1; print(k) }\nf(1)\nf(true)",
        &["S1002@1:11"],
    );
    t("g = |x| { y = x; x }\nprint(g(1))", &["S1002@1:11"]);
    // 使ったことになるもの
    t("v = [0]\nv[0] = 1", &[]);
    t("v = [0]\nv.push(1)", &[]);
    t("t = 1\nchmin(t, 0)", &[]);
    t("w = 2\nread c: [int; w]", &[]);
    t("n = 2\nmemo[n] fn f(i: int) -> int { i }\nprint(f(1))", &[]);
    t("n = 2\ng = || n\nprint(g())", &[]);
    t("x = 1\nwatch x", &[]);
    // 使わないのが普通のもの
    t("_a = 1", &[]);
    t("read n: int", &[]);
    t("for i in 0..3 { print(1) }", &[]);
    t("(p, q) = (1, 2)\nprint(p)", &[]);
    t("fn f(k: int) { print(1) }\nf(1)", &[]);
    t("const K = 3", &[]);
    // 誤りがある間は出さない（誤りのある式の中の使用を数えられない）
    t("a = 1\nprint(a + zz)", &["R0001@2:11"]);
}

#[test]
fn typo_hints() {
    #[track_caller]
    fn hint(src: &str, want: &str) {
        let r = run(src).1;
        assert!(r.contains(want), "入力: {src:?}\n{r}");
    }
    let general = "名前の綴りと、使う前に代入しているかを確かめる";
    hint("pritn(1)", "もしかして `print`");
    hint("count = 1\nprint(cuont)", "もしかして `count`");
    hint("print(IFN)", "もしかして `INF`");
    hint("fn solve() { 1 }\nprint(slove())", "もしかして `solve`");
    hint(
        "struct Edge { a: int }\nx: Egde = Edge(1)",
        "もしかして `Edge`",
    );
    hint(
        "enum Dir { Up, Down }\nprint(Dir::Donw == Dir::Up)",
        "もしかして `Dir::Down`",
    );
    // 見えない名前、種類の違う名前、似ていない名前は出さない
    hint(
        "fn f() { count = 1; print(count) }\nf()\nprint(cuont)",
        general,
    );
    hint("print(pritn)", general);
    hint("print(k)", general);
    // メソッドとフィールド
    hint("a = [1]\na.psuh(1)", "もしかして `push`");
    hint("s = \"a\"\nprint(s.uper())", "もしかして `upper`");
    hint("x = 1\nprint(x.abs_dif(2))", "もしかして `abs_diff`");
    let p = "struct P { cost: int }\nimpl P { fn total(self) -> int { self.cost } }\np = P(1)\n";
    hint(&format!("{p}print(p.cots)"), "もしかして `cost`");
    hint(&format!("{p}print(p.toatl())"), "もしかして `total`");
    hint(&format!("{p}print(p.cost())"), "`cost` はフィールド");
    hint(&format!("{p}print(p.total)"), "`total` はメソッド");
    hint(
        "struct P { cost: int }\np = P { csot: 1 }",
        "もしかして `cost`",
    );
}

#[test]
fn r0025_bare_comprehension() {
    ok("a = [1]\nprint(sum(x for x in a), max(x for x in a), min(x for x in a))");
    ok("a = [1]\nprint(any(x > 0 for x in a), all(x > 0 for x in a))");
    err("a = [1]\nprint(sorted(x for x in a))", &["R0025@2:14"]);
    err("a = [1]\nprint(max(x for x in a, 0))", &["R0025@2:11"]);
    err("a = [1]\nprint(sum(a = x for x in a))", &["R0025@2:15"]);
    err(
        "s = \",\"\nprint(s.join(\"b\" for i in 0..2))",
        &["R0025@2:14"],
    );
    err(
        "fn sum(a: [int]) -> int { len(a) }\nprint(sum(x for x in [1]))",
        &["R0025@2:11"],
    );
    err("print(any(x for x in [1]))", &["T0001@1:11"]);
}

#[test]
fn grid_neighbors() {
    ok("g = [[0; 2]; 2]\nfor (x, y) in adj4(g, 0, 0) { print(g[x][y]) }");
    ok("s = [\"ab\"]\nprint([p for p in adj8(s, 0, 0)])");
    ok(
        "fn f(g, i: int) { for (x, y) in adj4(g, i, 0) { print(x + y) } }\nf([[1]], 0)\nf([\"a\"], 0)",
    );
    // 同じ名前の宣言で隠せる
    ok("adj4 = [1]\nprint(adj4)");
    err(
        "a = [1]\nfor (x, y) in adj4(a, 0, 0) { print(x, y) }",
        &["T0001@2:20"],
    );
    err(
        "m = map[0: [1]]\nfor (x, y) in adj8(m, 0, 0) { print(x, y) }",
        &["T0001@2:20"],
    );
    err(
        "g = [[0]]\nfor (x, y) in adj4(g, (0, 0)) { print(x, y) }",
        &["T0007@2:15"],
    );
    err(
        "g = [[0]]\nfor (x, y) in adj4(g, 0, 0.5) { print(x, y) }",
        &["T0001@2:26"],
    );
    err("g = [[0]]\nx = adj4(g, 0, 0)", &["T0022@2:5"]);
    // 回す式の誤りから、分解した変数に「型が決まらない」を重ねない
    err("for (x, y) in 5 { print(x, y) }", &["T0014@1:15"]);
    err(
        "a = [1]\nfor (i, (x, y)) in enumerate(a) { print(i, x, y) }",
        &["T0001@2:30"],
    );
    err(
        "a = [1]\nprint([x + y for (x, y) in product(a)])",
        &["T0007@2:28"],
    );
}
