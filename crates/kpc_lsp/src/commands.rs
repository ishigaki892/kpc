//! 競プロ用のコマンド（LSP 7.12）：codeLens と、コマンドの結果の形・まとめの文。
//! 子プロセスと版の扱いは server.rs。

use crate::analysis::Snapshot;
use crate::driver::{
    Converted, RunFailure, RuntimeError, SampleOutcome, Verdict, runtime_error_at,
};
use crate::line_index::LineIndex;
use kpc_base::{Severity, SourceFile, Span};
use kpc_syntax::ast::ItemKind;
use lsp_types as lt;
use serde_json::{Value, json};

pub const SHOW_CPP: &str = "kpc.showCpp";
pub const COPY_SUBMIT: &str = "kpc.copySubmit";
pub const RUN_SAMPLES: &str = "kpc.runSamples";
pub const RUN_NO_INPUT: &str = "kpc.runNoInput";
pub const COMMANDS: &[&str] = &[SHOW_CPP, COPY_SUBMIT, RUN_SAMPLES, RUN_NO_INPUT];

/// `textDocument/codeLens`。意味検査までエラーが無いときだけ出す。
pub fn code_lenses(snap: &Snapshot, uri: &lt::Uri) -> Vec<lt::CodeLens> {
    if snap.front.typed.is_none() || snap.diags.iter().any(|d| d.severity == Severity::Error) {
        return Vec::new();
    }
    let lens = |line: u32, title: &str, command: &str, args: Vec<Value>| lt::CodeLens {
        range: lt::Range::new(lt::Position::new(line, 0), lt::Position::new(line, 0)),
        command: Some(lt::Command {
            title: title.to_string(),
            command: command.to_string(),
            arguments: Some(args),
        }),
        data: None,
    };
    let u = json!(uri.as_str());
    let samples: Vec<Span> = snap
        .front
        .ast
        .items
        .iter()
        .filter(|it| matches!(it.kind, ItemKind::Sample { .. }))
        .map(|it| snap.front.ast.spans[it.id.index()])
        .collect();
    let mut out = Vec::new();
    if !samples.is_empty() {
        out.push(lens(0, "▶ すべての sample", RUN_SAMPLES, vec![u.clone()]));
    }
    out.push(lens(0, "▶ 入力無しで実行", RUN_NO_INPUT, vec![u.clone()]));
    out.push(lens(
        0,
        "C++ を表示",
        SHOW_CPP,
        vec![u.clone(), json!("debug")],
    ));
    for (i, s) in samples.iter().enumerate() {
        let line = snap.index.position(s.lo).line;
        out.push(lens(
            line,
            "▶ 実行",
            RUN_SAMPLES,
            vec![u.clone(), json!(i + 1)],
        ));
    }
    out
}

/// `kpc.showCpp`・`kpc.copySubmit` の結果。
pub fn converted_json(c: &Converted) -> Value {
    match c {
        Converted::Ok { cpp, warnings } => json!({"ok": true, "cpp": cpp, "warnings": warnings}),
        Converted::Failed { diagnostics } => json!({"ok": false, "diagnostics": diagnostics}),
    }
}

fn verdict_name(v: &Verdict) -> &'static str {
    match v {
        Verdict::Ok => "ok",
        Verdict::Wrong => "wrong",
        Verdict::RuntimeError => "runtimeError",
        Verdict::Timeout(_) => "timeout",
        Verdict::OutputLimit(_) => "outputLimit",
        Verdict::Exit(_) => "exit",
        Verdict::Signal => "signal",
    }
}

/// 判定の説明（まとめとログに書く）。
pub fn verdict_text(v: &Verdict) -> String {
    match v {
        Verdict::Ok => "OK".into(),
        Verdict::Wrong => "不一致".into(),
        Verdict::RuntimeError => "実行時エラー".into(),
        Verdict::Timeout(s) => format!("時間切れ（{s} 秒）"),
        Verdict::OutputLimit(m) => format!("出力が多すぎる（{m} MiB を超えた）"),
        Verdict::Exit(c) => format!("終了コード {c}"),
        Verdict::Signal => "シグナルで止まった".into(),
    }
}

fn runtime_error_json(e: &RuntimeError) -> Value {
    json!({"line": e.line, "column": e.col, "code": e.code, "message": e.message})
}

