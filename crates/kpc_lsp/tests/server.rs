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

#[test]
fn requests_wait_for_current_version() {
    let mut c = Client::start(
        Config {
            debounce: Duration::from_millis(200),
            ..Config::default()
        },
        json!({"capabilities": {}}),
    )
    .0;
    c.open("fn f() { }\n");
    c.diags();
    // 打った直後のリクエストは、その版の解析が終わるまで待って答える
    c.change(2, json!([{"text": "struct P { x: int }\nfn g() { }\n"}]));
    let syms = c.request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": URI}}),
    );
    let names: Vec<&str> = syms
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["P", "g"]);
    // 待っている間に版が進めば ContentModified
    c.change(3, json!([{"text": "fn h() { }\n"}]));
    let id = c.send_request(
        "textDocument/foldingRange",
        json!({"textDocument": {"uri": URI}}),
    );
    c.change(4, json!([{"text": "fn k() { }\n"}]));
    let r = c.wait_response(id);
    assert_eq!(r.error.unwrap().code, -32801);
    // 取り消し
    c.change(5, json!([{"text": "fn m() { }\n"}]));
    let id = c.send_request(
        "textDocument/foldingRange",
        json!({"textDocument": {"uri": URI}}),
    );
    c.notify("$/cancelRequest", json!({"id": c.next_id}));
    let r = c.wait_response(id);
    assert_eq!(r.error.unwrap().code, -32800);
    c.finish().unwrap();
}

#[test]
fn syntax_requests_and_capabilities() {
    let (mut c, r) = Client::start(fast(), json!({"capabilities": {}}));
    let caps = &r["capabilities"];
    assert_eq!(caps["documentSymbolProvider"], true);
    assert_eq!(caps["foldingRangeProvider"], true);
    assert_eq!(caps["selectionRangeProvider"], true);
    assert_eq!(caps["semanticTokensProvider"]["full"], true);
    assert!(
        caps["semanticTokensProvider"]["legend"]["tokenTypes"]
            .as_array()
            .unwrap()
            .contains(&json!("label"))
    );
    // 構文エラーのある版でも答える
    c.open("fn f() {\n    x = (\n}\n");
    c.diags();
    let t = c.request(
        "textDocument/semanticTokens/full",
        json!({"textDocument": {"uri": URI}}),
    );
    // fn・x の前の位置などを含む列（5 個ずつ）
    let data = t["data"].as_array().unwrap();
    assert!(!data.is_empty() && data.len() % 5 == 0);
    let f = c.request(
        "textDocument/foldingRange",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(f[0]["startLine"], 0);
    let s = c.request(
        "textDocument/selectionRange",
        json!({"textDocument": {"uri": URI}, "positions": [{"line": 1, "character": 4}]}),
    );
    assert_eq!(s[0]["range"]["start"], json!({"line": 1, "character": 4}));
    // 開いていない文書は InvalidParams
    let id = c.send_request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": "file:///w/other.kp"}}),
    );
    assert_eq!(c.wait_response(id).error.unwrap().code, -32602);
    c.finish().unwrap();
}

#[test]
fn reading_requests() {
    let (mut c, r) = Client::start(fast(), json!({"capabilities": {}}));
    let caps = &r["capabilities"];
    for k in [
        "hoverProvider",
        "definitionProvider",
        "typeDefinitionProvider",
        "referencesProvider",
        "documentHighlightProvider",
    ] {
        assert_eq!(caps[k], true, "{k}");
    }
    c.open("x = 1\nprint(x + 1)\n");
    c.diags();
    let pos = json!({"textDocument": {"uri": URI}, "position": {"line": 1, "character": 6}});
    let h = c.request("textDocument/hover", pos.clone());
    assert_eq!(h["contents"]["kind"], "markdown");
    assert!(h["contents"]["value"].as_str().unwrap().contains("x: int"));
    let d = c.request("textDocument/definition", pos.clone());
    assert_eq!(d[0]["range"]["start"], json!({"line": 0, "character": 0}));
    let mut p = pos.clone();
    p["context"] = json!({"includeDeclaration": true});
    let r = c.request("textDocument/references", p);
    assert_eq!(r.as_array().unwrap().len(), 2);
    let hl = c.request("textDocument/documentHighlight", pos);
    assert_eq!(hl[0]["kind"], 3);
    assert_eq!(hl[1]["kind"], 2);
    c.finish().unwrap();
}

/// 範囲 `(行, 列)-(行, 列)` を本文に置き換える変更。
fn edit(l0: u32, c0: u32, l1: u32, c1: u32, text: &str) -> Value {
    json!([{"range": {"start": {"line": l0, "character": c0}, "end": {"line": l1, "character": c1}}, "text": text}])
}

fn at(line: u32, character: u32) -> Value {
    json!({"textDocument": {"uri": URI}, "position": {"line": line, "character": character}})
}

