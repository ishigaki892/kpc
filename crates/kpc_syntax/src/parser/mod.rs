//! 構文解析（字句・構文 4・6〜10 章）。
//!
//! 文と宣言は再帰下降、式は優先順位登り法（7 章）。バックトラックはしない。
//!
//! - **改行モード**（4.3）：`frames` の一番上が「無視」なら `Newline` を読み飛ばす
//! - **演算子の後の継続**（4.4）：[`Parser::bump_op`] が直後の `Newline` を飛ばす
//! - **診断**（10 章）：文ごとに最初の 1 つだけを保留し、文の終わりに出す。字句エラーの
//!   トークンを含む文では構文エラーを出さない。全体で 100 個まで

mod expr;
mod item;
mod pat;
mod stmt;
mod ty;

use crate::ast::*;
use crate::token::{Keyword, Punct, Token, TokenKind};
use crate::visit::{self, Visitor};
use kpc_base::{Code, Diagnostic, DiagnosticSink, Interner, Span, Stage, Sym};

/// 診断の上限（10.3）。
pub const MAX_DIAGNOSTICS: usize = 100;

/// 入れ子の深さの上限（P0033）。再帰下降のスタックあふれを防ぐ。
pub const MAX_DEPTH: u32 = 128;

/// 1 つの式につなげられる演算子や後置（`.f()`・`[i]`）の数の上限（P0033）。左にどこまでも深い木に
/// なり、後の段階の再帰がスタックをあふれさせるため。
pub const MAX_CHAIN: u32 = 4096;

pub struct ParseResult {
    pub ast: Ast,
    /// 診断が上限を超えて構文解析を打ち切ったか（「以降は省略」を表示する）。
    pub truncated: bool,
}

/// トークン列を AST にする。`src` は字下げの手掛かり（10.3）と誤りの表示に使う。
/// `sink` には字句解析の診断が入っていること（字句エラーのある文で構文エラーを出さないため）。
pub fn parse(
    src: &[u8],
    tokens: Vec<Token>,
    interner: &mut Interner,
    sink: &mut DiagnosticSink,
) -> ParseResult {
    assert!(
        matches!(tokens.last(), Some(t) if t.kind == TokenKind::Eof),
        "トークン列の最後は Eof"
    );
    let lex_err = mark_lex_errors(&tokens, sink);
    let quiet = sink
        .diagnostics()
        .iter()
        .filter(|d| d.code == Code::new(Stage::L, 12))
        .map(|d| crate::lexer::line_after(src, d.span.lo as usize))
        .collect();
    let names = Names {
        mod_: interner.intern("mod"),
        sample: interner.intern("sample"),
        gen_: interner.intern("gen"),
        brute: interner.intern("brute"),
        int1: interner.intern("int1"),
        line: interner.intern("line"),
        watch: interner.intern("watch"),
        as_: interner.intern("as"),
        error: interner.intern("<error>"),
    };
    let mut p = Parser {
        src,
        toks: tokens,
        lex_err,
        quiet,
        pos: 0,
        prev_end: 0,
        frames: vec![Frame {
            kind: FrameKind::Top,
        }],
        stmts: Vec::new(),
        spans: Vec::new(),
        sink,
        names,
        aborted: false,
        truncated: false,
        no_struct: false,
        cond_match: false,
        block_hint: None,
        next_block_decls: false,
        seen_top_item: false,
        depth: 0,
    };
    let items = p.program();
    let node_count = p.spans.len() as u32;
    ParseResult {
        ast: Ast {
            items,
            spans: p.spans,
            node_count,
        },
        truncated: p.truncated,
    }
}

/// 字句の診断の範囲に重なるトークンに印を付ける。
fn mark_lex_errors(tokens: &[Token], sink: &DiagnosticSink) -> Vec<bool> {
    let mut spans: Vec<Span> = sink
        .diagnostics()
        .iter()
        .filter(|d| d.code.stage == Stage::L)
        .map(|d| d.span)
        .collect();
    spans.sort();
    let mut out = vec![false; tokens.len()];
    for (i, t) in tokens.iter().enumerate() {
        if t.kind == TokenKind::Eof {
            continue;
        }
        // 範囲が重なるか、空のトークン・空の診断なら位置が中に入るか。
        let lo = t.span.lo;
        let hi = t.span.hi.max(lo + 1);
        let start = spans.partition_point(|s| s.hi.max(s.lo + 1) <= lo);
        out[i] = spans[start..]
            .iter()
            .take_while(|s| s.lo < hi)
            .any(|s| s.lo < hi && lo < s.hi.max(s.lo + 1));
    }
    out
}

