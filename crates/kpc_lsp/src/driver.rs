//! C++ への変換と sample の実行（LSP 7.12）。中身は `kpc` にあるので、`kpc` が [`Driver`] を
//! 実装して渡す（LSP 9 章：`kpc_lsp` から `kpc` への依存は作らない）。

use std::path::Path;
use std::sync::atomic::AtomicBool;

/// g++ の設定（7.13 の `kpc.gxx`・`kpc.aclDir`・`kpc.sanitize`）。空なら環境変数と `kpc` の探し方。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tools {
    pub gxx: Option<String>,
    pub acl_dir: Option<String>,
    pub sanitize: bool,
}

/// 変換の結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Converted {
    Ok {
        cpp: String,
        /// 表示用に整形した警告（無ければ空）。
        warnings: String,
    },
    /// 意味検査までにエラーがあって止まった。表示用に整形した診断。
    Failed { diagnostics: String },
}

/// 1 つの sample の判定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    /// 出力が期待と違う。
    Wrong,
    /// 実行時エラー（終了コード 101）。
    RuntimeError,
    /// 時間切れ（秒）。
    Timeout(u64),
    /// 出力が多すぎるので止めた（上限の MiB）。
    OutputLimit(u64),
    /// 0・101 以外の終了コード。
    Exit(i32),
    /// シグナルで止まった。
    Signal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleOutcome {
    /// 1 始まりの sample の番号（書いた順）。
    pub number: usize,
    pub verdict: Verdict,
    pub input: String,
    pub expected: String,
    pub actual: String,
    pub stderr: String,
}

/// sample を動かせなかった理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunFailure {
    /// 変換でエラーがあった（表示用に整形した診断）。
    Convert(String),
    /// g++ が見つからない（設定の仕方を含むメッセージ）。
    NoGxx(String),
    /// 環境のエラー：出力した C++ が ACL を使うのに ACL が見つからない、g++ が古い
    /// （全体 8 章。設定の仕方を含むメッセージ）。
    Env(String),
    /// 出力した C++ を g++ がコンパイルできない（変換器のバグ。全体 8 章）。
    Internal(String),
    /// その番号の sample が無い。
    NoSuchSample(usize),
    /// ファイルを書けない・実行できない。
    Io(String),
    /// 止められた。
    Cancelled,
}

/// 進み具合（`$/progress` に出す）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Compiling,
    /// `done` 個目まで終わった（全部で `total` 個）。
    Ran {
        done: usize,
        total: usize,
    },
}

pub trait Driver: Send + Sync {
    /// 今の本文を `kpc build` と同じ関数で変換する（ファイル名は `main.kp`・`main.cpp`）。
    fn convert(&self, text: &[u8], submit: bool) -> Converted;

    /// `kpc test` と同じ流れで debug をコンパイルし、sample を動かして照合する。`number` が
    /// None ならすべて。`dir` に `main.kp`・`main.cpp` を書く。`cancel` が立ったら子プロセスを
    /// 止めて `Cancelled` を返す。
    fn run_samples(
        &self,
        text: &[u8],
        number: Option<usize>,
        tools: &Tools,
        dir: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Vec<SampleOutcome>, RunFailure>;

    /// debug をコンパイルし、標準入力を空にして 1 回動かす（7.12 の「入力無しで実行」）。
    /// 結果は番号 0・期待する出力なしの [`SampleOutcome`] で、終了コード 0 なら `Ok`。
    fn run_no_input(
        &self,
        text: &[u8],
        tools: &Tools,
        dir: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<SampleOutcome, RunFailure>;
}

/// 実行時エラーの位置・番号・メッセージ。行・列は 1 始まりで、列は UTF-8 の文字数
/// （`SourceFile` の数え方）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeError {
    pub line: u32,
    pub col: u32,
    /// `X0001` など。変換器のバグ（到達しないはずの位置）には無い。
    pub code: Option<String>,
    pub message: String,
}

/// 実行時エラー（`main.kp:12:5: 実行時エラー[X0001]: ...`）を stderr から取り出す。
/// 警告（`警告[X1001]: ...`）は飛ばす。
pub fn runtime_error_at(stderr: &str) -> Option<RuntimeError> {
    stderr.lines().find_map(|l| {
        let mut it = l.strip_prefix("main.kp:")?.splitn(3, ':');
        let (line, col) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?);
        let (code, message) = split_runtime_error(it.next()?)?;
        Some(RuntimeError {
            line,
            col,
            code,
            message,
        })
    })
}

/// `実行時エラー[X0001]: 中身` を番号と中身に分ける。
pub fn split_runtime_error(s: &str) -> Option<(Option<String>, String)> {
    let rest = s.trim_start().strip_prefix("実行時エラー")?;
    let (code, msg) = match rest.strip_prefix('[') {
        Some(r) => {
            let (c, m) = r.split_once(']')?;
            (Some(c.to_string()), m)
        }
        None => (None, rest),
    };
    Some((code, msg.strip_prefix(':')?.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_runtime_error() {
        // 前に警告があっても、エラーの行を取り出す
        let e = "out\nmain.kp:3:1: 警告[X1001]: int1 の入力が 0 です\nmain.kp:12:5: 実行時エラー[X0001]: 添字 5 が範囲外です (len = 3)\n";
        assert_eq!(
            runtime_error_at(e),
            Some(RuntimeError {
                line: 12,
                col: 5,
                code: Some("X0001".into()),
                message: "添字 5 が範囲外です (len = 3)".into()
            })
        );
        let bug = runtime_error_at("main.kp:1:1: 実行時エラー: 到達しない\n").unwrap();
        assert_eq!((bug.code, bug.message.as_str()), (None, "到達しない"));
        assert_eq!(runtime_error_at("AddressSanitizer: ...\n"), None);
    }
}
