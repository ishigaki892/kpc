//! 整形（LSP 7.15、`docs/design/fmt.md` 7.2）。

use crate::analysis::Snapshot;
use kpc_syntax::fmt::{FmtError, format};
use lsp_types as lt;

/// `textDocument/formatting`（`range` があれば `rangeFormatting`）。構文エラーのある版では空。
/// 整形器のバグは `Err`。
pub fn formatting(snap: &Snapshot, range: Option<lt::Range>) -> Result<Vec<lt::TextEdit>, String> {
    let old = snap.index.text();
    let new = match format(old) {
        Ok(v) => v,
        Err(FmtError::Syntax(_)) => return Ok(Vec::new()),
        Err(FmtError::Bug(m)) => return Err(m),
    };
    // 選んだ行（終わりが行頭なら、その行は含めない）
    let lines = range.map(|r| {
        let hi = if r.end.character == 0 && r.end.line > r.start.line {
            r.end.line
        } else {
            r.end.line + 1
        };
        (r.start.line as usize, hi as usize)
    });
    Ok(line_edits(old, &new)
        .into_iter()
        .filter(|e| match lines {
            Some((lo, hi)) => {
                // 行を足すだけの編集は、足す位置で決める
                e.old_lines.0 < hi && e.old_lines.1.max(e.old_lines.0 + 1) > lo
            }
            None => true,
        })
        .map(|e| lt::TextEdit {
            // `LineIndex::range` は行末の改行を外すので使わない
            range: lt::Range::new(
                snap.index.position(e.lo as u32),
                snap.index.position(e.hi as u32),
            ),
            new_text: String::from_utf8_lossy(&e.text).into_owned(),
        })
        .collect())
}

/// 続いた行 1 かたまりの置き換え。
struct LineEdit {
    /// 元の行の範囲（0 始まり、終わりは含まない）
    old_lines: (usize, usize),
    lo: usize,
    hi: usize,
    text: Vec<u8>,
}

/// 整形の前後を行のかたまりごとの編集にする。整形が変えるのは空白・改行と、文の間の `;` だけ
/// なので、それ以外の文字を数えれば、対応する行の切れ目が正確に分かる。
fn line_edits(old: &[u8], new: &[u8]) -> Vec<LineEdit> {
    let (a, b) = (lines(old), lines(new));
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() || j < b.len() {
        let (i0, j0) = (i, j);
        // 両方の切れ目がそろう所まで進める
        loop {
            let (ca, cb) = (count(&a, i), count(&b, j));
            if (i, j) != (i0, j0) && ca == cb {
                break;
            }
            if (ca <= cb && i < a.len()) || j >= b.len() {
                i += 1;
            } else {
                j += 1;
            }
        }
        while i < a.len() && a[i].blank {
            i += 1;
        }
        while j < b.len() && b[j].blank {
            j += 1;
        }
        // 前後の同じ行を外す
        let (mut i1, mut j1, mut i2, mut j2) = (i0, j0, i, j);
        while i1 < i2 && j1 < j2 && a[i1].text == b[j1].text {
            i1 += 1;
            j1 += 1;
        }
        while i1 < i2 && j1 < j2 && a[i2 - 1].text == b[j2 - 1].text {
            i2 -= 1;
            j2 -= 1;
        }
        if i1 < i2 || j1 < j2 {
            let at = |k: usize| a.get(k).map_or(old.len(), |l| l.lo);
            out.push(LineEdit {
                old_lines: (i1, i2),
                lo: at(i1),
                hi: at(i2),
                text: b[j1..j2].iter().flat_map(|l| l.text).copied().collect(),
            });
        }
    }
    out
}

struct Line<'a> {
    lo: usize,
    /// 改行を含む
    text: &'a [u8],
    blank: bool,
    /// この行の終わりまでの、空白と `;` でないバイトの数
    count: usize,
}

/// 先頭から `n` 行の、空白と `;` でないバイトの数。
fn count(ls: &[Line], n: usize) -> usize {
    if n == 0 { 0 } else { ls[n - 1].count }
}

fn lines(s: &[u8]) -> Vec<Line<'_>> {
    let mut out = Vec::new();
    let (mut lo, mut total) = (0, 0);
    // BOM は整形で外れるので数えない
    let bom = if s.starts_with(b"\xEF\xBB\xBF") { 3 } else { 0 };
    for text in s.split_inclusive(|&b| b == b'\n') {
        let skip = if lo == 0 { bom } else { 0 };
        let n = text[skip..]
            .iter()
            .filter(|b| !b.is_ascii_whitespace() && **b != b';')
            .count();
        total += n;
        out.push(Line {
            lo,
            text,
            blank: n == 0,
            count: total,
        });
        lo += text.len();
    }
    out
}
