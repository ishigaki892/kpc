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

    /// リクエストを送り、返事が来るまでに届いた通知も返す。
    fn request_collect(&mut self, method: &str, params: Value) -> (Response, Vec<Notification>) {
        let id = self.send_request(method, params);
        let mut ns = Vec::new();
        loop {
            match self.recv() {
                Message::Response(r) if r.id == id => return (r, ns),
                Message::Notification(n) => ns.push(n),
                _ => {}
            }
        }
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
    // 待っている間に版が進めば、読むだけのものは新しい版で答え、名前の変更は ContentModified
    c.change(3, json!([{"text": "fn h() { }\n"}]));
    let id = c.send_request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": URI}}),
    );
    let rn = c.send_request(
        "textDocument/rename",
        json!({"textDocument": {"uri": URI}, "position": {"line": 0, "character": 3}, "newName": "z"}),
    );
    c.change(4, json!([{"text": "fn k() { }\n"}]));
    // 名前の変更は didChange の時点ですぐ断るので、先に届く
    let r = c.wait_response(rn);
    assert_eq!(r.error.unwrap().code, -32801);
    let r = c.wait_response(id);
    assert_eq!(r.result.unwrap()[0]["name"], "k");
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
    assert_eq!(caps["documentFormattingProvider"], true);
    assert_eq!(caps["documentRangeFormattingProvider"], true);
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
    // 整形：構文エラーのある版では空、直せば編集を返す
    let opts = json!({"tabSize": 2, "insertSpaces": true});
    let fmt = json!({"textDocument": {"uri": URI}, "options": opts});
    assert_eq!(c.request("textDocument/formatting", fmt.clone()), json!([]));
    c.change(2, json!([{"text": "a=1\nb=2\n"}]));
    let edit = |l: u32, t: &str| json!({"range": {"start": {"line": l, "character": 0}, "end": {"line": l + 1, "character": 0}}, "newText": t});
    assert_eq!(
        c.request("textDocument/formatting", fmt),
        json!([edit(0, "a = 1\n"), edit(1, "b = 2\n")])
    );
    let r = c.request(
        "textDocument/rangeFormatting",
        json!({"textDocument": {"uri": URI}, "options": opts, "range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 3}}}),
    );
    assert_eq!(r, json!([edit(1, "b = 2\n")]));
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
    // 混んでいると送り終わる前に待ち時間が切れ、途中の版の診断が先に届くことがある
    let mut d = c.diags();
    while d["version"].as_i64().unwrap() < 1003 {
        d = c.diags();
    }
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

// ---- 競プロ用のコマンド（7.12） ----

use kpc_lsp::Driver;
use kpc_lsp::driver::{Converted, Progress, RunFailure, SampleOutcome, Tools, Verdict};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// 偽のドライバ：本文に `ERR` があれば変換に失敗し、sample 1 だけを動かす依頼は止められるまで待つ。
#[derive(Default)]
struct Fake {
    tools: Mutex<Vec<Tools>>,
}

impl Driver for Fake {
    fn convert(&self, text: &[u8], submit: bool) -> Converted {
        if String::from_utf8_lossy(text).contains("ERR") {
            return Converted::Failed {
                diagnostics: "main.kp:1:1: エラー[R0001]: ...\n".into(),
            };
        }
        let mode = if submit { "submit" } else { "debug" };
        Converted::Ok {
            cpp: format!("// {mode} {}\n", text.len()),
            warnings: String::new(),
        }
    }

    fn run_samples(
        &self,
        _text: &[u8],
        number: Option<usize>,
        tools: &Tools,
        _dir: &std::path::Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Vec<SampleOutcome>, RunFailure> {
        self.tools.lock().unwrap().push(tools.clone());
        progress(Progress::Compiling);
        if number == Some(1) {
            while !cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(2));
            }
            return Err(RunFailure::Cancelled);
        }
        if number == Some(9) {
            return Err(RunFailure::NoSuchSample(9));
        }
        let s = |n: usize, verdict: Verdict, stderr: &str| SampleOutcome {
            number: n,
            verdict,
            input: format!("{n}\n"),
            expected: format!("{n}\n"),
            actual: format!("{n}\n"),
            stderr: stderr.into(),
        };
        progress(Progress::Ran { done: 1, total: 2 });
        progress(Progress::Ran { done: 2, total: 2 });
        Ok(vec![
            s(1, Verdict::Ok, ""),
            s(
                2,
                Verdict::RuntimeError,
                "main.kp:2:7: 実行時エラー[X0001]: 添字 5 が範囲外です (len = 3)\n",
            ),
        ])
    }

    fn run_no_input(
        &self,
        _text: &[u8],
        tools: &Tools,
        _dir: &std::path::Path,
        _cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<SampleOutcome, RunFailure> {
        self.tools.lock().unwrap().push(tools.clone());
        progress(Progress::Compiling);
        Ok(SampleOutcome {
            number: 0,
            verdict: Verdict::RuntimeError,
            input: String::new(),
            expected: String::new(),
            actual: "out\n".into(),
            stderr: "main.kp:2:7: 実行時エラー[X0014]: 入力の終わりに達しました\n".into(),
        })
    }
}

const PROGRAM: &str =
    "read n: int\nprint(n)\nsample \"1\\n\" -> \"1\\n\"\nsample \"2\\n\" -> \"2\\n\"\n";

fn with_fake(init: Value) -> (Client, Value, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    let cfg = Config {
        driver: Some(fake.clone()),
        ..fast()
    };
    let (c, r) = Client::start(cfg, init);
    (c, r, fake)
}

fn command(cmd: &str, args: Value) -> Value {
    json!({"command": cmd, "arguments": args})
}

#[test]
fn commands_convert_run_and_lenses() {
    let init = json!({"capabilities": {}, "initializationOptions": {"kpc": {"gxx": "g++-x", "sanitize": false}}});
    let (mut c, r, fake) = with_fake(init);
    assert_eq!(
        r["capabilities"]["executeCommandProvider"]["commands"],
        json!([
            "kpc.showCpp",
            "kpc.copySubmit",
            "kpc.runSamples",
            "kpc.runNoInput"
        ])
    );
    c.open(PROGRAM);
    c.diags();
    // codeLens
    let lenses = c.request(
        "textDocument/codeLens",
        json!({"textDocument": {"uri": URI}}),
    );
    let got: Vec<(String, u64, Value)> = lenses
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["command"]["title"].as_str().unwrap().to_string(),
                l["range"]["start"]["line"].as_u64().unwrap(),
                l["command"]["arguments"].clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("▶ すべての sample".to_string(), 0, json!([URI])),
            ("▶ 入力無しで実行".to_string(), 0, json!([URI])),
            ("C++ を表示".to_string(), 0, json!([URI, "debug"])),
            ("▶ 実行".to_string(), 2, json!([URI, 1])),
            ("▶ 実行".to_string(), 3, json!([URI, 2])),
        ]
    );
    // 変換
    let n = PROGRAM.len();
    let v = c.request(
        "workspace/executeCommand",
        command("kpc.showCpp", json!([URI, "debug"])),
    );
    assert_eq!(
        v,
        json!({"ok": true, "cpp": format!("// debug {n}\n"), "warnings": ""})
    );
    let v = c.request(
        "workspace/executeCommand",
        command("kpc.showCpp", json!([URI, "submit"])),
    );
    assert_eq!(v["cpp"], format!("// submit {n}\n"));
    let v = c.request(
        "workspace/executeCommand",
        command("kpc.copySubmit", json!([URI])),
    );
    assert_eq!(v["cpp"], format!("// submit {n}\n"));
    // sample の実行：進み具合・まとめ・実行時エラーの診断
    let mut p = command("kpc.runSamples", json!([URI]));
    p["workDoneToken"] = json!("t1");
    let (resp, ns) = c.request_collect("workspace/executeCommand", p);
    let v = resp.result.unwrap();
    assert_eq!(
        (v["ok"].clone(), v["passed"].clone(), v["total"].clone()),
        (json!(false), json!(1), json!(2))
    );
    assert_eq!(v["samples"][1]["verdict"], "runtimeError");
    assert_eq!(
        v["samples"][1]["runtimeError"],
        json!({"line": 2, "column": 7, "code": "X0001", "message": "添字 5 が範囲外です (len = 3)"})
    );
    let kinds: Vec<String> = ns
        .iter()
        .filter(|n| n.method == "$/progress")
        .map(|n| n.params["value"]["kind"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(kinds, ["begin", "report", "report", "report", "end"]);
    let shown: Vec<&Notification> = ns
        .iter()
        .filter(|n| n.method == "window/showMessage")
        .collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        shown[0].params["message"],
        "sample 1 / 2 通過（sample 2: 実行時エラー）"
    );
    let pd = ns
        .iter()
        .find(|n| n.method == "textDocument/publishDiagnostics")
        .expect("実行時エラーの診断");
    let d = &pd.params["diagnostics"][0];
    assert_eq!(d["source"], "kpc test");
    assert_eq!(
        d["message"],
        "sample 2: 実行時エラー: 添字 5 が範囲外です (len = 3)"
    );
    assert_eq!(d["code"], "X0001");
    assert_eq!(
        d["range"],
        json!({"start": {"line": 1, "character": 6}, "end": {"line": 1, "character": 7}})
    );
    assert_eq!(pd.params["version"], 1);
    assert_eq!(
        fake.tools.lock().unwrap()[0],
        Tools {
            gxx: Some("g++-x".into()),
            acl_dir: None,
            sanitize: false
        }
    );
    // 設定の変更は次の実行から
    c.notify(
        "workspace/didChangeConfiguration",
        json!({"settings": {"kpc": {"sanitize": true, "aclDir": "/acl"}}}),
    );
    c.request(
        "workspace/executeCommand",
        command("kpc.runSamples", json!([URI, 2])),
    );
    let t = fake.tools.lock().unwrap()[1].clone();
    assert!(t.sanitize && t.acl_dir.as_deref() == Some("/acl"));
    // 入力無しで実行：出力と実行時エラーの診断
    let (resp, ns) = c.request_collect(
        "workspace/executeCommand",
        command("kpc.runNoInput", json!([URI])),
    );
    let v = resp.result.unwrap();
    assert_eq!(
        (v["ok"].clone(), v["verdict"].clone(), v["stdout"].clone()),
        (json!(false), json!("runtimeError"), json!("out\n"))
    );
    let shown = ns
        .iter()
        .find(|n| n.method == "window/showMessage")
        .unwrap();
    assert_eq!(shown.params["message"], "入力無しで実行: 実行時エラー");
    let pd = ns
        .iter()
        .find(|n| n.method == "textDocument/publishDiagnostics")
        .expect("実行時エラーの診断");
    assert_eq!(
        pd.params["diagnostics"][0]["message"],
        "入力無しの実行: 実行時エラー: 入力の終わりに達しました"
    );
    // 編集すると実行時エラーの診断は次の解析の結果と一緒に消える
    c.change(2, edit(1, 0, 1, 0, " "));
    let d = c.diags();
    assert_eq!(d["diagnostics"], json!([]));
    assert_eq!(d["version"], 2);
    c.finish().unwrap();
}

#[test]
fn commands_cancel_and_refuse() {
    let (mut c, _, _) = with_fake(json!({"capabilities": {}}));
    c.open(PROGRAM);
    c.diags();
    // 新しい実行が来たら前の実行は RequestCancelled
    let a = c.send_request(
        "workspace/executeCommand",
        command("kpc.runSamples", json!([URI, 1])),
    );
    let b = c.send_request(
        "workspace/executeCommand",
        command("kpc.runSamples", json!([URI, 2])),
    );
    let ra = c.wait_response(a);
    assert_eq!(ra.error.unwrap().code, -32800);
    let rb = c.wait_response(b);
    assert_eq!(rb.result.unwrap()["total"], 2);
    // $/cancelRequest
    let a = c.send_request(
        "workspace/executeCommand",
        command("kpc.runSamples", json!([URI, 1])),
    );
    c.notify(
        "$/cancelRequest",
        json!({"id": a.to_string().trim_matches('"').parse::<i32>().unwrap()}),
    );
    assert_eq!(c.wait_response(a).error.unwrap().code, -32800);
    // 無い sample の番号・知らないコマンド・開いていない文書
    let x = c.send_request(
        "workspace/executeCommand",
        command("kpc.runSamples", json!([URI, 9])),
    );
    let e = c.wait_response(x).error.unwrap();
    assert_eq!((e.code, e.message.as_str()), (-32803, "sample 9 が無い"));
    let x = c.send_request(
        "workspace/executeCommand",
        command("kpc.nope", json!([URI])),
    );
    assert_eq!(c.wait_response(x).error.unwrap().code, -32602);
    let x = c.send_request(
        "workspace/executeCommand",
        command("kpc.showCpp", json!(["file:///other.kp"])),
    );
    assert_eq!(c.wait_response(x).error.unwrap().code, -32602);
    // 変換のエラー
    c.change(2, edit(0, 0, 0, 0, "ERR\n"));
    c.diags();
    let v = c.request(
        "workspace/executeCommand",
        command("kpc.showCpp", json!([URI])),
    );
    assert_eq!(v["ok"], false);
    // エラーがあると codeLens は出ない
    let lenses = c.request(
        "textDocument/codeLens",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(lenses, json!([]));
    // 実行中に閉じると止める
    c.change(3, edit(0, 0, 1, 0, ""));
    c.diags();
    let a = c.send_request(
        "workspace/executeCommand",
        command("kpc.runSamples", json!([URI, 1])),
    );
    c.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(c.wait_response(a).error.unwrap().code, -32800);
    c.finish().unwrap();
}

#[test]
fn commands_without_driver_are_refused() {
    let mut c = Client::default();
    c.open(PROGRAM);
    c.diags();
    let x = c.send_request(
        "workspace/executeCommand",
        command("kpc.showCpp", json!([URI])),
    );
    assert_eq!(c.wait_response(x).error.unwrap().code, -32803);
    c.finish().unwrap();
}

#[test]
fn panic_answers_from_old_version() {
    let mut c = Client::start(
        Config {
            analyze: panicking,
            ..fast()
        },
        json!({"capabilities": {}}),
    )
    .0;
    c.open("x = 1\nprint(x)\n");
    c.diags();
    // 先頭に `// PANIC` を足した版の解析が止まる。待っていたホバーは古い版で、
    // アウトライン（今の版のスナップショットが要る）は null で答える
    c.change(2, edit(0, 0, 0, 0, "// PANIC\n"));
    let h = c.send_request("textDocument/hover", at(2, 6));
    let o = c.send_request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": URI}}),
    );
    let h = c.wait_response(h).result.unwrap();
    assert!(
        h["contents"]["value"].as_str().unwrap().contains("x: int"),
        "{h}"
    );
    let o = c.wait_response(o);
    assert!(o.error.is_none());
    assert_eq!(o.result, Some(Value::Null));
    c.finish().unwrap();
}
