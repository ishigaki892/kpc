//! 構文解析のテスト（字句・構文 11.3〜11.5）。
//!
//! どのテストでも NodeId が一意で `0..node_count` に収まり、`spans.len() == node_count`
//! であることを確かめる（11.1）。

mod common;

use common::{parse_str, sx};

#[track_caller]
fn ok(src: &str, expected: &[&str]) {
    let r = parse_str(src);
    assert!(
        r.diags.is_empty(),
        "入力 {src:?} で診断: {:?}\n{}",
        r.diags,
        r.rendered
    );
    assert_eq!(r.lines(), expected, "入力: {src:?}");
}

#[track_caller]
fn err(src: &str, diags: &[&str]) {
    let r = parse_str(src);
    assert_eq!(r.diags, diags, "入力: {src:?}\n{}", r.rendered);
}

#[track_caller]
fn err_ast(src: &str, expected: &[&str], diags: &[&str]) {
    let r = parse_str(src);
    assert_eq!(r.diags, diags, "入力: {src:?}\n{}", r.rendered);
    assert_eq!(r.lines(), expected, "入力: {src:?}");
}

// ---- 11.3 改行の例 ----

#[test]
fn newline_examples_11_3() {
    ok("x = a +\n  b", &["(assign x (+ a b))"]);
    err_ast(
        "x = a\n  + b",
        &["(assign x a)", "(expr b)"],
        &["P0012@2:3"],
    );
    err_ast(
        "a = b\n-c",
        &["(assign a b)", "(expr (neg c))"],
        &["P1001@2:1"],
    );
    ok(
        "s = a.map(f)\n // c\n .sum()",
        &["(assign s (method (method a map f) sum))"],
    );
    ok(
        "if c {\n x\n}\nelse {\n y\n}",
        &["(expr (if c (block :tail x) (block :tail y)))"],
    );
    ok("f(a,\n  b)", &["(expr (call f a b))"]);
    ok("f\n(a)", &["(expr f)", "(expr (paren a))"]);
    // 2 行目の `= set[]` は別の文として P0001 になる
    err("x: set<int>\n= set[]", &["P0001@1:12", "P0001@2:1"]);
    ok("fn f(n)\n{\n n\n}", &["(fn f (n) (block :tail n))"]);
    ok(
        "gen\n{\n print(1)\n}",
        &["(gen (block :tail (call print 1)))"],
    );
    ok(
        "'a:\nfor i in 0..n { }",
        &["(expr (for :label a i (range 0 n) (block)))"],
    );
    ok(
        "struct P {\n x: int\n y: int\n}",
        &["(struct P (x int) (y int))"],
    );
    ok("a = 1 /* \n */ b = 2", &["(assign a 1)", "(assign b 2)"]);
    ok(
        "match x {\n 0 => a\n _ => b\n}",
        &["(expr (match x (arm 0 a) (arm _ b)))"],
    );
}

#[test]
fn newline_in_fstring_embed() {
    // 11.3 の最後の行。L0012 だけを出す（docs/open-questions.md の Q1 の回答 B）。
    err("x = f\"{a +\n b}\"", &["L0012@1:7"]);
}

#[test]
fn brace_on_next_line_4_5() {
    ok(
        "fn solve(n)\n{\n    if n == 0\n    {\n        return 0\n    }\n    n\n}",
        &["(fn solve (n) (block (expr (if (== n 0) (block :tail (return 0)))) :tail n))"],
    );
    ok("while c\n{\n}", &["(expr (while c (block)))"]);
    ok("loop\n{\n}", &["(expr (loop (block)))"]);
    ok("testcases\n{\n}", &["(testcases (block))"]);
    ok("testcases(T)\n{\n}", &["(testcases :count T (block))"]);
    // else の次の行の if は else if として読まない
    err("if a { } else\nif b { }", &["P0001@2:1"]);
}

// ---- 11.4 優先順位と曖昧さの例 ----

