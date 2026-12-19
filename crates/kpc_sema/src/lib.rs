//! 名前解決・型推論・意味検査（全体 6 章）。
//!
//! 3 つの段階は「入力 → 出力＋診断」の関数で、前の段階のデータを書き換えない
//! （CLAUDE.md 4 章の 1）。止める地点は名前解決の後と意味検査の後（型推論の後は止めない）。

pub mod check;
pub mod dump;
pub mod hir;
pub mod infer;
pub mod resolve;
pub mod ty;
pub mod typed;
pub mod visit;

pub use dump::dump_types;
pub use hir::Hir;
pub use ty::Ty;
pub use typed::TypedHir;

use kpc_base::{DiagnosticSink, Interner, StrTable};
use kpc_syntax::ast::Ast;

/// 名前解決から意味検査までを通した結果。
pub struct Analysis {
    pub hir: Hir,
    /// 名前解決でエラーがあれば None（型推論に進まない）。
    pub typed: Option<TypedHir>,
}

/// 名前解決 → 型推論 → 意味検査。エラーは `sink` に入る。
/// `typed` があっても `sink` にエラーがあれば下げに進まないこと。
pub fn analyze(
    ast: &Ast,
    interner: &Interner,
    strs: &StrTable,
    sink: &mut DiagnosticSink,
) -> Analysis {
    let r = resolve::resolve(ast, interner, strs, sink);
    if sink.has_errors() {
        return Analysis {
            hir: r.hir,
            typed: None,
        };
    }
    let typed = infer::infer(&r.hir, interner, sink);
    check::check(&r.hir, &typed, interner, sink);
    Analysis {
        hir: r.hir,
        typed: Some(typed),
    }
}
