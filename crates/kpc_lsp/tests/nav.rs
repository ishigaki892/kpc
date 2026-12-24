//! 読む機能のテスト（LSP 7.2〜7.4・7.8 の名前の部分）。`$0` はカーソルの印。

use kpc_lsp::analysis::{Snapshot, analyze};
use kpc_lsp::line_index::Encoding;
use kpc_lsp::shift::View;
use kpc_lsp::{nav, syntax};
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
        r.start.line + 1,
        r.start.character + 1,
        r.end.line + 1,
        r.end.character + 1
    )
}

fn uri() -> lt::Uri {
    "file:///main.kp".parse().unwrap()
}

fn snap(text: &str) -> Snapshot {
    analyze(text.as_bytes(), 1, Encoding::Utf16)
}

fn hover_text(s: &Snapshot, p: lt::Position) -> String {
    match nav::hover(&View::current(s), p) {
        None => "(なし)".into(),
        Some(h) => {
            let lt::HoverContents::Markup(m) = h.contents else {
                panic!()
            };
            format!("[{}]\n{}", rng(&h.range.unwrap()), m.value)
        }
    }
}

const PROGRAM: &str = r#"const N = 3
struct P {
    x: int,
    y: float,
}
enum D { U, L }
fn twice(a) { a + a }
fn fill(ref v: [int], k = 1) { v.push(k) }
fn unused(z) { z }
read n: int
xs = [0]
fill(x$0s, k = 2)
p = P$0(1, 0.5)
w = twi$0ce(1)$0 + twice(0.5)
s = set[1]
print(s.g$0e(2, INF), N$0, p.y$0, D::U$0, w + $0n * 1)
for i in 0..n { print(i$0) }
seg = segtree(xs, op = |a, b| a + b, e = 0)
print(seg.pr$0od(0, 1), le$0n(xs))
"#;

#[test]
fn hovers() {
    let (text, ps) = cursors(PROGRAM);
    let s = snap(&text);
    let mut out = String::new();
    for p in ps {
        out.push_str(&hover_text(&s, p));
        out.push_str("\n\n=====\n\n");
    }
    insta::assert_snapshot!(out);
}

#[test]
fn hover_uncalled_and_resolve_only() {
    let (text, ps) = cursors("fn unused(z) { z$0 + 1 }\nprint(1)\n");
    let s = snap(&text);
    let h = hover_text(&s, ps[0]);
    assert!(h.contains("呼ばれていない"), "{h}");
    // 名前解決で止まった版：型は出さず、宣言の種類だけ
    let (text, ps) = cursors("a = 1\nprint(a$0, zz)\n");
    let s = snap(&text);
    let h = hover_text(&s, ps[0]);
    assert!(h.contains("```kp\na\n```"), "{h}");
    assert!(h.contains("最上位の変数"), "{h}");
}

#[test]
fn definition_and_references() {
    let (text, ps) = cursors("fn f(ref a$0) {\n    a += 1\n}\nx = 0\nf(x$0)\nprint(x)\nx = 2\n");
    let s = snap(&text);
    let defs: Vec<String> = nav::definition(&View::current(&s), &uri(), ps[1])
        .iter()
        .map(|l| rng(&l.range))
        .collect();
    assert_eq!(defs, ["4:1-4:2"]);
    let refs: Vec<String> = nav::references(&View::current(&s), &uri(), ps[1], true)
        .iter()
        .map(|l| rng(&l.range))
        .collect();
    assert_eq!(refs, ["4:1-4:2", "5:3-5:4", "6:7-6:8", "7:1-7:2"]);
    let refs: Vec<String> = nav::references(&View::current(&s), &uri(), ps[1], false)
        .iter()
        .map(|l| rng(&l.range))
        .collect();
    assert_eq!(refs, ["5:3-5:4", "6:7-6:8", "7:1-7:2"]);
    let hl: Vec<String> = nav::highlight(&View::current(&s), ps[1])
        .iter()
        .map(|h| format!("{} {:?}", rng(&h.range), h.kind.unwrap()))
        .collect();
    assert_eq!(
        hl,
        [
            "4:1-4:2 Write",
            "5:3-5:4 Write",
            "6:7-6:8 Read",
            "7:1-7:2 Write"
        ]
    );
    // 引数：定義は Write、`a += 1` も Write
    let hl: Vec<String> = nav::highlight(&View::current(&s), ps[0])
        .iter()
        .map(|h| format!("{} {:?}", rng(&h.range), h.kind.unwrap()))
        .collect();
    assert_eq!(hl, ["1:10-1:11 Write", "2:5-2:6 Write"]);
}

#[test]
fn named_args_and_builtin_args() {
    let (text, ps) =
        cursors("fn f(a, sep = 1) { a + sep }\nprint(f(1, se$0p = 2), 1, s$0ep = \",\")\n");
    let s = snap(&text);
    let refs: Vec<String> = nav::references(&View::current(&s), &uri(), ps[0], true)
        .iter()
        .map(|l| rng(&l.range))
        .collect();
    // 仮引数の定義・本体の参照・名前付き引数。print の sep は入らない
    assert_eq!(refs, ["1:9-1:12", "1:24-1:27", "2:12-2:15"]);
    let refs: Vec<String> = nav::references(&View::current(&s), &uri(), ps[1], true)
        .iter()
        .map(|l| rng(&l.range))
        .collect();
    assert_eq!(refs, ["2:25-2:28"]);
    assert!(nav::definition(&View::current(&s), &uri(), ps[1]).is_empty());
}

