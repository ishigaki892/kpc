//! 言語サーバーの通しテスト（LSP 9 章）：`kpc build` との診断の一致と、`kpc lsp` を子プロセスで
//! 動かすプロトコルの通し。

use kpc_base::SourceFile;
use kpc_lsp::analysis::analyze;
use kpc_lsp::line_index::Encoding;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn programs() -> Vec<PathBuf> {
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        let mut es: Vec<PathBuf> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        es.sort();
        for p in es {
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|e| e == "kp") {
                out.push(p);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs");
    let mut v = Vec::new();
    walk(&root, &mut v);
    v
}

/// 誤りを含む入力（各段階で止まるもの・警告だけのもの）。
const ERRORS: &[&str] = &[
    "x = (1\nprint(x)\n",
    "s = \"abc\nx = 1\n",
    "x = 1 +\n",
    "print(z)\n",
    "fn f() { x = 2 }\nx = 1\n",
    "x: int = 0.5\n",
    "a = []\nprint(len(a))\n",
    "fn f(x) { x }\nprint(1)\n",
    "if 1 { }\n",
    "y = match 3 { 0 => 1 }\n",
    "m = map[]\nx = m[1]\n",
    "s = \"あいう\"\nprint(s + q)\n",
    "x = 1\r\ny = 1.0e400\r\n",
];

/// `kpc build` と LSP の解析が同じ診断を同じ順で出す（LSP 1 章の方針 1）。
#[test]
fn diagnostics_match_build() {
    let mut inputs: Vec<(String, Vec<u8>)> = ERRORS
        .iter()
        .enumerate()
        .map(|(i, s)| (format!("ERRORS[{i}]"), s.as_bytes().to_vec()))
        .collect();
    for p in programs() {
        inputs.push((p.display().to_string(), std::fs::read(&p).unwrap()));
    }
    for (name, text) in inputs {
        let opts = kpc::Options {
            mode: kpc::Mode::Debug,
            root: kpc::RootKind::Top,
            line_directives: true,
            profile: false,
            trace: false,
            src_name: "main.kp".into(),
            out_name: "main.cpp".into(),
        };
        let build = kpc::convert(&text, &opts).diagnostics;
        let snap = analyze(&text, 1, Encoding::Utf16);
        let src = SourceFile::new("main.kp", text.clone());
        let lsp: Vec<String> = snap.diags.iter().map(|d| d.render(&src)).collect();
        assert_eq!(lsp.join("\n"), build, "{name}");
        // 2 回作っても同じ（決定性）
        let again = analyze(&text, 1, Encoding::Utf16);
        let a: Vec<String> = again.diags.iter().map(|d| d.render(&src)).collect();
        assert_eq!(a, lsp, "{name}");
    }
}

// ---------------------------------------------------------------------------
// kpc lsp を子プロセスで動かす

struct Proc {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    rx: mpsc::Receiver<Value>,
}

fn frame(v: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(v).unwrap();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend(body);
    out
}

impl Proc {
    fn start() -> Proc {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kpc"))
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            loop {
                let mut len = 0usize;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(v) = line.strip_prefix("Content-Length: ") {
                        len = v.parse().unwrap();
                    }
                }
                let mut body = vec![0u8; len];
                if r.read_exact(&mut body).is_err() {
                    return;
                }
                if tx.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        Proc { child, stdin, rx }
    }

    fn send(&mut self, v: Value) {
        self.stdin.write_all(&frame(&v)).unwrap();
        self.stdin.flush().unwrap();
    }

    fn wait(&self, pred: impl Fn(&Value) -> bool) -> Value {
        loop {
            let v = self
                .rx
                .recv_timeout(Duration::from_secs(20))
                .expect("kpc lsp から返事が無い");
            if pred(&v) {
                return v;
            }
        }
    }
}

const URI: &str = "file:///w/main.kp";

#[test]
fn protocol_over_stdio() {
    let mut p = Proc::start();
    p.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}),
    );
    let r = p.wait(|v| v["id"] == 1);
    assert_eq!(r["result"]["serverInfo"]["name"], "kpc");
    p.send(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
    // 日本語の入った行と単独の \r の後の行で位置がずれない
    // （単独の \r は字句解析では空白なので、式の途中に置く。LSP では行の区切り）
    let text = "s = \"日本語\"\nprint(\"語\" + s +\r q)\n";
    p.send(json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": {"textDocument": {"uri": URI, "languageId": "kp", "version": 1, "text": text}}}));
    let d = p.wait(|v| v["method"] == "textDocument/publishDiagnostics");
    assert_eq!(d["params"]["version"], 1);
    let diag = &d["params"]["diagnostics"][0];
    assert_eq!(diag["code"], "R0001");
    assert_eq!(diag["range"]["start"], json!({"line": 2, "character": 1}));
    // 解析を待っている間に didChange・$/cancelRequest・shutdown が続けて届く
    p.send(json!({"jsonrpc": "2.0", "method": "textDocument/didChange",
        "params": {"textDocument": {"uri": URI, "version": 2},
                   "contentChanges": [{"text": "print(1)\n"}]}}));
    p.send(json!({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": 99}}));
    p.send(json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null}));
    let r = p.wait(|v| v["id"] == 2);
    assert!(r.get("error").is_none(), "{r}");
    p.send(json!({"jsonrpc": "2.0", "method": "exit", "params": null}));
    let st = p.child.wait().unwrap();
    assert!(st.success(), "{st}");
}

/// `kpc lsp` が変換の関数を渡している（LSP 7.12）：`kpc.showCpp` と `kpc.copySubmit`。
#[test]
fn commands_over_stdio() {
    let mut p = Proc::start();
    p.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}),
    );
    p.wait(|v| v["id"] == 1);
    p.send(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
    let text = "read n: int\nprint(n * 2)\nsample \"3\\n\" -> \"6\\n\"\n";
    p.send(json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": {"textDocument": {"uri": URI, "languageId": "kp", "version": 1, "text": text}}}));
    p.send(
        json!({"jsonrpc": "2.0", "id": 2, "method": "workspace/executeCommand",
        "params": {"command": "kpc.showCpp", "arguments": [URI, "debug"]}}),
    );
    let r = p.wait(|v| v["id"] == 2);
    assert_eq!(r["result"]["ok"], true, "{r}");
    assert!(
        r["result"]["cpp"]
            .as_str()
            .unwrap()
            .contains("#line 1 \"main.kp\"")
    );
    p.send(
        json!({"jsonrpc": "2.0", "id": 3, "method": "workspace/executeCommand",
        "params": {"command": "kpc.copySubmit", "arguments": [URI]}}),
    );
    let r = p.wait(|v| v["id"] == 3);
    let cpp = r["result"]["cpp"].as_str().unwrap();
    assert!(cpp.contains("int main()") && !cpp.contains("#line"));
    p.send(json!({"jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": null}));
    p.wait(|v| v["id"] == 4);
    p.send(json!({"jsonrpc": "2.0", "method": "exit", "params": null}));
    assert!(p.child.wait().unwrap().success());
}
