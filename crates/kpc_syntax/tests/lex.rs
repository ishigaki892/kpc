//! 字句解析のテスト（字句・構文 11.2、5 章、4.1・4.2）。

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::{TokenKind, lex, new_interner, token::describe};

/// トークン列（`Eof` を除く）を空白区切りにしたものと、診断のコード・行・列の一覧。
fn run(src: &str) -> (String, Vec<String>) {
    run_bytes(src.as_bytes())
}

fn run_bytes(src: &[u8]) -> (String, Vec<String>) {
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let tokens = lex(src, &mut interner, &mut strs, &mut sink);
    // 不変条件：最後は Eof 1 つ、Newline は連続しない、先頭は Newline でない。
    assert_eq!(tokens.last().unwrap().kind, TokenKind::Eof);
    assert_eq!(
        tokens.iter().filter(|t| t.kind == TokenKind::Eof).count(),
        1
    );
    for w in tokens.windows(2) {
        assert!(!(w[0].kind == TokenKind::Newline && w[1].kind == TokenKind::Newline));
        assert!(w[0].span.lo <= w[1].span.lo, "位置が後戻りした: {:?}", w);
    }
    assert_ne!(tokens[0].kind, TokenKind::Newline);
    if tokens.len() >= 2 {
        assert_ne!(tokens[tokens.len() - 2].kind, TokenKind::Newline);
    }
    let s = tokens[..tokens.len() - 1]
        .iter()
        .map(|t| describe(t.kind, &interner, &strs))
        .collect::<Vec<_>>()
        .join(" ");
    let file = SourceFile::new("main.kp", src.to_vec());
    let d = sink
        .sorted()
        .iter()
        .map(|d| {
            let lc = file.line_col(d.span.lo);
            format!("{}@{}:{}", d.code, lc.line, lc.col)
        })
        .collect();
    (s, d)
}

#[track_caller]
fn ok(src: &str, expected: &str) {
    let (t, d) = run(src);
    assert_eq!(t, expected, "入力: {src:?}");
    assert!(d.is_empty(), "入力 {src:?} で診断: {d:?}");
}

#[track_caller]
fn err(src: &str, expected_tokens: &str, expected_diags: &[&str]) {
    let (t, d) = run(src);
    assert_eq!(t, expected_tokens, "入力: {src:?}");
    assert_eq!(d, expected_diags, "入力: {src:?}");
}

// ---- 11.2 の表 ----

#[test]
fn table_11_2() {
    ok("0..n", "Int(0) .. Ident(n)");
    ok("a.1.0", "Ident(a) . Int(1) . Int(0)");
    ok("1e18", "Int(1000000000000000000)");
    ok("1e-9", "Float(\"1e-9\")");
    ok("1.0e18", "Float(\"1.0e18\")");
    ok("1_000_000", "Int(1000000)");
    ok("0xff", "Int(255)");
    ok("a /^ b", "Ident(a) /^ Ident(b)");
    ok("a /^= b", "Ident(a) /^= Ident(b)");
    ok("'a'", "Char(97)");
    ok("'outer", "Label(outer)");
    ok("'\\n'", "Char(10)");
    ok("x <?= y", "Ident(x) <?= Ident(y)");
    ok("set<set<int>>", "Kw(set) < Kw(set) < Kw(int) >>");
    ok(
        "f\"{x} {y}\"",
        "FStrStart FStrExprOpen Ident(x) FStrExprClose FStrText(\" \") FStrExprOpen Ident(y) FStrExprClose FStrEnd",
    );
    ok("/* a /* b */ c */ x", "Ident(x)");
    ok("\"\"\"\n1 2\n\"\"\"", "Str(\"1 2\\n\")");
}

#[test]
fn fstring_example_3_5() {
    ok(
        "f\"{x} and {y + 1}!\"",
        "FStrStart FStrExprOpen Ident(x) FStrExprClose FStrText(\" and \") FStrExprOpen Ident(y) + Int(1) FStrExprClose FStrText(\"!\") FStrEnd",
    );
}