#[test]
fn precedence_11_4() {
    ok("-2 ** 2", &["(expr (neg (** 2 2)))"]);
    ok("2 ** -1", &["(expr (** 2 (neg 1)))"]);
    ok("2 ** 3 ** 2", &["(expr (** 2 (** 3 2)))"]);
    ok("a & 1 == 0", &["(expr (== (& a 1) 0))"]);
    ok("0 <= i < n", &["(expr (chain 0 <= i < n))"]);
    ok("x in 0..n", &["(expr (in x (range 0 n)))"]);
    ok("x not in s", &["(expr (not-in x s))"]);
    ok("0 < x in s", &["(expr (chain 0 < x in s))"]);
    err("a..b..c", &["P0007@1:5"]);
    ok("a..b == c", &["(expr (== (range a b) c))"]);
    ok("a || b && c", &["(expr (|| a (&& b c)))"]);
    ok("a + b * c - d", &["(expr (- (+ a (* b c)) d))"]);
    ok("a << 1 + 2", &["(expr (<< a (+ 1 2)))"]);
    ok("a | b ^ c & d", &["(expr (| a (^ b (& c d))))"]);
    ok("-a.b", &["(expr (neg (field a b)))"]);
    ok("!x == y", &["(expr (== (not x) y))"]);
    ok("a /^ b % c", &["(expr (% (/^ a b) c))"]);
}

#[test]
fn index_and_slice_11_4() {
    ok("a[^i + 1]", &["(expr (index a (from-end (+ i 1))))"]);
    ok("a[^i ^ 1]", &["(expr (index a (from-end (^ i 1))))"]);
    ok("a[^3..]", &["(expr (slice a (from-end 3) _))"]);
    ok("a[..^1]", &["(expr (slice a _ (from-end 1)))"]);
    ok("a[l..=^1]", &["(expr (slice-incl a l (from-end 1)))"]);
    ok("a[(l..r)]", &["(expr (index a (paren (range l r))))"]);
    ok("m[a < b]", &["(expr (index m (< a b)))"]);
    ok("m[x == 1 && y]", &["(expr (index m (&& (== x 1) y)))"]);
    ok("a[l..r]", &["(expr (slice a l r))"]);
    ok("a[..]", &["(expr (slice a _ _))"]);
    ok("a[i][j]", &["(expr (index (index a i) j))"]);
    err("a[l..=]", &["P0009@1:4"]);
    err("x = ^1", &["P0008@1:5"]);
    err("a[(^1)]", &["P0008@1:4"]);
    err("r = ^1..n", &["P0008@1:5"]);
    err("for i in ..n { }", &["P0009@1:10"]);
    err("r = 3..", &["P0009@1:6"]);
}

#[test]
fn struct_literal_and_block_11_4() {
    ok(
        "if p == (P { x: 1 }) { }",
        &["(expr (if (== p (paren (struct P (x 1)))) (block)))"],
    );
    err("if p == P { x: 1 } { }", &["P0010@1:9"]);
    ok(
        "if ok { x: int = 1 }",
        &["(expr (if ok (block (annot-assign x int 1))))"],
    );
    err("if p == P { x: y + 1 } { }", &["P0010@1:9"]);
    err("if ok { x: int }", &["P0001@1:16"]);
    ok(
        "if ok { x: int = 1 }\n{\n y = 2\n}",
        &[
            "(expr (if ok (block (annot-assign x int 1))))",
            "(expr (block (assign y 2)))",
        ],
    );
    err("if p == P { x: 1 } && q { }", &["P0010@1:9"]);
    err("if ok { x: f(1) }", &["P0010@1:4"]);
    err("if ok { x: y }", &["P0010@1:4"]);
    err("match P { x: 1 } { _ => 0 }", &["P0010@1:7"]);
    ok(
        "if a.any(|q| q == P { x: 1 }) { }",
        &["(expr (if (method a any (closure (q) (== q (struct P (x 1))))) (block)))"],
    );
    ok(
        "p = P { x: 1, y: 2 }",
        &["(assign p (struct P (x 1) (y 2)))"],
    );
    ok(
        "p = P {\n x: 1,\n y: 2,\n}",
        &["(assign p (struct P (x 1) (y 2)))"],
    );
}

