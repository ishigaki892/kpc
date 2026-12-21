//! 主スレッドのループと解析スレッド（LSP 3 章・4.4・4.5）。
//!
//! 主スレッドは解析をせず、クライアントのメッセージ・解析スレッドの結果・待ち時間の満了を
//! `select!` でまとめて受ける。解析スレッドは版ごとにスナップショットを作り、取り出したときに
//! 版がもう古ければ飛ばす。

use crate::analysis::{self, Snapshot};
use crate::commands;
use crate::driver::{Converted, Driver, Progress, RunFailure, SampleOutcome, Tools};
use crate::line_index::{Encoding, LineIndex};
use crate::requests::{self, ClientCaps, Views};
use crate::settings::Settings;
use crate::shift::{Edit, EditLog, MAX_EDITS, View};
use crossbeam_channel::{Receiver, Sender, never, select};
use kpc_base::Span;
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, Response};
use lsp_types as lt;
use lsp_types::notification::Notification as _;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// C++ への変換と sample の実行（7.12）。無ければそのコマンドを断る。
    pub driver: Option<Arc<dyn Driver>>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            analyze: analysis::analyze,
            debounce: Duration::from_millis(150),
            timeout: Duration::from_secs(10),
            stack_size: 256 << 20,
            driver: None,
        }
    }
}

type Error = Box<dyn std::error::Error + Send + Sync>;

/// 標準入出力で動かす（`kpc lsp`）。`driver` は `kpc` の変換と sample の実行。
pub fn run_stdio(driver: Arc<dyn Driver>) -> Result<(), Error> {
    let (conn, io) = Connection::stdio();
    serve(
        conn,
        Config {
            driver: Some(driver),
            ..Config::default()
        },
    )?;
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
    let mut client = ClientCaps::from_init(&init);
    let mut settings = Settings::new(cfg.debounce);
    if let Some(o) = &init.initialization_options {
        settings.apply(o);
    }
    client.type_hints = settings.type_hints;
    client.coercion_hints = settings.coercion_hints;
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
    Server::new(conn, cfg, enc, client, settings).main_loop()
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
    /// sample の実行時エラーの診断と、実行した版（7.12）。編集で捨てる。
    test_diags: Option<(i32, Vec<lt::Diagnostic>)>,
    /// sample を動かすときに `main.kp`・`main.cpp` を書くディレクトリ。
    run_dir: PathBuf,
}

impl Doc {
    /// 古い版のスナップショットを、編集の列で今の本文に合わせた窓（4.3）。
    fn old_view<'a>(&'a self, s: &'a Option<Arc<Snapshot>>) -> Option<View<'a>> {
        let s = s.as_ref()?;
        Some(View::new(s, self.edits.after(s.version)?, &self.index))
    }

