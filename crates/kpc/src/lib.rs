//! kpc のドライバの中身（全体 10 章）。実行ファイル（main.rs）とテストの両方から使う。
//!
//! - [`convert`]：ソース 1 ファイルを字句解析から文字列化まで通す
//! - [`gxx`]：g++ を探して呼び出す（`KPC_GXX`・`KPC_ACL_DIR`）

pub mod gxx;
pub mod judge;

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_emit::{EmitOptions, Emitted};
pub use kpc_lower::ir::Mode;
pub use kpc_sema::typed::RootKind;
use kpc_syntax::{new_interner, parse_source};

/// 変換の設定。
pub struct Options {
    pub mode: Mode,
    /// どの根のプログラムを出すか（本体・`gen`・`brute`。C++出力 2.1）。
    pub root: RootKind,
    /// デバッグ用に `#line` を入れるか（`--no-line` で false）。
    pub line_directives: bool,
    /// `#line` と実行時エラーに書く元のファイル名。
    pub src_name: String,
    /// 出力のファイル名（`#line` で出力の行に戻すときに書く）。
    pub out_name: String,
}

/// 変換の結果。`emitted` が None のときはエラーで止まった。
pub struct Outcome {
    pub emitted: Option<Emitted>,
    /// 表示用に整形した診断（警告を含む。無ければ空）。
    pub diagnostics: String,
}

/// ソース 1 ファイルを C++ に変換する。止める地点は構文解析の後・名前解決の後・
/// 意味検査の後の 3 か所（CLAUDE.md 4 章の 2。名前解決の後は `analyze` の中で止まる）。
pub fn convert(text: &[u8], opts: &Options) -> Outcome {
    let src = SourceFile::new(opts.src_name.clone(), text.to_vec());
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let stop = |sink: &DiagnosticSink| Outcome {
        emitted: None,
        diagnostics: sink.render_all(&src),
    };
    let parsed = parse_source(text, &mut interner, &mut strs, &mut sink);
    if sink.has_errors() {
        return stop(&sink);
    }
    let a = kpc_sema::analyze(&parsed.ast, &interner, &strs, &mut sink);
    let typed = match a.typed {
        Some(t) if !sink.has_errors() => t,
        _ => return stop(&sink),
    };
    let root = match opts.root {
        RootKind::Top => typed.root,
        RootKind::Gen => typed.gen_root,
        RootKind::Brute => typed.brute_root,
    };
    let Some(root) = root else {
        let what = if opts.root == RootKind::Gen {
            "gen"
        } else {
            "brute"
        };
        return Outcome {
            emitted: None,
            diagnostics: format!("{}: `{what}` のブロックが無い\n", opts.src_name),
        };
    };
    let prog = kpc_lower::lower(&a.hir, &typed, &interner, &strs, &src, opts.mode, root);
    let emitted = kpc_emit::emit(
        &prog,
        &src,
        &EmitOptions {
            src_name: opts.src_name.clone(),
            out_name: opts.out_name.clone(),
            line_directives: opts.line_directives,
        },
    );
    Outcome {
        emitted: Some(emitted),
        diagnostics: sink.render_all(&src),
    }
}