#[test]
fn closures_11_4() {
    ok(
        "f = |x| { a } + 1",
        &["(assign f (closure (x) (+ (block :tail a) 1)))"],
    );
    ok("f(|x| x, y)", &["(expr (call f (closure (x) x) y))"]);
    ok(
        "a.sort_by_key(|p| (p.1, -p.0))",
        &["(expr (method a sort_by_key (closure (p) (tuple (tidx p 1) (neg (tidx p 0))))))"],
    );
    ok("g = || 1", &["(assign g (closure () 1))"]);
    ok("g = | | 1", &["(assign g (closure () 1))"]);
    ok(
        "c = |a, b| a.1 < b.1",
        &["(assign c (closure (a b) (< (tidx a 1) (tidx b 1))))"],
    );
    ok("h = |x: int,| x", &["(assign h (closure ((x int)) x))"]);
}

#[test]
fn literals_and_calls_11_4() {
    ok(
        "[x * x for x in a if x % 2 == 0]",
        &["(expr (comp (* x x) (for x a (if (== (% x 2) 0)))))"],
    );
    // 呼び出しの引数では `[ ]` を省いて書ける
    ok(
        "sum(x for x in a if x > 0 for y in b)",
        &["(expr (call sum (gen x (for x a (if (> x 0))) (for y b))))"],
    );
    ok(
        "print(a, sep = \"\\n\")",
        &["(expr (call print a (named sep \"\\n\")))"],
    );
    ok("a, b = b, a + b", &["(assign (a b) (b (+ a b)))"]);
    ok(
        "(i, j) = q.pop_front()",
        &["(assign (tuple-place i j) (method q pop_front))"],
    );
    ok(
        "i, j = q.pop_front()",
        &["(assign (i j) ((method q pop_front)))"],
    );
    ok("m[k] <?= d", &["(compound min (index-place m k) d)"]);
    ok(
        "x = if c { 1 } else { 2 } + 3",
        &["(assign x (+ (if c (block :tail 1) (block :tail 2)) 3))"],
    );
    ok(
        "fn f() {\n    if c { 1 } else { 2 } + 3\n}",
        &["(fn f () (block :tail (+ (if c (block :tail 1) (block :tail 2)) 3)))"],
    );
    err("if x { continue } y = 1", &["P0004@1:19"]);
    ok("mint<MOD>(3)", &["(expr (call (type mint MOD) 3))"]);
    ok(
        "dmint<1>::set_mod(M)",
        &["(expr (call (path (modint dmint 1) set_mod) M))"],
    );
    ok(
        "read N: int, A: [int1; N]",
        &["(read (N int) (A (array int1 N)))"],
    );
    ok(
        "read rows: [[int]; N]",
        &["(read (rows (array (array int prefixed) N)))"],
    );
    ok("read a: [int; *]", &["(read (a (array int *)))"]);
    ok("mod 998244353", &["(setting mod 998244353)"]);
    ok("mod = 5", &["(assign mod 5)"]);
    ok("mod(x)", &["(expr (call mod x))"]);
    ok(
        "match x { 0 => cnt += 1, }",
        &["(expr (match x (arm 0 (compound + cnt 1))))"],
    );
    ok(
        "match x { 0 => a, 1 => b }",
        &["(expr (match x (arm 0 a) (arm 1 b)))"],
    );
    ok("'a'", &["(expr (char 97))"]);
    ok("'a: loop { }", &["(expr (loop :label a (block)))"]);
    ok(
        "x = 'a: loop { break 'a 1 } + 2",
        &["(assign x (+ (loop :label a (block :tail (break :label a 1))) 2))"],
    );
    ok("int(x)", &["(expr (call (type int) x))"]);
    ok("deque[(si, sj)]", &["(expr (coll deque (tuple si sj)))"]);
    ok("s = set<int>[]", &["(assign s (coll set (int)))"]);
    ok(
        "m = map[1: \"a\", 2: \"b\"]",
        &["(assign m (map-lit map (1 \"a\") (2 \"b\")))"],
    );
    ok(
        "m = map<int, str>[]",
        &["(assign m (map-lit map (int str)))"],
    );
    ok(
        "d = [[-1; W]; H]",
        &["(assign d (repeat (repeat (neg 1) W) H))"],
    );
    ok("t = (1, 2,)", &["(assign t (tuple 1 2))"]);
    ok("x = Dir::U", &["(assign x (path Dir U))"]);
    ok("x = a.map", &["(assign x (field a map))"]);
    ok("x = a.1.0", &["(assign x (tidx (tidx a 1) 0))"]);
    ok(
        "x = f\"{a}b{c + 1}\"",
        &["(assign x (fstr a \"b\" (+ c 1)))"],
    );
    ok("x = s.in(1)", &["(assign x (method s in 1))"]);
}

