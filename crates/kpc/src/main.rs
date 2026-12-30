//! kpc：競プロ専用言語 → C++ 変換器のドライバ（全体 10 章）。
//!
//! - `kpc build [--debug] [--no-line] [--gen|--brute] [-o <出力>] <file.kp>`：C++ を書き出す
//!   （`--gen` / `--brute` はその根のプログラム）。出力の既定は
//!   提出用が `<名前>.cpp`、デバッグ用が `<名前>.debug.cpp`（`-o -` で標準出力）。デバッグ用は
//!   `<出力>.lldbinit`・`<出力>.gdbinit` も書く
//! - `kpc build --trace`：デバッグ用に `watch` の記録を足した C++（既定は `<名前>.trace.cpp`。
//!   `docs/design/visual.md` 3 章）
//! - `kpc run [--no-input] <file.kp>`：デバッグ用をコンパイルして 1 回動かす。標準入力は端末に
//!   つないだまま（`--no-input` で空）。終了コードはプログラムのもの（実行時エラーは 101）
//! - `kpc test <file.kp>`：デバッグ用をコンパイルし、すべての `sample` を動かして照合する
//! - `kpc stress <file.kp> [--iter N] [--seed S]`：本体・`gen`・`brute` を別々に変換・コンパイルし、
//!   `gen` の出力を本体と `brute` に与えて比べる。食い違ったら入力とシードを表示する
//! - `kpc profile [--gen] [--seed S] [--limit 秒] [--json] <file.kp>`：標準入力（`--gen` なら `gen` の
//!   出力）で 1 回動かし、行ごとの実行回数を表示する（`docs/design/visual.md` 2 章）。C++ だけなら
//!   `kpc build --profile`
//! - `kpc fmt [--check] <file.kp>`：整形してファイルを書き換える。`--check` は書き換えずに、変わる
//!   最初の行を表示して終了コード 1（`docs/design/fmt.md`）
//! - `kpc lsp`：言語サーバー（標準入出力で LSP を話す。`docs/design/lsp.md`）
//! - 開発用：`kpc lex <file>`（トークン列）、`kpc parse <file>`（AST の S 式と診断）

use kpc::Mode;
use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::{dump_tokens, lex, new_interner, parse_source, sexpr::ast_to_sexpr};
use std::path::Path;
use std::process::ExitCode;

/// 変換を動かすスレッドのスタックの大きさ。各段階は木を再帰でたどるので、
/// 長い演算子の連鎖（深い AST）でもあふれないよう大きく取る。
const STACK_SIZE: usize = 256 << 20;

/// サンプル・ストレステストの 1 回の実行の時間の上限。
const RUN_LIMIT: std::time::Duration = kpc::samples::RUN_LIMIT;

const USAGE: &str = "使い方: kpc build [--debug|--profile|--trace] [--no-line] [--gen|--brute] [-o <出力>] <file.kp>\n       kpc run [--no-input] <file.kp>\n       kpc test <file.kp>\n       kpc stress <file.kp> [--iter N] [--seed S]\n       kpc profile [--gen] [--seed S] [--limit 秒] [--json] <file.kp>\n       kpc fmt [--check] <file.kp>\n       kpc lsp\n       kpc <lex|parse> <file.kp>\n       kpc --help";

/// `kpc --help` で使い方の後に出す、環境変数の説明。
const ENV_HELP: &str = "環境変数:\n  KPC_GXX       g++ のコマンド名（無ければ g++-15・g++-16・g++-14・g++ の順に GCC を探す）\n  KPC_ACL_DIR   ACL（ac-library）の場所。atcoder/all がある親のディレクトリ（g++ に -I で渡す）\n  KPC_SANITIZE  0 にするとデバッグ用のコンパイルでサニタイザを外す\nエディタ（kpc lsp）では設定 kpc.gxx・kpc.aclDir・kpc.sanitize が環境変数より先に効く";

fn main() -> ExitCode {
    kpc::install_panic_hook();
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(|| {
            let code = run();
            clean_work_dir();
            code
        })
        .expect("スレッドを作れない")
        .join()
        .unwrap_or(ExitCode::from(101))
}

fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("build") => return build(&args[2..]),
        Some("test") => return test(&args[2..]),
        Some("run") => return run_program(&args[2..]),
        Some("stress") => return stress(&args[2..]),
        Some("profile") => return profile(&args[2..]),
        Some("fmt") => return fmt(&args[2..]),
        Some("lsp") => return lsp(&args[2..]),
        Some("--help" | "-h" | "help") => {
            println!("{USAGE}\n\n{ENV_HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    if args.len() != 3 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let path = &args[2];
    let text = match std::fs::read(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{path}: 読めない: {e}");
            return ExitCode::from(2);
        }
    };
    let name = std::path::Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    match args[1].as_str() {
        "lex" => {
            let tokens = lex(&text, &mut interner, &mut strs, &mut sink);
            print!("{}", dump_tokens(&tokens, &interner, &strs));
        }
        "parse" => {
            let r = parse_source(&text, &mut interner, &mut strs, &mut sink);
            print!("{}", ast_to_sexpr(&r.ast, &interner, &strs));
            if r.truncated {
                eprintln!("（診断が多すぎるので以降は省略）");
            }
        }
        other => {
            eprintln!("知らないサブコマンド: {other}");
            return ExitCode::from(2);
        }
    }
    let src = SourceFile::new(name, text);
    eprint!("{}", sink.render_all(&src));
    if sink.has_errors() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// `kpc fmt`（`docs/design/fmt.md` 7.1）。
fn fmt(args: &[String]) -> ExitCode {
    use kpc_syntax::fmt::{FmtError, format};
    let check = args.iter().any(|a| a == "--check");
    let rest: Vec<&String> = args.iter().filter(|a| *a != "--check").collect();
    let [input] = rest[..] else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if input.starts_with('-') {
        eprintln!("知らないオプション: {input}\n{USAGE}");
        return ExitCode::from(2);
    }
    let text = match std::fs::read(input) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{input}: 読めない: {e}");
            return ExitCode::from(2);
        }
    };
    let name = Path::new(input)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| input.clone());
    let new = match format(&text) {
        Ok(v) => v,
        Err(FmtError::Syntax(sink)) => {
            eprint!("{}", sink.render_all(&SourceFile::new(name, text)));
            return ExitCode::from(1);
        }
        Err(FmtError::Bug(m)) => {
            eprintln!("内部エラー（変換器のバグ）: {m}\n{input} は書き換えていない");
            return ExitCode::from(101);
        }
    };
    if new == text {
        return ExitCode::SUCCESS;
    }
    if check {
        let (a, b) = (lines_of(&text), lines_of(&new));
        let k = (0..).find(|&k| a.get(k) != b.get(k)).unwrap_or(0);
        println!("{name}:{}: 整形で変わる", k + 1);
        for (mark, l) in [("-", a.get(k)), ("+", b.get(k))] {
            if let Some(l) = l {
                println!(
                    "{mark} {}",
                    String::from_utf8_lossy(l).trim_end_matches(['\r', '\n'])
                );
            }
        }
        return ExitCode::from(1);
    }
    if let Err(e) = replace_file(Path::new(input), &new) {
        eprintln!("{input}: 書けない: {e}");
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}

/// 行に分ける（改行も含めて比べる）。
fn lines_of(s: &[u8]) -> Vec<&[u8]> {
    s.split_inclusive(|&b| b == b'\n').collect()
}

/// 同じフォルダの一時ファイルに書いてから名前を変える。途中で止まっても元のファイルは壊れない。
fn replace_file(path: &Path, body: &[u8]) -> std::io::Result<()> {
    let real = path.canonicalize()?; // シンボリックリンクなら指す先を書き換える
    let name = real.file_name().unwrap_or_default().to_string_lossy();
    let tmp = real.with_file_name(format!(".{name}.kpc-fmt-{}", std::process::id()));
    let r = std::fs::write(&tmp, body)
        .and_then(|()| std::fs::set_permissions(&tmp, std::fs::metadata(&real)?.permissions()))
        .and_then(|()| std::fs::rename(&tmp, &real));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// `kpc build` の出力先に書いてよいか。入力そのものと、kpc が作ったものでない中身のあるファイル
/// （手で書いた `main.cpp` など）は書き換えない。
fn check_output(input: &Path, out: &Path) -> Result<(), String> {
    let same = |a: &Path, b: &Path| matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y);
    if same(input, out) {
        return Err(format!(
            "{}: 入力と同じファイルには書き出せない（-o で別の名前を指定する）",
            out.display()
        ));
    }
    // 普通のファイルだけを見る（/dev/stdout などはそのまま書く）
    if !std::fs::metadata(out).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Ok(());
    }
    use std::io::Read;
    let mut head = Vec::new();
    let read = std::fs::File::open(out)
        .and_then(|f| f.take(GENERATED.len() as u64).read_to_end(&mut head));
    if read.is_ok() && head == GENERATED.as_bytes() {
        return Ok(());
    }
    Err(format!(
        "{}: kpc が作ったファイルではないので上書きしない（消すか、-o で別の名前を指定する）",
        out.display()
    ))
}

