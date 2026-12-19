//! kpc：競プロ専用言語 → C++ 変換器のドライバ（全体 10 章）。
//!
//! 今は開発用のサブコマンドだけを持つ。
//! - `kpc lex <file>`：トークン列を表示
//! - `kpc parse <file>`：AST の S 式と診断を表示

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::{dump_tokens, lex, new_interner, parse_source, sexpr::ast_to_sexpr};
use std::process::ExitCode;

/// 変換を動かすスレッドのスタックの大きさ。各段階は木を再帰でたどるので、
/// 長い演算子の連鎖（深い AST）でもあふれないよう大きく取る。
const STACK_SIZE: usize = 256 << 20;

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
    if args.len() != 3 {
        eprintln!("使い方: kpc <lex|parse> <file.kp>");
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