#[test]
fn statements_and_items() {
    ok("let x = 1", &["(let x 1)"]);
    ok("let x: int = 1", &["(let x :ty int 1)"]);
    ok(
        "let (a, _) = f()",
        &["(let-many ((tuple-place a _)) ((call f)))"],
    );
    ok(
        "let a, (b, c) = 1, (2, 3)",
        &["(let-many (a (tuple-place b c)) (1 (tuple 2 3)))"],
    );
    ok("let _ = 1", &["(let-many (_) (1))"]);
    err("let (a, b[0]) = v", &["P0034@1:9"]);
    ok(
        "let (a, b): (int, float) = v",
        &["(let-many ((tuple-place a b)) :ty (tuple-ty int float) (v))"],
    );
    ok(
        "let a, b: (int, int) = 1, 2",
        &["(let-many (a b) :ty (tuple-ty int int) (1 2))"],
    );
    err("let a, b = 1, 2, 3", &["P0028@1:12"]);
    ok("a: [int] = []", &["(annot-assign a (vec int) (array))"]);
    ok(
        "fn f(mut a, ref b: [int], c = 1) -> int { a }",
        &["(fn f ((a :mut) (b :ref :ty (vec int)) (c :default 1)) :ret int (block :tail a))"],
    );
    ok("memo fn f(i) { i }", &["(memo-fn f (i) (block :tail i))"]);
    ok(
        "memo[N, M] fn f(i, j) { 0 }",
        &["(memo-fn [N M] f (i j) (block :tail 0))"],
    );
    ok("enum Dir { U, D, L, R }", &["(enum Dir U D L R)"]);
    ok("enum Dir {\n U\n D\n}", &["(enum Dir U D)"]);
    ok(
        "impl P {\n fn +(self, o) { o }\n fn f(ref self) { }\n}",
        &["(impl P (fn + (self o) (block :tail o)) (fn f (ref-self) (block)))"],
    );
    ok("const N = 5", &["(const N 5)"]);
    ok("const M: int = 7", &["(const M :ty int 7)"]);
    ok(
        "sample \"1 2\\n\" -> \"3\\n\"",
        &["(sample \"1 2\\n\" \"3\\n\")"],
    );
    ok("@precision 15", &["(setting @precision 15)"]);
    ok("@yes \"YES\"", &["(setting @yes \"YES\")"]);
    ok("@interactive", &["(setting @interactive)"]);
    ok(
        "fn f() {\n nonlocal a, b\n global c\n a = 1\n}",
        &["(fn f () (block (nonlocal a b) (global c) (assign a 1)))"],
    );
    ok("brute { }", &["(brute (block))"]);
    ok("gen = 3", &["(assign gen 3)"]);
    // `watch` は、同じ行の次が識別子のときだけ文（可視化 3.1）
    ok(
        "watch d, g as tree\nwatch as",
        &["(watch (d) (g tree))", "(watch (as))"],
    );
    ok(
        "watch = 3\nwatch(x)\nwatch.push(1)\nwatch\nx",
        &[
            "(assign watch 3)",
            "(expr (call watch x))",
            "(expr (method watch push 1))",
            "(expr watch)",
            "(expr x)",
        ],
    );
    err("watch g[0]\nx = 1", &["P0038@1:8"]);
    err("watch g.x", &["P0038@1:8"]);
    err("watch g as", &["P0001@1:11"]);
    err("watch g h", &["P0004@1:9"]);
    ok("x; y;", &["(expr; x)", "(expr; y)"]);
    ok(
        "fn f() { g(); 1 }",
        &["(fn f () (block (expr; (call g)) :tail 1))"],
    );
    ok("fn f() { g(); }", &["(fn f () (block (expr; (call g))))"]);
    ok("_ = f()", &["(assign _ (call f))"]);
    ok("(a, _) = p", &["(assign (tuple-place a _) p)"]);
    ok("p.x += 1", &["(compound + (field-place p x) 1)"]);
    ok("t.0 = 1", &["(assign (tidx-place t 0) 1)"]);
    ok("a[^1] = 1", &["(assign (index-place a (from-end 1)) 1)"]);
    ok("for mut x in a { }", &["(expr (for (mut x) a (block)))"]);
    ok(
        "for (i, (a, _)) in v { }",
        &["(expr (for (tuple-pat i (tuple-pat a _)) v (block)))"],
    );
    ok(
        "x = match c { 'a'..='z' => 1, -5..0 | 7 => 2, \"s\" => 3, (1, b) => 4, Dir::U => 5, n if n > 0 => 6, _ => 0 }",
        &[
            "(assign x (match c (arm (prange-incl (char 97) (char 122)) 1) (arm (or (prange -5 0) 7) 2) (arm \"s\" 3) (arm (ptuple 1 b) 4) (arm (variant Dir U) 5) (arm n :guard (> n 0) 6) (arm _ 0)))",
        ],
    );
    ok(
        "match x { 0 =>\n a, 1 |\n 2 => b }",
        &["(expr (match x (arm 0 a) (arm (or 1 2) b)))"],
    );
    ok(
        "match x { 0 => x = 1 }",
        &["(expr (match x (arm 0 (assign x 1))))"],
    );
    ok("x = [\n 1,\n 2,\n]", &["(assign x (array 1 2))"]);
    ok("return", &["(expr (return))"]);
    ok(
        "f(|x| return\n)",
        &["(expr (call f (closure (x) (return))))"],
    );
    ok(
        "break\n'outer: loop {}",
        &["(expr (break))", "(expr (loop :label outer (block)))"],
    );
}

