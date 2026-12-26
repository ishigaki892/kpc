//! 型推論のテスト（型推論 14 章）。型はダンプ、誤りは「コード@行:列」で比べる。
//! 意味検査（S）の診断はここでは見ない（意味検査のテストは sema.rs）。

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::{new_interner, parse_source};

struct Out {
    diags: Vec<String>,
    rendered: String,
    dump: String,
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
        .filter(|d| !d.code.to_string().starts_with('S'))
        .map(|d| {
            let lc = file.line_col(d.span.lo);
            format!("{}@{}:{}", d.code, lc.line, lc.col)
        })
        .collect();
    let dump = a
        .typed
        .as_ref()
        .map(|t| kpc_sema::dump_types(&a.hir, t, &interner, &file))
        .unwrap_or_default();
    Out {
        diags,
        rendered: sink.render_all(&file),
        dump,
    }
}

/// 型推論の診断が無いことを確かめてダンプを返す。
fn ok(src: &str) -> String {
    let o = run(src);
    assert!(o.diags.is_empty(), "入力: {src:?}\n{}", o.rendered);
    o.dump
}

fn err(src: &str, expected: &[&str]) {
    let o = run(src);
    assert_eq!(
        o.diags, expected,
        "入力: {src:?}\n{}\n{}",
        o.rendered, o.dump
    );
}

fn has(dump: &str, line: &str) {
    assert!(dump.lines().any(|l| l == line), "{line:?} が無い:\n{dump}");
}

fn lacks(dump: &str, prefix: &str) {
    assert!(
        !dump.lines().any(|l| l.starts_with(prefix)),
        "{prefix:?} で始まる行がある:\n{dump}"
    );
}

// ====================================================================
// 10 章の 7 つの例
// ====================================================================

#[test]
fn ex_10_1_knapsack() {
    let d = ok(include_str!(
        "../../../tests/programs/spec/sample_knapsack.kp"
    ));
    has(&d, "2:7 -INF: int");
    has(&d, "2:1 dp: [int]");
    insta::assert_snapshot!("ex_10_1", d);
}

#[test]
fn ex_10_2_float_inf() {
    let d = ok("read N: int\ndp = [INF; N]\ndp[0] = 0.5\nok = dp[1] < INF");
    has(&d, "2:7 INF: float");
    has(&d, "4:14 INF: float");
    has(&d, "2:1 dp: [float]");
    insta::assert_snapshot!("ex_10_2", d);
}

#[test]
fn ex_10_3_provisional() {
    let d = ok("fn fill(ref a) { a.push(1) }\na = []\nfill(a)\nprint(a)");
    has(&d, "== fill<[int]>([int]) -> 値なし");
    has(&d, "2:1 a: [int]");
    insta::assert_snapshot!("ex_10_3", d);
}

#[test]
fn ex_10_4_recursion() {
    let d =
        ok("fn f(n) { if n == 0 { 1 } else { n * f(n - 1) } }\nread I: i128\nprint(f(5), f(I))");
    has(&d, "== f<int>(int) -> int");
    has(&d, "== f<i128>(i128) -> i128");
    insta::assert_snapshot!("ex_10_4", d);
}

#[test]
fn ex_10_5_speculative() {
    err(
        "fn g(a) { a * 1.5 }\nx = 0\ny = g(x)\nx = y",
        &["T0021@4:5"],
    );
}

#[test]
fn ex_10_6_ref_widens_caller() {
    let d =
        ok("read N: int\nfn init(ref dp) { dp[0] = 0.5 }\ndp = [INF; N]\ninit(dp)\nprint(dp[1])");
    has(&d, "3:1 dp: [float]");
    has(&d, "3:7 INF: float");
    has(&d, "== init<[float]>([float]) -> 値なし");
    insta::assert_snapshot!("ex_10_6", d);
}

#[test]
fn ex_10_7_sealed_return() {
    err("fn make() { [0] }\na = make()\na[0] = 0.5", &["T0026@3:8"]);
}

/// 重ねるたびに倍になる型は、広げる前に止める。
#[test]
fn doubling_types_are_stopped() {
    let dbl = |p: &str, n: usize| {
        let mut s = format!("{p}0 = 1\n");
        for i in 1..=n {
            s += &format!("{p}{i} = ({p}{0}, {p}{0})\n", i - 1);
        }
        s
    };
    ok(&(dbl("x", 9) + "print(x9.0.0 == x8.0)"));
    err(&dbl("x", 200), &["T0027@11:1"]);
    err(
        &(dbl("x", 40) + &dbl("y", 40) + "print(x40 == y40)"),
        &["T0027@11:1"],
    );
}

