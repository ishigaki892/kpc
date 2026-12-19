//! 主スレッドのループと解析スレッド（LSP 3 章・4.4・4.5）。
//!
//! 主スレッドは解析をせず、クライアントのメッセージ・解析スレッドの結果・待ち時間の満了を
//! `select!` でまとめて受ける。解析スレッドは版ごとにスナップショットを作り、取り出したときに
//! 版がもう古ければ飛ばす。

use crate::analysis::{self, Snapshot};
use crate::line_index::{Encoding, LineIndex};
use crate::requests::{self, ClientCaps, Views};
use crate::shift::{Edit, EditLog, MAX_EDITS, View};
use crossbeam_channel::{Receiver, Sender, never, select};
use kpc_base::Span;
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, Response};
use lsp_types as lt;
use lsp_types::notification::Notification as _;
use std::collections::{BTreeMap, HashMap};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 解析の関数（テストではパニック・止まらない解析に差し替える）。
pub type AnalyzeFn = fn(&[u8], i32, Encoding) -> Snapshot;

/// 主ループの設定（LSP 11 章の 5：待ち時間 150 ms、時間切れ 10 秒）。
#[derive(Clone)]
pub struct Config {
    pub analyze: AnalyzeFn,
    /// 編集から解析を始めるまでの待ち時間。
    pub debounce: Duration,
    /// これを過ぎても解析が終わらなければ変換器のバグとして知らせる。
    pub timeout: Duration,
    /// 解析スレッドのスタックの大きさ（`kpc build` と同じく深い木に備える）。
    pub stack_size: usize,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            analyze: analysis::analyze,
            debounce: Duration::from_millis(150),
            timeout: Duration::from_secs(10),
            stack_size: 256 << 20,
        }
    }
}

type Error = Box<dyn std::error::Error + Send + Sync>;

/// 標準入出力で動かす（`kpc lsp`）。
pub fn run_stdio() -> Result<(), Error> {
    let (conn, io) = Connection::stdio();
    serve(conn, Config::default())?;
    io.join()?;
    Ok(())
}

/// `initialize` から `exit` までを扱う。`exit` の前に `shutdown` が無ければ Err。
pub fn serve(conn: Connection, cfg: Config) -> Result<(), Error> {
    let (id, params) = conn.initialize_start()?;
    let init: lt::InitializeParams = serde_json::from_value(params)?;
    let utf8 = init
        .capabilities
        .general
        .as_ref()
        .and_then(|g| g.position_encodings.as_ref())
        .is_some_and(|v| v.contains(&lt::PositionEncodingKind::UTF8));
    let enc = if utf8 {
        Encoding::Utf8
    } else {
        Encoding::Utf16
    };
    let client = ClientCaps::from_init(&init);
    let mut caps = lt::ServerCapabilities {
        position_encoding: Some(if utf8 {
            lt::PositionEncodingKind::UTF8
        } else {
            lt::PositionEncodingKind::UTF16
        }),
        text_document_sync: Some(lt::TextDocumentSyncCapability::Options(
            lt::TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(lt::TextDocumentSyncKind::INCREMENTAL),
                ..Default::default()
            },
        )),
        ..Default::default()
    };
    requests::capabilities(&mut caps);
    let result = lt::InitializeResult {
        capabilities: caps,
        server_info: Some(lt::ServerInfo {
            name: "kpc".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
        }),
    };
    conn.initialize_finish(id, serde_json::to_value(result)?)?;
    Server::new(conn, cfg, enc, client).main_loop()
}

/// 開いている文書（LSP 4.1）。
struct Doc {
    uri: lt::Uri,
    text: Vec<u8>,
    version: i32,
    index: LineIndex,
    /// 最後に作れたスナップショット。
    snapshot: Option<Arc<Snapshot>>,
    /// 構文エラーの無かった最後の版（4.1）。
    last_hir: Option<Arc<Snapshot>>,
    /// 名前解決のエラーの無かった最後の版（4.1）。
    last_typed: Option<Arc<Snapshot>>,
    /// 編集の列（4.1）。`last_hir`・`last_typed` の版より後の編集だけを持つ。
    edits: EditLog,
    /// 解析を始める時刻（待ち時間の満了）。
    due: Option<Instant>,
    /// 時間切れになった版。次に編集されるまで解析しない。
    stuck: Option<i32>,
}

