//! 字句解析（字句・構文 2〜5 章）。
//!
//! ソースのバイト列を一度に読み、トークンの配列を返す。誤りは診断を 1 つ記録して
//! `Error` トークン（または値を埋めたトークン）にし、読み続ける。最後は必ず `Eof` 1 つ。

use crate::token::{FmtSpec, Keyword, Punct, Token, TokenKind};
use kpc_base::{Code, Diagnostic, DiagnosticSink, Interner, Span, Stage, StrTable};

/// ソースをトークン列にする。`interner` は [`crate::token::new_interner`] で作ったもの。
pub fn lex(
    src: &[u8],
    interner: &mut Interner,
    strs: &mut StrTable,
    sink: &mut DiagnosticSink,
) -> Vec<Token> {
    lex_with_comments(src, interner, strs, sink).0
}

/// [`lex`] と同じトークン列と、コメントの位置の列（ソースの順。`//` は行末の手前まで、
/// `/* */` は閉じまで）。言語サーバーの折り畳みと補完の判定が使う（LSP 8 章）。
pub fn lex_with_comments(
    src: &[u8],
    interner: &mut Interner,
    strs: &mut StrTable,
    sink: &mut DiagnosticSink,
) -> (Vec<Token>, Vec<Span>) {
    let mut lx = Lexer {
        comments: Vec::new(),
        src,
        pos: 0,
        tokens: Vec::new(),
        pending_nl: None,
        fstack: Vec::new(),
        quiet: Vec::new(),
        interner,
        strs,
        sink,
    };
    lx.run();
    (lx.tokens, lx.comments)
}