// ====================================================================
// 仕様書のサンプル
// ====================================================================

#[test]
fn spec_samples() {
    for (name, src) in [
        (
            "sample_bfs",
            include_str!("../../../tests/programs/spec/sample_bfs.kp"),
        ),
        (
            "sample_dfs",
            include_str!("../../../tests/programs/spec/sample_dfs.kp"),
        ),
        (
            "sample_ceil_div",
            include_str!("../../../tests/programs/spec/sample_ceil_div.kp"),
        ),
    ] {
        let d = ok(src);
        insta::assert_snapshot!(name, d);
    }
}

// ====================================================================
// 浮動小数点と INF
// ====================================================================

#[test]
fn floats_and_inf() {
    has(&ok("x: f80 = -0.1"), "1:10 -0.1: f80");
    let d = ok("y = 0.5\nc = true\nx: f80 = if c { 0.1 } else { y }");
    has(&d, "3:17 0.1: float");
    has(&d, "3:30 y: float");
    let d = ok("y = 0\nc = true\nx: float = if c { 1 } else { y }");
    has(&d, "3:12 if c { 1 } else { y }: int (int -> float)");
    let d = ok("d = 0.5\nm = max(d, 0)");
    has(&d, "2:5 max(d, 0): float");
    has(&d, "2:12 0: float");
}

// ====================================================================
// 演算子
// ====================================================================

#[test]
fn operators() {
    let d = ok("x = 0\ny = 2 ** x\nx = 0.5");
    has(&d, "1:1 x: float");
    has(&d, "2:5 2 ** x: float");
    err("x = 0\ny = x % 3\nx = 0.5", &["T0005@2:5"]);
    let d = ok("b = 'a' < 100");
    has(&d, "1:5 'a': char (char -> int)");
    let d = ok("s = \"x\"\na = []\nif a[0] == s { print(1) }");
    has(&d, "2:1 a: [str]");
    let d = ok("read N: int\na = []\ni = 0\nx = a[i]\ny = a[0..N]\na.push(1)");
    has(&d, "4:1 x: int");
    has(&d, "5:1 y: [int]");
    let d = ok("x = 2.0 ** 3");
    has(&d, "1:12 3: int (int -> float)");
    err("mod 998244353\nx = 2.0 ** mint(1)", &["T0005@2:5"]);
    let d = ok("a = []\nx = a[0] + 'a'\na.push(\"s\")");
    has(&d, "2:1 x: str");
    let d = ok("s = \"\"\na = []\ns += a[0]\na.push('c')");
    has(&d, "2:1 a: [char]");
}

// ====================================================================
// 数値の束
// ====================================================================

#[test]
fn numeric_lattice() {
    let d = ok("mod 998244353\nx = mint(3)\ny = x + 1");
    has(&d, "3:5 x + 1: mint<998244353>");
    err(
        "mod 998244353\nx = mint(3)\ny: i128 = 1\nz = x + y",
        &["T0003@4:9"],
    );
    err("x = mint<7>(1)\ny = mint<11>(1)\nz = x + y", &["T0003@3:9"]);
    err(
        "x = dmint<1>(1)\ny = dmint<2>(1)\nz = x + y",
        &["T0003@3:9"],
    );
    err("c = 'a'\nc = c + 1", &["T0004@2:5"]);
    ok("c = 'a'\nc += 1");
    err("x: int = 'a'", &["T0001@1:10"]);
}

// ====================================================================
// 単相化
// ====================================================================

