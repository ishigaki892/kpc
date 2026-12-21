//! 字句解析と構文解析（字句・構文 詳細設計書）。

pub mod ast;
pub mod fmt;
pub mod lexer;
pub mod parser;
pub mod printer;
pub mod sexpr;
pub mod token;
pub mod visit;

pub use lexer::{lex, lex_with_comments};
pub use parser::{ParseResult, parse};
pub use token::{Keyword, Punct, Token, TokenKind, new_interner};

use kpc_base::{DiagnosticSink, Interner, StrTable};

/// トークン列を 1 行に 1 つずつ `lo..hi 種類` の形で書く（スナップショット用）。
pub fn dump_tokens(tokens: &[Token], interner: &Interner, strs: &StrTable) -> String {
    let mut out = String::new();
    for t in tokens {
        out.push_str(&format!(
            "{}..{} {}\n",
            t.span.lo,
            t.span.hi,
            token::describe(t.kind, interner, strs)
        ));
    }
    out
}

/// 字句解析と構文解析をまとめて行う。診断は `sink` に入る。
pub fn parse_source(
    src: &[u8],
    interner: &mut Interner,
    strs: &mut StrTable,
    sink: &mut DiagnosticSink,
) -> ParseResult {
    let tokens = lex(src, interner, strs, sink);
    parse(src, tokens, interner, sink)
}