// ---- 11.5 エラーと回復の例 ----

#[test]
fn recovery_11_5() {
    let r = parse_str("x = (1 +\ny = 2");
    assert_eq!(r.diags, ["P0006@2:3"], "{}", r.rendered);
    assert!(r.rendered.contains("閉じていない括弧"), "{}", r.rendered);

    err_ast(
        "fn f() {\n x = 1 +\n}",
        &["(fn f () (block (assign x (+ 1 error))))"],
        &["P0001@3:1"],
    );
    err_ast("f(1, , 2)", &["(expr (call f 1 error 2))"], &["P0001@1:6"]);
    err_ast(
        "x = \"abc\ny = 1",
        &["(assign x \"abc\")", "(assign y 1)"],
        &["L0002@1:5"],
    );
    err("x = 1 # c", &["L0001@1:7"]);
    err_ast(
        "c = '\\n\nd = 1",
        &["(assign c (char 10))", "(assign d 1)"],
        &["L0006@1:5"],
    );
    let r = parse_str("fn f( {\nfn g() { 1 }");
    assert_eq!(r.diags.len(), 1, "{}", r.rendered);
    assert_eq!(r.lines()[1], "(fn g () (block :tail 1))");

    let r = parse_str("fn f() {\n    x = 1\nfn g() { }");
    assert_eq!(r.diags, ["P0002@1:8"], "{}", r.rendered);
    assert!(
        r.rendered.contains("3 | fn g() { }") && r.rendered.contains("ここで閉じるつもり"),
        "{}",
        r.rendered
    );

    err_ast(
        "x = 1 y = 2",
        &["(assign x 1)", "(assign y 2)"],
        &["P0004@1:7"],
    );
    err("if x = 1 { }", &["P0006@1:6"]);
    err("a = b = 0", &["P0006@1:7"]);
    err("a[1..3] = b", &["P0030@1:1"]);
    err("a[_] = 1", &["P0001@1:3"]);
    err("f(_)", &["P0001@1:3"]);
    err("_[0] = 1", &["P0001@1:1"]);
    err("a = _ + _", &["P0001@1:5"]);
    err("const N = _", &["P0001@1:11"]);
    err("fn f(x = _) { }", &["P0001@1:10"]);
    err_ast("struct P { x }", &["(struct P (x error))"], &["P0001@1:14"]);
    let r = parse_str("match x { 0 => a, b = b, a }");
    assert_eq!(r.diags, ["P0001@1:21"], "{}", r.rendered);
    assert!(r.rendered.contains("{ }` で囲む"), "{}", r.rendered);
    err("impl P { memo fn f(self) { 1 } }", &["P0022@1:10"]);
    err("fn f() {\n const N = 5\n}", &["P0016@2:2"]);
    err("fn f() {\n x = 1\n nonlocal x\n}", &["P0015@3:2"]);
    err("x = 'ab'", &["L0005@1:5"]);
    err("print(f\"{x\")", &["L0012@1:9"]);
    err("match x { , 0 => a }", &["P0001@1:11"]);
}