#[test]
fn monomorphization() {
    let d = ok("fn id(x) { x }\na = id(1)\nb = id(1.5)");
    has(&d, "== id<int>(int) -> int");
    has(&d, "== id<float>(float) -> float");
    // 未確定のインスタンスが既存のものとまとまる
    let d = ok("fn fill(ref a) { a.push(1) }\na: [int] = []\nfill(a)\nb = []\nfill(b)");
    assert_eq!(d.matches("== fill<").count(), 1, "{d}");
    // 相互再帰
    let d = ok(
        "fn ev(n) { if n == 0 { true } else { od(n - 1) } }\nfn od(n) { if n == 0 { false } else { ev(n - 1) } }\nprint(ev(10))",
    );
    has(&d, "== ev<int>(int) -> bool");
    has(&d, "== od<int>(int) -> bool");
    // 多相再帰
    err(
        "fn f(x, n) { if n == 0 { 0 } else { f((x, x), n - 1) } }\nprint(f(1, 3))",
        &["T0020@1:37"],
    );
    // ネストした関数は親のインスタンスごと
    let d = ok("fn outer(x) {\n    fn inner() { x }\n    inner()\n}\na = outer(1)\nb = outer(0.5)");
    has(&d, "== outer::inner() -> int");
    has(&d, "== outer::inner() -> float");
    // memo fn の配列版
    err(
        "memo[10] fn f(i) { if i == 0 { 0 } else { f(i - 1) } }\nprint(f(0.5))",
        &["T0023@2:9"],
    );
    // fn main だけのプログラムで main から呼ぶ関数が検査される
    let d = ok("fn sq(x) { x * x }\nfn main() { print(sq(3)) }");
    has(&d, "== sq<int>(int) -> int");
    // f(5) が 6.2 の 2 で解ける
    let d = ok("fn f(n) { n + 1 }\nx = f(5)");
    has(&d, "== f<int>(int) -> int");
}

#[test]
fn memo_clear_targets_all() {
    let o = run("memo fn f(x) { x }\na = f(1)\nb = f(0.5)\nf.clear()");
    assert!(o.diags.is_empty(), "{}", o.rendered);
    has(&o.dump, "== f<int>(int) -> int");
    has(&o.dump, "== f<float>(float) -> float");
}

#[test]
fn uncalled_function_warns() {
    err("fn f(x) { x }", &["T1001@1:4"]);
    // 型注釈付きなら呼ばれなくても検査する
    err("fn f(x: int) { x + true }", &["T0005@1:16"]);
}

// ====================================================================
// ref と戻り値
// ====================================================================

#[test]
fn refs_and_returns() {
    let d = ok("fn add_half(ref x) { x += 0.5 }\nx = 0\nadd_half(x)");
    has(&d, "2:1 x: float");
    // 再帰でインスタンスが 1 つだけ
    let d = ok(
        "fn g(ref a) { a.push(1) }\nfn f(ref a, n) { if n > 0 { f(a, n - 1) } else { g(a) } }\na = []\nf(a, 5)",
    );
    assert_eq!(d.matches("== f<").count(), 1, "{d}");
    has(&d, "3:1 a: [int]");
    // fn make_float(ref x) を f(x) の後で呼ぶと f のキーは float
    let d = ok("fn make_float(ref x) { x = 0.5 }\nfn f(x) { x }\nx = 0\ny = f(x)\nmake_float(x)");
    has(&d, "== f<float>(float) -> float");
    // match f() { x => { x = 0.5 } } は通り、f の戻り値は int のまま
    let d = ok("fn f() { 1 }\nmatch f() { x => { x = 0.5 } }");
    has(&d, "== f() -> int");
    // 既定値の写しは呼び出しごとに別の型
    let d = ok("fn f(a = []) { a }\nx = f()\nx.push(1)\ny = f()\ny.push(0.5)");
    has(&d, "== f<[int]>([int]) -> [int]");
    has(&d, "== f<[float]>([float]) -> [float]");
    // fn diverge() { loop {} } は値なし、fn bad() { a = []; a[0] } は T0002
    let d = ok("fn diverge() { loop {} }");
    has(&d, "== diverge() -> 値なし");
    err("fn bad() { a = []\na[0] }", &["T0002@1:12"]);
    // 封印：関数の中で決まらない戻り値は T0002（呼び出し側の注釈では決めない）
    err("fn make() { [] }\na: [int] = make()", &["T0002@1:13"]);
    ok("fn make() { [0] }\na: [int] = make()");
    err("fn make() { [0] }\na: [float] = make()", &["T0001@2:14"]);
    // グローバル変数の要素は封印されない
    ok("G = [0]\nfn get_g() { G }\na = get_g()\nG[0] = 0.5");
}

// ====================================================================
// 照会
// ====================================================================