/// 構文解析が文脈で読む名前（文脈キーワード）。
struct Names {
    mod_: Sym,
    sample: Sym,
    gen_: Sym,
    brute: Sym,
    int1: Sym,
    line: Sym,
    /// 名前を読めなかった所に入れる名前。
    error: Sym,
    watch: Sym,
    as_: Sym,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FrameKind {
    /// ファイルの最上位（区切り）
    Top,
    /// ブロック `{ }`（区切り）
    Block,
    /// `match` の分岐の並び（区切り）
    Arms,
    /// `impl` の中、`struct`・`enum` の定義の中（区切り）
    Body,
    /// `( )`（無視）
    Paren,
    /// `[ ]`（無視）
    Bracket,
    /// 構造体リテラルの `{ }`（無視）
    StructLit,
    /// 型引数の `< >`（無視）
    Angle,
    /// f 文字列の埋め込み式（無視）
    FStr,
}

impl FrameKind {
    fn ignores_newline(self) -> bool {
        matches!(
            self,
            FrameKind::Paren
                | FrameKind::Bracket
                | FrameKind::StructLit
                | FrameKind::Angle
                | FrameKind::FStr
        )
    }

    fn closer(self) -> Option<Closer> {
        match self {
            FrameKind::Block | FrameKind::Arms | FrameKind::Body | FrameKind::StructLit => {
                Some(Closer::Brace)
            }
            FrameKind::Paren => Some(Closer::Paren),
            FrameKind::Bracket => Some(Closer::Bracket),
            FrameKind::FStr => Some(Closer::FStrExpr),
            FrameKind::Top | FrameKind::Angle => None,
        }
    }
}

struct Frame {
    kind: FrameKind,
}

/// 閉じ括弧の種類。回復で数える括弧は `()`・`[]`・`{}` と f 文字列の対（10.2）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Closer {
    Paren,
    Bracket,
    Brace,
    FStrExpr,
    FStrEnd,
}

impl Closer {
    fn token(self) -> TokenKind {
        match self {
            Closer::Paren => TokenKind::Punct(Punct::RParen),
            Closer::Bracket => TokenKind::Punct(Punct::RBracket),
            Closer::Brace => TokenKind::Punct(Punct::RBrace),
            Closer::FStrExpr => TokenKind::FStrExprClose,
            Closer::FStrEnd => TokenKind::FStrEnd,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Closer::Paren => ")",
            Closer::Bracket => "]",
            Closer::Brace => "}",
            Closer::FStrExpr | Closer::FStrEnd => "}",
        }
    }
}

fn closer_of(kind: TokenKind) -> Option<Closer> {
    match kind {
        TokenKind::Punct(Punct::RParen) => Some(Closer::Paren),
        TokenKind::Punct(Punct::RBracket) => Some(Closer::Bracket),
        TokenKind::Punct(Punct::RBrace) => Some(Closer::Brace),
        TokenKind::FStrExprClose => Some(Closer::FStrExpr),
        TokenKind::FStrEnd => Some(Closer::FStrEnd),
        _ => None,
    }
}

fn opener_of(kind: TokenKind) -> Option<Closer> {
    match kind {
        TokenKind::Punct(Punct::LParen) => Some(Closer::Paren),
        TokenKind::Punct(Punct::LBracket) => Some(Closer::Bracket),
        TokenKind::Punct(Punct::LBrace) => Some(Closer::Brace),
        TokenKind::FStrExprOpen => Some(Closer::FStrExpr),
        TokenKind::FStrStart => Some(Closer::FStrEnd),
        _ => None,
    }
}

/// 1 つの文（最上位では項目）の診断の状態（10.3 の「1 文 1 個」）。
struct StmtFrame {
    /// 最初の構文エラー。文の終わりに出す。
    pending: Option<Diagnostic>,
    /// 字句エラーのトークンを含むか。含めば構文エラーは出さない。
    lex_err: bool,
    /// すでに誤りがあったか（字句エラーを含む）。
    errored: bool,
    /// 最上位の項目か（回復で行頭の定義のキーワードでも止める。10.2 の 2）。
    top: bool,
}

/// 文の並びの 1 つ分。
enum Entry {
    Item(ItemKind),
    Stmt(StmtKind),
}