// ---- 3.1〜3.4 ----

#[test]
fn identifiers_and_keywords() {
    ok("_ _x __ x1", "_ Ident(_x) Ident(__) Ident(x1)");
    ok(
        "fn let str set map",
        "Kw(fn) Kw(let) Kw(str) Kw(set) Kw(map)",
    );
    ok(
        "mod int1 line gen brute sample undirected INF",
        "Ident(mod) Ident(int1) Ident(line) Ident(gen) Ident(brute) Ident(sample) Ident(undirected) Ident(INF)",
    );
    ok("f \"x\"", "Ident(f) Str(\"x\")");
    ok("'a: for", "Label(a) : Kw(for)");
    ok("'_'", "Char(95)");
    ok("'+' '1' ' '", "Char(43) Char(49) Char(32)");
}

#[test]
fn punctuation_longest_match() {
    ok("/^= **= <<= >>= <?= >?= ..=", "/^= **= <<= >>= <?= >?= ..=");
    ok("** -> => :: .. ...", "** -> => :: .. .. .");
    ok("a**b", "Ident(a) ** Ident(b)");
    ok("@precision", "@ Ident(precision)");
    ok("x >>= 1", "Ident(x) >>= Int(1)");
}

#[test]
fn numbers() {
    ok("007", "Int(7)");
    ok(
        "0b1010 0B11 0XFF_FF 0x_ff",
        "Int(10) Int(3) Int(65535) Int(255)",
    );
    ok(
        "2e5 1E9 1e+9",
        "Int(200000) Int(1000000000) Int(1000000000)",
    );
    ok("1_000_", "Int(1000)");
    ok(
        "1.5 0.25 3.0e-9 5e-1",
        "Float(\"1.5\") Float(\"0.25\") Float(\"3.0e-9\") Float(\"5e-1\")",
    );
    ok("1_0.5_0", "Float(\"10.50\")");
    ok("1.max(2)", "Int(1) . Ident(max) ( Int(2) )");
    ok("0x1.5", "Int(1) . Int(5)");
    ok("0x1e-1", "Int(30) - Int(1)");
    ok("1..=2", "Int(1) ..= Int(2)");
    ok(".5", ". Int(5)");
    ok("1.", "Int(1) .");
    ok(
        "170141183460469231731687303715884105728",
        "Int(170141183460469231731687303715884105728)",
    );
    ok("t.0.1", "Ident(t) . Int(0) . Int(1)");
}

// ---- 4 章：改行 ----

#[test]
fn newlines() {
    ok("a\nb", "Ident(a) Newline Ident(b)");
    ok("\n\na\n\n\nb\n\n", "Ident(a) Newline Ident(b)");
    ok("a\r\nb", "Ident(a) Newline Ident(b)");
    ok("a\rb", "Ident(a) Ident(b)");
    ok("a // c\n// d\n\nb", "Ident(a) Newline Ident(b)");
    // 規則 3・4
    ok("x\n  .sum()", "Ident(x) . Ident(sum) ( )");
    ok("x = 0\n..n", "Ident(x) = Int(0) .. Ident(n)");
    ok("x = 0\n..=n", "Ident(x) = Int(0) ..= Ident(n)");
    ok("}\nelse {", "} Kw(else) {");
    ok(
        "s = a\n // c\n\n .sum()",
        "Ident(s) = Ident(a) . Ident(sum) ( )",
    );
    // 改行を含むブロックコメントは改行 1 つ、含まないものは空白
    ok(
        "a = 1 /* \n */ b = 2",
        "Ident(a) = Int(1) Newline Ident(b) = Int(2)",
    );
    ok("a /* x */ b", "Ident(a) Ident(b)");
    ok("a /*\n*/\n.b", "Ident(a) . Ident(b)");
    // 行頭の - ( [ は新しい文
    ok("a\n-c", "Ident(a) Newline - Ident(c)");
}

