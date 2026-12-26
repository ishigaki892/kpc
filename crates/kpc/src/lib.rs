//! kpc のドライバの中身（全体 10 章）。実行ファイル（main.rs）とテストの両方から使う。
//!
//! - [`convert`]：ソース 1 ファイルを字句解析から文字列化まで通す
//! - [`gxx`]：g++ を探して呼び出す（`KPC_GXX`・`KPC_ACL_DIR`）

pub mod gxx;
pub mod judge;
pub mod profile;
pub mod samples;
pub mod tmp;

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_emit::{EmitOptions, Emitted};
pub use kpc_lower::ir::Mode;
pub use kpc_sema::typed::RootKind;
use kpc_syntax::new_interner;

/// 変換の設定。
pub struct Options {
    pub mode: Mode,
    /// どの根のプログラムを出すか（本体・`gen`・`brute`。C++出力 2.1）。
    pub root: RootKind,
    /// デバッグ用に `#line` を入れるか（`--no-line` で false）。
    pub line_directives: bool,
    /// 行ごとの実行回数を数える C++ にするか（`--profile`。`mode` は提出用にする）。
    pub profile: bool,
    /// `watch` の値を記録する C++ にするか（`--trace`。`mode` はデバッグ用にする）。
    pub trace: bool,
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
    /// 変換の途中で panic した（変換器のバグ）ときの文と位置。`diagnostics` には表示用の文が入る。
    pub internal: Option<String>,
}

/// ソース 1 ファイルを C++ に変換する。止める地点は構文解析の後・名前解決の後・
/// 意味検査の後の 3 か所（CLAUDE.md 4 章の 2。名前解決の後は `analyze` の中で止まる）。
pub fn convert(text: &[u8], opts: &Options) -> Outcome {
    CAUGHT.with(|c| c.set(true));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| convert_inner(text, opts)));
    CAUGHT.with(|c| c.set(false));
    r.unwrap_or_else(|payload| {
        let msg = LAST_PANIC
            .with(|l| l.borrow_mut().take())
            .unwrap_or_else(|| panic_text(payload.as_ref()));
        Outcome {
            emitted: None,
            diagnostics: internal_error(&opts.src_name, &msg),
            internal: Some(msg),
        }
    })
}

thread_local! {
    /// [`convert`] の中で panic を受け止めているか（受け止めるときはフックが表示しない）。
    static CAUGHT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 受け止めた panic の文と位置。
    static LAST_PANIC: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// panic を Rust の既定の文でなく「変換器のバグ」として出すフック（全体 8 章の内部エラー）。
/// 実行ファイルの最初に 1 回入れる。
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let mut msg = panic_text(info.payload());
        if let Some(l) = info.location() {
            msg = format!("{msg}（{}:{}）", l.file(), l.line());
        }
        if CAUGHT.with(|c| c.get()) {
            LAST_PANIC.with(|l| *l.borrow_mut() = Some(msg));
        } else {
            eprintln!("内部エラー（変換器のバグ）: {msg}");
        }
    }));
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "（理由が分からない panic）".into())
}

/// 変換の途中で失敗したときの表示。再現用の本文は変換した .kp そのもの。
fn internal_error(src_name: &str, msg: &str) -> String {
    format!(
        "内部エラー（変換器のバグ）: 変換の途中で失敗した\n{msg}\n再現用の本文: {src_name}（このファイルを添えて報告してください）\n"
    )
}

fn convert_inner(text: &[u8], opts: &Options) -> Outcome {
    let src = SourceFile::new(opts.src_name.clone(), text.to_vec());
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let stop = |sink: &DiagnosticSink| Outcome {
        emitted: None,
        diagnostics: sink.render_all(&src),
        internal: None,
    };
    let f = kpc_sema::front(text, &mut interner, &mut strs, &mut sink);
    let (hir, typed) = match (f.hir, f.typed) {
        (Some(h), Some(t)) if !sink.has_errors() => (h, t),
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
            internal: None,
        };
    };
    let prog = kpc_lower::lower(
        &hir, &typed, &interner, &strs, &src, opts.mode, root, opts.trace,
    );
    let emitted = kpc_emit::emit(
        &prog,
        &src,
        &EmitOptions {
            src_name: opts.src_name.clone(),
            out_name: opts.out_name.clone(),
            line_directives: opts.line_directives,
            profile: opts.profile,
            trace: opts.trace,
        },
    );
    Outcome {
        emitted: Some(emitted),
        diagnostics: sink.render_all(&src),
        internal: None,
    }
}
