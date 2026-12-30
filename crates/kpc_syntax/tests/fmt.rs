//! 整形（`docs/design/fmt.md` 8 章）。

use kpc_syntax::fmt::{FmtError, format};
use std::path::{Path, PathBuf};

fn fmt(src: &str) -> String {
    match format(src.as_bytes()) {
        Ok(v) => String::from_utf8(v).unwrap(),
        Err(FmtError::Syntax(s)) => panic!(
            "構文エラー:\n{}\n{src}",
            s.render_all(&kpc_base::SourceFile::new(
                "main.kp",
                src.as_bytes().to_vec()
            ))
        ),
        Err(FmtError::Bug(m)) => panic!("{m}\n{src}"),
    }
}

#[track_caller]
fn check(src: &str, want: &str) {
    let got = fmt(src);
    assert!(got == want, "--- 期待\n{want}\n--- 実際\n{got}");
}

/// 1 行ずつの入力と期待。
#[track_caller]
fn lines(cases: &[(&str, &str)]) {
    for (src, want) in cases {
        check(src, &format!("{want}\n"));
    }
}

#[test]
fn spaces() {
    lines(
        &[
            // 二項・代入・単項
            ("x=1+2*3", "x = 1 + 2 * 3"),
            (
                "sum( x*x for x in a if x>0 )",
                "sum(x * x for x in a if x > 0)",
            ),
            ("x  =  -1  -  - y", "x = -1 - -y"),
            ("x+=2 ** 3/^2", "x += 2 ** 3 /^ 2"),
            ("a<?=b;c>?=d", "a <?= b\nc >?= d"),
            ("x = ! a&&~b|c^d", "x = !a && ~b | c ^ d"),
            ("x = a not   in b", "x = a not in b"),
            ("x=1<=a<b", "x = 1 <= a < b"),
            // 範囲・添字・呼び出し
            ("for i in 0 .. n{f (i)}", "for i in 0..n {\n    f(i)\n}"),
            (
                "for i in (0 ..= n) . rev ( ) {}",
                "for i in (0..=n).rev() {}",
            ),
            ("x = a [ i ] [ ^ 1 ]", "x = a[i][^1]"),
            ("x = a[ .. ^ 2]+a[l ..]", "x = a[..^2] + a[l..]"),
            ("x = t . 1 . 0", "x = t.1.0"),
            ("print (a , b ,end=\"\")", "print(a, b, end = \"\")"),
            ("x = 1 . 0 + t . 1 . 0", "x = 1 .0 + t.1.0"),
            ("(a , b)=(b , a)", "(a, b) = (b, a)"),
            ("x = f(1)(2)[3]", "x = f(1)(2)[3]"),
            ("x = s.in (1)", "x = s.in(1)"),
            ("testcases (2) { }", "testcases(2) {}"),
            // 配列・コレクション・型引数
            ("a=[ 0 ;n]", "a = [0; n]"),
            (
                "a = [ x*2 for x in b if x>0 ]",
                "a = [x * 2 for x in b if x > 0]",
            ),
            ("m = map < int , [ str ] > [ ]", "m = map<int, [str]>[]"),
            ("m = map[ 1 : 2,3:4 ]", "m = map[1: 2, 3: 4]"),
            (
                "let x :map<int,set<int >>= m",
                "let x: map<int, set<int>> = m",
            ),
            ("x = mint < 7 > ( 3 )", "x = mint<7>(3)"),
            ("x = Dir :: U", "x = Dir::U"),
            (
                "o :option < P < int,int >>= none",
                "o: option<P<int, int>> = none",
            ),
            ("struct P < A ,B >{ a:A }", "struct P<A, B> { a: A }"),
            ("x = P{x:1,y:2}", "x = P { x: 1, y: 2 }"),
            // クロージャ
            ("f = | x , y |x|y", "f = |x, y| x | y"),
            ("f = ||1", "f = || 1"),
            ("a.map( |x:int|( x,1 ) )", "a.map(|x: int| (x, 1))"),
            // 定義
            (
                "fn f( a:int,mut b,ref c:[int],d=1 )->int{a}",
                "fn f(a: int, mut b, ref c: [int], d = 1) -> int { a }",
            ),
            ("memo[N ,2]fn f(i){0}", "memo[N, 2] fn f(i) { 0 }"),
            (
                "read n:int,a:[(int , str);n],b:[int; *]",
                "read n: int, a: [(int, str); n], b: [int; *]",
            ),
            ("mod  998244353", "mod 998244353"),
            ("@ precision   10", "@precision 10"),
            ("'a :loop{break  'a}", "'a: loop {\n    break 'a\n}"),
            (
                "if a{b}else if c {d} else{ }",
                "if a {\n    b\n} else if c {\n    d\n} else {}",
            ),
            (
                "x = match y{-1=>2,0|1=>3,2 ..=5=>4,_=>{5}}",
                "x = match y { -1 => 2, 0 | 1 => 3, 2..=5 => 4, _ => { 5 } }",
            ),
            ("return", "return"),
            // 綴りはそのまま
            (
                "x = 1_000+0xFF+1e18+1.50+'a'",
                "x = 1_000 + 0xFF + 1e18 + 1.50 + 'a'",
            ),
            (
                "x = f\"{ a+b }  {c}\"+\"\\n\"",
                "x = f\"{ a+b }  {c}\" + \"\\n\"",
            ),
        ]
        .map(|(a, b)| {
            if a == "return" {
                ("fn f(){return}", "fn f() { return }")
            } else {
                (a, b)
            }
        }),
    );
}