/// L0012 の次の 1 行では、L0002 と対応の無い閉じ括弧（P0003）を出さない（open-questions Q1 の回答 B）。
#[test]
fn quiet_line_after_l0012() {
    err("x = f\"{a +\n b}\"", &["L0012@1:7"]);
    err("print(f\"{x\n)", &["L0012@1:9"]);
    // 抑えるのは次の 1 行だけ。2 行先の閉じ括弧は P0003
    err("x = f\"{a +\n b\n}", &["L0012@1:7", "P0003@3:1"]);
    // 次の行でも P0003 以外の構文エラーは出す
    err("x = f\"{a +\ny = = 1", &["L0012@1:7", "P0001@2:5"]);
}

#[test]
fn more_errors() {
    err("x = )", &["P0001@1:5"]);
    err("f(x]", &["P0003@1:4"]);
    err("}", &["P0003@1:1"]);
    err("f(x", &["P0002@1:2"]);
    err("if not x { }", &["P0011@1:4"]);
    err("x = a\n  && b", &["P0013@2:3"]);
    err("x = a\n  * 2", &["P0013@2:3"]);
    err("nonlocal x", &["P0015@1:1"]);
    err("x = 1\nmod 7", &["P0017@2:1"]);
    err("(a,)", &["P0018@1:3"]);
    err("f(())", &["P0018@1:3"]);
    err("print(sep = \" \", a)", &["P0019@1:18"]);
    err("fn +(a, b) { }", &["P0020@1:4"]);
    err("impl P { fn /^(self, o) { } }", &["P0020@1:13"]);
    err("fn f(a, self) { }", &["P0021@1:9"]);
    err("fn f(self) { }", &["P0021@1:6"]);
    err("read s: set<int>", &["P0023@1:9"]);
    err("x: int1 = 0", &["P0024@1:4"]);
    err("a: [int; N] = []", &["P0024@1:8"]);
    err("m: map<int> = map[]", &["P0024@1:7"]);
    err("int<int>(x)", &["P0024@1:4"]);
    err("x = mint<10**9 + 7>(1)", &["P0025@1:10"]);
    err("match x { 0.5 => 1 }", &["P0026@1:11"]);
    err("match x { n + 1 => 1 }", &["P0026@1:13"]);
    err("match x { \"a\"..\"z\" => 1 }", &["P0026@1:11"]);
    err("match x { 0..='a' => 1 }", &["P0026@1:11"]);
    err("s = set[x for x in a]", &["P0027@1:11"]);
    err("x = 1, 2", &["P0028@1:5"]);
    err("a, b = 1, 2, 3", &["P0028@1:8"]);
    err("a, b += 1", &["P0029@1:6"]);
    err("(a, b) += 1", &["P0029@1:1"]);
    err("_ += 1", &["P0029@1:1"]);
    err("|| b", &["P0031@1:1"]);
    err(
        "match x { 170141183460469231731687303715884105728 => 1 }",
        &["P0032@1:11"],
    );
    ok(
        "match x { -170141183460469231731687303715884105728 => 1 }",
        &["(expr (match x (arm -170141183460469231731687303715884105728 1)))"],
    );
    err("'a: x = 1", &["P0036@1:1"]);
    err("memo[] fn f(i) { }", &["P0037@1:5"]);
    err("a, b", &["P0001@1:1"]);
    err("f(1 2)", &["P0001@1:5"]);
    err("for mut (a, b) in v { }", &["P0001@1:9"]);
    err("x = 1 +", &["P0001@1:8"]);
    err("fn f() { 1 } x = 1", &["P0004@1:14"]);
    err("struct P { , x: int }", &["P0001@1:12"]);
    err("struct P { x: int,, y: int }", &["P0001@1:19"]);
    err("enum E { , A }", &["P0001@1:10"]);
    err("x: int", &["P0001@1:7"]);
    err("set()", &["P0001@1:4"]);
    err("x = int", &["P0001@1:8"]);
}

