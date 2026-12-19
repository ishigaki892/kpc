//! 壊れた入力でも字句解析と構文解析が必ず終わり、パニックしないこと（字句・構文 11.1）。
//!
//! `cargo fuzz`（fuzz/ ディレクトリ）と同じことを、決定的な乱数で通常のテストとしても確かめる。
//! ランダムなバイト列と、正しいプログラムのトークンを消したり入れ替えたりした入力を使う。

mod common;

use kpc_base::{DiagnosticSink, StrTable};
use kpc_syntax::{TokenKind, lex, new_interner, parse_source};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

/// xorshift64*。外部のクレートを使わずに決定的な乱数を作る。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn parse_all(src: &[u8]) {
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let r = parse_source(src, &mut interner, &mut strs, &mut sink);
    common::check_node_ids(&r.ast);
}

/// 入力の束を別スレッドで解析し、時間内に終わることを確かめる。
fn run_with_timeout(inputs: Vec<Vec<u8>>) {
    let (tx, rx) = mpsc::channel();
    // ドライバと同じく大きなスタックで動かす（長い演算子の連鎖は AST が深くなるため）。
    let handle = std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(move || {
            for (i, src) in inputs.iter().enumerate() {
                tx.send(Some((i, src.clone()))).unwrap();
                parse_all(src);
            }
            tx.send(None).unwrap();
        })
        .unwrap();
    let mut current: Option<(usize, Vec<u8>)> = None;
    loop {
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Some(x)) => current = Some(x),
            Ok(None) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let (i, src) = current.unwrap_or_default();
                panic!(
                    "入力 {i} の解析が終わらない: {:?}",
                    String::from_utf8_lossy(&src)
                );
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let (i, src) = current.unwrap_or_default();
                // スレッドがパニックした。
                let _ = handle.join();
                panic!(
                    "入力 {i} でパニックした: {:?}",
                    String::from_utf8_lossy(&src)
                );
            }
        }
    }
    handle.join().unwrap();
}

/// kpc のドライバが解析を動かすスレッドのスタックの大きさと同じ。
const STACK_SIZE: usize = 256 << 20;

const ALPHABET: &[u8] = b"abfxyz019_ \n\t\r(){}[]<>=+-*/^%&|!~.,;:'\"@#?\\`$\xE3\x81\x82";

#[test]
fn random_bytes() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut inputs = Vec::new();
    for _ in 0..3000 {
        let len = rng.below(60);
        let s: Vec<u8> = (0..len)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        inputs.push(s);
    }
    for _ in 0..300 {
        let len = rng.below(40);
        let s: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        inputs.push(s);
    }
    run_with_timeout(inputs);
}

fn corpus() -> Vec<Vec<u8>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs");
    let mut v = Vec::new();
    for dir in ["spec", "syntax"] {
        let mut files: Vec<_> = std::fs::read_dir(root.join(dir))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        for p in files {
            v.push(std::fs::read(p).unwrap());
        }
    }
    v
}

#[test]
fn mutated_programs() {
    let mut rng = Rng(0xdead_beef_cafe_f00d);
    let mut inputs = Vec::new();
    for src in corpus() {
        // トークンの範囲を求める。
        let mut interner = new_interner();
        let mut strs = StrTable::new();
        let mut sink = DiagnosticSink::new();
        let toks = lex(&src, &mut interner, &mut strs, &mut sink);
        let spans: Vec<(usize, usize)> = toks
            .iter()
            .filter(|t| t.kind != TokenKind::Eof)
            .map(|t| (t.span.lo as usize, t.span.hi as usize))
            .collect();
        if spans.is_empty() {
            continue;
        }
        for _ in 0..120 {
            let mut s = src.clone();
            let edits = 1 + rng.below(3);
            for _ in 0..edits {
                let (lo, hi) = spans[rng.below(spans.len())];
                if hi > s.len() || lo > hi {
                    continue;
                }
                match rng.below(4) {
                    // 消す
                    0 => {
                        s.drain(lo..hi);
                    }
                    // 別のトークンの綴りで置き換える
                    1 => {
                        let (a, b) = spans[rng.below(spans.len())];
                        let rep = src[a..b].to_vec();
                        s.splice(lo..hi, rep);
                    }
                    // 別のトークンを前に挿す
                    2 => {
                        let (a, b) = spans[rng.below(spans.len())];
                        let rep = src[a..b].to_vec();
                        s.splice(lo..lo, rep);
                    }
                    // 1 バイトを記号に変える
                    _ => {
                        if lo < s.len() {
                            s[lo] = ALPHABET[rng.below(ALPHABET.len())];
                        }
                    }
                }
            }
            inputs.push(s);
        }
        // 途中で切ったもの
        for _ in 0..20 {
            let cut = rng.below(src.len() + 1);
            inputs.push(src[..cut].to_vec());
        }
    }
    run_with_timeout(inputs);
}

#[test]
fn deeply_nested() {
    let mut inputs = Vec::new();
    inputs.push("(".repeat(2000).into_bytes());
    inputs.push("[".repeat(2000).into_bytes());
    inputs.push("{".repeat(2000).into_bytes());
    inputs.push(format!("x = {}1{}", "(".repeat(500), ")".repeat(500)).into_bytes());
    inputs.push("f\"{".repeat(300).into_bytes());
    inputs.push("-".repeat(3000).into_bytes());
    inputs.push(format!("if a {{ }}{}", " else if a { }".repeat(1000)).into_bytes());
    // 長い演算子の連鎖（解析は反復だが AST は深い）
    inputs.push(format!("x = 1{}", " + 1".repeat(20000)).into_bytes());
    inputs.push(format!("x = a{}", ".f()".repeat(20000)).into_bytes());
    inputs.push(format!("x = a{}", "[0]".repeat(20000)).into_bytes());
    run_with_timeout(inputs);
}