impl Doc {
    /// 答えるときに見るスナップショットの組（4.3）。`cur` は今の版のスナップショット。
    fn views<'a>(&'a self, cur: &'a Snapshot) -> Views<'a> {
        let old = |s: &'a Option<Arc<Snapshot>>| {
            let s = s.as_ref()?;
            Some(View::new(s, self.edits.after(s.version)?, &self.index))
        };
        Views {
            cur,
            names: if cur.names.is_some() {
                Some(View::current(cur))
            } else {
                old(&self.last_hir)
            },
            typed: if cur.front.typed.is_some() {
                Some(View::current(cur))
            } else {
                old(&self.last_typed)
            },
        }
    }

    /// 編集の列を縮める（4.1）。2 つのスナップショットの版のうち小さい方を m として、
    /// m 以下の編集を捨てる。列が上限を超えたら版 m を指すスナップショットを捨てて縮め直す。
    /// どちらも無いときは、届いた最後の版（これより古い版は後から届かない）まで捨てる。
    fn trim_edits(&mut self) {
        loop {
            let m = [&self.last_hir, &self.last_typed]
                .iter()
                .filter_map(|s| s.as_ref().map(|s| s.version))
                .min();
            let Some(m) = m else {
                if let Some(s) = &self.snapshot {
                    let v = s.version;
                    self.edits.drop_upto(v);
                }
                if self.edits.len() > MAX_EDITS {
                    self.edits.drop_all();
                }
                return;
            };
            self.edits.drop_upto(m);
            if self.edits.len() <= MAX_EDITS {
                return;
            }
            if self.last_hir.as_ref().is_some_and(|s| s.version == m) {
                self.last_hir = None;
            }
            if self.last_typed.as_ref().is_some_and(|s| s.version == m) {
                self.last_typed = None;
            }
        }
    }
}

enum Job {
    Analyze {
        key: String,
        version: i32,
        text: Vec<u8>,
    },
}

enum Out {
    Started {
        key: String,
        version: i32,
    },
    Done {
        key: String,
        version: i32,
        result: Result<Box<Snapshot>, String>,
    },
}

/// 解析スレッド。時間切れのときは捨てて作り直す（止まったスレッドは殺せないので放っておく）。
struct Worker {
    tx: Sender<Job>,
    rx: Receiver<Out>,
    /// 解析中の（文書, 版, 始めた時刻）。
    busy: Option<(String, i32, Instant)>,
}

