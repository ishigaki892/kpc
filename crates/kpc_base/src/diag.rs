//! 診断（全体 8 章「コンパイル時の診断」、CLAUDE.md 5 章）。
//!
//! 表示の形：
//!
//! ```text
//! main.kp:7:12: エラー[P0010]: 条件の中に構造体リテラルはそのまま書けない
//!   |
//! 7 |     if p == P { x: 1, y: 2 } {
//!   |             ^^^^^^^^^^^^^^^^
//!   = 直し方: (P { x: 1, y: 2 }) と括弧で囲むか、P(1, 2) と書く
//! ```

use crate::source::SourceFile;
use crate::span::Span;
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
}

/// 診断を出す段階。コードの頭文字になる。
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// 字句解析
    L,
    /// 構文解析
    P,
    /// 名前解決
    R,
    /// 型推論
    T,
    /// 意味検査
    S,
}

/// エラーコード。段階の頭文字＋4 桁。`0xxx` がエラー、`1xxx` が警告。
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub struct Code {
    pub stage: Stage,
    pub num: u16,
}

impl Code {
    pub const fn new(stage: Stage, num: u16) -> Code {
        Code { stage, num }
    }

    /// 番号から決まる重大度（1000 以上は警告）。
    pub fn severity(self) -> Severity {
        if self.num >= 1000 {
            Severity::Warning
        } else {
            Severity::Error
        }
    }
}

impl std::fmt::Display for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}{:04}", self.stage, self.num)
    }
}

/// 補助の位置。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Label {
    pub span: Span,
    /// 空なら印だけを付ける。
    pub message: String,
    /// true なら印を付けずに行だけを見せる（10.4 の P0013 の前の行のような文脈）。
    pub context_only: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: Code,
    pub message: String,
    pub span: Span,
    pub labels: Vec<Label>,
    /// `= 直し方: …`
    pub help: Vec<String>,
    /// `= 注: …`
    pub notes: Vec<String>,
}