#[test]
fn operator_names() {
    check(
        "struct P{x:int}\nimpl P{\nfn +(self,o:P)->P{P{x:self.x+o.x}}\n\nfn hash( self ){self.x}\n}",
        "struct P { x: int }\nimpl P {\n    fn +(self, o: P) -> P { P { x: self.x + o.x } }\n\n    fn hash(self) { self.x }\n}\n",
    );
}

#[test]
fn line_breaks_and_indent() {
    // 並べた文は分ける。複数行のブロックなら `{` の後と `}` の前で改行する
    check(
        "if a\n{\n  x=1;y=2\n }\n else\n {\n\n\n  z=3 }",
        "if a {\n    x = 1\n    y = 2\n} else {\n    z = 3\n}\n",
    );
    check("if a { x = 1\ny = 2 }", "if a {\n    x = 1\n    y = 2\n}\n");
    check("while a {\n}", "while a {}\n");
    // 空行は 1 行まで。先頭と末尾は消す
    check("\n\n\na=1\n\n\n\nb=2\n\n\n", "a = 1\n\nb = 2\n");
    // 続きの行と `.` で始まる行
    check(
        "x = a+\nb+\n   c\ny=a\n.f()\n.g()",
        "x = a +\n    b +\n    c\ny = a\n    .f()\n    .g()\n",
    );
    // 括弧の直後で改行していれば、閉じ括弧も行頭に置く。中の改行はそのまま
    check("f(\na,b,\nc+\nd)", "f(\n    a, b,\n    c +\n        d\n)\n");
    check("f(a,\nb)", "f(a,\n    b)\n");
    check(
        "a = [\n[1,2],\n[3,4],\n]",
        "a = [\n    [1, 2],\n    [3, 4],\n]\n",
    );
    check(
        "a = [x\nfor x in b\nif x>0]",
        "a = [x\n    for x in b\n        if x > 0]\n",
    );
    // クロージャのブロック
    check(
        "a.each(|x| {\nf(x)\n})\nb.g(1,|x|{\nx}, 2)",
        "a.each(|x| {\n    f(x)\n})\nb.g(1, |x| {\n    x\n}, 2)\n",
    );
    // 条件が 2 行に渡っても、本体は `if` の行から 1 段
    check(
        "fn f() {\nif a &&\nb\n{\nc\n}\nelse if d {\ne\n}\n}",
        "fn f() {\n    if a &&\n        b {\n        c\n    } else if d {\n        e\n    }\n}\n",
    );
    check(
        "x = match y {\n0 => 1\n1 =>\n2,\n_ => {\n3\n}\n}",
        "x = match y {\n    0 => 1\n    1 =>\n        2,\n    _ => {\n        3\n    }\n}\n",
    );
    check("x = P {\nx:1,\ny:2 }", "x = P {\n    x: 1,\n    y: 2\n}\n");
    check(
        "testcases{\nread n:int\nprint(n)}",
        "testcases {\n    read n: int\n    print(n)\n}\n",
    );
}