struct SeqEntry {
    id: NodeId,
    extra: Option<NodeId>,
    entry: Entry,
}

pub(crate) struct Parser<'a> {
    src: &'a [u8],
    toks: Vec<Token>,
    lex_err: Vec<bool>,
    /// L0012 の次の 1 行。ここの対応の無い閉じ括弧は P0003 を出さない（open-questions Q1）。
    quiet: Vec<(usize, usize)>,
    pos: usize,
    /// 最後に読んだトークンの終わり。
    prev_end: u32,
    frames: Vec<Frame>,
    stmts: Vec<StmtFrame>,
    spans: Vec<Span>,
    sink: &'a mut DiagnosticSink,
    names: Names,
    aborted: bool,
    truncated: bool,
    /// 条件の位置（7.2）。`名前 {` を構造体リテラルとして読まない。
    no_struct: bool,
    /// 条件の位置が `match` の対象か。
    cond_match: bool,
    /// 条件の位置が名前で終わり、直後の `{` の次が `IDENT :` だったときの名前の位置（7.2 の 2〜4）。
    block_hint: Option<Span>,
    /// 次に読むブロックで `nonlocal`・`global` を許すか（クロージャの本体）。
    next_block_decls: bool,
    /// 最上位で設定以外の項目を読んだか（P0017）。
    seen_top_item: bool,
    /// 今の入れ子の深さ（式・ブロック・型・パターン）。
    depth: u32,
}

fn code(n: u16) -> Code {
    Code::new(Stage::P, n)
}

impl<'a> Parser<'a> {
    // ================================================================
    // トークンの読み方
    // ================================================================

    fn ignoring_newlines(&self) -> bool {
        self.frames.last().is_some_and(|f| f.kind.ignores_newline())
    }

    /// `from` から見て、今の改行モードで次に意味のあるトークンの位置。
    fn sig(&self, from: usize) -> usize {
        let mut i = from.min(self.toks.len() - 1);
        if self.ignoring_newlines() && self.toks[i].kind == TokenKind::Newline {
            i += 1;
        }
        i
    }

    fn eof_index(&self) -> usize {
        self.toks.len() - 1
    }

    fn peek_index(&self) -> usize {
        if self.aborted {
            self.eof_index()
        } else {
            self.sig(self.pos)
        }
    }

    fn peek_tok(&self) -> Token {
        self.toks[self.peek_index()]
    }

    fn peek(&self) -> TokenKind {
        self.peek_tok().kind
    }

    /// 今のトークンの `n` 個後の意味のあるトークン（`n == 0` は今のトークン）。
    fn peek_n(&self, n: usize) -> TokenKind {
        let mut i = self.peek_index();
        for _ in 0..n {
            if self.toks[i].kind == TokenKind::Eof {
                break;
            }
            i = self.sig(i + 1);
        }
        self.toks[i].kind
    }

    /// 改行モードに関係なく、次の生のトークン（`Newline` も返す）。
    fn raw_peek(&self) -> TokenKind {
        if self.aborted {
            TokenKind::Eof
        } else {
            self.toks[self.pos].kind
        }
    }

    fn is(&self, p: Punct) -> bool {
        self.peek() == TokenKind::Punct(p)
    }

    fn is_kw(&self, k: Keyword) -> bool {
        self.peek() == TokenKind::Kw(k)
    }

    fn mark_lex(&mut self, i: usize) {
        if self.lex_err[i]
            && let Some(f) = self.stmts.last_mut()
        {
            f.lex_err = true;
            f.errored = true;
        }
    }

    /// 今のトークンを読む。`Eof` では進まない。
    fn bump(&mut self) -> Token {
        let i = self.peek_index();
        let t = self.toks[i];
        if t.kind != TokenKind::Eof {
            self.mark_lex(i);
            self.pos = i + 1;
            self.prev_end = t.span.hi;
        }
        t
    }

    /// 演算子として読む。直後の `Newline` を飛ばす（4.4 の規則 2）。
    fn bump_op(&mut self) -> Token {
        let t = self.bump();
        self.skip_nl();
        t
    }

    /// 生の `Newline` が 1 つあれば飛ばす（4.5 の必ず `{` が来る位置など）。
    fn skip_nl(&mut self) {
        if !self.aborted && self.toks[self.pos].kind == TokenKind::Newline {
            self.pos += 1;
        }
    }