/// kpc が出す C++ の 1 行目の始まり（`kpc_emit` の先頭コメント）。
const GENERATED: &str = "// Generated by kpc ";

fn build(args: &[String]) -> ExitCode {
    let mut mode = Mode::Submit;
    let mut line_directives = true;
    let mut profile = false;
    let mut trace = false;
    let mut out: Option<String> = None;
    let mut input: Option<String> = None;
    let mut it = args.iter();
    let mut root = kpc::RootKind::Top;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--debug" => mode = Mode::Debug,
            "--profile" => profile = true,
            "--trace" => trace = true,
            "--no-line" => line_directives = false,
            "--gen" => root = kpc::RootKind::Gen,
            "--brute" => root = kpc::RootKind::Brute,
            "-o" => match it.next() {
                Some(o) => out = Some(o.clone()),
                None => {
                    eprintln!("-o の後に出力のファイル名が要る\n{USAGE}");
                    return ExitCode::from(2);
                }
            },
            s if s.starts_with('-') && s != "-" => {
                eprintln!("知らないオプション: {s}\n{USAGE}");
                return ExitCode::from(2);
            }
            s if input.is_none() => input = Some(s.to_string()),
            _ => {
                eprintln!("入力は 1 ファイルだけ\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(input) = input else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if profile && (trace || mode == Mode::Debug) {
        eprintln!("--profile は --debug・--trace と一緒に使えない\n{USAGE}");
        return ExitCode::from(2);
    }
    if trace {
        mode = Mode::Debug;
    }
    let path = Path::new(&input);
    let text = match std::fs::read(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{input}: 読めない: {e}");
            return ExitCode::from(2);
        }
    };
    let out = out.unwrap_or_else(|| {
        let ext = if trace {
            "trace.cpp"
        } else if mode == Mode::Debug {
            "debug.cpp"
        } else if profile {
            "profile.cpp"
        } else {
            "cpp"
        };
        path.with_extension(ext).to_string_lossy().into_owned()
    });
    let file_name = |p: &str| {
        Path::new(p)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.to_string())
    };
    if out != "-"
        && let Err(m) = check_output(path, Path::new(&out))
    {
        eprintln!("{m}");
        return ExitCode::from(2);
    }
    let opts = kpc::Options {
        mode,
        root,
        line_directives,
        profile,
        trace,
        src_name: file_name(&input),
        out_name: if out == "-" {
            "main.cpp".into()
        } else {
            file_name(&out)
        },
    };
    let outcome = kpc::convert(&text, &opts);
    eprint!("{}", outcome.diagnostics);
    let Some(emitted) = outcome.emitted else {
        return ExitCode::from(1);
    };
    if mode == Mode::Submit
        && !profile
        && let Some(w) = kpc::samples::size_warning(&emitted.cpp)
    {
        eprintln!("{w}");
    }
    if out == "-" {
        print!("{}", emitted.cpp);
        return ExitCode::SUCCESS;
    }
    let mut files = vec![(out.clone(), emitted.cpp)];
    if let Some(l) = emitted.lldbinit {
        files.push((format!("{out}.lldbinit"), l));
    }
    if let Some(g) = emitted.gdbinit {
        files.push((format!("{out}.gdbinit"), g));
    }
    for (p, body) in files {
        if let Err(e) = std::fs::write(&p, body) {
            eprintln!("{p}: 書けない: {e}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

/// 変換してコンパイルした実行ファイル。
struct Built {
    exe: std::path::PathBuf,
}

static WORK_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
/// g++ が通らなかった C++ を見せるために、作業用のディレクトリを残すか。
static KEEP_WORK_DIR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 作業用のディレクトリ（プロセスごとに 1 つ。最後に [`clean_work_dir`] が消す）。
fn work_dir() -> &'static Path {
    WORK_DIR.get_or_init(|| {
        kpc::tmp::unique_dir("kpc").unwrap_or_else(|e| {
            eprintln!("一時フォルダを作れない: {e}");
            std::process::exit(2);
        })
    })
}

fn clean_work_dir() {
    if let Some(d) = WORK_DIR.get()
        && !KEEP_WORK_DIR.load(std::sync::atomic::Ordering::Relaxed)
    {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// デバッグ用に変換してコンパイルする。失敗したら表示して None。
fn build_debug(text: &[u8], src_name: &str, root: kpc::RootKind, tag: &str) -> Option<Built> {
    let Some(g) = kpc::gxx::find() else {
        // 変換のエラーは g++ が無くても見せる
        let opts = kpc::Options {
            mode: Mode::Debug,
            root,
            line_directives: true,
            profile: false,
            trace: false,
            src_name: src_name.to_string(),
            out_name: format!("{tag}.cpp"),
        };
        let outcome = kpc::convert(text, &opts);
        eprint!("{}", outcome.diagnostics);
        outcome.emitted?;
        eprintln!("g++ が見つからない（KPC_GXX で指定できる）");
        return None;
    };
    let never = std::sync::atomic::AtomicBool::new(false);
    match kpc::samples::build_debug(text, src_name, root, tag, work_dir(), g, &never) {
        Ok(b) => {
            eprint!("{}", b.warnings);
            Some(Built { exe: b.exe })
        }
        Err(kpc::samples::BuildError::Diagnostics(d)) => {
            eprint!("{d}");
            None
        }
        Err(kpc::samples::BuildError::Internal(m)) => {
            KEEP_WORK_DIR.store(true, std::sync::atomic::Ordering::Relaxed);
            eprintln!("{m}");
            None
        }
        Err(
            kpc::samples::BuildError::Io(m)
            | kpc::samples::BuildError::Env(m)
            | kpc::samples::BuildError::Panic { shown: m, .. },
        ) => {
            eprintln!("{m}");
            None
        }
        Err(kpc::samples::BuildError::Cancelled) => None,
    }
}

fn read_input(args: &[String]) -> Result<(String, Vec<u8>), ExitCode> {
    let Some(path) = args.first() else {
        eprintln!("{USAGE}");
        return Err(ExitCode::from(2));
    };
    match std::fs::read(path) {
        Ok(t) => Ok((path.clone(), t)),
        Err(e) => {
            eprintln!("{path}: 読めない: {e}");
            Err(ExitCode::from(2))
        }
    }
}

fn file_name_of(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string())
}

fn show(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b).into_owned();
    if s.is_empty() || s.ends_with('\n') {
        s
    } else {
        s + "\n"
    }
}

/// 実行の失敗（終了コードが 0 でない・時間切れ）の説明。成功なら None。
fn failure(r: &kpc::judge::Run) -> Option<String> {
    if r.too_much {
        return Some(format!(
            "出力が多すぎる（{} MiB を超えた）",
            kpc::judge::OUTPUT_LIMIT >> 20
        ));
    }
    if r.timed_out {
        return Some(format!("時間切れ（{} 秒）", RUN_LIMIT.as_secs()));
    }
    match r.code {
        Some(0) => None,
        Some(101) => {
            // `実行時エラー[X0001]`（番号は stderr の行から取る）
            let err = String::from_utf8_lossy(&r.stderr);
            let code = err.lines().find_map(|l| {
                let at = l.find("実行時エラー")?;
                kpc_lsp::driver::split_runtime_error(&l[at..])?.0
            });
            Some(match code {
                Some(c) => format!("実行時エラー[{c}]"),
                None => "実行時エラー".into(),
            })
        }
        Some(c) => Some(format!("終了コード {c}")),
        None => Some("シグナルで止まった".into()),
    }
}

/// `kpc run`：デバッグ用をコンパイルして 1 回動かす（全体 10 章）。入出力は端末のまま。
fn run_program(args: &[String]) -> ExitCode {
    let no_input = args.iter().any(|a| a == "--no-input");
    let rest: Vec<String> = args
        .iter()
        .filter(|a| *a != "--no-input")
        .cloned()
        .collect();
    if rest.len() != 1 || rest[0].starts_with("--") {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let (path, text) = match read_input(&rest) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let Some(built) = build_debug(&text, &file_name_of(&path), kpc::RootKind::Top, "main") else {
        return ExitCode::from(1);
    };
    let stdin = if no_input {
        std::process::Stdio::null()
    } else {
        std::process::Stdio::inherit()
    };
    match std::process::Command::new(&built.exe).stdin(stdin).status() {
        Ok(s) => match s.code() {
            Some(c) => ExitCode::from(c.clamp(0, 255) as u8),
            None => {
                eprintln!("シグナルで止まった");
                ExitCode::from(1)
            }
        },
        Err(e) => {
            eprintln!("{}: 実行できない: {e}", built.exe.display());
            ExitCode::from(1)
        }
    }
}

/// `kpc test`：すべての sample をデバッグ用で動かして照合する。
fn test(args: &[String]) -> ExitCode {
    if args.len() != 1 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let (path, text) = match read_input(args) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let Some(built) = build_debug(&text, &file_name_of(&path), kpc::RootKind::Top, "main") else {
        return ExitCode::from(1);
    };
    let Some(info) = kpc::judge::test_info(&text) else {
        return ExitCode::from(1);
    };
    if info.samples.is_empty() {
        println!("sample が無い");
        return ExitCode::SUCCESS;
    }
    let mut ok = 0;
    for (i, (input, expected)) in info.samples.iter().enumerate() {
        let n = i + 1;
        let r = match kpc::judge::run(&built.exe, &[], input, RUN_LIMIT) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("実行できない: {e}");
                return ExitCode::from(1);
            }
        };
        if let Some(why) = failure(&r) {
            println!("sample {n}: {why}");
            print!("{}", show(&r.stderr));
        } else if kpc::judge::same_output(&r.stdout, expected, info.eps) {
            println!("sample {n}: OK");
            ok += 1;
        } else {
            println!(
                "sample {n}: 不一致\n--- 入力 ---\n{}--- 期待 ---\n{}--- 実際 ---\n{}",
                show(input),
                show(expected),
                show(&r.stdout)
            );
            if !r.stderr.is_empty() {
                print!("--- stderr ---\n{}", show(&r.stderr));
            }
        }
    }
    let all = info.samples.len();
    println!("{ok} / {all} 通過");
    if ok == all {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// `kpc stress`：gen の出力を本体と brute に与えて比べる。
fn stress(args: &[String]) -> ExitCode {
    let mut iter: u64 = 100;
    let mut seed: Option<u64> = None;
    let mut input: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let num = |v: Option<&String>| v.and_then(|s| s.parse::<u64>().ok());
        match a.as_str() {
            "--iter" => match num(it.next()) {
                Some(n) => iter = n,
                None => {
                    eprintln!("--iter の後に回数が要る\n{USAGE}");
                    return ExitCode::from(2);
                }
            },
            "--seed" => match num(it.next()) {
                Some(n) => seed = Some(n),
                None => {
                    eprintln!("--seed の後に 0 以上の整数が要る\n{USAGE}");
                    return ExitCode::from(2);
                }
            },
            s if s.starts_with('-') => {
                eprintln!("知らないオプション: {s}\n{USAGE}");
                return ExitCode::from(2);
            }
            s => input.push(s.to_string()),
        }
    }
    if input.len() != 1 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let (path, text) = match read_input(&input) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let name = file_name_of(&path);
    let built: Vec<Built> = [
        (kpc::RootKind::Top, "main"),
        (kpc::RootKind::Gen, "gen"),
        (kpc::RootKind::Brute, "brute"),
    ]
    .iter()
    .filter_map(|(r, tag)| build_debug(&text, &name, *r, tag))
    .collect();
    let [main, gen_, brute] = built.as_slice() else {
        return ExitCode::from(1);
    };
    let eps = kpc::judge::test_info(&text).and_then(|t| t.eps);
    // シードは --seed か実行時刻から。i 回目は start + i（表示して再現できるようにする）。
    let start = seed.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_secs() % 1_000_000_007)
    });
    println!("シード {start} から {iter} 回");
    for i in 0..iter {
        let s = start.wrapping_add(i) % (i64::MAX as u64);
        let run = |exe: &Path, args: &[String], input: &[u8]| {
            kpc::judge::run(exe, args, input, RUN_LIMIT)
        };
        let g = match run(&gen_.exe, &[s.to_string()], &[]) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("実行できない: {e}");
                return ExitCode::from(1);
            }
        };
        if let Some(why) = failure(&g) {
            println!("gen が失敗した（シード {s}）: {why}\n{}", show(&g.stderr));
            return ExitCode::from(1);
        }
        let (Ok(m), Ok(b)) = (
            run(&main.exe, &[], &g.stdout),
            run(&brute.exe, &[], &g.stdout),
        ) else {
            eprintln!("実行できない");
            return ExitCode::from(1);
        };
        let bad = match (failure(&m), failure(&b)) {
            (Some(w), _) => Some(format!("本体が失敗した: {w}")),
            (None, Some(w)) => Some(format!("brute が失敗した: {w}")),
            (None, None) if !kpc::judge::same_output(&m.stdout, &b.stdout, eps) => {
                Some("本体と brute の出力が違う".to_string())
            }
            _ => None,
        };
        if let Some(why) = bad {
            println!(
                "{} 回目（シード {s}）: {why}\n--- 入力 ---\n{}--- 本体 ---\n{}--- brute ---\n{}",
                i + 1,
                show(&g.stdout),
                show(&m.stdout),
                show(&b.stdout)
            );
            for (who, r) in [("本体", &m), ("brute", &b)] {
                if !r.stderr.is_empty() {
                    print!("--- {who} の stderr ---\n{}", show(&r.stderr));
                }
            }
            return ExitCode::from(1);
        }
    }
    println!("{iter} 回とも一致");
    ExitCode::SUCCESS
}