impl Diagnostic {
    /// コードの番号から重大度を決めて作る。
    pub fn new(code: Code, span: Span, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            severity: code.severity(),
            code,
            message: message.into(),
            span,
            labels: Vec::new(),
            help: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub fn label(mut self, span: Span, message: impl Into<String>) -> Diagnostic {
        self.labels.push(Label {
            span,
            message: message.into(),
            context_only: false,
        });
        self
    }

    /// 印を付けずに、その位置の行を文脈として見せる。
    pub fn context(mut self, span: Span) -> Diagnostic {
        self.labels.push(Label {
            span,
            message: String::new(),
            context_only: true,
        });
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Diagnostic {
        self.help.push(help.into());
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Diagnostic {
        self.notes.push(note.into());
        self
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// 1 行目（`main.kp:12:5: エラー[T0003]: …`）だけ。テストの期待値に使う。
    pub fn headline(&self, src: &SourceFile) -> String {
        let lc = src.line_col(self.span.lo);
        let sev = match self.severity {
            Severity::Error => "エラー",
            Severity::Warning => "警告",
        };
        format!(
            "{}:{}:{}: {}[{}]: {}",
            printable(src.name()),
            lc.line,
            lc.col,
            sev,
            self.code,
            printable(&self.message)
        )
    }

    /// 位置の印・補助の位置・直し方を含めた表示。末尾に改行を付ける。
    pub fn render(&self, src: &SourceFile) -> String {
        let mut out = self.headline(src);
        out.push('\n');

        struct Mark<'a> {
            line: usize,
            start: usize,
            width: usize,
            ch: char,
            msg: &'a str,
        }
        let mut marks: Vec<Mark> = Vec::new();
        let mut lines: Vec<usize> = Vec::new();
        // 主な位置と補助の位置を行ごとの印にする。
        let mut items: Vec<(Span, Option<char>, &str)> = vec![(self.span, Some('^'), "")];
        for l in &self.labels {
            let ch = if l.context_only { None } else { Some('-') };
            items.push((l.span, ch, l.message.as_str()));
        }
        for (span, ch, msg) in items {
            let line = src.line_index(span.lo);
            lines.push(line);
            if let Some(ch) = ch {
                let text = src.line_text(line);
                let line_lo = src.line_span(line).hi as usize - text.len();
                let lo = (span.lo as usize).clamp(line_lo, line_lo + text.len());
                let hi = (span.hi as usize).clamp(lo, line_lo + text.len());
                let start = display_width(&text[..lo - line_lo]);
                let width = display_width(&text[lo - line_lo..hi - line_lo]).max(1);
                marks.push(Mark {
                    line,
                    start,
                    width,
                    ch,
                    msg,
                });
            }
        }
        lines.sort_unstable();
        lines.dedup();
        let gutter = lines
            .iter()
            .map(|l| (l + 1).to_string().len())
            .max()
            .unwrap_or(1);
        let pad = " ".repeat(gutter);
        let _ = writeln!(out, "{pad} |");
        let mut prev: Option<usize> = None;
        for &line in &lines {
            if let Some(p) = prev
                && line > p + 1
            {
                let _ = writeln!(out, "{:>gutter$} |", "...");
            }
            prev = Some(line);
            let text = src.line_text(line);
            let _ = writeln!(
                out,
                "{:>gutter$} | {}",
                line + 1,
                printable(&String::from_utf8_lossy(text))
            );
            for m in marks.iter().filter(|m| m.line == line) {
                let mut s = format!("{pad} | {}", " ".repeat(m.start));
                for _ in 0..m.width {
                    s.push(m.ch);
                }
                if !m.msg.is_empty() {
                    s.push(' ');
                    s.push_str(&printable(m.msg));
                }
                let _ = writeln!(out, "{}", s);
            }
        }
        for h in &self.help {
            let _ = writeln!(out, "{pad} = 直し方: {}", printable(h));
        }
        for n in &self.notes {
            let _ = writeln!(out, "{pad} = 注: {}", printable(n));
        }
        out
    }
}

/// 端末に出してよい形にする。ソースに紛れた制御文字（端末の色・題名・カーソルを変える ESC など）と
/// 文字の向きを変える文字を、同じ幅 1 の見える文字に置き換える。タブと改行はそのまま。
pub fn printable(s: &str) -> std::borrow::Cow<'_, str> {
    let shown = |c: char| match c as u32 {
        0x09 | 0x0A => c,
        n @ 0..=0x1F => char::from_u32(0x2400 + n).unwrap(),
        0x7F => '\u{2421}',
        0x80..=0x9F | 0x061C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069 => '\u{FFFD}',
        _ => c,
    };
    if s.chars().all(|c| shown(c) == c) {
        s.into()
    } else {
        s.chars().map(shown).collect::<String>().into()
    }
}

/// 端末での表示幅のおおよそ。東アジアの全角文字を 2、それ以外を 1 と数える。
fn display_width(bytes: &[u8]) -> usize {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|c| if is_wide(c) { 2 } else { 1 })
        .sum()
}

fn is_wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD)
}

/// 全段階が追記する診断の集積先（全体 8 章）。
#[derive(Default, Debug)]
pub struct DiagnosticSink {
    diags: Vec<Diagnostic>,
}

impl DiagnosticSink {
    pub fn new() -> DiagnosticSink {
        DiagnosticSink::default()
    }

    pub fn push(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    pub fn len(&self) -> usize {
        self.diags.len()
    }

    pub fn is_empty(&self) -> bool {
        self.diags.is_empty()
    }

    pub fn error_count(&self) -> usize {
        self.diags.iter().filter(|d| d.is_error()).count()
    }

    pub fn has_errors(&self) -> bool {
        self.diags.iter().any(|d| d.is_error())
    }

    /// 追記した順。
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diags
    }

    /// ファイル内の位置の順（同じ位置なら追記した順）に並べたもの。
    pub fn sorted(&self) -> Vec<&Diagnostic> {
        let mut v: Vec<&Diagnostic> = self.diags.iter().collect();
        v.sort_by_key(|d| d.span.lo);
        v
    }

    pub fn into_sorted(self) -> Vec<Diagnostic> {
        let mut v = self.diags;
        v.sort_by_key(|d| d.span.lo);
        v
    }

