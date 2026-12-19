//! LSP の位置と `Span` のバイト位置の変換（LSP 5 章）。
//!
//! 行は LSP の決まり（`\n`・`\r\n`・単独の `\r`）で区切る。字句解析は単独の `\r` を空白と
//! するので、`SourceFile` の行の表とは別に持つ。

use kpc_base::Span;
use lsp_types::{Position, Range};

/// 行の中の位置を数えるコード単位（`initialize` で決める）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    Utf16,
}

#[derive(Clone, Debug)]
struct Line {
    start: u32,
    /// 改行の文字を含まない行末。
    end: u32,
    ascii: bool,
}

/// 文書ごとに 1 つ持つ行の表。
#[derive(Clone, Debug)]
pub struct LineIndex {
    lines: Vec<Line>,
    text: Vec<u8>,
    enc: Encoding,
}

impl LineIndex {
    pub fn new(text: &[u8], enc: Encoding) -> LineIndex {
        let mut lines = Vec::new();
        let mut start = 0usize;
        let mut ascii = true;
        let mut i = 0usize;
        while i < text.len() {
            match text[i] {
                b'\n' => {
                    lines.push(Line {
                        start: start as u32,
                        end: i as u32,
                        ascii,
                    });
                    i += 1;
                    start = i;
                    ascii = true;
                }
                b'\r' => {
                    lines.push(Line {
                        start: start as u32,
                        end: i as u32,
                        ascii,
                    });
                    i += if text.get(i + 1) == Some(&b'\n') {
                        2
                    } else {
                        1
                    };
                    start = i;
                    ascii = true;
                }
                c => {
                    if c >= 0x80 {
                        ascii = false;
                    }
                    i += 1;
                }
            }
        }
        lines.push(Line {
            start: start as u32,
            end: text.len() as u32,
            ascii,
        });
        LineIndex {
            lines,
            text: text.to_vec(),
            enc,
        }
    }

    pub fn encoding(&self) -> Encoding {
        self.enc
    }