/// 計測の時間（`--limit`）が来てから、外から止めるまでの余裕（秒）。時間はプログラムが動き出してから
/// 自分で測るので、混んでいて起動が遅れても結果を書けるように長めに取る。ふつうは待たない。
const PROFILE_GRACE: u64 = 30;

/// 計測の結果が無かった理由。
fn profile_failure(r: &kpc::judge::Run, limit: u64) -> String {
    if r.timed_out {
        return format!(
            "起動してから {} 秒たっても止まらなかった（`--limit` は {limit} 秒）",
            limit + PROFILE_GRACE
        );
    }
    failure(r).unwrap_or_else(|| "結果が無い".into())
}

/// `kpc profile`：行ごとの実行回数（`docs/design/visual.md` 2 章）。
fn profile(args: &[String]) -> ExitCode {
    use std::io::{IsTerminal, Read};
    let (mut use_gen, mut json) = (false, false);
    let (mut seed, mut limit) = (1u64, 10u64);
    let mut input: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--gen" => use_gen = true,
            "--json" => json = true,
            "--seed" | "--limit" => {
                let v = it.next().and_then(|s| s.parse::<u64>().ok());
                match v {
                    Some(v) if a == "--seed" => seed = v,
                    Some(v) if (1..=3600).contains(&v) => limit = v,
                    _ => {
                        eprintln!("{a} の後の数が正しくない\n{USAGE}");
                        return ExitCode::from(2);
                    }
                }
            }
            s if s.starts_with('-') => {
                eprintln!("知らないオプション: {s}\n{USAGE}");
                return ExitCode::from(2);
            }
            s => input.push(s.to_string()),
        }
    }
    if input.len() != 1 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let (path, text) = match read_input(&input) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let name = file_name_of(&path);
    let dir = work_dir();
    let r = profile_run(&text, &name, dir, use_gen.then_some(seed), limit, || {
        let mut b = Vec::new();
        std::io::stdin().read_to_end(&mut b).map(|_| b)
    });
    let (out, run) = match r {
        Ok(x) => x,
        Err(m) => {
            eprint!("{}", show(m.as_bytes()));
            return ExitCode::from(1);
        }
    };
    let p = kpc::profile::parse(&out);
    let Some(p) = p else {
        let why = profile_failure(&run, limit);
        eprintln!("計測できなかった: {why}\n{}", show(&run.stderr));
        return ExitCode::from(1);
    };
    if json {
        print!("{out}");
    } else {
        let color = std::io::stdout().is_terminal();
        print!("{}", kpc::profile::render(&text, &p, color));
    }
    if !p.finished {
        eprintln!("{limit} 秒で終わらなかったので、そこまでの回数");
    }
    eprint!("{}", kpc::profile::slow_notes(&name, &p));
    eprint!("{}", show(&run.stderr));
    ExitCode::SUCCESS
}