fn spawn_worker(cfg: &Config, enc: Encoding, latest: Arc<Mutex<HashMap<String, i32>>>) -> Worker {
    let (tx, job_rx) = crossbeam_channel::unbounded::<Job>();
    let (out_tx, rx) = crossbeam_channel::unbounded::<Out>();
    let analyze = cfg.analyze;
    std::thread::Builder::new()
        .name("kpc-lsp-analysis".into())
        .stack_size(cfg.stack_size)
        .spawn(move || {
            for job in job_rx {
                let Job::Analyze { key, version, text } = job;
                // 取り出したときに版がもう古ければ飛ばす（4.4）。
                if latest.lock().unwrap().get(&key) != Some(&version) {
                    continue;
                }
                if out_tx
                    .send(Out::Started {
                        key: key.clone(),
                        version,
                    })
                    .is_err()
                {
                    return;
                }
                let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    Box::new(analyze(&text, version, enc))
                }))
                .map_err(panic_message);
                if out_tx
                    .send(Out::Done {
                        key,
                        version,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .expect("解析スレッドを作れない");
    Worker { tx, rx, busy: None }
}

fn panic_message(p: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "（中身の分からないパニック）".to_string()
    }
}

/// 解析の終わりを待つリクエスト（4.4）。
struct Pending {
    id: lsp_server::RequestId,
    method: String,
    params: serde_json::Value,
    key: String,
    /// リクエストを受けた時の版。
    version: i32,
}

/// LSP のエラーコード（lsp-server の ErrorCode に無いもの）。
const CONTENT_MODIFIED: i32 = -32801;
const REQUEST_CANCELLED: i32 = -32800;
const REQUEST_FAILED: i32 = -32803;

struct Server {
    conn: Connection,
    cfg: Config,
    enc: Encoding,
    client: ClientCaps,
    pending: Vec<Pending>,
    docs: BTreeMap<String, Doc>,
    /// 文書ごとの最新の版（解析スレッドが古い依頼を飛ばすのに使う）。
    latest: Arc<Mutex<HashMap<String, i32>>>,
    worker: Worker,
    shutdown: bool,
    crash_count: u32,
}

impl Server {
    fn new(conn: Connection, cfg: Config, enc: Encoding, client: ClientCaps) -> Server {
        let latest = Arc::new(Mutex::new(HashMap::new()));
        let worker = spawn_worker(&cfg, enc, latest.clone());
        Server {
            conn,
            cfg,
            enc,
            client,
            pending: Vec::new(),
            docs: BTreeMap::new(),
            latest,
            worker,
            shutdown: false,
            crash_count: 0,
        }
    }

    fn main_loop(mut self) -> Result<(), Error> {
        loop {
            let deadline = self.next_deadline();
            let timer = match deadline {
                Some(t) => crossbeam_channel::at(t),
                None => never(),
            };
            let client = self.conn.receiver.clone();
            let results = self.worker.rx.clone();
            select! {
                recv(client) -> msg => {
                    let Ok(msg) = msg else {
                        return Err("クライアントとの接続が切れた".into());
                    };
                    match msg {
                        Message::Request(req) => self.on_request(req),
                        Message::Notification(n) => {
                            if n.method == lt::notification::Exit::METHOD {
                                return if self.shutdown {
                                    Ok(())
                                } else {
                                    Err("shutdown の前に exit が来た".into())
                                };
                            }
                            self.on_notification(n);
                        }
                        Message::Response(_) => {}
                    }
                }
                recv(results) -> out => {
                    if let Ok(out) = out {
                        self.on_result(out);
                    }
                }
                recv(timer) -> _ => {}
            }
            self.fire_due();
            self.check_timeout();
        }
    }

    /// 待ち時間の満了と解析の時間切れのうち、早い方。
    fn next_deadline(&self) -> Option<Instant> {
        let due = self.docs.values().filter_map(|d| d.due).min();
        let to = self.worker.busy.as_ref().map(|b| b.2 + self.cfg.timeout);
        match (due, to) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn send(&self, m: Message) {
        let _ = self.conn.sender.send(m);
    }

    fn notify<N: lt::notification::Notification>(&self, params: N::Params) {
        self.send(Message::Notification(Notification::new(
            N::METHOD.to_string(),
            params,
        )));
    }

    fn show(&self, typ: lt::MessageType, message: String) {
        self.notify::<lt::notification::ShowMessage>(lt::ShowMessageParams { typ, message });
    }

    fn log(&self, typ: lt::MessageType, message: String) {
        self.notify::<lt::notification::LogMessage>(lt::LogMessageParams { typ, message });
    }

    fn on_request(&mut self, req: Request) {
        if self.shutdown {
            self.send(Message::Response(Response::new_err(
                req.id,
                ErrorCode::InvalidRequest as i32,
                "shutdown の後のリクエスト".into(),
            )));
            return;
        }
        if req.method == "shutdown" {
            self.shutdown = true;
            self.send(Message::Response(Response::new_ok(req.id, ())));
            return;
        }
        if !requests::known(&req.method) {
            self.send(Message::Response(Response::new_err(
                req.id,
                ErrorCode::MethodNotFound as i32,
                format!("知らないリクエスト: {}", req.method),
            )));
            return;
        }
        let Some(key) = requests::doc_uri(&req.params) else {
            self.fail(
                req.id,
                ErrorCode::InvalidParams as i32,
                "textDocument が無い",
            );
            return;
        };
        let Some(doc) = self.docs.get(&key) else {
            self.fail(req.id, ErrorCode::InvalidParams as i32, "開いていない文書");
            return;
        };
        let p = Pending {
            id: req.id,
            method: req.method,
            params: req.params,
            key,
            version: doc.version,
        };
        match &doc.snapshot {
            Some(snap) if snap.version == doc.version => {
                let snap = snap.clone();
                self.reply(p, &snap);
            }
            _ => self.pending.push(p),
        }
    }

    fn fail(&self, id: lsp_server::RequestId, code: i32, msg: &str) {
        self.send(Message::Response(Response::new_err(
            id,
            code,
            msg.to_string(),
        )));
    }

    /// スナップショットから答える。パニックしたら `RequestFailed`（4.5）。
    fn reply(&mut self, p: Pending, snap: &Snapshot) {
        let client = self.client;
        let method = p.method.clone();
        let params = p.params;
        let doc = self.docs.get(&p.key);
        let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let views = match doc {
                Some(d) if d.version == snap.version => d.views(snap),
                _ => Views::current(snap),
            };
            requests::answer(&method, params, &views, client)
        }));
        let resp = match r {
            Ok(Ok(v)) => Response::new_ok(p.id, v),
            Ok(Err((code, msg))) => Response::new_err(p.id, code, msg),
            Err(e) => {
                let msg = panic_message(e);
                let text = Some(snap.index.text().to_vec());
                self.report_bug(
                    &p.key,
                    p.version,
                    &format!("{method} の応答中に止まった"),
                    &msg,
                    text,
                );
                Response::new_err(p.id, REQUEST_FAILED, format!("変換器のバグ: {msg}"))
            }
        };
        self.send(Message::Response(resp));
    }

    /// 文書 `key` の保留のうち、`pred` に当たるものを取り出す。
    fn take_pending(&mut self, pred: impl Fn(&Pending) -> bool) -> Vec<Pending> {
        let (hit, rest): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|p| pred(p));
        self.pending = rest;
        hit
    }

    fn on_notification(&mut self, n: Notification) {
        use lt::notification::{DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument};
        match n.method.as_str() {
            "$/cancelRequest" => {
                let Ok(p) = serde_json::from_value::<lt::CancelParams>(n.params) else {
                    return;
                };
                let id: lsp_server::RequestId = match p.id {
                    lt::NumberOrString::Number(n) => n.into(),
                    lt::NumberOrString::String(s) => s.into(),
                };
                for p in self.take_pending(|q| q.id == id) {
                    self.fail(p.id, REQUEST_CANCELLED, "取り消された");
                }
            }
            DidOpenTextDocument::METHOD => {
                let Ok(p) = serde_json::from_value::<lt::DidOpenTextDocumentParams>(n.params)
                else {
                    return;
                };
                let key = p.text_document.uri.as_str().to_string();
                let text = p.text_document.text.into_bytes();
                let version = p.text_document.version;
                self.docs.insert(
                    key.clone(),
                    Doc {
                        uri: p.text_document.uri,
                        index: LineIndex::new(&text, self.enc),
                        text,
                        version,
                        snapshot: None,
                        last_hir: None,
                        last_typed: None,
                        edits: EditLog::default(),
                        due: Some(Instant::now()),
                        stuck: None,
                    },
                );
                self.latest.lock().unwrap().insert(key, version);
            }
            DidChangeTextDocument::METHOD => {
                let Ok(p) = serde_json::from_value::<lt::DidChangeTextDocumentParams>(n.params)
                else {
                    return;
                };
                let key = p.text_document.uri.as_str().to_string();
                let Some(doc) = self.docs.get_mut(&key) else {
                    return;
                };
                let version = p.text_document.version;
                for c in p.content_changes {
                    let new = c.text.into_bytes();
                    let s = match c.range {
                        Some(r) => doc.index.span(r),
                        None => Span::new(0, doc.text.len() as u32),
                    };
                    doc.edits.push(Edit {
                        lo: s.lo,
                        old_len: s.hi - s.lo,
                        new_len: new.len() as u32,
                        version,
                    });
                    doc.text.splice(s.lo as usize..s.hi as usize, new);
                    doc.index = LineIndex::new(&doc.text, self.enc);
                }
                doc.version = version;
                doc.trim_edits();
                doc.due = Some(Instant::now() + self.cfg.debounce);
                doc.stuck = None;
                let v = doc.version;
                self.latest.lock().unwrap().insert(key.clone(), v);
                // 古い版で受けたリクエストは答えても位置がずれるので ContentModified にする。
                for p in self.take_pending(|q| q.key == key && q.version < v) {
                    self.fail(p.id, CONTENT_MODIFIED, "文書が変わった");
                }
            }
            DidCloseTextDocument::METHOD => {
                let Ok(p) = serde_json::from_value::<lt::DidCloseTextDocumentParams>(n.params)
                else {
                    return;
                };
                let key = p.text_document.uri.as_str().to_string();
                self.docs.remove(&key);
                self.latest.lock().unwrap().remove(&key);
                for p in self.take_pending(|q| q.key == key) {
                    self.fail(p.id, CONTENT_MODIFIED, "文書が閉じられた");
                }
                self.notify::<lt::notification::PublishDiagnostics>(lt::PublishDiagnosticsParams {
                    uri: p.text_document.uri,
                    diagnostics: Vec::new(),
                    version: None,
                });
            }
            _ => {}
        }
    }

    /// 待ち時間が満ちた文書の解析を依頼する。
    fn fire_due(&mut self) {
        let now = Instant::now();
        let mut jobs = Vec::new();
        for (key, d) in self.docs.iter_mut() {
            if d.due.is_some_and(|t| t <= now) {
                d.due = None;
                if d.stuck != Some(d.version) {
                    jobs.push(Job::Analyze {
                        key: key.clone(),
                        version: d.version,
                        text: d.text.clone(),
                    });
                }
            }
        }
        for j in jobs {
            let _ = self.worker.tx.send(j);
        }
    }

    fn on_result(&mut self, out: Out) {
        match out {
            Out::Started { key, version } => {
                self.worker.busy = Some((key, version, Instant::now()));
            }
            Out::Done {
                key,
                version,
                result,
            } => {
                self.worker.busy = None;
                match result {
                    Ok(snap) => self.on_snapshot(&key, snap),
                    Err(msg) => {
                        let text = self.docs.get(&key).map(|d| d.text.clone());
                        self.report_bug(&key, version, "解析中に止まった", &msg, text);
                        for p in self.take_pending(|q| q.key == key && q.version == version) {
                            self.fail(p.id, REQUEST_FAILED, "変換器のバグで解析できなかった");
                        }
                    }
                }
            }
        }
    }

    fn on_snapshot(&mut self, key: &str, snap: Box<Snapshot>) {
        let Some(doc) = self.docs.get_mut(key) else {
            return;
        };
        if doc
            .snapshot
            .as_ref()
            .is_some_and(|s| s.version > snap.version)
        {
            return;
        }
        let snap: Arc<Snapshot> = Arc::from(snap);
        doc.snapshot = Some(snap.clone());
        if snap.front.hir.is_some() {
            doc.last_hir = Some(snap.clone());
        }
        if snap.front.typed.is_some() {
            doc.last_typed = Some(snap.clone());
        }
        doc.trim_edits();
        let v = snap.version;
        for p in self.take_pending(|q| q.key == key && q.version == v) {
            self.reply(p, &snap);
        }
        let Some(doc) = self.docs.get(key) else {
            return;
        };
        // 古い版の診断は送らない（4.4）。
        if snap.version != doc.version {
            return;
        }
        let uri = doc.uri.clone();
        let diagnostics = snap
            .diags
            .iter()
            .map(|d| analysis::to_lsp(d, &snap.index, &uri))
            .collect();
        self.notify::<lt::notification::PublishDiagnostics>(lt::PublishDiagnosticsParams {
            uri,
            diagnostics,
            version: Some(snap.version),
        });
    }

    /// 変換器のバグを知らせる（4.5。全体 8 章の内部エラーと同じ扱い）。
    fn report_bug(
        &mut self,
        key: &str,
        version: i32,
        what: &str,
        detail: &str,
        text: Option<Vec<u8>>,
    ) {
        self.show(
            lt::MessageType::ERROR,
            format!("変換器のバグ（{what}）。詳しくは出力のログを見てください"),
        );
        let saved = text.and_then(|t| self.save_crash(&t));
        let place = saved
            .map(|p| format!("再現用の本文: {}", p.display()))
            .unwrap_or_else(|| "再現用の本文は書き出せなかった".into());
        self.log(
            lt::MessageType::ERROR,
            format!("変換器のバグ（{what}）: {key} の版 {version}\n{detail}\n{place}"),
        );
    }

    fn save_crash(&mut self, text: &[u8]) -> Option<std::path::PathBuf> {
        let dir = std::env::temp_dir().join("kpc-lsp");
        std::fs::create_dir_all(&dir).ok()?;
        self.crash_count += 1;
        let p = dir.join(format!(
            "crash-{}-{}.kp",
            std::process::id(),
            self.crash_count
        ));
        std::fs::write(&p, text).ok()?;
        Some(p)
    }

    /// 解析が時間切れなら知らせ、解析スレッドを作り直す（4.5）。
    fn check_timeout(&mut self) {
        let Some((key, version, start)) = self.worker.busy.clone() else {
            return;
        };
        if start.elapsed() < self.cfg.timeout {
            return;
        }
        let text = self.docs.get(&key).map(|d| d.text.clone());
        let secs = self.cfg.timeout.as_secs_f64();
        self.report_bug(
            &key,
            version,
            &format!("解析が {secs} 秒で終わらない"),
            "解析スレッドを作り直した。この本文は次に編集されるまで解析しない",
            text,
        );
        if let Some(d) = self.docs.get_mut(&key)
            && d.version == version
        {
            d.stuck = Some(version);
        }
        for p in self.take_pending(|q| q.key == key && q.version == version) {
            self.fail(p.id, REQUEST_FAILED, "変換器のバグで解析が終わらなかった");
        }
        self.worker = spawn_worker(&self.cfg, self.enc, self.latest.clone());
        // 捨てたスレッドの列に積んであった依頼を積み直す。
        let now = Instant::now();
        for d in self.docs.values_mut() {
            let fresh = d.snapshot.as_ref().is_some_and(|s| s.version == d.version);
            if !fresh && d.stuck != Some(d.version) && d.due.is_none() {
                d.due = Some(now);
            }
        }
    }
}
