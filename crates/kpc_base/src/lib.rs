//! kpc の全段階で共有する部品。
//!
//! - [`Span`]：ファイル内のバイト位置（字句・構文 2.2）
//! - [`SourceFile`]：ファイル名・本文・行頭位置の表（全体 3 章）
//! - [`Interner`] / [`Sym`]：識別子の表
//! - [`StrTable`] / [`StrId`]：文字列リテラルの中身（バイト列）の表
//! - [`Diagnostic`] / [`DiagnosticSink`]：診断とその集積・表示（全体 8 章）

mod diag;
mod intern;
mod similar;
mod source;
mod span;

pub use diag::{Code, Diagnostic, DiagnosticSink, Label, Severity, Stage};
pub use intern::{Interner, StrId, StrTable, Sym};
pub use similar::similar;
pub use source::{LineCol, SourceFile};
pub use span::Span;