    fn eat(&mut self, p: Punct) -> bool {
        if self.is(p) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, k: Keyword) -> bool {
        if self.is_kw(k) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// 今のトークンが行頭にあるか（直前の生のトークンが `Newline`）。
    fn at_line_start(&self) -> bool {
        let i = self.peek_index();
        i > 0 && self.toks[i - 1].kind == TokenKind::Newline
    }

    /// 今のトークンの始まり。
    fn lo(&self) -> u32 {
        self.peek_tok().span.lo
    }

    /// `lo` から最後に読んだトークンの終わりまで。
    fn span_from(&self, lo: u32) -> Span {
        Span::new(lo, self.prev_end.max(lo))
    }

    fn new_id(&mut self, span: Span) -> NodeId {
        let id = NodeId(self.spans.len() as u32);
        self.spans.push(span);
        id
    }

    fn ident_from(&mut self, sym: Sym, span: Span) -> Ident {
        Ident {
            sym,
            id: self.new_id(span),
        }
    }

    fn error_ident(&mut self) -> Ident {
        let sp = self.peek_tok().span.shrink_to_lo();
        self.ident_from(self.names.error, sp)
    }

    fn mk_expr(&mut self, lo: u32, kind: ExprKind) -> Expr {
        let id = self.new_id(self.span_from(lo));
        Expr { id, kind }
    }

    fn error_expr_here(&mut self) -> Expr {
        let sp = self.peek_tok().span.shrink_to_lo();
        Expr {
            id: self.new_id(sp),
            kind: ExprKind::Error,
        }
    }

    fn push_frame(&mut self, kind: FrameKind) {
        self.frames.push(Frame { kind });
    }

    fn pop_frame(&mut self) {
        self.frames.pop();
        debug_assert!(!self.frames.is_empty());
    }

    /// 開いている括弧のうち一番上を除いたものに、この種類の閉じ括弧があるか。
    fn closer_open_below(&self, c: Closer) -> bool {
        let n = self.frames.len();
        self.frames[..n.saturating_sub(1)]
            .iter()
            .any(|f| f.kind.closer() == Some(c))
    }

    fn closer_open(&self, c: Closer) -> bool {
        self.frames.iter().any(|f| f.kind.closer() == Some(c))
    }

    /// トークンのソースの綴り（診断のメッセージ用）。
    fn tok_text(&self, t: Token) -> String {
        match t.kind {
            TokenKind::Newline => "改行".into(),
            TokenKind::Eof => "ファイルの終わり".into(),
            TokenKind::FStrEnd => "\"".into(),
            TokenKind::FStrExprClose => "}".into(),
            _ => {
                let s = &self.src[t.span.lo as usize..t.span.hi as usize];
                let s = String::from_utf8_lossy(s);
                let s: String = s.chars().take(20).collect();
                format!("`{s}`")
            }
        }
    }

    /// 入れ子を 1 段深くする。上限を超えたら P0033 を出して false（呼ぶ側は `leave` してから
    /// 誤りのノードを返す）。
    fn enter(&mut self) -> bool {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            let sp = self.peek_tok().span;
            let d = self
                .diag(33, sp, format!("入れ子が深すぎる（{MAX_DEPTH} 段まで）"))
                .help("途中の値を変数に入れて分ける");
            self.error(d);
            return false;
        }
        true
    }

