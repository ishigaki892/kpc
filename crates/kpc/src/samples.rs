//! debug のビルドと sample の実行。`kpc test`・`kpc stress` と言語サーバーの `kpc.runSamples`
//! （LSP 7.12）が同じ関数を使う。

use crate::gxx::{CompileError, Gxx};
use crate::{Mode, Options, RootKind, convert, judge};
use kpc_lsp::driver::{Converted, Driver, Progress, RunFailure, SampleOutcome, Tools, Verdict};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// 1 回の実行の時間の上限。
pub const RUN_LIMIT: Duration = Duration::from_secs(10);

/// AtCoder の提出の長さの上限（512 KiB）。
pub const SUBMIT_LIMIT: usize = 512 * 1024;

/// 提出用の C++ が長すぎるときの警告。
pub fn size_warning(cpp: &str) -> Option<String> {
    (cpp.len() > SUBMIT_LIMIT).then(|| {
        format!(
            "警告: 提出用の C++ が {} KiB あり、AtCoder の提出の上限 512 KiB を超えている",
            cpp.len().div_ceil(1024)
        )
    })
}

/// debug のビルドの失敗。
#[derive(Debug)]
pub enum BuildError {
    /// 変換でエラーがあった（表示用に整形した診断）。
    Diagnostics(String),
    Io(String),
    /// 出力した C++ を g++ がコンパイルできない（変換器のバグ）。`#line` を外した C++ も残した。
    Internal(String),
    /// 変換の途中で panic した（変換器のバグ）。`shown` は表示用の文、`msg` は panic の文と位置。
    Panic {
        shown: String,
        msg: String,
    },
    /// 環境の問題（ACL が見つからないなど）。設定の仕方を含む文。
    Env(String),
    Cancelled,
}

/// 変換してコンパイルした実行ファイルと、変換の警告。
pub struct Built {
    pub exe: PathBuf,
    pub warnings: String,
}

/// debug に変換して `dir` に `<tag>.cpp` を書き、`dir/<tag>` にコンパイルする。
pub fn build_debug(
    text: &[u8],
    src_name: &str,
    root: RootKind,
    tag: &str,
    dir: &Path,
    gxx: &Gxx,
    cancel: &AtomicBool,
) -> Result<Built, BuildError> {
    let opts = Options {
        mode: Mode::Debug,
        root,
        line_directives: true,
        profile: false,
        trace: false,
        src_name: src_name.to_string(),
        out_name: format!("{tag}.cpp"),
    };
    let outcome = convert(text, &opts);
    if let Some(msg) = outcome.internal {
        return Err(BuildError::Panic {
            shown: outcome.diagnostics,
            msg,
        });
    }
    let Some(emitted) = outcome.emitted else {
        return Err(BuildError::Diagnostics(outcome.diagnostics));
    };
    let cpp = dir.join(format!("{tag}.cpp"));
    let exe = dir.join(tag);
    std::fs::create_dir_all(dir)
        .map_err(|e| BuildError::Io(format!("{}: 作れない: {e}", dir.display())))?;
    std::fs::write(&cpp, &emitted.cpp)
        .map_err(|e| BuildError::Io(format!("{}: 書けない: {e}", cpp.display())))?;
    match gxx.compile_cancellable(&cpp, &exe, Mode::Debug, cancel) {
        Ok(()) => Ok(Built {
            exe,
            warnings: outcome.diagnostics,
        }),
        Err(CompileError::Cancelled) => Err(BuildError::Cancelled),
        Err(CompileError::Env(m)) => Err(BuildError::Env(m)),
        Err(CompileError::Failed(msg)) => {
            // 内部エラー：#line を外した C++ も残す（全体 8 章）。
            let plain = dir.join(format!("{tag}.noline.cpp"));
            let stripped: String = emitted
                .cpp
                .lines()
                .filter(|l| !l.starts_with("#line "))
                .map(|l| format!("{l}\n"))
                .collect();
            let _ = std::fs::write(&plain, stripped);
            Err(BuildError::Internal(format!(
                "内部エラー（変換器のバグ）: 出力した C++ を g++ がコンパイルできない\nC++: {}\n#line を外した C++: {}\n{msg}",
                cpp.display(),
                plain.display()
            )))
        }
    }
}

/// 実行の結果と期待する出力から判定する。
pub fn verdict(r: &judge::Run, expected: &[u8], eps: Option<f64>) -> Verdict {
    if r.too_much {
        return Verdict::OutputLimit((judge::OUTPUT_LIMIT >> 20) as u64);
    }
    if r.timed_out {
        return Verdict::Timeout(RUN_LIMIT.as_secs());
    }
    match r.code {
        Some(0) if judge::same_output(&r.stdout, expected, eps) => Verdict::Ok,
        Some(0) => Verdict::Wrong,
        Some(101) => Verdict::RuntimeError,
        Some(c) => Verdict::Exit(c),
        None => Verdict::Signal,
    }
}

/// 言語サーバーに渡す変換と sample の実行（LSP 7.12）。
pub struct LspDriver;