/// 1 行に書いたブロックと並べた文（5.3）。
#[test]
fn one_line_blocks() {
    // 文として書いたものは改行する
    check(
        "for i in 0..N { if i == 1 { continue }; print(i) }",
        "for i in 0..N {\n    if i == 1 {\n        continue\n    }\n    print(i)\n}\n",
    );
    check("while a { a = f() }", "while a {\n    a = f()\n}\n");
    check(
        "testcases { read n: int; print(n) }",
        "testcases {\n    read n: int\n    print(n)\n}\n",
    );
    check(
        "if a { if b { c } else { d } } else { e }",
        "if a {\n    if b {\n        c\n    } else {\n        d\n    }\n} else {\n    e\n}\n",
    );
    // 値を使う `if`、短い関数、クロージャ、`match` の分岐は 1 行のまま
    lines(&[
        ("let x = if a {1} else {2}", "let x = if a { 1 } else { 2 }"),
        (
            "x = if a {t = 1; t} else {2}",
            "x = if a { t = 1; t } else { 2 }",
        ),
        (
            "fn f(a: int) -> int { a+1 }",
            "fn f(a: int) -> int { a + 1 }",
        ),
        (
            "fn f(a) { if a {1} else {2} }",
            "fn f(a) { if a { 1 } else { 2 } }",
        ),
        (
            "a.each(|x| { y = x; if y {f(y)} })",
            "a.each(|x| { y = x; if y { f(y) } })",
        ),
        (
            "match a { 0 => { b = 1; c = 2 }, _ => {} }",
            "match a { 0 => { b = 1; c = 2 }, _ => {} }",
        ),
        ("struct P { x: int, y: int }", "struct P { x: int, y: int }"),
    ]);
    // 文が 2 つ以上か、`if`・ループの文のある関数は改行する
    check(
        "fn f(a) { b = a; b*b }",
        "fn f(a) {\n    b = a\n    b * b\n}\n",
    );
    check(
        "fn f(a) { if a { return } }",
        "fn f(a) {\n    if a {\n        return\n    }\n}\n",
    );
    // 複数行のクロージャの中の文
    check(
        "a.each(|x| {\ny = x; if y {f(y)}\n})",
        "a.each(|x| {\n    y = x\n    if y {\n        f(y)\n    }\n})\n",
    );
    // ブロックの値を変える末尾の `;` と、行末に書いた `;` は残す
    check("fn f() { a; b; }", "fn f() {\n    a\n    b;\n}\n");
    check("if a { b; }", "if a {\n    b;\n}\n");
    check("a = 1;\nb = 2; // c\nc = 3", "a = 1;\nb = 2; // c\nc = 3\n");
    // 行頭に置くと読み方や警告が変わるものの前では `;` を残す
    check("a; -b", "a;\n-b\n");
    // コメント
    check("a = 1; /* b の */ b = 2", "a = 1\n/* b の */ b = 2\n");
    check(
        "if a { /* c */ b = 1 } // d",
        "if a {\n    /* c */ b = 1\n} // d\n",
    );
}

