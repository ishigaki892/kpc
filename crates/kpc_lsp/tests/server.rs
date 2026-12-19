//! 主ループのテスト（LSP 9 章）。メモリ上の接続でサーバーを動かす。

use kpc_lsp::analysis::{Snapshot, analyze};
use kpc_lsp::line_index::Encoding;
use kpc_lsp::{Config, serve};
use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use serde_json::{Value, json};
use std::thread::JoinHandle;
use std::time::Duration;

type ServeResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

struct Client {
    conn: Connection,
    server: Option<JoinHandle<ServeResult>>,
    next_id: i32,
}

const URI: &str = "file:///w/main.kp";

impl Client {
    fn start(cfg: Config, init: Value) -> (Client, Value) {
        let (server_conn, conn) = Connection::memory();
        let server = std::thread::spawn(move || serve(server_conn, cfg));
        let mut c = Client {
            conn,
            server: Some(server),
            next_id: 0,
        };
        let r = c.request("initialize", init);
        c.notify("initialized", json!({}));
        (c, r)
    }

    fn default() -> Client {
        Client::start(fast(), json!({"capabilities": {}})).0
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send_request(method, params);
        let resp = self.wait_response(id);
        assert!(resp.error.is_none(), "{method}: {:?}", resp.error);
        resp.result.unwrap_or(Value::Null)
    }

    fn send_request(&mut self, method: &str, params: Value) -> RequestId {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.conn
            .sender
            .send(Message::Request(Request::new(
                id.clone(),
                method.to_string(),
                params,
            )))
            .unwrap();
        id
    }

    fn wait_response(&mut self, id: RequestId) -> Response {
        loop {
            match self.recv() {
                Message::Response(r) if r.id == id => return r,
                _ => {}
            }
        }
    }

    fn notify(&self, method: &str, params: Value) {
        self.conn
            .sender
            .send(Message::Notification(Notification::new(
                method.to_string(),
                params,
            )))
            .unwrap();
    }

    fn recv(&self) -> Message {
        self.conn
            .receiver
            .recv_timeout(Duration::from_secs(20))
            .expect("サーバーから返事が無い")
    }

    /// 次の通知 `method` の params を待つ（ほかの通知は捨てる）。
    fn wait_notification(&self, method: &str) -> Value {
        loop {
            if let Message::Notification(n) = self.recv()
                && n.method == method
            {
                return n.params;
            }
        }
    }

    fn open(&self, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": URI, "languageId": "kp", "version": 1, "text": text}}),
        );
    }

    fn change(&self, version: i32, changes: Value) {
        self.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": URI, "version": version}, "contentChanges": changes}),
        );
    }

    fn diags(&self) -> Value {
        self.wait_notification("textDocument/publishDiagnostics")
    }

    fn finish(mut self) -> ServeResult {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.take().unwrap().join().unwrap()
    }
}

fn fast() -> Config {
    Config {
        debounce: Duration::from_millis(20),
        ..Config::default()
    }
}

fn codes(d: &Value) -> Vec<String> {
    d["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            format!(
                "{}@{}:{}",
                x["code"].as_str().unwrap(),
                x["range"]["start"]["line"],
                x["range"]["start"]["character"]
            )
        })
        .collect()
}

#[test]
fn diagnostics_follow_edits() {
    let c = Client::default();
    c.open("x = 1\nprint(y)\n");
    let d = c.diags();
    assert_eq!(d["version"], 1);
    assert_eq!(d["uri"], URI);
    assert_eq!(codes(&d), vec!["R0001@1:6"]);
    // 差分の同期：y を x に直す
    c.change(
        2,
        json!([{"range": {"start": {"line": 1, "character": 6}, "end": {"line": 1, "character": 7}}, "text": "x"}]),
    );
    let d = c.diags();
    assert_eq!(d["version"], 2);
    assert_eq!(codes(&d), Vec::<String>::new());
    // 構文エラーがあると名前解決以降の診断は出ない（kpc build と同じ）
    c.change(3, json!([{"text": "x = (1\nprint(y)\n"}]));
    let d = c.diags();
    assert_eq!(d["version"], 3);
    assert!(
        codes(&d)
            .iter()
            .all(|s| s.starts_with('P') || s.starts_with('L')),
        "{d}"
    );
    // 閉じたら空の列
    c.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": URI}}),
    );
    let d = c.diags();
    assert_eq!(codes(&d), Vec::<String>::new());
    c.finish().unwrap();
}

