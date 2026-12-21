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

/// 実行時エラーの位置（`main.kp:12:5: 実行時エラー: ...`）を stderr から取り出す。
/// 行・列は 1 始まりで、列は UTF-8 の文字数（`SourceFile` の数え方）。
pub fn runtime_error_at(stderr: &str) -> Option<(u32, u32, String)> {
    for l in stderr.lines() {
        let Some(rest) = l.strip_prefix("main.kp:") else {
            continue;
        };
        let mut it = rest.splitn(3, ':');
        let (Some(line), Some(col), Some(msg)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        let (Ok(line), Ok(col)) = (line.parse::<u32>(), col.parse::<u32>()) else {
            continue;
        };
        let msg = msg.trim_start();
        let msg = msg.strip_prefix("実行時エラー:").unwrap_or(msg).trim();
        return Some((line, col, msg.to_string()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_runtime_error() {
        let e = "out\nmain.kp:12:5: 実行時エラー: 添字 5 が範囲外です (len = 3)\n";
        assert_eq!(
            runtime_error_at(e),
            Some((12, 5, "添字 5 が範囲外です (len = 3)".into()))
        );
        assert_eq!(runtime_error_at("AddressSanitizer: ...\n"), None);
    }
}