/// 値の `if` をつないだ演算子の後ろで改行する（5.3）。
#[test]
fn joined_ifs() {
    check(
        "a = if x {1} else {0} + if y {1} else {0} + if z {1} else if zz {2} else {0}",
        "a = if x { 1 } else { 0 } +\n    if y { 1 } else { 0 } +\n    if z { 1 } else if zz { 2 } else { 0 }\n",
    );
    // 両側に `if` がある演算子だけ。1 行に `if` が 1 つずつになる
    check(
        "a = n + 2 * if x {1} else {0} - if y {1} else {0} * 3 + 4",
        "a = n + 2 * if x { 1 } else { 0 } -\n    if y { 1 } else { 0 } * 3 + 4\n",
    );
    lines(&[
        ("a = n+if x {1} else {0}", "a = n + if x { 1 } else { 0 }"),
        ("a = if x {1} else {0}+n", "a = if x { 1 } else { 0 } + n"),
        (
            "a = f(if x {1} else {0})+if y {1} else {0}",
            "a = f(if x { 1 } else { 0 }) + if y { 1 } else { 0 }",
        ),
        (
            "a = [if x {1} else {0},if y {1} else {0}]",
            "a = [if x { 1 } else { 0 }, if y { 1 } else { 0 }]",
        ),
        (
            "s = f\"{if x {1} else {0} + if y {1} else {0}}\"",
            "s = f\"{if x {1} else {0} + if y {1} else {0}}\"",
        ),
    ]);
    // 括弧と単項の中の `if` も数える
    check(
        "a = (if x {1} else {0})+ -(if y {1} else {0})",
        "a = (if x { 1 } else { 0 }) +\n    -(if y { 1 } else { 0 })\n",
    );
    check(
        "print(if x {1} else {0}+if y {1} else {0}, 2)",
        "print(if x { 1 } else { 0 } +\n    if y { 1 } else { 0 }, 2)\n",
    );
    // もう改行してあるもの、複数行の `if`
    check(
        "a = if x {1} else {0} +\nif y {\n1\n} else {\n0\n} + if z {1} else {0}",
        "a = if x { 1 } else { 0 } +\n    if y {\n        1\n    } else {\n        0\n    } +\n    if z { 1 } else { 0 }\n",
    );
    // 直にこの形のある短い関数は改行する
    check(
        "fn f(x, y) { if x {1} else {0} + if y {1} else {0} }",
        "fn f(x, y) {\n    if x { 1 } else { 0 } +\n        if y { 1 } else { 0 }\n}\n",
    );
    check(
        "for i in 0..n { a += if x {1} else {0} + if y {1} else {0} }",
        "for i in 0..n {\n    a += if x { 1 } else { 0 } +\n        if y { 1 } else { 0 }\n}\n",
    );
    // 1 行のまま残すブロックの中は変えない
    lines(&[
        (
            "a.each(|x| { f(if x {1} else {0}+if y {1} else {0}) })",
            "a.each(|x| { f(if x { 1 } else { 0 } + if y { 1 } else { 0 }) })",
        ),
        (
            "a = if z { if x {1} else {0}+if y {1} else {0} } else { 0 }",
            "a = if z { if x { 1 } else { 0 } + if y { 1 } else { 0 } } else { 0 }",
        ),
    ]);
    // 途中にコメントのある文は元のまま
    check(
        "a=if x {1} else {0} + /* c */ if y {1} else {0}",
        "a=if x {1} else {0} + /* c */ if y {1} else {0}\n",
    );
}

#[test]
fn comments() {
    check(
        "// 頭\n\n  // 次\na=1// 詰まった\nb=2     // 幅は残す\nif a { // 開き\n// 中\nb=1\n\n// 末尾\n}\n// 終わり  \n",
        "// 頭\n\n// 次\na = 1 // 詰まった\nb = 2     // 幅は残す\nif a { // 開き\n    // 中\n    b = 1\n\n    // 末尾\n}\n// 終わり\n",
    );
    check(
        "if a {\n// 空のブロック\n}",
        "if a {\n    // 空のブロック\n}\n",
    );
    // `{`・`else` との間のコメントは動かさない
    check(
        "if a // c\n{\nb=1\n}\n// d\nelse {\nb=2\n}",
        "if a // c\n{\n    b = 1\n}\n// d\nelse {\n    b = 2\n}\n",
    );
    // 複数行の括弧の要素
    check(
        "a = [ // 表\n1, // 一\n// 二の前\n2\n// 末尾\n]",
        "a = [ // 表\n    1, // 一\n    // 二の前\n    2\n    // 末尾\n]\n",
    );
    check(
        "struct P {\nx:int // 横\n// 縦\ny:int\n}",
        "struct P {\n    x: int // 横\n    // 縦\n    y: int\n}\n",
    );
    check(
        "match a {\n0=>f(), // 零\n// ほか\n_=>g()\n}",
        "match a {\n    0 => f(), // 零\n    // ほか\n    _ => g()\n}\n",
    );
    // ブロックコメントの中は動かさない
    check(
        "if a {\n/* 一\n  二  \n*/\nb=1\n}",
        "if a {\n    /* 一\n  二\n*/\n    b = 1\n}\n",
    );
    check("/* a */b=1", "/* a */ b = 1\n");
    check("a=1 /* c */;b=2", "a = 1 /* c */\nb = 2\n");
    check("// だけ", "// だけ\n");
}