#[test]
fn only_latest_version_is_published() {
    let c = Client::start(
        Config {
            debounce: Duration::from_millis(100),
            ..Config::default()
        },
        json!({"capabilities": {}}),
    )
    .0;
    c.open("print(a)\n");
    assert_eq!(c.diags()["version"], 1);
    // 待ち時間の中で続けて打つ：途中の版は解析しない
    for v in 2..=6 {
        c.change(v, json!([{"text": format!("print(a{v})\n")}]));
    }
    let d = c.diags();
    assert_eq!(d["version"], 6);
    assert_eq!(
        d["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .lines()
            .next(),
        Some("`a6` が見つからない")
    );
    c.finish().unwrap();
}

fn panicking(text: &[u8], v: i32, enc: Encoding) -> Snapshot {
    if text.starts_with(b"// PANIC") {
        panic!("わざと止めた");
    }
    analyze(text, v, enc)
}

#[test]
fn panic_is_reported_and_server_survives() {
    let c = Client::start(
        Config {
            analyze: panicking,
            ..fast()
        },
        json!({"capabilities": {}}),
    )
    .0;
    c.open("// PANIC\nx = 1\n");
    let m = c.wait_notification("window/showMessage");
    assert_eq!(m["type"], 1);
    assert!(
        m["message"]
            .as_str()
            .unwrap()
            .contains("変換器のバグ（解析中に止まった）")
    );
    let l = c.wait_notification("window/logMessage");
    let l = l["message"].as_str().unwrap();
    assert!(
        l.contains("わざと止めた") && l.contains("再現用の本文"),
        "{l}"
    );
    // 次の版は普通に解析する
    c.change(2, json!([{"text": "print(q)\n"}]));
    assert_eq!(codes(&c.diags()), vec!["R0001@0:6"]);
    c.finish().unwrap();
}

fn hanging(text: &[u8], v: i32, enc: Encoding) -> Snapshot {
    if text.starts_with(b"// HANG") {
        std::thread::sleep(Duration::from_secs(3));
    }
    analyze(text, v, enc)
}

#[test]
fn timeout_restarts_analysis() {
    let c = Client::start(
        Config {
            analyze: hanging,
            timeout: Duration::from_millis(300),
            ..fast()
        },
        json!({"capabilities": {}}),
    )
    .0;
    c.open("// HANG\nx = 1\n");
    let m = c.wait_notification("window/showMessage");
    assert!(
        m["message"].as_str().unwrap().contains("秒で終わらない"),
        "{m}"
    );
    // 作り直した解析スレッドで次の版を解析する（止まったスレッドの結果は待たない）
    c.change(2, json!([{"text": "print(w)\n"}]));
    let d = c.diags();
    assert_eq!(d["version"], 2);
    assert_eq!(codes(&d), vec!["R0001@0:6"]);
    c.finish().unwrap();
}

#[test]
fn shutdown_while_analyzing() {
    let c = Client::start(
        Config {
            analyze: hanging,
            ..fast()
        },
        json!({"capabilities": {}}),
    )
    .0;
    // 解析を待っている間も shutdown を読める
    c.open("// HANG\nx = 1\n");
    std::thread::sleep(Duration::from_millis(100));
    let start = std::time::Instant::now();
    c.finish().unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn requests_after_shutdown_and_exit_without_shutdown() {
    let mut c = Client::default();
    c.request("shutdown", Value::Null);
    let id = c.send_request("textDocument/hover", json!({}));
    let r = c.wait_response(id);
    assert_eq!(
        r.error.unwrap().code,
        lsp_server::ErrorCode::InvalidRequest as i32
    );
    c.notify("exit", Value::Null);
    assert!(c.server.take().unwrap().join().unwrap().is_ok());

    let mut c = Client::default();
    c.notify("exit", Value::Null);
    assert!(c.server.take().unwrap().join().unwrap().is_err());
}

#[test]
fn position_encoding_negotiation() {
    let (c, r) = Client::start(fast(), json!({"capabilities": {}}));
    assert_eq!(r["capabilities"]["positionEncoding"], "utf-16");
    assert_eq!(r["capabilities"]["textDocumentSync"]["change"], 2);
    // UTF-16：文字列の中の「あ」は 1 単位
    c.open("s = \"あ\"\nprint(zz)\n");
    assert_eq!(codes(&c.diags()), vec!["R0001@1:6"]);
    c.change(
        2,
        json!([{"range": {"start": {"line": 0, "character": 5}, "end": {"line": 0, "character": 6}}, "text": "い"}]),
    );
    c.change(3, json!([{"range": {"start": {"line": 1, "character": 6}, "end": {"line": 1, "character": 8}}, "text": "s"}]));
    assert_eq!(codes(&c.diags()), Vec::<String>::new());
    c.finish().unwrap();

    let (c, r) = Client::start(
        fast(),
        json!({"capabilities": {"general": {"positionEncodings": ["utf-8", "utf-16"]}}}),
    );
    assert_eq!(r["capabilities"]["positionEncoding"], "utf-8");
    // UTF-8：「あ」は 3 単位
    c.open("s = \"あ\" + q\n");
    assert_eq!(codes(&c.diags()), vec!["R0001@0:12"]);
    c.finish().unwrap();
}