impl Driver for LspDriver {
    fn convert(&self, text: &[u8], submit: bool) -> Converted {
        let opts = Options {
            mode: if submit { Mode::Submit } else { Mode::Debug },
            root: RootKind::Top,
            line_directives: true,
            profile: false,
            trace: false,
            src_name: "main.kp".into(),
            out_name: "main.cpp".into(),
        };
        let outcome = convert(text, &opts);
        // 変換器のバグは言語サーバーの受け止め（再現用の本文を残す。LSP 4.5）に任せる
        if let Some(msg) = outcome.internal {
            std::panic::resume_unwind(Box::new(msg));
        }
        match outcome.emitted {
            Some(e) => {
                let mut warnings = outcome.diagnostics;
                if submit && let Some(w) = size_warning(&e.cpp) {
                    warnings.push_str(&w);
                    warnings.push('\n');
                }
                Converted::Ok {
                    cpp: e.cpp,
                    warnings,
                }
            }
            None => Converted::Failed {
                diagnostics: outcome.diagnostics,
            },
        }
    }

    fn run_samples(
        &self,
        text: &[u8],
        number: Option<usize>,
        tools: &Tools,
        dir: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Vec<SampleOutcome>, RunFailure> {
        let Some(info) = judge::test_info(text) else {
            // 構文エラー：変換の診断で報告する
            return match self.convert(text, false) {
                Converted::Failed { diagnostics } => Err(RunFailure::Convert(diagnostics)),
                Converted::Ok { .. } => Err(RunFailure::Convert(String::new())),
            };
        };
        // （番号, (入力, 期待する出力)）
        type Picked<'a> = Vec<(usize, &'a (Vec<u8>, Vec<u8>))>;
        let picked: Picked = match number {
            None => info
                .samples
                .iter()
                .enumerate()
                .map(|(i, s)| (i + 1, s))
                .collect(),
            Some(n) => match info.samples.get(n.wrapping_sub(1)) {
                Some(s) => vec![(n, s)],
                None => return Err(RunFailure::NoSuchSample(n)),
            },
        };
        let built = compile_for_run(text, tools, dir, cancel, progress)?;
        let total = picked.len();
        let mut out = Vec::new();
        for (k, (n, (input, expected))) in picked.into_iter().enumerate() {
            let r = judge::run_cancellable(&built.exe, &[], input, RUN_LIMIT, cancel)
                .map_err(|e| RunFailure::Io(format!("実行できない: {e}")))?;
            if r.cancelled {
                return Err(RunFailure::Cancelled);
            }
            let s = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            out.push(SampleOutcome {
                number: n,
                verdict: verdict(&r, expected, info.eps),
                input: s(input),
                expected: s(expected),
                actual: s(&r.stdout),
                stderr: s(&r.stderr),
            });
            progress(Progress::Ran { done: k + 1, total });
        }
        Ok(out)
    }

    fn run_no_input(
        &self,
        text: &[u8],
        tools: &Tools,
        dir: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<SampleOutcome, RunFailure> {
        let built = compile_for_run(text, tools, dir, cancel, progress)?;
        let r = judge::run_cancellable(&built.exe, &[], b"", RUN_LIMIT, cancel)
            .map_err(|e| RunFailure::Io(format!("実行できない: {e}")))?;
        if r.cancelled {
            return Err(RunFailure::Cancelled);
        }
        let verdict = match verdict(&r, b"", None) {
            // 期待する出力が無いので、正常に終われば通ったものとする
            Verdict::Wrong => Verdict::Ok,
            v => v,
        };
        let s = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        progress(Progress::Ran { done: 1, total: 1 });
        Ok(SampleOutcome {
            number: 0,
            verdict,
            input: String::new(),
            expected: String::new(),
            actual: s(&r.stdout),
            stderr: s(&r.stderr),
        })
    }
}

/// 言語サーバーの実行のために debug をコンパイルする（sample の実行と入力無しの実行で共通）。
fn compile_for_run(
    text: &[u8],
    tools: &Tools,
    dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Built, RunFailure> {
    let Some(gxx) = crate::gxx::resolve(
        tools.gxx.as_deref(),
        tools.acl_dir.as_deref(),
        tools.sanitize,
    ) else {
        return Err(RunFailure::NoGxx(
                "g++（GCC）が見つからない。設定 kpc.gxx か環境変数 KPC_GXX で g++ のコマンド名を指定してください（例: g++-15）"
                    .into(),
            ));
    };
    std::fs::create_dir_all(dir)
        .map_err(|e| RunFailure::Io(format!("{}: 作れない: {e}", dir.display())))?;
    let _ = std::fs::write(dir.join("main.kp"), text);
    progress(Progress::Compiling);
    build_debug(text, "main.kp", RootKind::Top, "main", dir, &gxx, cancel).map_err(|e| match e {
        BuildError::Diagnostics(d) => RunFailure::Convert(d),
        BuildError::Io(m) => RunFailure::Io(m),
        BuildError::Internal(m) => RunFailure::Internal(m),
        BuildError::Env(m) => RunFailure::Env(m),
        // 言語サーバーの受け止め（再現用の本文を残す）に任せる
        BuildError::Panic { msg, .. } => std::panic::resume_unwind(Box::new(msg)),
        BuildError::Cancelled => RunFailure::Cancelled,
    })
}