#[test]
fn comment_in_expression_keeps_the_statement() {
    check(
        "x=1\ny=a+/* 重み */b\nz=2",
        "x = 1\ny=a+/* 重み */b\nz = 2\n",
    );
    check("f(a, /* x */ b);g( 1 )", "f(a, /* x */ b)\ng(1)\n");
    // 字下げだけ合わせる。文字列の中の行はずらさない
    check(
        "if a {\n  x=a+ // 左  \n    b+\"\"\"p  \n  q\"\"\"\n  y=1\n}",
        "if a {\n    x=a+ // 左\n      b+\"\"\"p  \n  q\"\"\"\n    y = 1\n}\n",
    );
    // 複数行のコメントの終わりと同じ行から始まる文
    check(
        "/* a\n   b */ for i in 5/* c */..n {\n    f(i)\n}",
        "/* a\n   b */ for i in 5/* c */..n {\n    f(i)\n}\n",
    );
    // 外側の文は整形する
    check(
        "if a{\nx=1+/* c */2\ny=3\n}",
        "if a {\n    x=1+/* c */2\n    y = 3\n}\n",
    );
}

#[test]
fn whole_file() {
    check("", "");
    check("\n\n", "");
    check("\u{feff}a=1", "a = 1\n");
    assert_eq!(
        format(b"a=1\r\n\r\n\r\nb=2").unwrap(),
        b"a = 1\r\n\r\nb = 2\r\n"
    );
    check(
        "sample \"\"\"\n1 2  \n\"\"\" ->   \"\"\"\n3\n\"\"\"",
        "sample \"\"\"\n1 2  \n\"\"\" -> \"\"\"\n3\n\"\"\"\n",
    );
    let Err(FmtError::Syntax(s)) = format(b"a = (1") else {
        panic!("構文エラーになるはず");
    };
    assert!(s.has_errors());
}

fn kp_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            kp_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "kp") {
            out.push(p);
        }
    }
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// 行頭と行末の空白、空行を乱す（文字列とコメントの中の行には触れない）。
fn perturb(src: &[u8], rng: &mut Rng) -> Vec<u8> {
    let (mut i, mut st) = (kpc_syntax::new_interner(), kpc_base::StrTable::new());
    let mut sink = kpc_base::DiagnosticSink::new();
    let (toks, comments) = kpc_syntax::lex_with_comments(src, &mut i, &mut st, &mut sink);
    let mut spans: Vec<kpc_base::Span> = comments;
    spans.extend(
        toks.iter()
            .filter(|t| {
                use kpc_syntax::TokenKind as K;
                !matches!(t.kind, K::Newline | K::Eof)
            })
            .map(|t| t.span),
    );
    let inside = |p: usize| {
        spans
            .iter()
            .any(|s| (s.lo as usize) < p && p < s.hi as usize)
    };
    let mut out = Vec::new();
    for (p, &b) in src.iter().enumerate() {
        if b == b'\n' && !inside(p) {
            out.extend(std::iter::repeat_n(b' ', rng.below(3) as usize));
            out.extend(std::iter::repeat_n(b'\n', 1 + rng.below(3) as usize));
            out.extend(std::iter::repeat_n(b' ', rng.below(7) as usize));
        } else {
            out.push(b);
        }
    }
    out
}

