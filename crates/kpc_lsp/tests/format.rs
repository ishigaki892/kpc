//! 整形の応答（LSP 7.15、`docs/design/fmt.md` 7.2）。

use kpc_lsp::analysis::{Snapshot, analyze};
use kpc_lsp::format::formatting;
use kpc_lsp::line_index::Encoding;
use lsp_types as lt;

fn snap(src: &str) -> Snapshot {
    analyze(src.as_bytes(), 1, Encoding::Utf16)
}

/// 編集を後ろから当てる。
fn apply(s: &Snapshot, edits: &[lt::TextEdit]) -> String {
    let mut text = s.index.text().to_vec();
    let mut last = u32::MAX;
    for e in edits.iter().rev() {
        let sp = s.index.span(e.range);
        assert!(sp.hi <= last, "編集が重なっている");
        last = sp.lo;
        text.splice(sp.lo as usize..sp.hi as usize, e.new_text.bytes());
    }
    String::from_utf8(text).unwrap()
}

fn range(l0: u32, l1: u32) -> Option<lt::Range> {
    Some(lt::Range::new(
        lt::Position::new(l0, 0),
        lt::Position::new(l1, 0),
    ))
}

#[test]
fn edits_give_the_formatted_text() {
    let mut files = vec![
        "".to_string(),
        "a=1".into(),
        "a = 1\n\n\n\n".into(),
        "\n\n\na=1\nb = 2\n".into(),
        "x = 1\nfor i in 0..3 { if i == 1 { continue }; print(i); }\na = 1; b = 2\n;c = \";\"\nd = 1\n".into(),
        "\u{feff}a=1\nb = 2\n".into(),
        "a = 1\r\nb=2\r\n\r\n\r\nc = 3\r\n".into(),
        "if a\n{\nb=1 }\nelse\n{ c = 2\n}\nprint( \"あ😀\" )// 😀\n".into(),
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs/run");
    let mut ps: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "kp"))
        .collect();
    ps.sort();
    files.extend(ps.iter().map(|p| std::fs::read_to_string(p).unwrap()));
    for src in files {
        let s = snap(&src);
        let want = kpc_syntax::fmt::format(src.as_bytes()).ok().unwrap();
        let edits = formatting(&s, None).unwrap();
        assert_eq!(apply(&s, &edits), String::from_utf8(want).unwrap());
        // もう整形してある本文には編集を返さない
        let again = snap(&apply(&s, &edits));
        assert!(formatting(&again, None).unwrap().is_empty());
    }
}

#[test]
fn unchanged_lines_are_not_touched() {
    let s = snap("a = 1\nb=2\nc = 3\nd=4\n");
    let e = formatting(&s, None).unwrap();
    let ls: Vec<(u32, u32)> = e
        .iter()
        .map(|e| (e.range.start.line, e.range.end.line))
        .collect();
    assert_eq!(ls, [(1, 2), (3, 4)]);
}

#[test]
fn range_formatting() {
    let src = "a=1\nif c {\nb=2\n  d=3\n}\ne=4\n";
    let s = snap(src);
    let got = |r| apply(&s, &formatting(&s, r).unwrap());
    // 字下げは全体の整形で決まる
    assert_eq!(got(range(2, 3)), "a=1\nif c {\n    b = 2\n  d=3\n}\ne=4\n");
    assert_eq!(got(range(3, 6)), "a=1\nif c {\nb=2\n    d = 3\n}\ne = 4\n");
    assert_eq!(got(range(1, 2)), src);
}

#[test]
fn syntax_error_gives_no_edits() {
    let s = snap("a=(1\nb=2\n");
    assert!(formatting(&s, None).unwrap().is_empty());
    // 型エラーは関係ない
    let s = snap("a=1+\"x\"\n");
    assert_eq!(formatting(&s, None).unwrap().len(), 1);
}