    /// 演算子や後置を 1 つつなげた式を返す。上限を超えたら P0033 を出して、読んだ分を誤りにする。
    fn chain(&mut self, n: &mut u32, e: Expr) -> Expr {
        *n += 1;
        if *n <= MAX_CHAIN {
            return e;
        }
        *n = 0;
        let sp = self.peek_tok().span;
        let d = self
            .diag(
                33,
                sp,
                format!("式が長すぎる（つなげるのは {MAX_CHAIN} 個まで）"),
            )
            .help("途中の値を変数に入れて分ける");
        self.error(d);
        let lo = self.spans[e.id.index()].lo;
        self.mk_expr(lo, ExprKind::Error)
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    // ================================================================
    // 診断
    // ================================================================

    fn begin_stmt(&mut self, top: bool) {
        self.stmts.push(StmtFrame {
            pending: None,
            lex_err: false,
            errored: false,
            top,
        });
    }

    fn end_stmt(&mut self) {
        let f = self.stmts.pop().expect("begin_stmt と対になる");
        if !f.lex_err
            && let Some(d) = f.pending
        {
            self.push_diag(d);
        }
    }

    fn stmt_errored(&self) -> bool {
        self.stmts.last().is_some_and(|f| f.errored)
    }

    fn push_diag(&mut self, d: Diagnostic) {
        if self.aborted {
            return;
        }
        if self.sink.len() >= MAX_DIAGNOSTICS {
            self.truncated = true;
            self.aborted = true;
            return;
        }
        self.sink.push(d);
    }

    /// 構文エラーを記録する。文の最初の 1 つだけを保留し、文の終わりに出す。
    fn error(&mut self, d: Diagnostic) {
        // 今のトークンが字句エラーのトークンなら、その誤りから続いたものなので出さない（10.3）。
        let i = self.peek_index();
        self.mark_lex(i);
        match self.stmts.last_mut() {
            Some(f) => {
                if !f.errored {
                    f.errored = true;
                    f.pending = Some(d);
                }
            }
            None => self.push_diag(d),
        }
    }

    /// L0012 の次の行の誤りは、文を誤りにする（続く誤りを抑える）だけで出さない。
    fn error_unless_quiet(&mut self, at: Span, d: Diagnostic) {
        let lo = at.lo as usize;
        if self.quiet.iter().any(|&(a, b)| a <= lo && lo <= b) {
            if let Some(f) = self.stmts.last_mut() {
                f.errored = true;
            }
            return;
        }
        self.error(d);
    }

    /// 警告は文の誤りとは別に出す（字句エラーのある文では出さない）。
    fn warn(&mut self, d: Diagnostic) {
        if self.stmts.last().is_some_and(|f| f.lex_err) {
            return;
        }
        self.push_diag(d);
    }

    /// すでに出した誤りの補助の位置として、閉じていない括弧を示す（10.2 の 4・5）。
    fn note_unclosed(&mut self, open: Span) {
        if let Some(f) = self.stmts.last_mut()
            && let Some(d) = &mut f.pending
            && d.labels.len() < 8
        {
            d.labels.push(kpc_base::Label {
                span: open,
                message: "閉じていない括弧".into(),
                context_only: false,
            });
        }
    }

    fn diag(&self, n: u16, span: Span, msg: impl Into<String>) -> Diagnostic {
        Diagnostic::new(code(n), span, msg)
    }

    /// 今のトークンが予期しないものだった（P0001）。`=` や複合代入なら P0006。
    fn unexpected(&mut self, expected: &str) {
        self.unexpected_inner(expected, true);
    }

    /// `assign_is_p0006` が false なら `=` でも P0001 にする（式を 1 つも読んでいない所）。
    fn unexpected_inner(&mut self, expected: &str, assign_is_p0006: bool) {
        let t = self.peek_tok();
        if assign_is_p0006 && is_assign_op(t.kind) {
            let d = self
                .diag(6, t.span, "代入は値を持たないので式の中に書けない")
                .help("比較なら `==`、複数の変数に入れるなら 1 つずつ代入する");
            self.error(d);
            return;
        }
        let found = self.tok_text(t);
        let d = self.diag(1, t.span, format!("{expected}が必要（{found} がある）"));
        self.error(d);
    }

    // ================================================================
    // 回復（10.2）
    // ================================================================

    /// 誤りの後で読み飛ばす。止まるのは同じ深さの `Newline`・`;`（区切りのモードのとき）、
    /// `stop_comma` なら同じ深さの `,`、開いている括弧の閉じ括弧（読まない）、`Eof`、
    /// 最上位の項目では行頭の定義のキーワード。開いていない閉じ括弧は捨てる。
    fn skip(&mut self, stop_comma: bool) {
        let sep_mode = !self.ignoring_newlines();
        let top = self.stmts.last().is_some_and(|f| f.top);
        let mut depth: u32 = 0;
        while !self.aborted {
            let i = self.pos;
            let t = self.toks[i];
            match t.kind {
                TokenKind::Eof => return,
                TokenKind::Newline => {
                    if depth == 0 && sep_mode {
                        return;
                    }
                }
                TokenKind::Punct(Punct::Semi) if depth == 0 && sep_mode => return,
                TokenKind::Punct(Punct::Comma) if depth == 0 && stop_comma => return,
                TokenKind::Kw(
                    Keyword::Fn
                    | Keyword::Memo
                    | Keyword::Struct
                    | Keyword::Enum
                    | Keyword::Impl
                    | Keyword::Const
                    | Keyword::Testcases,
                ) if top && i > 0 && self.toks[i - 1].kind == TokenKind::Newline => return,
                k => {
                    if opener_of(k).is_some() {
                        depth += 1;
                    } else if let Some(c) = closer_of(k) {
                        if depth > 0 {
                            depth -= 1;
                        } else if self.closer_open(c) {
                            return;
                        }
                        // 開いていない閉じ括弧は捨てる。
                    }
                }
            }
            self.mark_lex(i);
            self.pos = i + 1;
            self.prev_end = t.span.hi;
        }
    }

    /// 閉じ括弧を読む（10.2 の 4・5）。読めたら true。
    ///
    /// 別の種類の閉じ括弧が来て、それが外側で開いていれば、この括弧を閉じたことにして
    /// P0002 を出す（読まない）。どこにも開いていない閉じ括弧は P0003 を出して捨てる。
    fn expect_close(&mut self, c: Closer, open: Span) -> bool {
        loop {
            let t = self.peek_tok();
            if t.kind == c.token() {
                self.bump();
                return true;
            }
            if t.kind == TokenKind::Eof || self.aborted {
                self.unclosed(c, open);
                return false;
            }
            if let Some(other) = closer_of(t.kind) {
                if self.closer_open_below(other) {
                    self.unclosed(c, open);
                    return false;
                }
                let d = self
                    .diag(
                        3,
                        t.span,
                        format!("対応する開き括弧の無い `{}`", other.as_str()),
                    )
                    .label(
                        open,
                        format!("ここで開いた括弧は `{}` で閉じる", c.as_str()),
                    );
                self.error_unless_quiet(t.span, d);
                self.bump();
                continue;
            }
            self.unexpected(&format!("`{}`", c.as_str()));
            self.skip_to_closer();
            if closer_of(self.peek()).is_none() && self.peek() != TokenKind::Eof {
                return false;
            }
        }
    }

    /// 同じ深さの閉じ括弧（開いているもの）か `Eof` まで読み飛ばす。
    fn skip_to_closer(&mut self) {
        let top = self.stmts.last().is_some_and(|f| f.top);
        let mut depth: u32 = 0;
        while !self.aborted {
            let i = self.pos;
            let t = self.toks[i];
            match t.kind {
                TokenKind::Eof => return,
                TokenKind::Kw(
                    Keyword::Fn
                    | Keyword::Memo
                    | Keyword::Struct
                    | Keyword::Enum
                    | Keyword::Impl
                    | Keyword::Const
                    | Keyword::Testcases,
                ) if top && i > 0 && self.toks[i - 1].kind == TokenKind::Newline => return,
                k => {
                    if opener_of(k).is_some() {
                        depth += 1;
                    } else if let Some(c) = closer_of(k) {
                        if depth > 0 {
                            depth -= 1;
                        } else if self.closer_open(c) {
                            return;
                        }
                    }
                }
            }
            self.mark_lex(i);
            self.pos = i + 1;
            self.prev_end = t.span.hi;
        }
    }

    /// 閉じていない括弧（P0002）。文にすでに誤りがあれば、その診断に補助の位置として足す。
    fn unclosed(&mut self, c: Closer, open: Span) {
        if self.stmt_errored() {
            self.note_unclosed(open);
            return;
        }
        let mut d = self.diag(
            2,
            open,
            format!("閉じていない括弧（`{}` が無い）", c.as_str()),
        );
        if c == Closer::Brace
            && let Some(sp) = self.indent_hint(open)
        {
            d = d.label(
                sp,
                "ここで閉じるつもりだった可能性がある（字下げが戻っている）",
            );
        }
        self.error(d);
    }

    /// 開き括弧の行より字下げが浅いか同じ行のうち、最初のもの（10.3）。
    fn indent_hint(&self, open: Span) -> Option<Span> {
        let src = self.src;
        let line_start = |pos: usize| {
            src[..pos]
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(0, |i| i + 1)
        };
        let indent_of = |start: usize| {
            src[start..]
                .iter()
                .take_while(|&&b| b == b' ' || b == b'\t')
                .count()
        };
        let open_line = line_start(open.lo as usize);
        let base = indent_of(open_line);
        let mut i = open.lo as usize;
        while let Some(off) = src[i..].iter().position(|&b| b == b'\n') {
            let start = i + off + 1;
            let ind = indent_of(start);
            let first = start + ind;
            let blank = first >= src.len() || matches!(src[first], b'\n' | b'\r');
            if !blank && ind <= base {
                let end = src[first..]
                    .iter()
                    .position(|&b| b == b'\n' || b == b'\r')
                    .map_or(src.len(), |e| first + e);
                return Some(Span::new(first as u32, end as u32));
            }
            i = start;
        }
        None
    }

    // ================================================================
    // プログラムと文の並び
    // ================================================================

    fn program(&mut self) -> Vec<Item> {
        let entries = self.seq(true, false, None);
        entries
            .into_iter()
            .map(|e| match e.entry {
                Entry::Item(kind) => Item { id: e.id, kind },
                Entry::Stmt(kind) => Item {
                    id: e.extra.expect("最上位の文には Item の番号も振る"),
                    kind: ItemKind::Stmt(Stmt { id: e.id, kind }),
                },
            })
            .collect()
    }

    /// 文（最上位では項目）の並び。区切りのモードの中で呼ぶ。`}`・`Eof` の前で止まる。
    ///
    /// 最上位の文には `Stmt` と `Item` の 2 つの番号を、ブロックの中に書いた項目（P0016）には
    /// `Stmt` と誤りの式の 2 つの番号を振る（[`SeqEntry::extra`]）。
    fn seq(&mut self, top: bool, decls_ok: bool, hint: Option<Span>) -> Vec<SeqEntry> {
        let mut out = Vec::new();
        let mut decls_ok = decls_ok;
        let mut first = true;
        loop {
            while matches!(
                self.peek(),
                TokenKind::Newline | TokenKind::Punct(Punct::Semi)
            ) {
                self.bump();
            }
            let t = self.peek_tok();
            if t.kind == TokenKind::Eof {
                break;
            }
            if let Some(c) = closer_of(t.kind) {
                if !top && self.closer_open(c) {
                    break;
                }
                self.begin_stmt(top);
                let d = self.diag(
                    3,
                    t.span,
                    format!("対応する開き括弧の無い `{}`", c.as_str()),
                );
                self.error_unless_quiet(t.span, d);
                self.bump();
                self.end_stmt();
                continue;
            }
            let start_pos = self.pos;
            self.begin_stmt(top);
            let lo = self.lo();
            if first
                && let Some(name) = hint
                && self.struct_lit_in_cond_block(name)
            {
                // 7.2 の 4：P0010 にしてその文を読み飛ばす。
                self.skip(false);
                self.end_stmt();
                first = false;
                continue;
            }
            first = false;
            let entry = self.stmt_or_item(top, &mut decls_ok);
            self.check_underscores(&entry);
            if self.stmt_errored() {
                self.skip(false);
            } else {
                let k = self.peek();
                let ends = matches!(
                    k,
                    TokenKind::Newline | TokenKind::Punct(Punct::Semi) | TokenKind::Eof
                ) || closer_of(k).is_some();
                if !ends {
                    let t = self.peek_tok();
                    if is_assign_op(t.kind) {
                        // `a = b = 0` の 2 つ目の `=`。文の残りを読み飛ばす。
                        self.unexpected("");
                        self.skip(false);
                    } else {
                        let d = self
                            .diag(4, t.span, "文の区切りが無い")
                            .help("改行か `;` で区切る");
                        self.error(d);
                    }
                }
            }
            let sp = self.span_from(lo);
            let id = self.new_id(sp);
            let extra = match (&entry, top) {
                (Entry::Stmt(_), true) | (Entry::Item(_), false) => Some(self.new_id(sp)),
                _ => None,
            };
            self.end_stmt();
            if top && !matches!(&entry, Entry::Item(ItemKind::Setting(_))) {
                self.seen_top_item = true;
            }
            out.push(SeqEntry { id, extra, entry });
            if self.pos == start_pos && !self.aborted {
                // 進まなかったときは 1 トークン捨てて必ず進める。
                self.bump();
            }
        }
        out
    }

    /// `{ ... }` のブロック。`decls_ok` なら先頭に `nonlocal`・`global` を書ける。
    fn block(&mut self, decls_ok: bool) -> Block {
        self.block_with_hint(decls_ok, None)
    }

    fn block_with_hint(&mut self, decls_ok: bool, hint: Option<Span>) -> Block {
        if !self.enter() {
            self.leave();
            let id = self.new_id(self.peek_tok().span.shrink_to_lo());
            return Block {
                id,
                stmts: Vec::new(),
                tail: None,
            };
        }
        let b = self.block_inner(decls_ok, hint);
        self.leave();
        b
    }

    fn block_inner(&mut self, decls_ok: bool, hint: Option<Span>) -> Block {
        let lo = self.lo();
        let decls_ok = decls_ok || std::mem::take(&mut self.next_block_decls);
        if !self.is(Punct::LBrace) {
            self.unexpected("`{`");
            let id = self.new_id(self.peek_tok().span.shrink_to_lo());
            return Block {
                id,
                stmts: Vec::new(),
                tail: None,
            };
        }
        let open = self.bump().span;
        self.push_frame(FrameKind::Block);
        let saved = self.save_cond();
        let entries = self.seq(false, decls_ok, hint);
        self.expect_close(Closer::Brace, open);
        self.restore_cond(saved);
        self.pop_frame();
        let mut stmts: Vec<Stmt> = entries
            .into_iter()
            .map(|e| Stmt {
                id: e.id,
                kind: match e.entry {
                    Entry::Stmt(k) => k,
                    // ブロックの中の項目は P0016 を出してあるので、誤りの式の文にする。
                    Entry::Item(_) => StmtKind::Expr {
                        expr: Expr {
                            id: e.extra.expect("ブロックの中の項目には式の番号も振る"),
                            kind: ExprKind::Error,
                        },
                        semi: true,
                    },
                },
            })
            .collect();
        let mut tail = None;
        if let Some(Stmt {
            kind: StmtKind::Expr { semi: false, .. },
            ..
        }) = stmts.last()
            && let Some(Stmt {
                kind: StmtKind::Expr { expr, .. },
                ..
            }) = stmts.pop()
        {
            tail = Some(Box::new(expr));
        }
        let id = self.new_id(self.span_from(lo));
        Block { id, stmts, tail }
    }

    fn save_cond(&mut self) -> (bool, bool) {
        let s = (self.no_struct, self.cond_match);
        self.no_struct = false;
        self.cond_match = false;
        s
    }

    fn restore_cond(&mut self, s: (bool, bool)) {
        self.no_struct = s.0;
        self.cond_match = s.1;
    }

    // ================================================================
    // 式としての `_` の検査（8.4）
    // ================================================================

    /// 左辺の `Wild` に作り直されずに残った `_` を P0001 にする。ブロックの中の文は
    /// それぞれの文の終わりで調べたので、ここではブロックの中に入らない。
    fn check_underscores(&mut self, entry: &Entry) {
        struct Finder {
            found: Option<NodeId>,
        }
        impl Visitor for Finder {
            fn visit_block(&mut self, _b: &Block) {}
            fn visit_expr(&mut self, e: &Expr) {
                if self.found.is_some() {
                    return;
                }
                if matches!(e.kind, ExprKind::Underscore) {
                    self.found = Some(e.id);
                    return;
                }
                visit::walk_expr(self, e);
            }
        }
        if self.stmt_errored() {
            return;
        }
        let mut f = Finder { found: None };
        match entry {
            Entry::Item(k) => visit::walk_item_kind(&mut f, k),
            Entry::Stmt(k) => visit::walk_stmt_kind(&mut f, k),
        }
        if let Some(id) = f.found {
            let sp = self.spans[id.index()];
            let d = self.diag(1, sp, "`_` は代入の左辺にだけ書ける");
            self.error(d);
        }
    }
}

fn is_assign_op(k: TokenKind) -> bool {
    matches!(k, TokenKind::Punct(Punct::Eq)) || compound_op(k).is_some()
}

fn compound_op(k: TokenKind) -> Option<CompoundOp> {
    let TokenKind::Punct(p) = k else {
        return None;
    };
    Some(match p {
        Punct::PlusEq => CompoundOp::Add,
        Punct::MinusEq => CompoundOp::Sub,
        Punct::StarEq => CompoundOp::Mul,
        Punct::SlashEq => CompoundOp::Div,
        Punct::SlashCaretEq => CompoundOp::CeilDiv,
        Punct::PercentEq => CompoundOp::Rem,
        Punct::StarStarEq => CompoundOp::Pow,
        Punct::AmpEq => CompoundOp::BitAnd,
        Punct::PipeEq => CompoundOp::BitOr,
        Punct::CaretEq => CompoundOp::BitXor,
        Punct::ShlEq => CompoundOp::Shl,
        Punct::ShrEq => CompoundOp::Shr,
        Punct::MinEq => CompoundOp::Min,
        Punct::MaxEq => CompoundOp::Max,
        _ => return None,
    })
}