/// 空の map の値の型を複合代入・`push` だけで決める（7.2。open-questions Q9.1）。
#[test]
fn empty_map_defaults() {
    // m[k] op= v：v の型から値の型を決める（数値は下限として）
    let d = ok("cnt = map[]\nfor w in [\"a\", \"b\"] { cnt[w] += 1 }");
    has(&d, "1:1 cnt: map<str, int>");
    let d = ok("f = map[]\nf[1] += 1\nf[2] += 0.5");
    has(&d, "1:1 f: map<int, float>");
    let d = ok("s = hashmap[]\ns[1] += \"ab\"");
    has(&d, "1:1 s: hashmap<int, str>");
    // char を足すなら str（`s += 'c'`）
    let d = ok("c = map[]\nc[0] += 'a'");
    has(&d, "1:1 c: map<int, str>");
    // 下限なので、後で別の代入があれば広がる
    let d = ok("m = map[]\nm[0] += 1\nm[1] = 0.5");
    has(&d, "1:1 m: map<int, float>");
    // m[k].push(v)：受け手の形が決まらなければ配列
    let d = ok("g = map[]\nfor (u, v) in [(1, 2)] { g[u].push(v) }");
    has(&d, "1:1 g: map<int, [int]>");
    // 値の型が他で決まるなら既定は使わない
    let d = ok("q = map[]\nq[0].push(1)\nq[1] = [0.5]");
    has(&d, "1:1 q: map<int, [float]>");
    let d = ok("h = map[]\nh[1] += 1\nh[0] = 0.5");
    has(&d, "1:1 h: map<int, float>");
    // 何も入らなければ今までどおり T0002
    err("m = map[]\nx = m[1]", &["T0002@1:1"]);
}

#[test]
fn lookups() {
    err("s = [1]\nb = 0.5 in s", &["T0001@2:5"]);
    let d = ok("s = multiset<int>[]\nx = 1\nc = s.count(x)");
    has(&d, "1:1 s: multiset<int>");
    let d = ok("m = map[]\nm[1] = 2");
    has(&d, "1:1 m: map<int, int>");
    err("m = map[]\nm[1] = 2\nx = m.get(1, -1.5)", &["T0001@3:14"]);
    err("m = map[]\nm[1] = 2\nx = m[0.5]", &["T0001@3:7"]);
    let d = ok("m = map[]\nm[1] = 2\nx = m[1]");
    has(&d, "3:1 x: int");
    let d = ok("p = (1, 0.5)\nb = p == (1, INF)");
    has(&d, "2:14 INF: float");
    let d = ok("b = (1, INF) == (1, 0.5)");
    has(&d, "1:9 INF: float");
    err(
        "p = (1, 0)\nq: (int, float) = (1, 0.5)\nb = p == q",
        &["T0001@3:5"],
    );
    err(
        "mod 998244353\ny = mint(1)\nb = (1, 0.5) == (1, y)",
        &["T0001@3:5"],
    );
}

// ====================================================================
// クロージャと ACL
// ====================================================================

#[test]
fn closures_and_acl() {
    ok("f = |x| x + 1\nf = f\nprint(f(1))");
    err("f = |x| x + 1\nf = |x| x * 2", &["T0018@2:5"]);
    let d = ok("a = [(1, 2)]\na.sort_by_key(|p| p.1)");
    has(&d, "2:16 p: (int, int)");
    let d = ok("read N: int\na = [0; N]\nst = segtree(a, op = |x, y| max(x, y), e = -INF)");
    has(&d, "3:44 -INF: int");
    err(
        "a = [0]\nc = true\ns = segtree(a, op = |x, y| x + y, e = 0)\nif c { s = segtree(a, op = |x, y| x + y, e = 0) }",
        &["T0019@4:12"],
    );
}

// ====================================================================
// 値の位置
// ====================================================================

#[test]
fn value_positions() {
    err("c = true\nx = if c { 1 }", &["T0017@2:5"]);
    ok("fn f(c: bool) -> int { x = if c { return 1 } else { 2 }\nx }");
    err("x = print(1)", &["T0016@1:5"]);
    let d = ok("i = 0\nx = loop { i += 1\n if i > 3 { break i } }");
    has(&d, "2:1 x: int");
    err("fn f() { x = return 1 }", &["T0002@1:10"]);
    err(
        "fn f(c: bool) -> int { y = if c { return 1 } else { return 2 }\n0 }",
        &["T0002@1:24"],
    );
}

// ====================================================================
// 誤り型と決定性
// ====================================================================

#[test]
fn one_error_from_one_mistake() {
    let mut src = String::from("x: int = \"a\"\n");
    for i in 0..10 {
        src.push_str(&format!("y{i} = x + {i}\n"));
    }
    err(&src, &["T0001@1:10"]);
}