#[test]
fn type_definition() {
    let (text, ps) = cursors(
        "struct A { x: int }\nenum E { X }\nfn mk(a) { (a, E::X) }\nt = m$0k(A(1))\nu = [A(2)]\nprint(t$0, u$0)\n",
    );
    let s = snap(&text);
    let td = |p| -> Vec<String> {
        nav::type_definition(&View::current(&s), &uri(), p)
            .iter()
            .map(|l| rng(&l.range))
            .collect()
    };
    // mk は関数なので式の型でなく名前：関数のシンボルの型は無い
    assert_eq!(td(ps[1]), ["1:8-1:9", "2:6-2:7"]);
    assert_eq!(td(ps[2]), ["1:8-1:9"]);
}

#[test]
fn polymorphic_hover_groups_instances() {
    let (text, ps) = cursors("fn id(a) { a$0 }\nprint(id(1), id(0.5), id(\"s\"))\n");
    let s = snap(&text);
    let h = hover_text(&s, ps[0]);
    assert!(h.contains("a: int — id<int>"), "{h}");
    assert!(h.contains("a: float — id<float>"), "{h}");
    assert!(h.contains("a: str — id<str>"), "{h}");
}

#[test]
fn semantic_name_kinds() {
    let text = "const N = 3\nstruct P { x: int }\nfn f(ref a, b) { a += b }\nfor mut i in [N] { f(i, 1) }\np = P(1)\nprint(p.x)\n";
    let s = snap(text);
    let toks = syntax::semantic_tokens(&s, false, &|sp| nav::name_kind(&s, sp));
    // 解いた列から (行, 列, 綴り, 種類, 修飾) を作る
    let legend = syntax::legend();
    let lines: Vec<&str> = text.lines().collect();
    let (mut line, mut col) = (0u32, 0u32);
    let mut out = String::new();
    for t in &toks.data {
        if t.delta_line > 0 {
            line += t.delta_line;
            col = t.delta_start;
        } else {
            col += t.delta_start;
        }
        let word: String = lines[line as usize]
            .chars()
            .skip(col as usize)
            .take(t.length as usize)
            .collect();
        let kind = legend.token_types[t.token_type as usize].as_str();
        if matches!(kind, "keyword" | "number" | "string" | "operator" | "type") {
            continue;
        }
        let mods: Vec<&str> = (0..legend.token_modifiers.len())
            .filter(|i| t.token_modifiers_bitset & (1 << i) != 0)
            .map(|i| legend.token_modifiers[i].as_str())
            .collect();
        out.push_str(&format!(
            "{}:{} {word} {kind} {}\n",
            line + 1,
            col + 1,
            mods.join(",")
        ));
    }
    insta::assert_snapshot!(out);
}

/// 定義のすぐ上に書いた `///` は、使った場所の説明に出る。
#[test]
fn hover_doc_comment() {
    let (text, ps) = cursors(
        "/// 最初の説明\n/// 2 行目\nfn f(x) { x }\n// 普通のコメント\nn = 1\n\n/// 離れた説明\n\nm = 2\nprint(f$0(1), n$0, m$0)\n",
    );
    let s = snap(&text);
    let h = hover_text(&s, ps[0]);
    assert!(h.contains("```\n\n最初の説明\n\n2 行目"), "{h}");
    assert!(!hover_text(&s, ps[1]).contains("コメント"));
    assert!(!hover_text(&s, ps[2]).contains("離れた"));
}

/// 引数を分解したクロージャと、クロージャの代わりに渡した関数の名前。
#[test]
fn closure_tuple_params_and_fn_names() {
    let (text, ps) = cursors(
        "fn f(x) { x }\nprint([(1, 2)].map(|(i, k$0)| i * k$0))\nprint([1].map(f$0))\nprint(f(2))\n",
    );
    let s = snap(&text);
    assert!(
        hover_text(&s, ps[1]).contains("k: int"),
        "{}",
        hover_text(&s, ps[1])
    );
    let find = |p| -> Vec<String> {
        nav::references(&View::current(&s), &uri(), p, true)
            .iter()
            .map(|l| rng(&l.range))
            .collect()
    };
    assert_eq!(find(ps[0]), ["2:25-2:26", "2:33-2:34"]);
    assert_eq!(find(ps[2]), ["1:4-1:5", "3:15-3:16", "4:7-4:8"]);
}

#[test]
fn generic_struct_hover() {
    let (text, ps) = cursors(
        "struct P<T> { x: T }\nimpl P<T> { fn get(self) -> T { self.x } }\na$0 = P(1)\nb = P$0(\"s\").ge$0t()\no = some$0(1)\nprint(o.ge$0t(2), b)\nc: P$0<int> = a\n",
    );
    let s = snap(&text);
    let mut out = String::new();
    for p in ps {
        out.push_str(&hover_text(&s, p));
        out.push_str("\n=====\n");
    }
    insta::assert_snapshot!(out);
}