#[test]
fn one_error_per_statement() {
    // 1 文から 1 つ、文が違えばそれぞれ出す
    err("x = ) )\ny = ] ]", &["P0001@1:5", "P0001@2:5"]);
    err("fn f() {\n x = )\n y = )\n}", &["P0001@2:6", "P0001@3:6"]);
}

/// 演算子や後置のつながりは 4096 個まで（Q29 の 1）。
#[test]
fn chain_limit() {
    let run = |src: String| {
        // kpc と同じ大きさのスタックで動かす
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || parse_str(&src).diags)
            .unwrap()
            .join()
            .unwrap()
    };
    let sum = |n: usize| format!("x = {}", vec!["a"; n + 1].join(" + "));
    assert_eq!(run(sum(4096)), Vec::<String>::new());
    let d = run(sum(100_000));
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(d[0].starts_with("P0033@1:"), "{d:?}");
    let d = run(format!("x = a{}", ".f()".repeat(50_000)));
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(d[0].starts_with("P0033@1:"), "{d:?}");
}

#[test]
fn nesting_limit_q2() {
    // 128 段までは読める（docs/open-questions.md Q2）
    let ok_src = format!("x = {}1{}", "(".repeat(120), ")".repeat(120));
    assert_eq!(parse_str(&ok_src).diags, Vec::<String>::new());
    let deep = format!("x = {}1{}", "(".repeat(200), ")".repeat(200));
    let r = parse_str(&deep);
    assert_eq!(r.diags.len(), 1, "{}", r.rendered);
    assert!(r.diags[0].starts_with("P0033@1:"), "{:?}", r.diags);
    let r = parse_str(&"{".repeat(300));
    assert!(
        r.diags.iter().any(|d| d.starts_with("P0033")),
        "{:?}",
        r.diags
    );
}

#[test]
fn diagnostic_limit() {
    let src = "x = )\n".repeat(150);
    let r = parse_str(&src);
    assert_eq!(r.diags.len(), 100);
    assert!(r.truncated);
}

#[test]
fn sexpr_strip_paren_helper() {
    assert_eq!(sx("x = (a)", true), "(assign x a)\n");
}