/// 計測用にコンパイルして 1 回動かす。`seed` があれば `gen` の出力を、無ければ `stdin` を入力にする。
/// 結果の JSON と実行の結果を返す。
fn profile_run(
    text: &[u8],
    name: &str,
    dir: &Path,
    seed: Option<u64>,
    limit: u64,
    stdin: impl FnOnce() -> std::io::Result<Vec<u8>>,
) -> Result<(String, kpc::judge::Run), String> {
    let compile = |root: kpc::RootKind, profile: bool, tag: &str| {
        let outcome = kpc::convert(
            text,
            &kpc::Options {
                mode: Mode::Submit,
                root,
                line_directives: false,
                profile,
                trace: false,
                src_name: name.to_string(),
                out_name: format!("{tag}.cpp"),
            },
        );
        let Some(e) = outcome.emitted else {
            return Err(outcome.diagnostics);
        };
        if profile {
            eprint!("{}", outcome.diagnostics);
        }
        let Some(g) = kpc::gxx::find() else {
            return Err("g++ が見つからない（KPC_GXX で指定できる）".into());
        };
        let (cpp, exe) = (dir.join(format!("{tag}.cpp")), dir.join(tag));
        std::fs::write(&cpp, e.cpp).map_err(|e| format!("{}: 書けない: {e}", cpp.display()))?;
        g.compile(&cpp, &exe, Mode::Submit)?;
        Ok(exe)
    };
    let main = compile(kpc::RootKind::Top, true, "main")?;
    let io = |e: std::io::Error| format!("実行できない: {e}");
    let input = match seed {
        None => stdin().map_err(io)?,
        Some(s) => {
            let exe = compile(kpc::RootKind::Gen, false, "gen")?;
            let g = kpc::judge::run(&exe, &[s.to_string()], &[], RUN_LIMIT).map_err(io)?;
            if let Some(why) = failure(&g) {
                return Err(format!(
                    "gen が失敗した（シード {s}）: {why}\n{}",
                    show(&g.stderr)
                ));
            }
            g.stdout
        }
    };
    let out = dir.join("profile.json");
    let env = [
        ("KPC_PROFILE_OUT", out.to_string_lossy().into_owned()),
        ("KPC_PROFILE_LIMIT_MS", (limit * 1000).to_string()),
    ];
    // 時間切れの結果はプログラムが自分で書くので、外から止めるのは余裕を見て少し後
    let wait = std::time::Duration::from_secs(limit + PROFILE_GRACE);
    let run = kpc::judge::run_with_env(&main, &env, &input, wait).map_err(io)?;
    Ok((std::fs::read_to_string(&out).unwrap_or_default(), run))
}

/// `kpc lsp`：言語サーバー。
fn lsp(args: &[String]) -> ExitCode {
    if !args.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    match kpc_lsp::run_stdio(std::sync::Arc::new(kpc::samples::LspDriver)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kpc lsp: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_failure_tells_the_real_wait() {
        let run = |code, timed_out| kpc::judge::Run {
            code,
            stdout: Vec::new(),
            stderr: Vec::new(),
            timed_out,
            too_much: false,
            cancelled: false,
        };
        assert_eq!(
            profile_failure(&run(None, true), 1),
            "起動してから 31 秒たっても止まらなかった（`--limit` は 1 秒）"
        );
        assert_eq!(profile_failure(&run(Some(3), false), 1), "終了コード 3");
        assert_eq!(profile_failure(&run(Some(0), false), 1), "結果が無い");
    }
}