#[test]
fn deterministic_twice() {
    let src = "fn f(x) { x * 2 }\nfn g(ref a) { a.push(f(1)) }\na = []\ng(a)\nb = f(0.5)\nm = map[]\nm[\"k\"] = a\nprint(b)";
    let a = run(src);
    let b = run(src);
    assert_eq!(a.dump, b.dump);
    assert_eq!(a.diags, b.diags);
    assert!(a.diags.is_empty(), "{}", a.rendered);
}

#[test]
fn inner_name_per_outer_type() {
    let d = ok(
        "fn outer(x) {\n    fn inner(y) { x + y }\n    inner(1)\n}\na = outer(1)\nb = outer(1.5)",
    );
    has(&d, "== outer::inner<int>(int) -> int");
    has(&d, "== outer::inner<int>(int) -> float");
    lacks(&d, "== outer::inner<float>");
}

// ====================================================================
// 文法の広い範囲（誤りが出ないこと・代表の型）
// ====================================================================

#[test]
fn structs_impl_and_operators() {
    let src = "struct P { x: int, y: int }\n\
impl P {\n\
    fn norm2(self) { self.x ** 2 + self.y ** 2 }\n\
    fn shift(ref self, d) { self.x += d }\n\
    fn +(self, o) { P(self.x + o.x, self.y + o.y) }\n\
}\n\
p = P(1, 2)\n\
q = P { x: 3, y: 4 }\n\
r = p + q\n\
r += p\n\
n = r.norm2()\n\
r.shift(5)\n\
print(n, r.x)";
    let d = ok(src);
    has(&d, "9:1 r: P");
    has(&d, "11:1 n: int");
    has(&d, "== norm2(P) -> int");
    has(&d, "== shift<int>(P, int) -> 値なし");
}

#[test]
fn enums_and_match() {
    let src = "enum Dir { U, D, L, R }\n\
d = Dir::U\n\
k = match d { Dir::U => 0, Dir::D => 1, _ => 2 }\n\
i = int(d)\n\
x = 3\n\
s = match x { 0 => \"zero\", 1 | 2 => \"small\", _ => \"big\" }";
    let d = ok(src);
    has(&d, "2:1 d: Dir");
    has(&d, "3:1 k: int");
    has(&d, "6:1 s: str");
}

#[test]
fn collections_and_methods() {
    let src = "read N: int, A: [int; N]\n\
s = set<int>[]\n\
s.insert(3)\n\
m = map<str, int>[]\n\
m[\"a\"] += 1\n\
h = minheap[]\n\
h.push((1, 2))\n\
(c, v) = h.pop()\n\
q = deque[]\n\
q.push_back('x')\n\
b = sorted(A)\n\
t = sum(A)\n\
pre = prefix(A)\n\
idx = lower_bound(b, 5)\n\
sq = [x * x for x in A if x > 0]\n\
pairs = [(i, x) for (i, x) in enumerate(A)]\n\
st = A.map(|x| x * 0.5)\n\
for (k, cnt) in m { print(k, cnt) }\n\
g = s.ge(2)\n\
print(f\"{t} {idx}\")";
    let d = ok(src);
    has(&d, "6:1 h: minheap<(int, int)>");
    has(&d, "9:1 q: deque<char>");
    has(&d, "13:1 pre: [int]");
    has(&d, "15:1 sq: [int]");
    has(&d, "16:1 pairs: [(int, int)]");
    has(&d, "17:1 st: [float]");
    has(&d, "19:1 g: int");
}

#[test]
fn acl_and_graphs() {
    let src = "read N: int, A: [int; N]\n\
seg = segtree(A, op = |a, b| max(a, b), e = -INF)\n\
seg.set(0, 5)\n\
x = seg.prod(0, N)\n\
lseg = lazy_segtree(A, op = |a, b| min(a, b), e = INF, mapping = |f, x| f + x, composition = |f, g| f + g, id = 0)\n\
lseg.apply(0, N, 5)\n\
u = dsu(N)\n\
u.merge(0, 1)\n\
same = u.same(0, 1)\n\
fw = fenwick(N)\n\
fw.add(0, 3)\n\
r = max_right_ok(seg)\n\
fn max_right_ok(s) { s.all_prod() }";
    let d = ok(src);
    has(&d, "4:1 x: int");
    has(&d, "9:1 same: bool");
}

#[test]
fn modint_and_testcases() {
    let src = "mod 998244353\n\
x = mint(3)\n\
y = x ** 10\n\
z = y.inv() * 2\n\
w = z.val()\n\
dmint::set_mod(7)\n\
e = dmint(3) + 1\n\
testcases {\n\
    read n: int\n\
    print(n * 2)\n\
}";
    let d = ok(src);
    has(&d, "3:1 y: mint<998244353>");
    has(&d, "5:1 w: int");
    has(&d, "7:1 e: dmint");
    has(&d, "== testcases");
    err("x = 3\ny = x.val()", &["T0009@2:7"]);
}