    pub fn text(&self) -> &[u8] {
        &self.text
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// バイト位置を含む行の番号（改行の文字はその行に含める）。
    fn line_of(&self, byte: u32) -> usize {
        self.lines
            .partition_point(|l| l.start <= byte)
            .saturating_sub(1)
    }

    /// 行の中のバイト位置 `byte`（行末まで）を、行頭からのコード単位の数にする。
    fn units(&self, line: &Line, byte: u32) -> u32 {
        let byte = byte.min(line.end);
        if line.ascii || self.enc == Encoding::Utf8 {
            // UTF-8 ならバイト数そのもの。文字の途中は文字の先頭に寄せる。
            let mut b = byte;
            while b > line.start && b < line.end && is_cont(self.text[b as usize]) {
                b -= 1;
            }
            return b - line.start;
        }
        let mut n = 0u32;
        let mut i = line.start as usize;
        while i < byte as usize {
            let len = utf8_len(self.text[i]);
            if i + len > byte as usize {
                break;
            }
            n += if len == 4 { 2 } else { 1 };
            i += len;
        }
        n
    }

    /// 行の長さ（改行の文字を含まない。コード単位）。
    pub fn line_len(&self, line: u32) -> u32 {
        match self.lines.get(line as usize) {
            Some(l) => self.units(l, l.end),
            None => 0,
        }
    }

    /// バイト位置を LSP の位置にする。改行の文字を指す位置はその行の末尾にする。
    pub fn position(&self, byte: u32) -> Position {
        let byte = byte.min(self.text.len() as u32);
        let li = self.line_of(byte);
        let l = &self.lines[li];
        Position {
            line: li as u32,
            character: self.units(l, byte),
        }
    }

    /// LSP の位置をバイト位置にする。行末より後ろは行末に、文字の途中は文字の先頭に寄せる。
    pub fn offset(&self, pos: Position) -> u32 {
        let Some(l) = self.lines.get(pos.line as usize) else {
            return self.text.len() as u32;
        };
        if l.ascii {
            return (l.start + pos.character).min(l.end);
        }
        let mut n = 0u32;
        let mut i = l.start as usize;
        while i < l.end as usize {
            let len = utf8_len(self.text[i]);
            let w = match self.enc {
                Encoding::Utf8 => len as u32,
                Encoding::Utf16 => {
                    if len == 4 {
                        2
                    } else {
                        1
                    }
                }
            };
            if n + w > pos.character {
                break;
            }
            n += w;
            i += len;
        }
        i as u32
    }

    /// `Span` を LSP の範囲にする。`hi` が次の行の先頭で `lo` が前の行にあれば、前の行の末尾に寄せる。
    pub fn range(&self, span: Span) -> Range {
        let start = self.position(span.lo);
        let mut end = self.position(span.hi.max(span.lo));
        if span.hi > span.lo {
            let li = self.line_of(span.hi);
            if li > 0 && self.lines[li].start == span.hi && span.lo < span.hi {
                let prev = &self.lines[li - 1];
                end = Position {
                    line: (li - 1) as u32,
                    character: self.units(prev, prev.end),
                };
            }
        }
        Range { start, end }
    }

    /// LSP の範囲をバイト位置の組にする。
    pub fn span(&self, r: Range) -> Span {
        let lo = self.offset(r.start);
        let hi = self.offset(r.end).max(lo);
        Span { lo, hi }
    }
}

fn is_cont(b: u8) -> bool {
    b & 0xC0 == 0x80
}

fn utf8_len(b: u8) -> usize {
    match b {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        // 続きのバイト（正しい UTF-8 では先頭に来ない）は 1 バイトとして進める。
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(line: u32, character: u32) -> Position {
        Position { line, character }
    }

    #[test]
    fn line_breaks() {
        // \n・\r\n・単独の \r のどれでも行を区切る。
        let ix = LineIndex::new(b"ab\ncd\r\nef\rgh", Encoding::Utf16);
        assert_eq!(ix.line_count(), 4);
        assert_eq!(ix.position(0), p(0, 0));
        assert_eq!(ix.position(3), p(1, 0));
        assert_eq!(ix.position(7), p(2, 0));
        assert_eq!(ix.position(10), p(3, 0));
        assert_eq!(ix.position(12), p(3, 2));
        // 改行の文字（\r\n の 2 バイト目を含む）は行の末尾
        assert_eq!(ix.position(2), p(0, 2));
        assert_eq!(ix.position(5), p(1, 2));
        assert_eq!(ix.position(6), p(1, 2));
        assert_eq!(ix.offset(p(2, 1)), 8);
        assert_eq!(ix.offset(p(3, 2)), 12);
    }

    #[test]
    fn utf16_and_utf8() {
        // "あ" は 3 バイト・UTF-16 で 1 単位、"😀" は 4 バイト・2 単位。
        let text = "x = \"あ😀b\"\n".as_bytes();
        let ix = LineIndex::new(text, Encoding::Utf16);
        let b = text.iter().position(|&c| c == b'b').unwrap() as u32;
        assert_eq!(ix.position(b), p(0, 8));
        assert_eq!(ix.offset(p(0, 8)), b);
        let ix8 = LineIndex::new(text, Encoding::Utf8);
        assert_eq!(ix8.position(b), p(0, b));
        assert_eq!(ix8.offset(p(0, b)), b);
        // サロゲートの組の途中は文字の先頭に寄せる
        let emoji = b - 4;
        assert_eq!(ix.offset(p(0, 7)), emoji);
        // UTF-8 の文字の途中のバイト位置は文字の先頭として数える
        assert_eq!(ix.position(emoji + 1), p(0, 6));
    }

    #[test]
    fn clamp() {
        let ix = LineIndex::new(b"ab\ncd", Encoding::Utf16);
        // 行末より後ろは行末、行が無ければ本文の末尾
        assert_eq!(ix.offset(p(0, 99)), 2);
        assert_eq!(ix.offset(p(9, 0)), 5);
        assert_eq!(ix.position(99), p(1, 2));
    }

    #[test]
    fn ranges() {
        let ix = LineIndex::new(b"s = \"abc\nx = 1\n", Encoding::Utf16);
        // 改行の直後で終わる範囲は前の行の末尾に寄せる（閉じていない文字列 L0002 など）
        let r = ix.range(Span { lo: 4, hi: 9 });
        assert_eq!(r.start, p(0, 4));
        assert_eq!(r.end, p(0, 8));
        // 空の範囲は寄せない
        let r = ix.range(Span { lo: 9, hi: 9 });
        assert_eq!((r.start, r.end), (p(1, 0), p(1, 0)));
        let s = ix.span(Range {
            start: p(1, 0),
            end: p(1, 5),
        });
        assert_eq!((s.lo, s.hi), (9, 14));
    }

    #[test]
    fn bom() {
        // BOM は U+FEFF の 1 文字として数える
        let text = "\u{FEFF}ab".as_bytes();
        let ix = LineIndex::new(text, Encoding::Utf16);
        assert_eq!(ix.position(3), p(0, 1));
        assert_eq!(ix.offset(p(0, 1)), 3);
    }
}
