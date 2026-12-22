//! 構文だけで答える機能のテスト（LSP 7.6・7.7・7.8 の字句の部分）。`$0` はカーソルの印。

use kpc_lsp::analysis::analyze;
use kpc_lsp::line_index::Encoding;
use kpc_lsp::syntax;
use lsp_types as lt;

/// `$0` を外した本文と、`$0` の位置の列。
fn cursors(src: &str) -> (String, Vec<lt::Position>) {
    let mut text = String::new();
    let mut ps = Vec::new();
    let (mut line, mut col) = (0u32, 0u32);
    let mut rest = src;
    while let Some(i) = rest.find("$0") {
        for ch in rest[..i].chars() {
            if ch == '\n' {
                line += 1;
                col = 0;
            } else {
                col += ch.len_utf16() as u32;
            }
        }
        text.push_str(&rest[..i]);
        ps.push(lt::Position::new(line, col));
        rest = &rest[i + 2..];
    }
    text.push_str(rest);
    (text, ps)
}

fn rng(r: &lt::Range) -> String {
    format!(
        "{}:{}-{}:{}",
        r.start.line, r.start.character, r.end.line, r.end.character
    )
}

fn outline(syms: &[lt::DocumentSymbol], depth: usize, out: &mut String) {
    for s in syms {
        out.push_str(&format!(
            "{}{:?} {}{} {} sel {}\n",
            "  ".repeat(depth),
            s.kind,
            s.name,
            s.detail
                .as_ref()
                .map(|d| format!(" [{d}]"))
                .unwrap_or_default(),
            rng(&s.range),
            rng(&s.selection_range)
        ));
        if let Some(c) = &s.children {
            outline(c, depth + 1, out);
        }
    }
}

const PROGRAM: &str = "mod 998244353
// 先頭のコメント
// 2 行目
const N: int = 10
struct P {
    x: int,
    y: [int],
}
impl P {
    fn +(self, o) { P(self.x + o.x, self.y) }
    fn norm(self) -> int { self.x * self.x }
}
enum D { U, L }
memo fn f(n, ref a: [int]) -> int {
    fn g(k) {
        fn h() { 0 }
        k + h()
    }
    if n == 0 { 0 } else { g(n) }
}
read T: int, s: line, ps: [int1; 2]
testcases {
    fn inner() { }
    print(f(1, [0]))
}
/* 複数行の
   コメント */
x = match T {
    0 => 1,
    _ => 2,
}
sample \"\"\"
1
\"\"\" -> \"\"\"
2
\"\"\"
gen {
    print(1)
}
brute {
    read n: int
}
";

#[test]
fn outline_tree() {
    let s = analyze(PROGRAM.as_bytes(), 1, Encoding::Utf16);
    let mut out = String::new();
    outline(&syntax::document_symbols(&s), 0, &mut out);
    insta::assert_snapshot!(out);
}

#[test]
fn outline_with_syntax_error() {
    // 構文エラーがあっても回復した AST から作る（今の版で答える）
    let s = analyze(
        b"fn f(x) {\n    y = (\n}\nstruct Q { a: int }\n",
        1,
        Encoding::Utf16,
    );
    assert!(!s.diags.is_empty());
    let mut out = String::new();
    outline(&syntax::document_symbols(&s), 0, &mut out);
    insta::assert_snapshot!(out);
}

#[test]
fn folding() {
    let s = analyze(PROGRAM.as_bytes(), 1, Encoding::Utf16);
    let out: Vec<String> = syntax::folding_ranges(&s)
        .iter()
        .map(|r| format!("{}-{} {:?}", r.start_line, r.end_line, r.kind))
        .collect();
    insta::assert_snapshot!(out.join("\n"));
}

#[test]
fn selection() {
    let (text, ps) = cursors("fn f(a) {\n    x = (a + b$0[1]) * 2\n}\n");
    let s = analyze(text.as_bytes(), 1, Encoding::Utf16);
    let r = syntax::selection_ranges(&s, &ps);
    let mut out = Vec::new();
    let mut cur = Some(&r[0]);
    while let Some(c) = cur {
        let sp = s.index.span(c.range);
        out.push(text[sp.lo as usize..sp.hi as usize].replace('\n', "⏎"));
        cur = c.parent.as_deref();
    }
    insta::assert_snapshot!(out.join("\n"));
}

/// トークンを「行:列 長さ 種類 綴り」に戻す。
fn decode(text: &str, toks: &[lt::SemanticToken]) -> String {
    let lines: Vec<Vec<u16>> = text
        .split('\n')
        .map(|l| l.encode_utf16().collect())
        .collect();
    let (mut l, mut c) = (0u32, 0u32);
    let mut out = String::new();
    for t in toks {
        if t.delta_line > 0 {
            l += t.delta_line;
            c = t.delta_start;
        } else {
            c += t.delta_start;
        }
        let line = &lines[l as usize];
        let end = ((c + t.length) as usize).min(line.len());
        let word = String::from_utf16_lossy(&line[c as usize..end]);
        out.push_str(&format!(
            "{l}:{c} {} {} {word}\n",
            t.length,
            syntax::TOKEN_TYPES[t.token_type as usize]
        ));
    }
    out
}

#[test]
fn semantic_watch() {
    let text = "g = [[1]]\nwatch g as tree, g\nwatch = 1\n";
    let s = analyze(text.as_bytes(), 1, Encoding::Utf16);
    let toks = syntax::semantic_tokens(&s, false, &|_| None);
    let d = decode(text, &toks.data);
    let kw: Vec<&str> = d.lines().filter(|l| l.contains(" keyword ")).collect();
    assert_eq!(
        kw,
        [
            "1:0 5 keyword watch",
            "1:8 2 keyword as",
            "1:11 4 keyword tree"
        ]
    );
}

#[test]
fn semantic_lexical() {
    let text = "mod 7\nsample \"\"\"\n\"\"\" -> \"\"\"\n\"\"\"\nread n: int1, s: line\n'outer: for i in 0..n {\n    x = f\"{i}あ\" + \"\"\"a\nbc\"\"\"\n    break 'outer\n}\ngen { print(1.5, 'c', true) }\n";
    let s = analyze(text.as_bytes(), 1, Encoding::Utf16);
    let toks = syntax::semantic_tokens(&s, false, &|_| None);
    insta::assert_snapshot!(decode(text, &toks.data));
    // multilineTokenSupport があれば行をまたぐトークンを切らない
    let m = syntax::semantic_tokens(&s, true, &|_| None);
    assert_eq!(m.data.len() + 3, toks.data.len());
}