/// 文の間の改行を `;` に替えて 1 行に詰める（コメントのあるファイルは使わない）。
fn join_lines(src: &[u8]) -> Option<Vec<u8>> {
    use kpc_syntax::TokenKind as K;
    use kpc_syntax::token::Punct;
    let (mut i, mut st) = (kpc_syntax::new_interner(), kpc_base::StrTable::new());
    let mut sink = kpc_base::DiagnosticSink::new();
    let (toks, comments) = kpc_syntax::lex_with_comments(src, &mut i, &mut st, &mut sink);
    if !comments.is_empty() {
        return None;
    }
    let mut out = src.to_vec();
    for w in toks.windows(3).rev() {
        if w[1].kind != K::Newline {
            continue;
        }
        let bare =
            matches!(w[0].kind, K::Punct(Punct::LBrace)) || w[2].kind == K::Punct(Punct::RBrace);
        let new: &[u8] = if bare { b" " } else { b"; " };
        out.splice(
            w[0].span.hi as usize..w[2].span.lo as usize,
            new.iter().copied(),
        );
    }
    Some(out)
}

#[test]
fn joined_lines_are_split() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs");
    let mut files = Vec::new();
    kp_files(&root, &mut files);
    files.sort();
    let mut rng = Rng(0x0f1e_2d3c_4b5a_6978);
    let mut done = 0;
    for f in files {
        let src = std::fs::read(&f).unwrap();
        let Some(text) = join_lines(&src) else {
            continue;
        };
        // そのままと、でたらめな位置にコメントを入れたもの
        let mut texts: Vec<Vec<u8>> = (0..8).map(|_| add_comments(&text, &mut rng)).collect();
        texts.push(text);
        for text in texts {
            match format(&text) {
                Ok(_) => done += 1,
                Err(FmtError::Syntax(_)) => {}
                Err(FmtError::Bug(m)) => {
                    panic!("{}: {m}\n{}", f.display(), String::from_utf8_lossy(&text))
                }
            }
        }
    }
    assert!(done > 300, "{done}");
}

/// トークンの間のでたらめな位置にコメントを差し込む。
fn add_comments(src: &[u8], rng: &mut Rng) -> Vec<u8> {
    let (mut i, mut st) = (kpc_syntax::new_interner(), kpc_base::StrTable::new());
    let mut sink = kpc_base::DiagnosticSink::new();
    let toks = kpc_syntax::lex(src, &mut i, &mut st, &mut sink);
    let mut out = src.to_vec();
    let mut at: Vec<usize> = toks.iter().map(|t| t.span.lo as usize).collect();
    at.dedup();
    let mut picks: Vec<usize> = (0..3)
        .map(|_| at[rng.below(at.len() as u64) as usize])
        .collect();
    picks.sort();
    picks.dedup();
    for p in picks.into_iter().rev() {
        let c: &[u8] = [
            &b"/* c */"[..],
            b" /* a  \n   b */ ",
            b"// c \n",
            b" // d\n\n  ",
        ][rng.below(4) as usize];
        out.splice(p..p, c.iter().copied());
    }
    out
}

#[test]
fn comments_anywhere() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs");
    let mut files = Vec::new();
    kp_files(&root, &mut files);
    files.sort();
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut done = 0;
    for f in files {
        let src = std::fs::read(&f).unwrap();
        for _ in 0..12 {
            let text = add_comments(&src, &mut rng);
            match format(&text) {
                Ok(_) => done += 1,
                // `//` の改行で文が切れる位置もある
                Err(FmtError::Syntax(_)) => {}
                Err(FmtError::Bug(m)) => {
                    panic!("{}: {m}\n{}", f.display(), String::from_utf8_lossy(&text))
                }
            }
        }
    }
    assert!(done > 300, "{done}");
}

#[test]
fn every_program() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs");
    let mut files = Vec::new();
    kp_files(&root, &mut files);
    files.sort();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut done = 0;
    for f in files {
        let src = std::fs::read(&f).unwrap();
        // 構文エラーの例は飛ばす。確かめ（AST・コメント・2 回目）は `format` の中で済む
        for text in [
            src.clone(),
            perturb(&src, &mut rng),
            perturb(&src, &mut rng),
        ] {
            match format(&text) {
                Ok(_) => done += 1,
                Err(FmtError::Syntax(_)) => {}
                Err(FmtError::Bug(m)) => {
                    panic!("{}: {m}\n{}", f.display(), String::from_utf8_lossy(&text))
                }
            }
        }
    }
    assert!(done > 300, "{done}");
}
