//! `kpc test` / `kpc stress` の中身（全体 10 章）：サンプルの取り出し、出力の照合、実行。

use kpc_base::{DiagnosticSink, StrTable};
use kpc_syntax::ast::{ItemKind, Lit, Setting};
use kpc_syntax::{new_interner, parse_source};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// ソースに書いた `sample` と `@eps`。
pub struct TestInfo {
    /// （入力, 期待する出力）を書いた順に。
    pub samples: Vec<(Vec<u8>, Vec<u8>)>,
    pub eps: Option<f64>,
}

/// `sample` と `@eps` を取り出す。構文エラーがあれば None（変換の診断で報告する）。
pub fn test_info(text: &[u8]) -> Option<TestInfo> {
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let parsed = parse_source(text, &mut interner, &mut strs, &mut sink);
    if sink.has_errors() {
        return None;
    }
    let mut samples = Vec::new();
    let mut eps = None;
    for it in &parsed.ast.items {
        match &it.kind {
            ItemKind::Sample { input, output } => {
                samples.push((strs.get(*input).to_vec(), strs.get(*output).to_vec()));
            }
            ItemKind::Setting(Setting::Attr { name, value })
                if interner.resolve(name.sym) == "eps" =>
            {
                eps = match value {
                    Some(Lit::Float(f)) => interner.resolve(*f).parse::<f64>().ok(),
                    Some(Lit::Int(v)) => Some(*v as f64),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    Some(TestInfo { samples, eps })
}

/// 行末の空白と末尾の改行を除いた行の列。
fn lines(b: &[u8]) -> Vec<String> {
    let s = String::from_utf8_lossy(b);
    let mut v: Vec<String> = s.split('\n').map(|l| l.trim_end().to_string()).collect();
    while v.last().is_some_and(|l| l.is_empty()) {
        v.pop();
    }
    v
}

/// 出力が期待と合うか（行末の空白と末尾の改行は無視。`eps` があれば数は絶対誤差か
/// 相対誤差が `eps` 以下なら等しいとみなす）。
pub fn same_output(actual: &[u8], expected: &[u8], eps: Option<f64>) -> bool {
    let (a, e) = (lines(actual), lines(expected));
    if a.len() != e.len() {
        return false;
    }
    a.iter().zip(&e).all(|(x, y)| {
        if x == y {
            return true;
        }
        let Some(eps) = eps else { return false };
        let (xs, ys): (Vec<&str>, Vec<&str>) = (
            x.split_whitespace().collect(),
            y.split_whitespace().collect(),
        );
        xs.len() == ys.len()
            && xs.iter().zip(&ys).all(|(p, q)| {
                p == q
                    || match (p.parse::<f64>(), q.parse::<f64>()) {
                        (Ok(u), Ok(v)) => {
                            let d = (u - v).abs();
                            d <= eps || d <= eps * v.abs()
                        }
                        _ => false,
                    }
            })
    })
}

/// 標準出力・標準エラー出力それぞれの大きさの上限。無限ループの `print` でメモリを使い切らない。
pub const OUTPUT_LIMIT: usize = 64 << 20;

/// 上限を超えたときに残す先頭の大きさ。
const OUTPUT_HEAD: usize = 4 << 10;

/// `r` を最後まで読む。上限を超えたら `over` を立て、先頭だけ残して読むのをやめる。
fn read_limited(r: impl Read, over: &AtomicBool) -> Vec<u8> {
    let mut b = Vec::new();
    let _ = r.take(OUTPUT_LIMIT as u64 + 1).read_to_end(&mut b);
    if b.len() > OUTPUT_LIMIT {
        over.store(true, Ordering::Relaxed);
        b.truncate(OUTPUT_HEAD);
        b.shrink_to_fit();
    }
    b
}

/// 実行の結果。`code` が None ならシグナルで止まったか時間切れ。
pub struct Run {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    /// 出力が [`OUTPUT_LIMIT`] を超えたので止めた（`stdout`・`stderr` は先頭だけ）。
    pub too_much: bool,
    /// 止められた（[`run_cancellable`] の `cancel`）。
    pub cancelled: bool,
}

/// 実行ファイルに入力を与えて動かす。`limit` を過ぎたら止める。
pub fn run(exe: &Path, args: &[String], input: &[u8], limit: Duration) -> std::io::Result<Run> {
    run_cancellable(exe, args, input, limit, &AtomicBool::new(false))
}

/// [`run`] と同じ。`cancel` が立ったら止めて `cancelled` を立てる。
pub fn run_cancellable(
    exe: &Path,
    args: &[String],
    input: &[u8],
    limit: Duration,
    cancel: &AtomicBool,
) -> std::io::Result<Run> {
    run_command(Command::new(exe).args(args), input, limit, cancel)
}

/// [`run`] と同じ。環境変数を足して動かす。
pub fn run_with_env(
    exe: &Path,
    env: &[(&str, String)],
    input: &[u8],
    limit: Duration,
) -> std::io::Result<Run> {
    let mut c = Command::new(exe);
    c.envs(env.iter().map(|(k, v)| (k, v)));
    run_command(&mut c, input, limit, &AtomicBool::new(false))
}

fn run_command(
    command: &mut Command,
    input: &[u8],
    limit: Duration,
    cancel: &AtomicBool,
) -> std::io::Result<Run> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let w = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let over = std::sync::Arc::new(AtomicBool::new(false));
    let (o1, o2) = (over.clone(), over.clone());
    let ro = std::thread::spawn(move || read_limited(out, &o1));
    let re = std::thread::spawn(move || read_limited(err, &o2));
    let start = Instant::now();
    let mut timed_out = false;
    let mut cancelled = false;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s);
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            cancelled = true;
            break None;
        }
        if over.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            timed_out = true;
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let _ = w.join();
    let stdout = ro.join().unwrap_or_default();
    let stderr = re.join().unwrap_or_default();
    Ok(Run {
        code: status.and_then(|s| s.code()),
        stdout,
        stderr,
        timed_out,
        too_much: over.load(Ordering::Relaxed),
        cancelled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare() {
        assert!(same_output(b"1 2\n3\n", b"1 2\n3", None));
        assert!(same_output(b"1 2   \n3\n\n\n", b"1 2\n3\n", None));
        assert!(!same_output(b"1 2\n", b"1  2\n", None));
        assert!(!same_output(b"1\n2\n", b"1\n", None));
        assert!(!same_output(b"0.5000001\n", b"0.5\n", None));
        assert!(same_output(b"0.5000001\n", b"0.5\n", Some(1e-6)));
        assert!(same_output(b"1000000.5\n", b"1000000.0\n", Some(1e-6)));
        assert!(!same_output(b"0.51\n", b"0.5\n", Some(1e-6)));
        assert!(!same_output(b"Yes\n", b"No\n", Some(1e-6)));
    }

    #[test]
    fn endless_output_is_stopped() {
        let t = Instant::now();
        let r = run(Path::new("/usr/bin/yes"), &[], b"", Duration::from_secs(60)).unwrap();
        assert!(r.too_much && !r.timed_out);
        assert_eq!(r.stdout.len(), OUTPUT_HEAD);
        assert!(t.elapsed() < Duration::from_secs(50));
        let r = run(
            Path::new("/bin/echo"),
            &["a".into()],
            b"",
            Duration::from_secs(60),
        )
        .unwrap();
        assert!(!r.too_much);
        assert_eq!((r.code, r.stdout.as_slice()), (Some(0), &b"a\n"[..]));
    }

    #[test]
    fn info() {
        let t = test_info(
            b"@eps 1e-6\nread n: int\nprint(n)\nsample \"\"\"\n3\n\"\"\" -> \"\"\"\n3\n\"\"\"\n",
        )
        .unwrap();
        assert_eq!(t.eps, Some(1e-6));
        assert_eq!(t.samples, vec![(b"3\n".to_vec(), b"3\n".to_vec())]);
    }
}
