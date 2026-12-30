//! 名前解決・型推論・意味検査（全体 6 章）。
//!
//! 3 つの段階は「入力 → 出力＋診断」の関数で、前の段階のデータを書き換えない
//! （CLAUDE.md 4 章の 1）。止める地点は名前解決の後と意味検査の後（型推論の後は止めない）。

pub mod check;
pub mod dump;
pub mod hir;
pub mod infer;
pub mod methods;
pub mod resolve;
pub mod ty;
pub mod typed;
pub mod visit;
pub mod watch;

pub use dump::{dump_types, instance_name, instance_title};
pub use hir::Hir;
pub use ty::Ty;
pub use typed::TypedHir;

use kpc_base::{DiagnosticSink, Interner, StrTable};
use kpc_syntax::Token;
use kpc_syntax::ast::Ast;

/// どの段階まで通ったか（止める地点。全体 8 章）。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Reached {
    /// 字句・構文解析まで（構文エラーで止まった）。
    Parsed,
    /// 名前解決まで（名前解決のエラーで止まった）。
    Resolved,
    /// 型推論と意味検査まで。エラーがあれば下げには進まない。
    Checked,
}

/// 字句解析から意味検査までを通した結果（`kpc build` と言語サーバーが共有する。LSP 4.2）。
pub struct Front {
    pub tokens: Vec<Token>,
    /// コメントの位置（ソースの順）。
    pub comments: Vec<kpc_base::Span>,
    pub ast: Ast,
    /// 診断が上限を超えて構文解析を打ち切ったか。
    pub truncated: bool,
    /// 構文エラーが無ければ Some。
    pub hir: Option<Hir>,
    /// 名前解決のエラーが無ければ Some。
    pub typed: Option<TypedHir>,
    pub reached: Reached,
}

/// 字句解析 → 構文解析 → 名前解決 → 型推論 → 意味検査。止める地点は `kpc build` と同じ
/// （構文解析の後・名前解決の後。型推論の後は止めない）。診断は `sink` に入る。
pub fn front(
    text: &[u8],
    interner: &mut Interner,
    strs: &mut StrTable,
    sink: &mut DiagnosticSink,
) -> Front {
    front_probe(text, interner, strs, sink, None).0
}

/// 探り付きの `front`（LSP 8 章）。`probe` の位置の識別子を解決した時点で見えていた名前も返す。
pub fn front_probe(
    text: &[u8],
    interner: &mut Interner,
    strs: &mut StrTable,
    sink: &mut DiagnosticSink,
    probe: Option<u32>,
) -> (Front, Option<Vec<resolve::Visible>>) {
    let (tokens, comments) = kpc_syntax::lex_with_comments(text, interner, strs, sink);
    let parsed = kpc_syntax::parse(text, tokens.clone(), interner, sink);
    if sink.has_errors() {
        let f = Front {
            tokens,
            comments,
            ast: parsed.ast,
            truncated: parsed.truncated,
            hir: None,
            typed: None,
            reached: Reached::Parsed,
        };
        return (f, None);
    }
    let (a, visible) = analyze_probe(&parsed.ast, interner, strs, sink, probe);
    let reached = if a.typed.is_some() {
        Reached::Checked
    } else {
        Reached::Resolved
    };
    let f = Front {
        tokens,
        comments,
        ast: parsed.ast,
        truncated: parsed.truncated,
        hir: Some(a.hir),
        typed: a.typed,
        reached,
    };
    (f, visible)
}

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
    analyze_probe(ast, interner, strs, sink, None).0
}

fn analyze_probe(
    ast: &Ast,
    interner: &Interner,
    strs: &StrTable,
    sink: &mut DiagnosticSink,
    probe: Option<u32>,
) -> (Analysis, Option<Vec<resolve::Visible>>) {
    let r = resolve::resolve_probe(ast, interner, strs, sink, probe);
    if sink.has_errors() {
        let a = Analysis {
            hir: r.hir,
            typed: None,
        };
        return (a, r.probe);
    }
    let typed = infer::infer(&r.hir, interner, sink);
    check::check(&r.hir, &typed, interner, sink);
    let a = Analysis {
        hir: r.hir,
        typed: Some(typed),
    };
    (a, r.probe)
}