/// `kpc.runSamples` の結果。
pub fn samples_json(rs: &[SampleOutcome]) -> Value {
    let passed = rs.iter().filter(|r| r.verdict == Verdict::Ok).count();
    let samples: Vec<Value> = rs
        .iter()
        .map(|r| {
            let at = (r.verdict == Verdict::RuntimeError)
                .then(|| runtime_error_at(&r.stderr))
                .flatten()
                .map(|e| runtime_error_json(&e));
            json!({
                "number": r.number,
                "verdict": verdict_name(&r.verdict),
                "message": verdict_text(&r.verdict),
                "input": r.input,
                "expected": r.expected,
                "actual": r.actual,
                "stderr": r.stderr,
                "runtimeError": at,
            })
        })
        .collect();
    json!({"ok": passed == rs.len(), "passed": passed, "total": rs.len(), "samples": samples})
}

/// `kpc.runNoInput` の結果：`{ok, verdict, message, stdout, stderr, runtimeError}`。
pub fn no_input_json(r: &SampleOutcome) -> Value {
    let at = (r.verdict == Verdict::RuntimeError)
        .then(|| runtime_error_at(&r.stderr))
        .flatten()
        .map(|e| runtime_error_json(&e));
    json!({
        "ok": r.verdict == Verdict::Ok,
        "verdict": verdict_name(&r.verdict),
        "message": verdict_text(&r.verdict),
        "stdout": r.actual,
        "stderr": r.stderr,
        "runtimeError": at,
    })
}

/// 入力無しの実行のまとめ（`window/showMessage`）。出力そのものはクライアントが見せる。
pub fn no_input_summary(r: &SampleOutcome) -> (lt::MessageType, String) {
    match r.verdict {
        Verdict::Ok => (lt::MessageType::INFO, "入力無しで実行: 終了".into()),
        _ => (
            lt::MessageType::WARNING,
            format!("入力無しで実行: {}", verdict_text(&r.verdict)),
        ),
    }
}

/// まとめ（`window/showMessage`）。
pub fn summary(rs: &[SampleOutcome]) -> (lt::MessageType, String) {
    let passed = rs.iter().filter(|r| r.verdict == Verdict::Ok).count();
    let bad: Vec<String> = rs
        .iter()
        .filter(|r| r.verdict != Verdict::Ok)
        .map(|r| format!("sample {}: {}", r.number, verdict_text(&r.verdict)))
        .collect();
    if bad.is_empty() {
        (
            lt::MessageType::INFO,
            format!("sample {passed} / {} 通過", rs.len()),
        )
    } else {
        (
            lt::MessageType::WARNING,
            format!("sample {passed} / {} 通過（{}）", rs.len(), bad.join("、")),
        )
    }
}

/// 食い違いの全文（`window/logMessage`）。通ったものは書かない。
pub fn details(rs: &[SampleOutcome]) -> Option<String> {
    let mut out = String::new();
    let fix = |s: &str| {
        if s.is_empty() || s.ends_with('\n') {
            s.to_string()
        } else {
            format!("{s}\n")
        }
    };
    for r in rs.iter().filter(|r| r.verdict != Verdict::Ok) {
        out.push_str(&format!(
            "sample {}: {}\n",
            r.number,
            verdict_text(&r.verdict)
        ));
        out.push_str(&format!("--- 入力 ---\n{}", fix(&r.input)));
        if r.verdict == Verdict::Wrong {
            out.push_str(&format!(
                "--- 期待 ---\n{}--- 実際 ---\n{}",
                fix(&r.expected),
                fix(&r.actual)
            ));
        } else if !r.actual.is_empty() {
            out.push_str(&format!("--- stdout ---\n{}", fix(&r.actual)));
        }
        if !r.stderr.is_empty() {
            out.push_str(&format!("--- stderr ---\n{}", fix(&r.stderr)));
        }
    }
    (!out.is_empty()).then_some(out)
}

/// 断るときのメッセージ（`RunFailure::Cancelled` は呼ぶ側で扱う）。
pub fn failure_text(f: &RunFailure) -> String {
    match f {
        RunFailure::Convert(d) if d.is_empty() => {
            "変換でエラーがあったので sample を動かせない".into()
        }
        RunFailure::Convert(_) => {
            "変換でエラーがあったので sample を動かせない（診断を直してください）".into()
        }
        RunFailure::NoGxx(m) | RunFailure::Env(m) | RunFailure::Internal(m) | RunFailure::Io(m) => {
            m.clone()
        }
        RunFailure::NoSuchSample(n) => format!("sample {n} が無い"),
        RunFailure::Cancelled => "止められた".into(),
    }
}

