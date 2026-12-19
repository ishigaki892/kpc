//! 字句解析と構文解析（字句・構文 詳細設計書）。

pub mod lexer;
pub mod token;

pub use lexer::lex;
pub use token::{Keyword, Punct, Token, TokenKind, new_interner};

use kpc_base::{Interner, StrTable};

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