#[test]
fn old_version_fallback() {
    let (mut c, _) = Client::start(fast(), json!({"capabilities": {}}));
    c.open("x = 1\nfn f(a) { a + 1 }\nprint(f(x))\n");
    assert!(codes(&c.diags()).is_empty());
    // 1 行目の頭に崩れた行を足す（構文エラー）。古い版の位置は 1 行ずれる
    c.change(2, edit(0, 0, 0, 0, "y = (\n"));
    assert!(codes(&c.diags())[0].starts_with('P'));
    // 4 行目の x の上でホバー・定義・参照
    let h = c.request("textDocument/hover", at(3, 8));
    assert!(
        h["contents"]["value"].as_str().unwrap().contains("x: int"),
        "{h}"
    );
    assert_eq!(h["range"]["start"], json!({"line": 3, "character": 8}));
    let d = c.request("textDocument/definition", at(3, 8));
    assert_eq!(d[0]["range"]["start"], json!({"line": 1, "character": 0}));
    let mut p = at(3, 8);
    p["context"] = json!({"includeDeclaration": true});
    let r = c.request("textDocument/references", p);
    assert_eq!(r.as_array().unwrap().len(), 2);
    // 型の定義・ハイライトも古い版で答える
    let hl = c.request("textDocument/documentHighlight", at(2, 10));
    assert_eq!(hl.as_array().unwrap().len(), 2);
    // 足した行の中は古い版に無いので答えない
    assert_eq!(c.request("textDocument/hover", at(0, 0)), Value::Null);
    // セマンティックトークン：古い版の名前の種類で x・f に色が付く
    let t = c.request(
        "textDocument/semanticTokens/full",
        json!({"textDocument": {"uri": URI}}),
    );
    let data: Vec<u64> = t["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    let legend_fn = 6; // TOKEN_TYPES の function
    assert!(data.chunks(5).any(|k| k[3] == legend_fn), "{data:?}");
    // 名前を書き換えた所は綴りが変わったので答えない（f → g）
    c.change(3, edit(2, 3, 2, 4, "g"));
    c.diags();
    assert_eq!(c.request("textDocument/hover", at(2, 3)), Value::Null);
    // 構文を直すと今の版で答える
    c.change(4, edit(0, 0, 1, 0, ""));
    assert!(codes(&c.diags())[0].starts_with("R0001"));
    let h = c.request("textDocument/hover", at(2, 6));
    assert!(
        h["contents"]["value"].as_str().unwrap().contains("fn f"),
        "{h}"
    );
    c.finish().unwrap();
}

#[test]
fn edit_log_cap_drops_old_versions() {
    let (mut c, _) = Client::start(fast(), json!({"capabilities": {}}));
    c.open("x = 1\nprint(x)\n");
    c.diags();
    // 構文エラーにしてから、3 行目に 1 文字ずつ 1,001 回打つ
    c.change(2, edit(2, 0, 2, 0, "y = ("));
    for i in 0..1001u32 {
        c.change(3 + i as i32, edit(2, 5 + i, 2, 5 + i, "1"));
    }
    let d = c.diags();
    assert_eq!(d["version"], 1003);
    // 編集が上限を超えたので古い版は捨てた：x の上でも答えない
    assert_eq!(c.request("textDocument/hover", at(1, 6)), Value::Null);
    // 構文が通れば持ち直す
    c.change(1004, edit(2, 0, 2, 1006, ""));
    c.diags();
    let h = c.request("textDocument/hover", at(1, 6));
    assert!(
        h["contents"]["value"].as_str().unwrap().contains("x: int"),
        "{h}"
    );
    c.finish().unwrap();
}

fn completion_labels(v: &Value) -> Vec<String> {
    v["items"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|i| i["label"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn completion_falls_back_to_old_version() {
    let (mut c, r) = Client::start(fast(), json!({"capabilities": {}}));
    assert_eq!(
        r["capabilities"]["completionProvider"]["triggerCharacters"],
        json!([".", ":", "@"])
    );
    c.open("struct P { x: int }\nfn f(a) { a }\np = P(1)\nprint(f(p.x))\n");
    assert!(codes(&c.diags()).is_empty());
    // 閉じ括弧を補っても直らない構文エラーを足し、最後の行で `p.` と打つ
    c.change(2, edit(0, 0, 0, 0, "z = )\n"));
    c.change(3, edit(5, 0, 5, 0, "print(p."));
    c.diags();
    let v = c.request("textDocument/completion", at(5, 8));
    assert_eq!(completion_labels(&v), ["x"]);
    // 名前の補完も古い版から（最上位の定義と組み込み）
    c.change(4, edit(5, 0, 5, 8, "pr"));
    c.diags();
    let v = completion_labels(&c.request("textDocument/completion", at(5, 2)));
    for l in ["p", "f", "P", "print"] {
        assert!(v.contains(&l.to_string()), "{l}: {v:?}");
    }
    c.finish().unwrap();
}

#[test]
fn signature_help_by_spelling_in_old_version() {
    let (mut c, r) = Client::start(fast(), json!({"capabilities": {}}));
    assert_eq!(
        r["capabilities"]["signatureHelpProvider"]["triggerCharacters"],
        json!(["(", ","])
    );
    c.open("fn f(a, k = 1) { a + k }\nprint(f(1))\n");
    c.diags();
    // 新しい行で `x = f(2, k = ` まで打つ（閉じ括弧を補っても構文が通らない）
    c.change(2, edit(2, 0, 2, 0, "x = f(2, k = "));
    c.diags();
    let h = c.request("textDocument/signatureHelp", at(2, 13));
    assert_eq!(
        h["signatures"][0]["label"],
        "fn f(a: int, k: int = 1) -> int"
    );
    assert_eq!(h["activeParameter"], 1);
    c.finish().unwrap();
}

#[test]
fn inlay_hints_skip_edited_lines_in_old_version() {
    let (mut c, _) = Client::start(fast(), json!({"capabilities": {}}));
    c.open("x = 1\ny = 0.5\nprint(x, y)\n");
    c.diags();
    let all = json!({"textDocument": {"uri": URI}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}}});
    let h = c.request("textDocument/inlayHint", all.clone());
    let lines: Vec<u64> = h
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["position"]["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [0, 1]);
    // 2 行目を構文エラーにする：古い版で答え、編集した 2 行目には出さない
    c.change(2, edit(1, 7, 1, 7, " +"));
    c.diags();
    let h = c.request("textDocument/inlayHint", all);
    let got: Vec<(u64, String)> = h
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["position"]["line"].as_u64().unwrap(),
                x["label"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(got, [(0, ": int".to_string())]);
    c.finish().unwrap();
}