#[test]
fn memo_and_nested() {
    let src = "memo fn fib(n) { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }\n\
read N: int\n\
memo[N + 1] fn ways(i) { if i == 0 { 1 } else { ways(i - 1) * 2 } }\n\
print(fib(30), ways(N))\n\
fn outer(a) {\n\
    total = 0\n\
    fn add(v) { nonlocal total\n total += v }\n\
    for x in a { add(x) }\n\
    total\n\
}\n\
print(outer([1, 2, 3]))";
    let d = ok(src);
    has(&d, "== fib<int>(int) -> int");
    has(&d, "== ways(int) -> int");
    has(&d, "== outer::add<int>(int) -> 値なし");
}

#[test]
fn error_codes() {
    err("x = 1\ny = x(2)", &["T0006@2:5"]);
    err("struct P { x: int }\np = P(1)\ny = p.z", &["T0010@3:7"]);
    err("t = (1, 2)\ny = t.2", &["T0011@2:5"]);
    err(
        "struct P { x: int, y: int }\np = P { x: 1 }",
        &["T0012@2:5"],
    );
    err("x = 1\ny = x[0]", &["T0013@2:5"]);
    err("for c in 5 { print(c) }", &["T0014@1:10"]);
    err("a, b = (1, 2, 3)", &["T0015@1:8"]);
    err("a = [1]\ne = enumerate(a)", &["T0022@2:5"]);
    err("x = mint(1)", &["T0024@1:5"]);
    err("a = [1]\na.append(2)", &["T0009@2:3"]);
}

/// 前からある変数への代入で型が合わないときは、その変数の話として説明する（8.3 の T0001）。
#[test]
fn t0001_reassign() {
    let has = |src: &str, at: &str, parts: &[&str]| {
        let o = run(src);
        assert_eq!(o.diags, [format!("T0001@{at}")], "{src:?}\n{}", o.rendered);
        for p in parts {
            assert!(
                o.rendered.contains(p),
                "{src:?} に {p:?} が無い\n{}",
                o.rendered
            );
        }
    };
    has(
        "fn f() { return ([1], \"a\") }\nt = 3\ns = \"x\"\n(t, s) = f()",
        "4:10",
        &[
            "`t` は前に `int` の変数として作られていて、`[int]` を代入できない",
            "2 | t = 3\n  | - `t` はここで作られている",
            "`let (t, s) = …`",
        ],
    );
    has(
        "x = 1\nx = [2]",
        "2:5",
        &["`x` は前に `int`", "`let x = …`"],
    );
    // 中の要素が合わないときも、変数全体の型で言う。
    has(
        "y = [1]\ny = [\"a\"]",
        "2:5",
        &["`y` は前に `[int]`", "`[str]` を"],
    );
    has(
        "w: int = 1\nw = 2.5",
        "2:5",
        &["`w` は前に `int`", "`float` を"],
    );
    has(
        "v = [0]\no = 1\nv[0], o = 1, \"z\"",
        "3:14",
        &["別の名前の変数で受ける"],
    );
    has("o = 1\nread o: str", "2:6", &["`o` は前に `int`"]);
    // 新しく作る変数と、要素への代入は今までどおり。
    has("z: int = \"a\"", "1:10", &["同じ型にできない"]);
    has("v = [0]\nv[0] = \"a\"", "2:8", &["同じ型にできない"]);
}

#[test]
fn generic_struct_and_option_types() {
    let d = ok(
        "struct P<T> { x: T }\nimpl P<T> { fn get(self) -> T { self.x } }\na = P(1).get()\nb = P(\"s\").get()\nc: P<float> = P(1)\no = some(2)\no = none\n",
    );
    for want in ["a: int", "b: str", "c: P<float>", "o: option<int>"] {
        assert!(d.contains(want), "{want}\n{d}");
    }
    // メソッドは型引数の組ごとに 1 つ
    err("x = none", &["T0002@1:1"]);
    err("o: option<int> = 5", &["T0001@1:18"]);
    err("o = some(1)\nprint(len(o))", &["T0001@2:11"]);
    err("o = some(1)\nfor x in o { print(x) }", &["T0014@2:10"]);
}