    /// 位置の順に、診断の間を空行で区切って表示する。
    pub fn render_all(&self, src: &SourceFile) -> String {
        let mut out = String::new();
        for (i, d) in self.sorted().into_iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&d.render(src));
        }
        out
    }

    /// 1 行目だけを位置の順に並べたもの。テストの期待値に使う。
    pub fn headlines(&self, src: &SourceFile) -> Vec<String> {
        self.sorted().into_iter().map(|d| d.headline(src)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_display() {
        assert_eq!(Code::new(Stage::T, 3).to_string(), "T0003");
        assert_eq!(Code::new(Stage::P, 1001).to_string(), "P1001");
        assert_eq!(Code::new(Stage::P, 1001).severity(), Severity::Warning);
    }

    #[test]
    fn render_example() {
        let text = "a = 1\n\n\n\n\n\n    if p == P { x: 1, y: 2 } {\n";
        let src = SourceFile::new("main.kp", text);
        let lo = text.find("P {").unwrap() as u32;
        let hi = text.find("} {").unwrap() as u32 + 1;
        let d = Diagnostic::new(
            Code::new(Stage::P, 10),
            Span::new(lo, hi),
            "条件の中に構造体リテラルはそのまま書けない",
        )
        .help("(P { x: 1, y: 2 }) と括弧で囲むか、P(1, 2) と書く");
        assert_eq!(
            d.render(&src),
            "main.kp:7:13: エラー[P0010]: 条件の中に構造体リテラルはそのまま書けない\n\
             \x20 |\n\
             7 |     if p == P { x: 1, y: 2 } {\n\
             \x20 |             ^^^^^^^^^^^^^^^^\n\
             \x20 = 直し方: (P { x: 1, y: 2 }) と括弧で囲むか、P(1, 2) と書く\n"
        );
    }

    #[test]
    fn render_context_and_label() {
        let text = "    ok = a > 0\n        && b > 0\n";
        let src = SourceFile::new("main.kp", text);
        let lo = text.find("&&").unwrap() as u32;
        let d = Diagnostic::new(
            Code::new(Stage::P, 13),
            Span::new(lo, lo + 2),
            "行頭の && は前の行に続かない",
        )
        .context(Span::new(4, 5));
        let r = d.render(&src);
        assert!(r.contains("1 |     ok = a > 0\n2 |         && b > 0\n  |         ^^\n"));
    }

    #[test]
    fn wide_chars_align() {
        let text = "x = \"あ\" #\n";
        let src = SourceFile::new("main.kp", text);
        let lo = text.find('#').unwrap() as u32;
        let d = Diagnostic::new(
            Code::new(Stage::L, 1),
            Span::new(lo, lo + 1),
            "使えない文字",
        );
        assert!(d.render(&src).contains("  |          ^\n"));
    }

    #[test]
    fn control_chars_are_shown() {
        let text = "x\u{1b}[31m\u{202e}\r\n";
        let src = SourceFile::new("ma\u{7}in.kp", text);
        let d = Diagnostic::new(Code::new(Stage::L, 1), Span::new(1, 2), "文字 \u{1b}")
            .help("\u{9b}1m")
            .note("a\tb\u{7f}");
        let r = d.render(&src);
        assert_eq!(
            r,
            "ma␇in.kp:1:2: エラー[L0001]: 文字 ␛\n  |\n1 | x␛[31m\u{fffd}\n  |  ^\n  = 直し方: \u{fffd}1m\n  = 注: a\tb␡\n"
        );
    }

    #[test]
    fn sorted_by_position() {
        let mut s = DiagnosticSink::new();
        s.push(Diagnostic::new(
            Code::new(Stage::P, 1),
            Span::new(5, 6),
            "b",
        ));
        s.push(Diagnostic::new(
            Code::new(Stage::L, 1),
            Span::new(1, 2),
            "a",
        ));
        let src = SourceFile::new("main.kp", "0123456789");
        assert_eq!(
            s.headlines(&src),
            vec![
                "main.kp:1:2: エラー[L0001]: a".to_string(),
                "main.kp:1:6: エラー[P0001]: b".to_string()
            ]
        );
    }
}
