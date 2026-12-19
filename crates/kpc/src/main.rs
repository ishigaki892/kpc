//! kpc：競プロ専用言語 → C++ 変換器のドライバ（全体 10 章）。
//!
//! - `kpc build [--debug] [--no-line] [--gen|--brute] [-o <出力>] <file.kp>`：C++ を書き出す
//!   （`--gen` / `--brute` はその根のプログラム）。出力の既定は
//!   提出用が `<名前>.cpp`、デバッグ用が `<名前>.debug.cpp`（`-o -` で標準出力）。デバッグ用は
//!   `<出力>.lldbinit`・`<出力>.gdbinit` も書く
//! - 開発用：`kpc lex <file>`（トークン列）、`kpc parse <file>`（AST の S 式と診断）

use kpc::Mode;
use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::{dump_tokens, lex, new_interner, parse_source, sexpr::ast_to_sexpr};
use std::path::Path;
use std::process::ExitCode;

/// 変換を動かすスレッドのスタックの大きさ。各段階は木を再帰でたどるので、
/// 長い演算子の連鎖（深い AST）でもあふれないよう大きく取る。
const STACK_SIZE: usize = 256 << 20;

const USAGE: &str = "使い方: kpc build [--debug] [--no-line] [--gen|--brute] [-o <出力>] <file.kp>\n       kpc <lex|parse> <file.kp>";

fn main() -> ExitCode {
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(run)
        .expect("スレッドを作れない")
        .join()
        .unwrap_or(ExitCode::from(101))
}

fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("build") {
        return build(&args[2..]);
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

fn build(args: &[String]) -> ExitCode {
    let mut mode = Mode::Submit;
    let mut line_directives = true;
    let mut out: Option<String> = None;
    let mut input: Option<String> = None;
    let mut it = args.iter();
    let mut root = kpc::RootKind::Top;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--debug" => mode = Mode::Debug,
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
    let path = Path::new(&input);
    let text = match std::fs::read(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{input}: 読めない: {e}");
            return ExitCode::from(2);
        }
    };
    let out = out.unwrap_or_else(|| {
        let ext = if mode == Mode::Debug {
            "debug.cpp"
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
    let opts = kpc::Options {
        mode,
        root,
        line_directives,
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