    /// 答えるときに見るスナップショットの組（4.3）。`cur` は今の版のスナップショット。
    fn views<'a>(&'a self, cur: &'a Snapshot) -> Views<'a> {
        let old = |s: &'a Option<Arc<Snapshot>>| self.old_view(s);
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
    /// `kpc.showCpp`・`kpc.copySubmit`（4.4：飛ばさずに必ず答える）。
    Convert {
        id: lsp_server::RequestId,
        key: String,
        version: i32,
        text: Vec<u8>,
        submit: bool,
    },
}

enum Out {
    Started {
        key: String,
        version: i32,
        convert: bool,
    },
    Done {
        key: String,
        version: i32,
        result: Result<Box<Snapshot>, String>,
    },
    Converted {
        id: lsp_server::RequestId,
        result: Result<Converted, String>,
    },
}

/// 解析スレッド。時間切れのときは捨てて作り直す（止まったスレッドは殺せないので放っておく）。
struct Worker {
    tx: Sender<Job>,
    rx: Receiver<Out>,
    /// 解析中の（文書, 版, 始めた時刻, 変換か）。
    busy: Option<(String, i32, Instant, bool)>,
}

fn spawn_worker(cfg: &Config, enc: Encoding, latest: Arc<Mutex<HashMap<String, i32>>>) -> Worker {
    let (tx, job_rx) = crossbeam_channel::unbounded::<Job>();
    let (out_tx, rx) = crossbeam_channel::unbounded::<Out>();
    let analyze = cfg.analyze;
    let driver = cfg.driver.clone();
    std::thread::Builder::new()
        .name("kpc-lsp-analysis".into())
        .stack_size(cfg.stack_size)
        .spawn(move || {
            for job in job_rx {
                let (key, version, text) = match job {
                    Job::Analyze { key, version, text } => (key, version, text),
                    Job::Convert {
                        id,
                        key,
                        version,
                        text,
                        submit,
                    } => {
                        let started = Out::Started {
                            key,
                            version,
                            convert: true,
                        };
                        if out_tx.send(started).is_err() {
                            return;
                        }
                        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                            let d = driver.as_ref().expect("変換の関数が無い");
                            d.convert(&text, submit)
                        }))
                        .map_err(panic_message);
                        if out_tx.send(Out::Converted { id, result }).is_err() {
                            return;
                        }
                        continue;
                    }
                };
                // 取り出したときに版がもう古ければ飛ばす（4.4）。
                if latest.lock().unwrap().get(&key) != Some(&version) {
                    continue;
                }
                if out_tx
                    .send(Out::Started {
                        key: key.clone(),
                        version,
                        convert: false,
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

/// 実行スレッドへの依頼（`kpc.runSamples`）。
struct RunJob {
    id: lsp_server::RequestId,
    text: Vec<u8>,
    number: Option<usize>,
    /// 入力無しで 1 回動かす（`kpc.runNoInput`）。
    no_input: bool,
    tools: Tools,
    dir: PathBuf,
    cancel: Arc<AtomicBool>,
}

enum RunOut {
    Progress {
        id: lsp_server::RequestId,
        progress: Progress,
    },
    Done {
        id: lsp_server::RequestId,
        result: Result<Result<Vec<SampleOutcome>, RunFailure>, String>,
    },
}

/// 実行スレッド（4.4）。g++ と sample の子プロセスを動かす。
fn spawn_runner(driver: Option<Arc<dyn Driver>>) -> (Sender<RunJob>, Receiver<RunOut>) {
    let (tx, job_rx) = crossbeam_channel::unbounded::<RunJob>();
    let (out_tx, rx) = crossbeam_channel::unbounded::<RunOut>();
    std::thread::Builder::new()
        .name("kpc-lsp-run".into())
        .spawn(move || {
            for job in job_rx {
                let id = job.id.clone();
                let tx = out_tx.clone();
                let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    let d = driver.as_ref().expect("sample を動かす関数が無い");
                    let mut report = |progress: Progress| {
                        let _ = tx.send(RunOut::Progress {
                            id: job.id.clone(),
                            progress,
                        });
                    };
                    if job.no_input {
                        d.run_no_input(&job.text, &job.tools, &job.dir, &job.cancel, &mut report)
                            .map(|o| vec![o])
                    } else {
                        d.run_samples(
                            &job.text,
                            job.number,
                            &job.tools,
                            &job.dir,
                            &job.cancel,
                            &mut report,
                        )
                    }
                }))
                .map_err(panic_message);
                if out_tx.send(RunOut::Done { id, result }).is_err() {
                    return;
                }
            }
        })
        .expect("実行スレッドを作れない");
    (tx, rx)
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

/// 解析スレッドで変換中の `kpc.showCpp`・`kpc.copySubmit`。
struct Converting {
    id: lsp_server::RequestId,
    key: String,
}

/// 実行中の `kpc.runSamples`。
struct Running {
    id: lsp_server::RequestId,
    key: String,
    version: i32,
    text: Vec<u8>,
    cancel: Arc<AtomicBool>,
    token: Option<lt::ProgressToken>,
    no_input: bool,
}

struct Server {
    conn: Connection,
    cfg: Config,
    enc: Encoding,
    client: ClientCaps,
    settings: Settings,
    pending: Vec<Pending>,
    converting: Vec<Converting>,
    running: Option<Running>,
    runner: (Sender<RunJob>, Receiver<RunOut>),
    /// sample を動かすときの作業ディレクトリの親（プロセスごと）。
    base_dir: PathBuf,
    opened: u32,
    docs: BTreeMap<String, Doc>,
    /// 文書ごとの最新の版（解析スレッドが古い依頼を飛ばすのに使う）。
    latest: Arc<Mutex<HashMap<String, i32>>>,
    worker: Worker,
    shutdown: bool,
    crash_count: u32,
}

impl Server {
    fn new(
        conn: Connection,
        cfg: Config,
        enc: Encoding,
        client: ClientCaps,
        settings: Settings,
    ) -> Server {
        let latest = Arc::new(Mutex::new(HashMap::new()));
        let worker = spawn_worker(&cfg, enc, latest.clone());
        let runner = spawn_runner(cfg.driver.clone());
        Server {
            conn,
            cfg,
            enc,
            client,
            settings,
            pending: Vec::new(),
            converting: Vec::new(),
            running: None,
            runner,
            base_dir: std::env::temp_dir().join(format!("kpc-lsp-{}", std::process::id())),
            opened: 0,
            docs: BTreeMap::new(),
            latest,
            worker,
            shutdown: false,
            crash_count: 0,
        }
    }

    fn main_loop(mut self) -> Result<(), Error> {
        let r = self.main_loop_inner();
        if let Some(run) = &self.running {
            run.cancel.store(true, Ordering::Relaxed);
        }
        let _ = std::fs::remove_dir_all(&self.base_dir);
        r
    }

    fn main_loop_inner(&mut self) -> Result<(), Error> {
        loop {
            let deadline = self.next_deadline();
            let timer = match deadline {
                Some(t) => crossbeam_channel::at(t),
                None => never(),
            };
            let client = self.conn.receiver.clone();
            let results = self.worker.rx.clone();
            let runs = self.runner.1.clone();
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
                recv(runs) -> out => {
                    if let Ok(out) = out {
                        self.on_run(out);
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
            // 保留をすべて片付けてから答える（4.4）
            for p in self.take_pending(|_| true) {
                self.fail(p.id, REQUEST_CANCELLED, "shutdown");
            }
            for c in std::mem::take(&mut self.converting) {
                self.fail(c.id, REQUEST_CANCELLED, "shutdown");
            }
            self.stop_run(|_| true, "shutdown");
            self.send(Message::Response(Response::new_ok(req.id, ())));
            return;
        }
        if req.method == "workspace/executeCommand" {
            self.on_command(req);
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
            _ => {
                // 待ち時間の途中でも解析をすぐ依頼する（4.4）
                if let Some(d) = self.docs.get_mut(&p.key)
                    && d.due.is_some()
                {
                    d.due = Some(Instant::now());
                }
                self.pending.push(p);
            }
        }
    }

    /// `workspace/executeCommand`（7.12）。引数の先頭は文書の URI。
    fn on_command(&mut self, req: Request) {
        let Ok(p) = serde_json::from_value::<lt::ExecuteCommandParams>(req.params) else {
            self.fail(req.id, ErrorCode::InvalidParams as i32, "引数が読めない");
            return;
        };
        if !commands::COMMANDS.contains(&p.command.as_str()) {
            let msg = format!("知らないコマンド: {}", p.command);
            self.fail(req.id, ErrorCode::InvalidParams as i32, &msg);
            return;
        }
        let key = p
            .arguments
            .first()
            .and_then(|v| v.as_str().or_else(|| v["uri"].as_str()).map(str::to_string));
        let Some(doc) = key.as_ref().and_then(|k| self.docs.get(k)) else {
            self.fail(req.id, ErrorCode::InvalidParams as i32, "開いていない文書");
            return;
        };
        let key = key.unwrap();
        if self.cfg.driver.is_none() {
            self.fail(
                req.id,
                REQUEST_FAILED,
                "このサーバーには C++ への変換が無い",
            );
            return;
        }
        let version = doc.version;
        let text = doc.text.clone();
        let dir = doc.run_dir.clone();
        match p.command.as_str() {
            commands::RUN_SAMPLES | commands::RUN_NO_INPUT => {
                let no_input = p.command == commands::RUN_NO_INPUT;
                let number = match p.arguments.get(1).filter(|_| !no_input) {
                    None | Some(Value::Null) => None,
                    Some(v) => match v.as_u64() {
                        Some(n) if n >= 1 => Some(n as usize),
                        _ => {
                            self.fail(
                                req.id,
                                ErrorCode::InvalidParams as i32,
                                "sample の番号が読めない",
                            );
                            return;
                        }
                    },
                };
                // 新しい実行が来たら前の子プロセスを止める（7.12）
                self.stop_run(|_| true, "新しい実行が始まった");
                let cancel = Arc::new(AtomicBool::new(false));
                let token = p.work_done_progress_params.work_done_token;
                if let Some(t) = &token {
                    self.progress(
                        t,
                        lt::WorkDoneProgress::Begin(lt::WorkDoneProgressBegin {
                            title: if no_input {
                                "入力無しで実行".into()
                            } else {
                                "sample を実行".into()
                            },
                            cancellable: Some(false),
                            message: Some("コンパイル中".into()),
                            percentage: None,
                        }),
                    );
                }
                let _ = self.runner.0.send(RunJob {
                    id: req.id.clone(),
                    text: text.clone(),
                    number,
                    no_input,
                    tools: self.settings.tools.clone(),
                    dir,
                    cancel: cancel.clone(),
                });
                self.running = Some(Running {
                    id: req.id,
                    key,
                    version,
                    text,
                    cancel,
                    token,
                    no_input,
                });
            }
            cmd => {
                let submit = cmd == commands::COPY_SUBMIT
                    || p.arguments.get(1).and_then(Value::as_str) == Some("submit");
                self.converting.push(Converting {
                    id: req.id.clone(),
                    key: key.clone(),
                });
                let _ = self.worker.tx.send(Job::Convert {
                    id: req.id,
                    key,
                    version,
                    text,
                    submit,
                });
            }
        }
    }

    fn progress(&self, token: &lt::ProgressToken, value: lt::WorkDoneProgress) {
        self.notify::<lt::notification::Progress>(lt::ProgressParams {
            token: token.clone(),
            value: lt::ProgressParamsValue::WorkDone(value),
        });
    }

    /// 実行中の `kpc.runSamples` が `pred` に当たれば止め、`RequestCancelled` で答える。
    fn stop_run(&mut self, pred: impl Fn(&Running) -> bool, why: &str) {
        if !self.running.as_ref().is_some_and(&pred) {
            return;
        }
        let run = self.running.take().unwrap();
        run.cancel.store(true, Ordering::Relaxed);
        if let Some(t) = &run.token {
            self.progress(
                t,
                lt::WorkDoneProgress::End(lt::WorkDoneProgressEnd {
                    message: Some("止めた".into()),
                }),
            );
        }
        self.fail(run.id, REQUEST_CANCELLED, why);
    }

    /// 実行スレッドの結果。
    fn on_run(&mut self, out: RunOut) {
        match out {
            RunOut::Progress { id, progress } => {
                let Some(run) = self.running.as_ref().filter(|r| r.id == id) else {
                    return;
                };
                let Some(t) = run.token.clone() else {
                    return;
                };
                let (message, percentage) = match progress {
                    Progress::Compiling => ("コンパイル中".to_string(), None),
                    Progress::Ran { done, total } => (
                        format!("{done} / {total}"),
                        Some((done * 100 / total.max(1)) as u32),
                    ),
                };
                self.progress(
                    &t,
                    lt::WorkDoneProgress::Report(lt::WorkDoneProgressReport {
                        cancellable: Some(false),
                        message: Some(message),
                        percentage,
                    }),
                );
            }
            RunOut::Done { id, result } => {
                // 止めた実行の結果は捨てる（もう RequestCancelled で答えてある）
                if self.running.as_ref().is_none_or(|r| r.id != id) {
                    return;
                }
                let run = self.running.take().unwrap();
                if let Some(t) = &run.token {
                    self.progress(
                        t,
                        lt::WorkDoneProgress::End(lt::WorkDoneProgressEnd { message: None }),
                    );
                }
                match result {
                    Ok(Ok(rs)) => self.on_samples(run, rs),
                    Ok(Err(RunFailure::Cancelled)) => {
                        self.fail(run.id, REQUEST_CANCELLED, "止められた");
                    }
                    Ok(Err(f)) => {
                        let msg = commands::failure_text(&f);
                        match &f {
                            RunFailure::Internal(detail) => {
                                self.report_bug(
                                    &run.key,
                                    run.version,
                                    "出力した C++ を g++ がコンパイルできない",
                                    detail,
                                    Some(run.text.clone()),
                                );
                            }
                            RunFailure::Convert(d) if !d.is_empty() => {
                                self.log(lt::MessageType::ERROR, d.clone());
                                self.show(lt::MessageType::ERROR, msg.clone());
                            }
                            _ => self.show(lt::MessageType::ERROR, msg.clone()),
                        }
                        self.fail(run.id, REQUEST_FAILED, &msg);
                    }
                    Err(panic) => {
                        self.report_bug(
                            &run.key,
                            run.version,
                            "sample の実行中に止まった",
                            &panic,
                            Some(run.text.clone()),
                        );
                        self.fail(run.id, REQUEST_FAILED, &format!("変換器のバグ: {panic}"));
                    }
                }
            }
        }
    }

    /// sample の結果：まとめを見せ、食い違いをログに書き、実行時エラーを診断にする（7.12）。
    fn on_samples(&mut self, run: Running, rs: Vec<SampleOutcome>) {
        let (typ, summary) = if run.no_input {
            commands::no_input_summary(&rs[0])
        } else {
            commands::summary(&rs)
        };
        if let Some(d) = commands::details(&rs) {
            self.log(lt::MessageType::INFO, d);
        }
        // 実行中に版が進んでいれば、位置は出さずにまとめだけを見せる
        let current = self
            .docs
            .get(&run.key)
            .is_some_and(|d| d.version == run.version);
        if current {
            let doc = self.docs.get_mut(&run.key).unwrap();
            let diags = commands::runtime_diagnostics(&rs, &run.text, &doc.index);
            doc.test_diags = Some((run.version, diags));
            self.publish(&run.key);
        }
        self.show(typ, summary);
        let result = if run.no_input {
            commands::no_input_json(&rs[0])
        } else {
            commands::samples_json(&rs)
        };
        self.send(Message::Response(Response::new_ok(run.id, result)));
    }

    /// 文書の診断を送る。今の版のコンパイルの診断と `test_diags` を合わせて 1 回で送る（7.12）。
    fn publish(&self, key: &str) {
        let Some(doc) = self.docs.get(key) else {
            return;
        };
        let mut diagnostics: Vec<lt::Diagnostic> = match &doc.snapshot {
            Some(snap) if snap.version == doc.version => snap
                .diags
                .iter()
                .map(|d| analysis::to_lsp(d, &snap.index, &doc.uri))
                .collect(),
            _ => Vec::new(),
        };
        if let Some((v, t)) = &doc.test_diags
            && *v == doc.version
        {
            diagnostics.extend(t.iter().cloned());
        }
        self.notify::<lt::notification::PublishDiagnostics>(lt::PublishDiagnosticsParams {
            uri: doc.uri.clone(),
            diagnostics,
            version: Some(doc.version),
        });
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
                let (hit, rest): (Vec<Converting>, Vec<Converting>) =
                    std::mem::take(&mut self.converting)
                        .into_iter()
                        .partition(|c| c.id == id);
                self.converting = rest;
                for c in hit {
                    self.fail(c.id, REQUEST_CANCELLED, "取り消された");
                }
                self.stop_run(|r| r.id == id, "取り消された");
            }
            "workspace/didChangeConfiguration" => {
                let Ok(p) = serde_json::from_value::<lt::DidChangeConfigurationParams>(n.params)
                else {
                    return;
                };
                self.settings.apply(&p.settings);
                self.client.type_hints = self.settings.type_hints;
                self.client.coercion_hints = self.settings.coercion_hints;
            }
            DidOpenTextDocument::METHOD => {
                let Ok(p) = serde_json::from_value::<lt::DidOpenTextDocumentParams>(n.params)
                else {
                    return;
                };
                let key = p.text_document.uri.as_str().to_string();
                let text = p.text_document.text.into_bytes();
                let version = p.text_document.version;
                self.opened += 1;
                let run_dir = self.base_dir.join(self.opened.to_string());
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
                        test_diags: None,
                        run_dir,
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
                // 実行時エラーの診断は捨てる（次の版の解析の結果を送るときに一緒に消える）
                doc.test_diags = None;
                doc.due = Some(Instant::now() + self.settings.delay);
                doc.stuck = None;
                let v = doc.version;
                self.latest.lock().unwrap().insert(key.clone(), v);
                // 保留のうち書き換えを返すもの（名前の変更）は ContentModified で断り、
                // 読むだけのものは新しい版の保留に移す（4.4）
                for p in self.take_pending(|q| q.key == key && q.version < v) {
                    if p.method == "textDocument/rename" {
                        self.fail(p.id, CONTENT_MODIFIED, "文書が変わった");
                    } else {
                        self.pending.push(Pending { version: v, ..p });
                    }
                }
            }
            DidCloseTextDocument::METHOD => {
                let Ok(p) = serde_json::from_value::<lt::DidCloseTextDocumentParams>(n.params)
                else {
                    return;
                };
                let key = p.text_document.uri.as_str().to_string();
                if let Some(d) = self.docs.remove(&key) {
                    self.stop_run(|r| r.key == key, "文書が閉じられた");
                    let _ = std::fs::remove_dir_all(&d.run_dir);
                }
                self.latest.lock().unwrap().remove(&key);
                for p in self.take_pending(|q| q.key == key) {
                    self.fail(p.id, REQUEST_CANCELLED, "文書が閉じられた");
                }
                let (hit, rest): (Vec<Converting>, Vec<Converting>) =
                    std::mem::take(&mut self.converting)
                        .into_iter()
                        .partition(|c| c.key == key);
                self.converting = rest;
                for c in hit {
                    self.fail(c.id, REQUEST_CANCELLED, "文書が閉じられた");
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
            Out::Started {
                key,
                version,
                convert,
            } => {
                self.worker.busy = Some((key, version, Instant::now(), convert));
            }
            Out::Converted { id, result } => {
                self.worker.busy = None;
                // 取り消した依頼の結果は捨てる
                let Some(i) = self.converting.iter().position(|c| c.id == id) else {
                    return;
                };
                let c = self.converting.remove(i);
                match result {
                    Ok(conv) => {
                        self.send(Message::Response(Response::new_ok(
                            c.id,
                            commands::converted_json(&conv),
                        )));
                    }
                    Err(msg) => {
                        let text = self.docs.get(&c.key).map(|d| d.text.clone());
                        let v = self.docs.get(&c.key).map_or(0, |d| d.version);
                        self.report_bug(&c.key, v, "C++ への変換中に止まった", &msg, text);
                        self.fail(c.id, REQUEST_FAILED, &format!("変換器のバグ: {msg}"));
                    }
                }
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
                        self.answer_without_current(&key, version);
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
        self.publish(key);
    }

    /// 版 `version` の解析がパニック・時間切れのとき、その版を待っていたリクエストに答える（4.4）。
    /// 古い版で答えられるものは古い版で、ほかは `null` で答える。
    fn answer_without_current(&mut self, key: &str, version: i32) {
        for p in self.take_pending(|q| q.key == key && q.version == version) {
            let doc = self.docs.get(key);
            let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
                let doc = doc?;
                let names = doc.old_view(&doc.last_hir);
                let typed = doc.old_view(&doc.last_typed);
                requests::answer_old(&p.method, p.params.clone(), names.as_ref(), typed.as_ref())
            }));
            let resp = match r {
                Ok(Some(Ok(v))) => Response::new_ok(p.id, v),
                Ok(Some(Err((code, msg)))) => Response::new_err(p.id, code, msg),
                Ok(None) | Err(_) => Response::new_ok(p.id, Value::Null),
            };
            self.send(Message::Response(resp));
        }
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
        let Some((key, version, start, convert)) = self.worker.busy.clone() else {
            return;
        };
        if start.elapsed() < self.cfg.timeout {
            return;
        }
        let text = self.docs.get(&key).map(|d| d.text.clone());
        let secs = self.cfg.timeout.as_secs_f64();
        if convert {
            self.report_bug(
                &key,
                version,
                &format!("C++ への変換が {secs} 秒で終わらない"),
                "解析スレッドを作り直した",
                text,
            );
        } else {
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
            self.answer_without_current(&key, version);
        }
        // 捨てたスレッドの列に積んであった変換は答えられないので断る（4.4）
        for c in std::mem::take(&mut self.converting) {
            self.fail(
                c.id,
                REQUEST_FAILED,
                "変換器のバグで C++ への変換が終わらなかった",
            );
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