#[test]
fn bom_is_skipped() {
    let (t, d) = run_bytes(b"\xEF\xBB\xBFx");
    assert_eq!(t, "Ident(x)");
    assert!(d.is_empty());
}

// ---- 3.5 文字列 ----

#[test]
fn strings() {
    ok(r#""a\tb\n\\\"\'\0\r""#, r#"Str("a\tb\n\\\"'\0\r")"#);
    ok("\"あい\"", "Str(\"あい\")");
    ok("\"\"", "Str(\"\")");
    ok("\"\"\"a\\nb\"\"\"", "Str(\"a\\\\nb\")");
    ok("\"\"\"\r\na\r\nb\"\"\"", "Str(\"a\\nb\")");
    ok("\"\"\"  x\n  y\"\"\"", "Str(\"  x\\n  y\")");
}

#[test]
fn fstrings() {
    ok("f\"{{a}}\"", "FStrStart FStrText(\"{a}\") FStrEnd");
    ok("f\"\"", "FStrStart FStrEnd");
    ok(
        "f\"{d[\"k\"]}\"",
        "FStrStart FStrExprOpen Ident(d) [ Str(\"k\") ] FStrExprClose FStrEnd",
    );
    ok(
        "f\"{f\"{x}\"}\"",
        "FStrStart FStrExprOpen FStrStart FStrExprOpen Ident(x) FStrExprClose FStrEnd FStrExprClose FStrEnd",
    );
    ok(
        "f\"{ { x = 1; x } }\"",
        "FStrStart FStrExprOpen { Ident(x) = Int(1) ; Ident(x) } FStrExprClose FStrEnd",
    );
    // 桁数の指定は `:0N` と `:.N` だけ
    err(
        "f\"{p.x:3}\"",
        "FStrStart FStrExprOpen Ident(p) . Ident(x) FStrExprClose FStrEnd",
        &["L0014@1:7"],
    );
    ok(
        "print(f\"a{x}\")\ny",
        "Ident(print) ( FStrStart FStrText(\"a\") FStrExprOpen Ident(x) FStrExprClose FStrEnd ) Newline Ident(y)",
    );
}

// ---- 5 章：字句エラー ----

#[test]
fn l0001_invalid_chars() {
    err(
        "x = 1 # c",
        "Ident(x) = Int(1) Error Ident(c)",
        &["L0001@1:7"],
    );
    err("#$?", "Error", &["L0001@1:1"]);
    err("x変数 = 1", "Error = Int(1)", &["L0001@1:1"]);
    err("変数x = 1", "Error = Int(1)", &["L0001@1:1"]);
    err("a\u{3000}b", "Ident(a) Error Ident(b)", &["L0001@1:2"]);
    err("a ? b", "Ident(a) Error Ident(b)", &["L0001@1:3"]);
    err("x <? y", "Ident(x) < Error Ident(y)", &["L0001@1:4"]);
}

#[test]
fn l0002_unclosed_string() {
    err(
        "x = \"abc\ny = 1",
        "Ident(x) = Str(\"abc\") Newline Ident(y) = Int(1)",
        &["L0002@1:5"],
    );
    err(
        "f\"abc",
        "FStrStart FStrText(\"abc\") FStrEnd",
        &["L0002@1:1"],
    );
    err(
        "f\"{x}abc\nz",
        "FStrStart FStrExprOpen Ident(x) FStrExprClose FStrText(\"abc\") FStrEnd Newline Ident(z)",
        &["L0002@1:1"],
    );
    err(
        "f\"{f\"abc",
        "FStrStart FStrExprOpen FStrStart FStrText(\"abc\") FStrEnd FStrExprClose FStrEnd",
        &["L0002@1:4"],
    );
}

#[test]
fn l0003_l0004() {
    err("x = \"\"\"abc", "Ident(x) = Str(\"abc\")", &["L0003@1:5"]);
    err("x /* a /* b */", "Ident(x)", &["L0004@1:3"]);
}

#[test]
fn l0005_l0006_chars() {
    err("x = 'ab'", "Ident(x) = Char(0)", &["L0005@1:5"]);
    err("''", "Char(0)", &["L0005@1:1"]);
    err("'あ'", "Char(0)", &["L0005@1:1"]);
    err("'+-'", "Char(0)", &["L0005@1:1"]);
    err("'+\nx", "Char(43) Newline Ident(x)", &["L0006@1:1"]);
    err(
        "c = '\\n\nd = 1",
        "Ident(c) = Char(10) Newline Ident(d) = Int(1)",
        &["L0006@1:5"],
    );
    err(
        "x = '\ny",
        "Ident(x) = Error Newline Ident(y)",
        &["L0006@1:5"],
    );
    err("x = '", "Ident(x) = Error", &["L0006@1:5"]);
    err("'\\\ny", "Char(0) Newline Ident(y)", &["L0006@1:1"]);
    err("'あ\ny", "Char(0) Newline Ident(y)", &["L0006@1:1"]);
}

#[test]
fn l0007_unknown_escape() {
    err("\"a\\qb\"", "Str(\"ab\")", &["L0007@1:3"]);
    err("'\\x'", "Char(0)", &["L0007@1:2"]);
    err("'\\x y", "Char(0) Ident(y)", &["L0007@1:2"]);
}

#[test]
fn l0008_l0009_numbers() {
    err(
        "340282366920938463463374607431768211456",
        "Int(0)",
        &["L0008@1:1"],
    );
    err(
        "170141183460469231731687303715884105729",
        "Int(0)",
        &["L0008@1:1"],
    );
    err("1e40", "Int(0)", &["L0008@1:1"]);
    for bad in [
        "0x", "0b12", "1e", "123abc", "0o17", "0xfg", "0x_", "0b__", "1e+", "1e-", "1.0e", "1.5f",
    ] {
        err(bad, "Error", &["L0009@1:1"]);
    }
    err("x = 1e+ 2", "Ident(x) = Error Int(2)", &["L0009@1:5"]);
}

#[test]
fn l0009_octal_help() {
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    lex(b"0o17", &mut interner, &mut strs, &mut sink);
    assert_eq!(
        sink.diagnostics()[0].help,
        vec!["8 進数は無い。10 進で `15` と書く"]
    );
}

#[test]
fn l0010_l0011_fstring() {
    err(
        "f\"a}b\"",
        "FStrStart FStrText(\"a}b\") FStrEnd",
        &["L0010@1:4"],
    );
    err(
        "f\"{}\"",
        "FStrStart FStrExprOpen Error FStrExprClose FStrEnd",
        &["L0011@1:3"],
    );
    err(
        "f\"{ }\"",
        "FStrStart FStrExprOpen Error FStrExprClose FStrEnd",
        &["L0011@1:3"],
    );
    err(
        "f\"{/* */}\"",
        "FStrStart FStrExprOpen Error FStrExprClose FStrEnd",
        &["L0011@1:3"],
    );
}

#[test]
fn l0012_unclosed_embed() {
    err(
        "print(f\"{x\")",
        "Ident(print) ( FStrStart FStrExprOpen Ident(x) FStrExprClose FStrEnd )",
        &["L0012@1:9"],
    );
    err(
        "f\"{x",
        "FStrStart FStrExprOpen Ident(x) FStrExprClose FStrEnd",
        &["L0012@1:3"],
    );
    err(
        "f\"{f(a,\nb",
        "FStrStart FStrExprOpen Ident(f) ( Ident(a) , FStrExprClose FStrEnd Newline Ident(b)",
        &["L0012@1:3"],
    );
    err(
        "x = f\"{a +\n b}\"",
        "Ident(x) = FStrStart FStrExprOpen Ident(a) + FStrExprClose FStrEnd Newline Ident(b) } Str(\"\")",
        // 2 行目の `"` は新しい文字列の開きになるが、L0012 の次の行なので L0002 は出さない
        // （docs/open-questions.md の Q1 の回答 B）
        &["L0012@1:7"],
    );
    // 入れ子の f"{f"{x" は 2 段とも閉じる
    err(
        "f\"{f\"{x\"",
        "FStrStart FStrExprOpen FStrStart FStrExprOpen Ident(x) FStrExprClose FStrEnd FStrExprClose FStrEnd",
        &["L0012@1:6"],
    );
    // 埋め込み式の中の複数行の文字列
    err(
        "f\"{\"\"\"a\"\"\"}\"\nz",
        "FStrStart FStrExprOpen FStrExprClose FStrEnd Newline Ident(z)",
        &["L0012@1:4"],
    );
    err(
        "f\"{f\"\"\"a\"\"\"}\"\nz",
        "FStrStart FStrExprOpen FStrExprClose FStrEnd Newline Ident(z)",
        &["L0012@1:4"],
    );
    // 埋め込み式の中の改行を含むブロックコメント
    err(
        "f\"{x /*\n*/ y",
        "FStrStart FStrExprOpen Ident(x) FStrExprClose FStrEnd Newline Ident(y)",
        &["L0012@1:3"],
    );
}

#[test]
fn l0013_multiline_fstring() {
    err("f\"\"\"a{x}\"\"\"", "Str(\"a{x}\")", &["L0013@1:1"]);
}

#[test]
fn never_panics_on_odd_input() {
    for src in [
        &b"\xff\xfe"[..],
        b"'",
        b"'\\",
        b"\"\\",
        b"f\"\\",
        b"f\"{",
        b"f\"{\"",
        b"/*",
        b"0x",
        b"\"\"\"",
        b"f\"\"\"",
        b"f\"{'",
        b"\xE3\x80",
        b"a\xE3",
    ] {
        let _ = run_bytes(src);
    }
}

/// コメントの位置の列（言語サーバーが使う。LSP 8 章）。
#[test]
fn comment_spans() {
    let src = b"x = 1 // a\n/* b\n /* c */ */ y = 2\n\"// not\" // d";
    let mut interner = kpc_syntax::new_interner();
    let mut strs = kpc_base::StrTable::new();
    let mut sink = kpc_base::DiagnosticSink::new();
    let (toks, comments) = kpc_syntax::lex_with_comments(src, &mut interner, &mut strs, &mut sink);
    let got: Vec<&str> = comments
        .iter()
        .map(|s| std::str::from_utf8(&src[s.lo as usize..s.hi as usize]).unwrap())
        .collect();
    assert_eq!(got, vec!["// a", "/* b\n /* c */ */", "// d"]);
    // トークン列は lex と同じ
    let mut i2 = kpc_syntax::new_interner();
    let mut s2 = kpc_base::StrTable::new();
    let mut k2 = kpc_base::DiagnosticSink::new();
    assert_eq!(toks, kpc_syntax::lex(src, &mut i2, &mut s2, &mut k2));
}

/// f 文字列の桁数の指定（3.5）。`:` の直後が数字か `.` のときだけ指定として読む。
#[test]
fn fstr_format_spec() {
    let head = "FStrStart FStrExprOpen Ident(x) ";
    err(
        "f\"{x:02}\"",
        &format!("{head}FStrSpec(:02) FStrExprClose FStrEnd"),
        &[],
    );
    err(
        "f\"{x:.3}\"",
        &format!("{head}FStrSpec(:.3) FStrExprClose FStrEnd"),
        &[],
    );
    err(
        "f\"{x:2}\"",
        &format!("{head}FStrExprClose FStrEnd"),
        &["L0014@1:5"],
    );
    err(
        "f\"{x:.101}\"",
        &format!("{head}FStrExprClose FStrEnd"),
        &["L0014@1:5"],
    );
}
