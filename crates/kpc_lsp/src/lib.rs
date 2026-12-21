//! kpc の言語サーバー（LSP 詳細設計書。`docs/design/lsp.md`）。
//!
//! `kpc lsp` で起動し、標準入出力で LSP 3.17 を話す。解析は `kpc build` と同じ
//! [`kpc_sema::front`] で段階を通し、結果を読むだけにする（LSP 1 章）。

pub mod analysis;
pub mod builtin_docs;
pub mod commands;
pub mod complete;
pub mod driver;
pub mod format;
pub mod hints;
pub mod index;
pub mod line_index;
pub mod nav;
pub mod rename;
pub mod requests;
pub mod server;
pub mod settings;
pub mod shift;
pub mod sighelp;

pub use driver::Driver;
pub use server::{Config, run_stdio, serve};
pub mod syntax;
