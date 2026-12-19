//! インレイヒントのテスト（LSP 7.11）。ヒントを本文に差し込んで見る。

use kpc_lsp::analysis::analyze;
use kpc_lsp::hints;
use kpc_lsp::line_index::Encoding;
use kpc_lsp::requests::Views;
use lsp_types as lt;

fn render(text: &str, coercions: bool) -> String {
    let snap = analyze(text.as_bytes(), 1, Encoding::Utf16);
    let all = lt::Range::new(lt::Position::new(0, 0), lt::Position::new(10_000, 0));
    let hs = hints::inlay_hints(&Views::current(&snap), all, true, coercions);
    let mut out = text.to_string();
    // 後ろから差し込む
    let mut ins: Vec<(usize, String)> = hs
        .iter()
        .map(|h| {
            let lt::InlayHintLabel::String(l) = &h.label else {
                panic!()
            };
            (snap.index.offset(h.position) as usize, format!("⟨{l}⟩"))
        })
        .collect();
    ins.sort_by(|a, b| b.0.cmp(&a.0));
    for (p, l) in ins {
        out.insert_str(p, &l);
    }
    out
}

#[test]
fn hints_for_declarations() {
    let text = r#"const N = 3
const M: int = 4
read n: int
x = 1
x = 2
y: float = 1
a, (b, c) = 1, (0.5, "s")
let z = [1]
fn sq(v) { v * v }
fn id(t) { t }
fn unit() { print(1) }
print(sq(n), id(1), id(0.5))
unit()
for i in 0..n {
    print(i)
}
f = |p| p + 1
print(f(1), y + 1)
w: float = x
"#;
    insta::assert_snapshot!(render(text, false));
    insta::assert_snapshot!("with_coercions", render(text, true));
}