/// `pos` を含む行の次の 1 行のバイトの範囲（改行を含まない）。
///
/// L0012（埋め込み式が閉じない）の次の行では、そこから続く誤り（文字列の閉じ忘れ L0002 と
/// 対応の無い閉じ括弧 P0003）を出さない（open-questions Q1 の回答 B）。埋め込み式は必ず
/// `{` と同じ行で閉じるので、「閉じた次の行」は `{` の行の次の行になる。
pub(crate) fn line_after(src: &[u8], pos: usize) -> (usize, usize) {
    let Some(nl) = src[pos.min(src.len())..].iter().position(|&b| b == b'\n') else {
        return (src.len(), src.len());
    };
    let lo = pos + nl + 1;
    let hi = src[lo..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(src.len(), |n| lo + n);
    (lo, hi)
}

fn code(n: u16) -> Code {
    Code::new(Stage::L, n)
}

/// 開いている f 文字列 1 つ分の状態（3.5）。
struct FFrame {
    /// 埋め込み式の中か（false なら文字列の部分）。
    in_expr: bool,
    /// 埋め込み式の中で開いている `(` `[` `{` の深さ。
    depth: u32,
    /// `f"` の位置。
    open: Span,
    /// 今の埋め込み式の `{` の位置。
    expr_open: Span,
}

struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    /// まとめた改行の候補（4.1）。次の実際のトークンを見て出すかを決める。
    pending_nl: Option<Span>,
    fstack: Vec<FFrame>,
    /// L0012 の次の 1 行（バイトの範囲）。ここでは L0002 を出さない（open-questions Q1）。
    quiet: Vec<(usize, usize)>,
    comments: Vec<Span>,
    interner: &'a mut Interner,
    strs: &'a mut StrTable,
    sink: &'a mut DiagnosticSink,
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// 単独で使えない ASCII の文字（L0001）。
fn is_invalid_ascii(b: u8) -> bool {
    matches!(b, b'#' | b'$' | b'?' | b'`' | b'\\')
        || (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r'))
        || b == 0x7F
}

/// UTF-8 の 1 文字のバイト数（先頭バイトから）。正しくない列でも 1 以上を返す。
fn utf8_len(b: u8) -> usize {
    match b {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => 1,
    }
}

const FULLWIDTH_SPACE: &[u8] = "\u{3000}".as_bytes();

impl<'a> Lexer<'a> {
    // ---- 基本操作 ----

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn peek_at(&self, n: usize) -> Option<u8> {
        self.src.get(self.pos + n).copied()
    }

    fn span(&self, lo: usize, hi: usize) -> Span {
        Span::new(lo as u32, hi as u32)
    }

    /// 今の位置が行末（`\n`、`\r\n`）か。
    fn at_line_end(&self) -> bool {
        match self.peek() {
            Some(b'\n') => true,
            Some(b'\r') => self.peek_at(1) == Some(b'\n'),
            _ => false,
        }
    }

    /// 今の位置から UTF-8 の 1 文字分の長さ（ファイルの終わりを越えない）。
    fn char_len_here(&self) -> usize {
        match self.peek() {
            None => 0,
            Some(b) => utf8_len(b).min(self.src.len() - self.pos),
        }
    }

    fn diag(&mut self, d: Diagnostic) {
        self.sink.push(d);
    }

    /// L0012 の次の行（`quiet`）で始まる誤りは出さない。
    fn diag_unless_quiet(&mut self, at: usize, d: Diagnostic) {
        if !self.quiet.iter().any(|&(lo, hi)| lo <= at && at <= hi) {
            self.diag(d);
        }
    }

    /// トークンを出す。保留中の改行があれば、規則 3・4 に当たらない限り先に出す（4.1）。
    fn emit(&mut self, kind: TokenKind, span: Span) {
        if let Some(nl) = self.pending_nl.take() {
            let continues = matches!(
                kind,
                TokenKind::Punct(Punct::Dot | Punct::DotDot | Punct::DotDotEq)
                    | TokenKind::Kw(Keyword::Else)
            );
            if !continues && !self.tokens.is_empty() {
                self.tokens.push(Token {
                    kind: TokenKind::Newline,
                    span: nl,
                });
            }
        }
        self.tokens.push(Token { kind, span });
    }

    fn newline_candidate(&mut self, span: Span) {
        if self.pending_nl.is_none() {
            self.pending_nl = Some(span);
        }
    }

    /// 開いているすべての f 文字列を内側から順に閉じる（埋め込み式の中なら `FStrExprClose` も）。
    fn close_all_fstrings(&mut self, at: usize) {
        let sp = self.span(at, at);
        while let Some(frame) = self.fstack.pop() {
            if frame.in_expr {
                self.emit(TokenKind::FStrExprClose, sp);
            }
            self.emit(TokenKind::FStrEnd, sp);
        }
    }

    /// 埋め込み式が閉じないまま行末・ファイルの終わり・閉じない `"` に来た（L0012）。
    fn unclosed_embed(&mut self, at: usize) {
        let open = self.fstack.last().map(|f| f.expr_open).unwrap_or_default();
        self.quiet.push(line_after(self.src, open.lo as usize));
        self.diag(
            Diagnostic::new(code(12), open, "f 文字列の埋め込み式の `{` が閉じていない")
                .help("埋め込み式は 1 行に書き、`}` で閉じる"),
        );
        self.close_all_fstrings(at);
    }

    // ---- 本体 ----

    fn run(&mut self) {
        if self.src.starts_with(b"\xEF\xBB\xBF") {
            self.pos = 3;
        }
        loop {
            if self.fstack.last().is_some_and(|f| !f.in_expr) {
                self.lex_fstr_text();
                continue;
            }
            let Some(b) = self.peek() else {
                if !self.fstack.is_empty() {
                    self.unclosed_embed(self.pos);
                }
                break;
            };
            match b {
                b' ' | b'\t' | b'\r' => self.pos += 1,
                b'\n' => {
                    let at = self.pos;
                    if !self.fstack.is_empty() {
                        self.unclosed_embed(at);
                    }
                    self.newline_candidate(self.span(at, at + 1));
                    self.pos += 1;
                }
                b'/' if self.peek_at(1) == Some(b'/') => {
                    let lo = self.pos;
                    while self.peek().is_some() && !self.at_line_end() {
                        self.pos += 1;
                    }
                    self.comments.push(self.span(lo, self.pos));
                }
                b'/' if self.peek_at(1) == Some(b'*') => self.block_comment(),
                b'"' => {
                    if self.src[self.pos..].starts_with(b"\"\"\"") {
                        if !self.fstack.is_empty() {
                            self.multiline_in_embed(self.pos);
                        } else {
                            let lo = self.pos;
                            self.multiline_string(lo, self.pos + 3);
                        }
                    } else {
                        self.string();
                    }
                }
                b'\'' => self.quote(),
                b'0'..=b'9' => self.number(),
                b if is_ident_start(b) => self.ident(),
                b if b >= 0x80 || is_invalid_ascii(b) => self.invalid_run(self.pos),
                _ => self.punct(),
            }
        }
        let end = self.src.len();
        // Eof の直前の改行は出さない（4.1）。
        self.pending_nl = None;
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: self.span(end, end),
        });
    }

    // ---- コメント ----

    fn block_comment(&mut self) {
        let lo = self.pos;
        self.pos += 2;
        let mut depth = 1u32;
        let mut first_nl: Option<usize> = None;
        loop {
            match self.peek() {
                None => {
                    self.diag(
                        Diagnostic::new(
                            code(4),
                            self.span(lo, lo + 2),
                            "ブロックコメントが閉じていない",
                        )
                        .help("`*/` で閉じる（`/* */` は入れ子にできる）"),
                    );
                    break;
                }
                Some(b'*') if self.peek_at(1) == Some(b'/') => {
                    self.pos += 2;
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Some(b'/') if self.peek_at(1) == Some(b'*') => {
                    self.pos += 2;
                    depth += 1;
                }
                Some(b'\n') => {
                    first_nl.get_or_insert(self.pos);
                    self.pos += 1;
                }
                Some(_) => self.pos += 1,
            }
        }
        self.comments.push(self.span(lo, self.pos));
        if let Some(nl) = first_nl {
            // 改行を含むコメントは改行 1 つ（3.6）。埋め込み式の中なら L0012（3.5）。
            if !self.fstack.is_empty() {
                let open = self.fstack.last().map(|f| f.expr_open).unwrap_or_default();
                self.quiet.push(line_after(self.src, open.lo as usize));
                self.diag(
                    Diagnostic::new(code(12), open, "f 文字列の埋め込み式の `{` が閉じていない")
                        .label(
                            self.span(nl, nl + 1),
                            "埋め込み式の中のコメントが改行を含む",
                        )
                        .help("埋め込み式は 1 行に書き、`}` で閉じる"),
                );
                // 位置が後戻りしないよう、閉じのトークンはコメントの始まりに置く。
                self.close_all_fstrings(lo);
            }
            self.newline_candidate(self.span(lo, self.pos));
        }
    }

    // ---- 識別子・予約語・使えない文字 ----

    fn ident(&mut self) {
        let lo = self.pos;
        while self.peek().is_some_and(is_ident_continue) {
            self.pos += 1;
        }
        // 識別子の途中に ASCII 以外の文字（全角空白を除く）があれば、全体を 1 つの誤りにする。
        if self.peek().is_some_and(|b| b >= 0x80)
            && !self.src[self.pos..].starts_with(FULLWIDTH_SPACE)
        {
            self.invalid_run(lo);
            return;
        }
        let text = &self.src[lo..self.pos];
        let sp = self.span(lo, self.pos);
        if text == b"f" && self.peek() == Some(b'"') {
            self.fstring_start(lo);
            return;
        }
        if text == b"_" {
            self.emit(TokenKind::Underscore, sp);
            return;
        }
        // ASCII だけなので UTF-8 として正しい。
        let s = std::str::from_utf8(text).expect("識別子は ASCII");
        if let Some(kw) = Keyword::from_spelling(s) {
            self.emit(TokenKind::Kw(kw), sp);
        } else {
            let sym = self.interner.intern(s);
            self.emit(TokenKind::Ident(sym), sp);
        }
    }

    /// 使えない文字の並びを `Error` 1 つにする（L0001）。`lo` から読み始める。
    ///
    /// 連続する使えない文字（ASCII の記号と ASCII 以外の文字）をまとめる。ASCII 以外の文字
    /// （全角空白を除く）に隣り合う英数字と `_` も含める（`x変数`、`変数x` を 1 つにするため。5 章）。
    fn invalid_run(&mut self, lo: usize) {
        let mut prev_wordlike = self.pos > lo; // 識別子から来たときは英数字の後
        let mut has_fullwidth_space = false;
        let mut has_non_ascii_word = false;
        while let Some(b) = self.peek() {
            if self.src[self.pos..].starts_with(FULLWIDTH_SPACE) {
                has_fullwidth_space = true;
                self.pos += FULLWIDTH_SPACE.len();
                prev_wordlike = false;
            } else if b >= 0x80 {
                has_non_ascii_word = true;
                self.pos += self.char_len_here();
                prev_wordlike = true;
            } else if is_invalid_ascii(b) {
                self.pos += 1;
                prev_wordlike = false;
            } else if is_ident_continue(b) && prev_wordlike {
                self.pos += 1;
            } else {
                break;
            }
        }
        let sp = self.span(lo, self.pos);
        let text = String::from_utf8_lossy(&self.src[lo..self.pos]).into_owned();
        let mut d = Diagnostic::new(code(1), sp, format!("使えない文字 `{text}`"));
        if has_fullwidth_space {
            d = d.note("全角の空白は使えない");
        }
        if has_non_ascii_word {
            d = d.note("ASCII 以外の文字は文字列とコメントの中だけで使える");
        }
        self.diag(d);
        self.emit(TokenKind::Error, sp);
    }

    // ---- 記号 ----

    fn punct(&mut self) {
        let lo = self.pos;
        let Some((p, len)) = Punct::longest_match(&self.src[lo..]) else {
            // ここに来るのは is_invalid_ascii に当たらない未知の ASCII だけだが、念のため。
            self.invalid_run(lo);
            return;
        };
        self.pos += len;
        let sp = self.span(lo, self.pos);
        if p == Punct::Colon
            && self
                .fstack
                .last()
                .is_some_and(|f| f.in_expr && f.depth == 0)
            && self.fstr_spec(lo)
        {
            return;
        }
        if let Some(frame) = self.fstack.last_mut()
            && frame.in_expr
        {
            match p {
                Punct::LParen | Punct::LBracket | Punct::LBrace => frame.depth += 1,
                Punct::RParen | Punct::RBracket if frame.depth > 0 => frame.depth -= 1,
                Punct::RBrace if frame.depth > 0 => frame.depth -= 1,
                Punct::RBrace => {
                    // 深さ 0 の `}` で文字列の部分に戻る。
                    frame.in_expr = false;
                    let open = frame.expr_open;
                    if matches!(
                        self.tokens.last(),
                        Some(Token {
                            kind: TokenKind::FStrExprOpen,
                            ..
                        })
                    ) {
                        self.diag(
                            Diagnostic::new(code(11), open.to(sp), "f 文字列の埋め込み式が空")
                                .help("`{` そのものを書くなら `{{` と書く"),
                        );
                        self.emit(TokenKind::Error, self.span(open.hi as usize, lo));
                    }
                    self.emit(TokenKind::FStrExprClose, sp);
                    return;
                }
                _ => {}
            }
        }
        self.emit(TokenKind::Punct(p), sp);
    }

    // ---- 数値 ----

    fn number(&mut self) {
        let lo = self.pos;
        // 直前のトークンが `.` なら 10 進の数字だけを読む（`a.1.0`）。
        if matches!(
            self.tokens.last(),
            Some(Token {
                kind: TokenKind::Punct(Punct::Dot),
                ..
            })
        ) {
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
            if self.trailing_garbage(lo) {
                return;
            }
            let digits = &self.src[lo..self.pos];
            let v = parse_radix(digits, 10);
            self.finish_int(lo, v);
            return;
        }

        let b0 = self.src[lo];
        let b1 = self.peek_at(1);
        if b0 == b'0' && matches!(b1, Some(b'x' | b'X' | b'b' | b'B')) {
            let radix = if matches!(b1, Some(b'x' | b'X')) {
                16
            } else {
                2
            };
            self.pos += 2;
            let ds = self.pos;
            while self
                .peek()
                .is_some_and(|b| b == b'_' || (b as char).is_digit(radix))
            {
                self.pos += 1;
            }
            let digits = &self.src[ds..self.pos];
            let has_digit = digits.iter().any(|&b| b != b'_');
            if self.trailing_garbage(lo) {
                return;
            }
            if !has_digit {
                self.malformed_number(lo);
                return;
            }
            let v = parse_radix(digits, radix);
            self.finish_int(lo, v);
            return;
        }

        // 10 進
        self.eat_decimal_digits();
        let int_end = self.pos;
        let mut is_float = false;
        if self.peek() == Some(b'.') && self.peek_at(1).is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
            self.eat_decimal_digits();
            is_float = true;
        }
        let mut exp: Option<(bool, usize, usize)> = None; // (負か, 数字の始まり, 終わり)
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            let mut neg = false;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                neg = self.peek() == Some(b'-');
                self.pos += 1;
            }
            let es = self.pos;
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                // `1e`、`1e+`、`1.0e`
                while self.peek().is_some_and(is_ident_continue) {
                    self.pos += 1;
                }
                self.malformed_number(lo);
                return;
            }
            self.eat_decimal_digits();
            exp = Some((neg, es, self.pos));
            if neg {
                is_float = true;
            }
        }
        if self.trailing_garbage(lo) {
            return;
        }
        if is_float {
            let spelling: String = self.src[lo..self.pos]
                .iter()
                .filter(|&&b| b != b'_')
                .map(|&b| b as char)
                .collect();
            let sym = self.interner.intern(&spelling);
            self.emit(TokenKind::Float(sym), self.span(lo, self.pos));
            return;
        }
        let mantissa = parse_radix(&self.src[lo..int_end], 10);
        let v = match exp {
            None => mantissa,
            Some((_, es, ee)) => {
                let e = parse_radix(&self.src[es..ee], 10);
                match (mantissa, e) {
                    (Some(0), _) => Some(0),
                    (Some(m), Some(e)) => u32::try_from(e)
                        .ok()
                        .and_then(|e| 10u128.checked_pow(e))
                        .and_then(|p| m.checked_mul(p)),
                    _ => None,
                }
            }
        };
        self.finish_int(lo, v);
    }

    fn eat_decimal_digits(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_digit() || b == b'_') {
            self.pos += 1;
        }
    }

    /// 数値の後に英数字か `_` が続いていたら、まとめて L0009 にして true を返す。
    fn trailing_garbage(&mut self, lo: usize) -> bool {
        if !self.peek().is_some_and(is_ident_continue) {
            return false;
        }
        while self.peek().is_some_and(is_ident_continue) {
            self.pos += 1;
        }
        self.malformed_number(lo);
        true
    }

    fn malformed_number(&mut self, lo: usize) {
        let sp = self.span(lo, self.pos);
        let text = String::from_utf8_lossy(&self.src[lo..self.pos]).into_owned();
        let mut d = Diagnostic::new(code(9), sp, format!("数値の形が正しくない `{text}`"));
        let t = text.as_bytes();
        if t.len() >= 2 && t[0] == b'0' && matches!(t[1], b'o' | b'O') {
            let octal = &t[2..];
            let v = if !octal.is_empty() && octal.iter().all(|&b| matches!(b, b'0'..=b'7' | b'_')) {
                parse_radix(octal, 8)
            } else {
                None
            };
            d = match v {
                Some(v) => d.help(format!("8 進数は無い。10 進で `{v}` と書く")),
                None => d.help("8 進数は無い。10 進で書く"),
            };
        }
        self.diag(d);
        self.emit(TokenKind::Error, sp);
    }

    fn finish_int(&mut self, lo: usize, v: Option<u128>) {
        let sp = self.span(lo, self.pos);
        match v {
            Some(v) if v <= 1u128 << 127 => self.emit(TokenKind::Int(v), sp),
            _ => {
                self.diag(
                    Diagnostic::new(code(8), sp, "整数リテラルが大きすぎる（2^127 まで）")
                        .help("int は 64bit、i128 は 128bit の符号付き整数"),
                );
                self.emit(TokenKind::Int(0), sp);
            }
        }
    }

    // ---- 文字・ラベル ----

    /// `'` の読み分け（3.1）。
    fn quote(&mut self) {
        let lo = self.pos;
        self.pos += 1; // '
        // 改行か Eof：`'` だけを Error にする。
        if self.peek().is_none() || self.at_line_end() {
            let sp = self.span(lo, lo + 1);
            self.unclosed_char(sp);
            self.emit(TokenKind::Error, sp);
            return;
        }
        let b = self.peek().unwrap();
        if b == b'\\' {
            // エスケープ
            let next = self.peek_at(1);
            let eol = next.is_none()
                || next == Some(b'\n')
                || (next == Some(b'\r') && self.peek_at(2) == Some(b'\n'));
            if eol {
                self.pos += 1; // `\` までを読み飛ばす
                let sp = self.span(lo, self.pos);
                self.unclosed_char(sp);
                self.emit(TokenKind::Char(0), sp);
                return;
            }
            let (value, ok) = self.escape();
            if self.peek() == Some(b'\'') {
                self.pos += 1;
                let sp = self.span(lo, self.pos);
                self.emit(TokenKind::Char(if ok { value } else { 0 }), sp);
            } else {
                let sp = self.span(lo, self.pos);
                if ok {
                    self.unclosed_char(sp);
                    self.emit(TokenKind::Char(value), sp);
                } else {
                    self.emit(TokenKind::Char(0), sp);
                }
            }
            return;
        }
        if is_ident_start(b) {
            let ids = self.pos;
            while self.peek().is_some_and(is_ident_continue) {
                self.pos += 1;
            }
            let name_end = self.pos;
            if self.peek() == Some(b'\'') {
                self.pos += 1;
                let sp = self.span(lo, self.pos);
                if name_end - ids == 1 {
                    self.emit(TokenKind::Char(self.src[ids]), sp);
                } else {
                    self.char_not_one_byte(sp);
                    self.emit(TokenKind::Char(0), sp);
                }
            } else {
                let s = std::str::from_utf8(&self.src[ids..name_end]).expect("ASCII");
                let sym = self.interner.intern(s);
                self.emit(TokenKind::Label(sym), self.span(lo, name_end));
            }
            return;
        }
        // それ以外：同じ行の次の `'` までを中身として見る。
        let cs = self.pos;
        let mut close = None;
        let mut i = cs;
        while i < self.src.len() {
            match self.src[i] {
                b'\n' => break,
                b'\'' => {
                    close = Some(i);
                    break;
                }
                _ => i += 1,
            }
        }
        match close {
            Some(ce) => {
                self.pos = ce + 1;
                let sp = self.span(lo, self.pos);
                if ce - cs == 1 {
                    self.emit(TokenKind::Char(self.src[cs]), sp);
                } else {
                    self.char_not_one_byte(sp);
                    self.emit(TokenKind::Char(0), sp);
                }
            }
            None => {
                let value = if b < 0x80 { b } else { 0 };
                self.pos += self.char_len_here();
                let sp = self.span(lo, self.pos);
                self.unclosed_char(sp);
                self.emit(TokenKind::Char(value), sp);
            }
        }
    }

    fn unclosed_char(&mut self, sp: Span) {
        self.diag(
            Diagnostic::new(code(6), sp, "文字リテラルが閉じていない")
                .help("`'a'` のように `'` で閉じる"),
        );
    }

    fn char_not_one_byte(&mut self, sp: Span) {
        self.diag(
            Diagnostic::new(code(5), sp, "文字リテラルは 1 バイトの文字 1 つだけ")
                .help("2 文字以上や ASCII 以外の文字は文字列 `\"...\"` で書く"),
        );
    }

    /// `\` から始まるエスケープを読む（3.5）。(値, 知っているエスケープか) を返す。
    /// 知らないエスケープは L0007 を出し、`\` と次の 1 文字を読み飛ばす。
    /// 呼ぶ側は `\` の次が行末・ファイルの終わりでないことを確かめておく。
    fn escape(&mut self) -> (u8, bool) {
        let lo = self.pos;
        self.pos += 1; // `\`
        let e = self.peek().expect("エスケープの次の文字");
        let v = match e {
            b'n' => Some(b'\n'),
            b't' => Some(b'\t'),
            b'r' => Some(b'\r'),
            b'\\' => Some(b'\\'),
            b'"' => Some(b'"'),
            b'\'' => Some(b'\''),
            b'0' => Some(0),
            _ => None,
        };
        match v {
            Some(v) => {
                self.pos += 1;
                (v, true)
            }
            None => {
                self.pos += self.char_len_here();
                let sp = self.span(lo, self.pos);
                let text = String::from_utf8_lossy(&self.src[lo..self.pos]).into_owned();
                self.diag(
                    Diagnostic::new(code(7), sp, format!("知らないエスケープ `{text}`"))
                        .note("使えるのは \\n \\t \\r \\\\ \\\" \\' \\0"),
                );
                (0, false)
            }
        }
    }

    /// 文字列の中で `\` を読む。行末の `\` は読み飛ばすだけにする（続く行末で L0002）。
    fn string_escape(&mut self, buf: &mut Vec<u8>) {
        let next = self.peek_at(1);
        let eol = next.is_none()
            || next == Some(b'\n')
            || (next == Some(b'\r') && self.peek_at(2) == Some(b'\n'));
        if eol {
            self.pos += 1;
            return;
        }
        let (v, ok) = self.escape();
        if ok {
            buf.push(v);
        }
    }

    // ---- 文字列 ----

    /// `"..."`（3.5）。
    fn string(&mut self) {
        let lo = self.pos;
        self.pos += 1;
        let mut buf = Vec::new();
        loop {
            match self.peek() {
                None => break,
                Some(_) if self.at_line_end() => break,
                Some(b'"') => {
                    self.pos += 1;
                    let id = self.strs.intern(&buf);
                    self.emit(TokenKind::Str(id), self.span(lo, self.pos));
                    return;
                }
                Some(b'\\') => self.string_escape(&mut buf),
                Some(b) => {
                    buf.push(b);
                    self.pos += 1;
                }
            }
        }
        // 行末まで閉じなかった。
        if !self.fstack.is_empty() {
            // 埋め込み式の中：その `"` は外側の f 文字列を閉じるつもりだったとみなす。
            self.pos = lo + 1;
            self.unclosed_embed(lo);
            return;
        }
        let sp = self.span(lo, self.pos);
        self.diag_unless_quiet(
            lo,
            Diagnostic::new(code(2), sp, "文字列が閉じていない")
                .help("行の終わりまでに `\"` で閉じる。複数行なら `\"\"\"...\"\"\"`"),
        );
        let id = self.strs.intern(&buf);
        self.emit(TokenKind::Str(id), sp);
    }

    /// `"""..."""`。`lo` は開き（`f"""` なら `f`）の位置、`body` は開きの `"""` の直後。
    fn multiline_string(&mut self, lo: usize, body: usize) {
        self.pos = body;
        // 開きの直後の改行 1 つは捨てる。
        if self.peek() == Some(b'\n') {
            self.pos += 1;
        } else if self.peek() == Some(b'\r') && self.peek_at(1) == Some(b'\n') {
            self.pos += 2;
        }
        let mut buf = Vec::new();
        loop {
            match self.peek() {
                None => {
                    let sp = self.span(lo, self.pos);
                    self.diag(
                        Diagnostic::new(
                            code(3),
                            self.span(lo, body),
                            "複数行の文字列が閉じていない",
                        )
                        .help("`\"\"\"` で閉じる"),
                    );
                    let id = self.strs.intern(&buf);
                    self.emit(TokenKind::Str(id), sp);
                    return;
                }
                Some(b'"') if self.src[self.pos..].starts_with(b"\"\"\"") => {
                    self.pos += 3;
                    let id = self.strs.intern(&buf);
                    self.emit(TokenKind::Str(id), self.span(lo, self.pos));
                    return;
                }
                Some(b'\r') if self.peek_at(1) == Some(b'\n') => {
                    buf.push(b'\n');
                    self.pos += 2;
                }
                Some(b) => {
                    buf.push(b);
                    self.pos += 1;
                }
            }
        }
    }

    /// 埋め込み式の中の `"""`・`f"""`（L0012）。閉じの `"""` がある行の行末まで読み飛ばし、
    /// 開いているすべての f 文字列を閉じる（3.5）。
    fn multiline_in_embed(&mut self, lo: usize) {
        let open_end = if self.src[lo] == b'f' { lo + 4 } else { lo + 3 };
        self.diag(Diagnostic::new(
            code(12),
            self.span(lo, open_end),
            "埋め込み式の中に複数行の文字列は書けない",
        ));
        let rest = &self.src[open_end..];
        let end = match rest.windows(3).position(|w| w == b"\"\"\"") {
            Some(i) => {
                let mut j = open_end + i + 3;
                while j < self.src.len() && self.src[j] != b'\n' {
                    j += 1;
                }
                if j > 0 && j < self.src.len() && self.src[j - 1] == b'\r' {
                    j -= 1;
                }
                j
            }
            None => self.src.len(),
        };
        self.pos = end;
        self.close_all_fstrings(end);
    }

    // ---- f 文字列 ----

    /// `f"` を読んだ所。`lo` は `f` の位置、`self.pos` は `"` の位置。
    fn fstring_start(&mut self, lo: usize) {
        if self.src[self.pos..].starts_with(b"\"\"\"") {
            if !self.fstack.is_empty() {
                self.multiline_in_embed(lo);
                return;
            }
            self.diag(
                Diagnostic::new(
                    code(13),
                    self.span(lo, self.pos + 3),
                    "複数行の f 文字列は書けない",
                )
                .help("f\"...\" を 1 行ずつ書くか、文字列を + でつなぐ"),
            );
            let body = self.pos + 3;
            self.multiline_string(lo, body);
            return;
        }
        self.pos += 1;
        let sp = self.span(lo, self.pos);
        self.emit(TokenKind::FStrStart, sp);
        self.fstack.push(FFrame {
            in_expr: false,
            depth: 0,
            open: sp,
            expr_open: sp,
        });
    }

    /// 埋め込み式の深さ 0 の `:` の後の桁数の指定（`:02`、`:.3`）。指定の形でなければ何もせず
    /// false を返す（クロージャの型注釈の `:` など）。
    fn fstr_spec(&mut self, lo: usize) -> bool {
        if !matches!(self.peek(), Some(b'0'..=b'9' | b'.')) {
            return false;
        }
        let from = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9' | b'.')) {
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.src[from..self.pos]).expect("ASCII");
        let num = |s: &str| s.parse::<u8>().ok().filter(|n| *n <= 100);
        let spec = match (text.strip_prefix('.'), text.strip_prefix('0')) {
            (Some(n), _) => num(n).map(FmtSpec::Prec),
            (_, Some(n)) => num(n).filter(|n| *n > 0).map(FmtSpec::Zero),
            _ => None,
        };
        let sp = self.span(lo, self.pos);
        match spec.filter(|_| self.peek() == Some(b'}')) {
            Some(s) => self.emit(TokenKind::FStrSpec(s), sp),
            None => self.diag(
                Diagnostic::new(code(14), sp, "f 文字列の桁数の指定の形が違う").help(
                    "`{x:02}`（0 を補って 2 文字）か `{x:.3}`（小数点以下 3 桁）と書く。桁数は 100 まで",
                ),
            ),
        }
        true
    }

    /// f 文字列の文字列の部分を、`"`・`{`・行末のいずれかまで読む。
    fn lex_fstr_text(&mut self) {
        let text_lo = self.pos;
        let mut buf = Vec::new();
        loop {
            match self.peek() {
                None => break,
                Some(_) if self.at_line_end() => break,
                Some(b'"') => {
                    self.flush_fstr_text(text_lo, &buf);
                    let at = self.pos;
                    self.pos += 1;
                    self.emit(TokenKind::FStrEnd, self.span(at, at + 1));
                    self.fstack.pop();
                    return;
                }
                Some(b'{') if self.peek_at(1) == Some(b'{') => {
                    buf.push(b'{');
                    self.pos += 2;
                }
                Some(b'}') if self.peek_at(1) == Some(b'}') => {
                    buf.push(b'}');
                    self.pos += 2;
                }
                Some(b'{') => {
                    self.flush_fstr_text(text_lo, &buf);
                    let at = self.pos;
                    self.pos += 1;
                    let sp = self.span(at, at + 1);
                    self.emit(TokenKind::FStrExprOpen, sp);
                    let frame = self.fstack.last_mut().expect("f 文字列の中");
                    frame.in_expr = true;
                    frame.depth = 0;
                    frame.expr_open = sp;
                    return;
                }
                Some(b'}') => {
                    let at = self.pos;
                    self.diag(
                        Diagnostic::new(
                            code(10),
                            self.span(at, at + 1),
                            "f 文字列の中の単独の `}`",
                        )
                        .help("`}` そのものを書くなら `}}` と書く"),
                    );
                    buf.push(b'}');
                    self.pos += 1;
                }
                Some(b'\\') => self.string_escape(&mut buf),
                Some(b) => {
                    buf.push(b);
                    self.pos += 1;
                }
            }
        }
        // 行末かファイルの終わりまで閉じなかった（L0002）。
        let open = self.fstack.last().map(|f| f.open).unwrap_or_default();
        self.diag_unless_quiet(
            open.lo as usize,
            Diagnostic::new(
                code(2),
                self.span(open.lo as usize, self.pos),
                "文字列が閉じていない",
            )
            .help("行の終わりまでに `\"` で閉じる"),
        );
        self.flush_fstr_text(text_lo, &buf);
        let at = self.pos;
        self.emit(TokenKind::FStrEnd, self.span(at, at));
        self.fstack.pop();
        self.close_all_fstrings(at);
    }

    fn flush_fstr_text(&mut self, lo: usize, buf: &[u8]) {
        if !buf.is_empty() {
            let id = self.strs.intern(buf);
            self.emit(TokenKind::FStrText(id), self.span(lo, self.pos));
        }
    }
}

/// `_` を飛ばして数字の列を読む。桁あふれなら `None`。
fn parse_radix(digits: &[u8], radix: u32) -> Option<u128> {
    let mut v: u128 = 0;
    for &b in digits {
        if b == b'_' {
            continue;
        }
        let d = (b as char).to_digit(radix)? as u128;
        v = v.checked_mul(radix as u128)?.checked_add(d)?;
    }
    Some(v)
}
