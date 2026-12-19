use crate::Span;

/// 1 始まりの行と列。列は行頭からの UTF-8 の文字数 + 1（字句・構文 2.2）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LineCol {
    pub line: u32,
    pub col: u32,
}

/// ソース 1 ファイル。ファイル名・本文のバイト列・行頭位置の表を持つ（全体 3 章）。
///
/// 行の区切りは `\n`（`\r\n` も `\n` で区切れる）。単独の `\r` は空白なので行を区切らない。
pub struct SourceFile {
    name: String,
    text: Vec<u8>,
    /// 各行の先頭のバイト位置。`line_starts[0] == 0`。
    line_starts: Vec<u32>,
}

const BOM: &[u8] = b"\xEF\xBB\xBF";

impl SourceFile {
    pub fn new(name: impl Into<String>, text: impl Into<Vec<u8>>) -> SourceFile {
        let text = text.into();
        assert!(
            text.len() < u32::MAX as usize,
            "ソースが大きすぎる（4 GiB 以上）"
        );
        let mut line_starts = vec![0u32];
        for (i, &b) in text.iter().enumerate() {
            if b == b'\n' {
                line_starts.push(i as u32 + 1);
            }
        }
        SourceFile {
            name: name.into(),
            text,
            line_starts,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn text(&self) -> &[u8] {
        &self.text
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// 0 始まりの行番号。
    pub fn line_index(&self, pos: u32) -> usize {
        match self.line_starts.binary_search(&pos) {
            Ok(i) => i,
            Err(i) => i - 1,
        }
    }

    /// 0 始まりの行の範囲（行末の `\r\n`・`\n` を含まない）。
    pub fn line_span(&self, line: usize) -> Span {
        let lo = self.line_starts[line];
        let mut hi = self
            .line_starts
            .get(line + 1)
            .map(|&s| s - 1)
            .unwrap_or(self.text.len() as u32);
        if hi > lo && self.text[hi as usize - 1] == b'\r' && (hi as usize) < self.text.len() {
            hi -= 1;
        }
        Span::new(lo, hi)
    }

    /// 0 始まりの行の中身（行末を含まない。先頭行の BOM は除く）。
    pub fn line_text(&self, line: usize) -> &[u8] {
        let sp = self.line_span(line);
        let mut lo = sp.lo as usize;
        if line == 0 && self.text.starts_with(BOM) {
            lo = lo.max(BOM.len()).min(sp.hi as usize);
        }
        &self.text[lo..sp.hi as usize]
    }

    /// バイト位置を 1 始まりの行と列にする。列は UTF-8 の文字数で数える。
    pub fn line_col(&self, pos: u32) -> LineCol {
        let pos = pos.min(self.text.len() as u32);
        let line = self.line_index(pos);
        let mut lo = self.line_starts[line] as usize;
        if line == 0 && self.text.starts_with(BOM) {
            lo = lo.max(BOM.len()).min(pos as usize);
        }
        let col = count_chars(&self.text[lo..pos as usize]);
        LineCol {
            line: line as u32 + 1,
            col: col as u32 + 1,
        }
    }
}

/// UTF-8 の文字数（継続バイトを数えない）。正しくない UTF-8 でも止まらない。
pub(crate) fn count_chars(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| (b & 0xC0) != 0x80).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_ascii_and_utf8() {
        let src = SourceFile::new("main.kp", "ab\n\"あい\" x\r\nz");
        assert_eq!(src.line_col(0), LineCol { line: 1, col: 1 });
        assert_eq!(src.line_col(2), LineCol { line: 1, col: 3 });
        assert_eq!(src.line_col(3), LineCol { line: 2, col: 1 });
        // `"あい" x` の x は 3 + 3 + 3 バイト目の後
        let x = 3 + 1 + 6 + 1 + 1;
        assert_eq!(src.text()[x], b'x');
        assert_eq!(src.line_col(x as u32), LineCol { line: 2, col: 6 });
        assert_eq!(src.line_text(1), "\"あい\" x".as_bytes());
        assert_eq!(src.line_text(2), b"z");
        assert_eq!(src.line_count(), 3);
    }

    #[test]
    fn bom_is_not_counted() {
        let src = SourceFile::new("main.kp", b"\xEF\xBB\xBFab".to_vec());
        assert_eq!(src.line_col(3), LineCol { line: 1, col: 1 });
        assert_eq!(src.line_col(4), LineCol { line: 1, col: 2 });
        assert_eq!(src.line_text(0), b"ab");
    }
}