/// 実行時エラーを `source: kpc test` の診断にする。`text` は実行した版の本文、`index` はその
/// 本文の位置の表。`main.kp:12:5` は `SourceFile` の数え方なので、バイト位置に戻してから変換する。
pub fn runtime_diagnostics(
    rs: &[SampleOutcome],
    text: &[u8],
    index: &LineIndex,
) -> Vec<lt::Diagnostic> {
    let src = SourceFile::new("main.kp", text.to_vec());
    let mut out: Vec<lt::Diagnostic> = Vec::new();
    for r in rs.iter().filter(|r| r.verdict == Verdict::RuntimeError) {
        let Some(e) = runtime_error_at(&r.stderr) else {
            continue;
        };
        let Some(lo) = byte_of(&src, e.line, e.col) else {
            continue;
        };
        let hi = word_end(text, lo);
        let message = if r.number == 0 {
            format!("入力無しの実行: 実行時エラー: {}", e.message)
        } else {
            format!("sample {}: 実行時エラー: {}", r.number, e.message)
        };
        let range = index.range(Span::new(lo, hi));
        if out.iter().any(|d| d.range == range && d.message == message) {
            continue;
        }
        out.push(lt::Diagnostic {
            range,
            severity: Some(lt::DiagnosticSeverity::ERROR),
            code: e.code.map(lt::NumberOrString::String),
            source: Some("kpc test".into()),
            message,
            ..Default::default()
        });
    }
    out
}

/// 1 始まりの行と列（列は UTF-8 の文字数）をバイト位置に戻す。
fn byte_of(src: &SourceFile, line: u32, col: u32) -> Option<u32> {
    let l = (line as usize).checked_sub(1)?;
    if l >= src.line_count() {
        return None;
    }
    let sp = src.line_span(l);
    let body = src.line_text(l);
    let skip = (sp.hi - sp.lo) as usize - body.len();
    let s = std::str::from_utf8(body).ok()?;
    let k = (col as usize).checked_sub(1)?;
    let off = s.char_indices().nth(k).map_or(s.len(), |(i, _)| i);
    Some(sp.lo + (skip + off) as u32)
}

/// 診断の範囲の終わり：名前・数ならその終わり、ほかは 1 文字。
fn word_end(text: &[u8], lo: u32) -> u32 {
    let w = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut hi = lo as usize;
    while hi < text.len() && w(text[hi]) {
        hi += 1;
    }
    if hi == lo as usize && hi < text.len() && text[hi] != b'\n' {
        hi += 1;
        while hi < text.len() && (text[hi] & 0xC0) == 0x80 {
            hi += 1;
        }
    }
    hi as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line_index::Encoding;

    fn outcome(n: usize, stderr: &str) -> SampleOutcome {
        SampleOutcome {
            number: n,
            verdict: Verdict::RuntimeError,
            input: String::new(),
            expected: String::new(),
            actual: String::new(),
            stderr: stderr.into(),
        }
    }

    #[test]
    fn runtime_error_positions() {
        // BOM・\r\n・ASCII 以外の文字の後ろ。列は UTF-8 の文字数、LSP は UTF-16
        let text = "\u{FEFF}a = [1]\r\nprint(\"日本\", a[5])\n".as_bytes();
        let index = LineIndex::new(text, Encoding::Utf16);
        let rs = [
            outcome(
                1,
                "main.kp:2:13: 実行時エラー: 添字 5 が範囲外です (len = 1)\n",
            ),
            outcome(
                2,
                "main.kp:2:13: 実行時エラー: 添字 5 が範囲外です (len = 1)\n",
            ),
            outcome(3, "main.kp:1:1: 実行時エラー: x\n"),
            outcome(4, "main.kp:9:1: 実行時エラー: 行が無い\n"),
        ];
        let ds = runtime_diagnostics(&rs, text, &index);
        let got: Vec<(u32, u32, u32, &str)> = ds
            .iter()
            .map(|d| {
                (
                    d.range.start.line,
                    d.range.start.character,
                    d.range.end.character,
                    d.message.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (
                    1,
                    12,
                    13,
                    "sample 1: 実行時エラー: 添字 5 が範囲外です (len = 1)"
                ),
                (
                    1,
                    12,
                    13,
                    "sample 2: 実行時エラー: 添字 5 が範囲外です (len = 1)"
                ),
                // 本文の BOM は LSP の位置では 1 文字に数える
                (0, 1, 2, "sample 3: 実行時エラー: x"),
            ]
        );
    }
}
