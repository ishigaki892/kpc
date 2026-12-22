//! 通しテスト（CLAUDE.md 6 章、C++出力 12 章）。`tests/programs/` の .kp を変換し、
//! g++ でコンパイルして動かす。
//!
//! - `run/<名前>.kp`・`header/<名前>.kp`：両モードで、`<名前>.in`（無ければ空）を与えた出力が `<名前>.out` と
//!   一致し、終了コードが 0
//! - `rterr/<名前>.kp`：デバッグ用で、終了コードが 101、stderr が `<名前>.err`、それまでの
//!   stdout が `<名前>.out` と一致
//! - g++ を使わない確認：決定性（2 回変換してバイト列が同じ）、先頭コメントの往復
//!   （`header/` は行末の `\\`・`*/`・`??/`・空行・CRLF を含む元のコード）
//! - デバッグ用と提出用の出力が同じことは `run` の両モードの照合で確かめる
//!
//! g++ が見つからない環境では、g++ を使うテストは何もせずに通る（理由を表示する）。
//! ファイル名は固定の `main.kp`・`main.cpp` を渡す。

use kpc::{Mode, Options, convert, gxx};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn programs_dir(sub: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs")
        .join(sub)
}

/// ディレクトリの .kp を名前の順に返す。
fn kp_files(sub: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(programs_dir(sub))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "kp"))
        .collect();
    v.sort();
    v
}

fn read_or_empty(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap_or_default()
}

fn opts_root(mode: Mode, root: kpc::RootKind) -> Options {
    Options {
        mode,
        root,
        line_directives: true,
        profile: false,
        trace: false,
        src_name: "main.kp".into(),
        out_name: "main.cpp".into(),
    }
}

fn to_cpp(kp: &Path, mode: Mode) -> String {
    to_cpp_root(kp, mode, kpc::RootKind::Top)
}

fn to_cpp_root(kp: &Path, mode: Mode, root: kpc::RootKind) -> String {
    let text = std::fs::read(kp).unwrap();
    let o = convert(&text, &opts_root(mode, root));
    match o.emitted {
        Some(e) => e.cpp,
        None => panic!("{}: 変換できない:\n{}", kp.display(), o.diagnostics),
    }
}

fn work_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("kpc-test-{}", std::process::id()))
        .join(name);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct RunResult {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// g++ と実行を同時に動かす数をコア数までに抑える（このファイルのテスト全体で共通）。
/// 全ファイル分を一度に起動すると取り合いになって、かえって遅くなる。
struct Slots {
    free: std::sync::Mutex<usize>,
    cv: std::sync::Condvar,
}

struct Slot(&'static Slots);

fn slot() -> Slot {
    static SLOTS: std::sync::OnceLock<Slots> = std::sync::OnceLock::new();
    let s = SLOTS.get_or_init(|| Slots {
        free: std::sync::Mutex::new(std::thread::available_parallelism().map_or(4, |n| n.get())),
        cv: std::sync::Condvar::new(),
    });
    let mut n =
        s.cv.wait_while(s.free.lock().unwrap(), |n| *n == 0)
            .unwrap();
    *n -= 1;
    Slot(s)
}

impl Drop for Slot {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap() += 1;
        self.0.cv.notify_one();
    }
}

/// `<bits/stdc++.h>` をモードごとに 1 回だけプリコンパイルしたヘッダ（`-include` で渡す）。
/// コンパイルの時間のほとんどはこのヘッダの解析なので、使い回す。作れなければ None で、
/// 素のコンパイルにする。素の経路は `driver` と samples.rs のテストが通る。
fn pch(g: &gxx::Gxx, mode: Mode) -> Option<&'static Path> {
    static DEBUG: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    static SUBMIT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let (cell, name) = match mode {
        Mode::Debug => (&DEBUG, "pch-debug"),
        Mode::Submit => (&SUBMIT, "pch-submit"),
    };
    cell.get_or_init(|| {
        let h = work_dir(name).join("pre.h");
        std::fs::write(&h, "#include <bits/stdc++.h>\n").ok()?;
        let ok = Command::new(&g.cmd)
            .args(g.flags(mode))
            .args(["-x", "c++-header"])
            .arg(&h)
            .arg("-o")
            .arg(h.with_extension("h.gch"))
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(h)
    })
    .as_deref()
}

/// [`gxx::Gxx::compile`] と同じフラグで、プリコンパイルしたヘッダを使ってコンパイルする。
fn compile(g: &gxx::Gxx, cpp: &Path, exe: &Path, mode: Mode) -> Result<(), String> {
    let Some(h) = pch(g, mode) else {
        return g.compile(cpp, exe, mode);
    };
    let o = Command::new(&g.cmd)
        .args(g.flags(mode))
        .arg("-include")
        .arg(h)
        .arg(cpp)
        .arg("-o")
        .arg(exe)
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(s(&o.stderr))
    }
}

/// 変換 → コンパイル → 実行。コンパイルに失敗したら g++ のメッセージ付きで panic する。
fn build_and_run(g: &gxx::Gxx, kp: &Path, mode: Mode, input: &[u8]) -> RunResult {
    build_and_run_root(g, kp, mode, kpc::RootKind::Top, input)
}

fn build_and_run_root(
    g: &gxx::Gxx,
    kp: &Path,
    mode: Mode,
    root: kpc::RootKind,
    input: &[u8],
) -> RunResult {
    let tag = match (mode, root) {
        (Mode::Debug, kpc::RootKind::Top) => "debug",
        (Mode::Submit, kpc::RootKind::Top) => "submit",
        (Mode::Debug, kpc::RootKind::Gen) => "gen-debug",
        (Mode::Submit, kpc::RootKind::Gen) => "gen-submit",
        (Mode::Debug, kpc::RootKind::Brute) => "brute-debug",
        (Mode::Submit, kpc::RootKind::Brute) => "brute-submit",
    };
    let stem = kp.file_stem().unwrap().to_string_lossy();
    let parent = kp.parent().unwrap().file_name().unwrap().to_string_lossy();
    let dir = work_dir(&format!("{parent}-{stem}-{tag}"));
    let cpp = dir.join("main.cpp");
    let exe = dir.join("main");
    let src = to_cpp_root(kp, mode, root);
    std::fs::write(&cpp, &src).unwrap();
    let _slot = slot();
    // ヘッダを -include で渡すので、出力が自分で読み込んでいることは別に確かめる
    assert!(
        src.contains("\n#include <bits/stdc++.h>\n"),
        "{}: <bits/stdc++.h> の include が無い",
        kp.display()
    );
    if let Err(msg) = compile(g, &cpp, &exe, mode) {
        panic!(
            "{} ({tag}): g++ が通らない:\n{msg}\n--- #line を外した C++ ---\n{}",
            kp.display(),
            kpc_emit_strip(&src)
        );
    }
    let mut child = Command::new(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    RunResult {
        code: out.status.code(),
        stdout: out.stdout,
        stderr: out.stderr,
    }
}

fn kpc_emit_strip(src: &str) -> String {
    src.lines()
        .filter(|l| !l.starts_with("#line "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn s(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// 全部の組を並べて動かし、失敗をまとめて報告する。
fn run_all<T, F>(jobs: Vec<T>, f: F)
where
    T: Sync,
    F: Fn(&T) -> Result<(), String> + Sync,
{
    let errors: Vec<String> = std::thread::scope(|sc| {
        let hs: Vec<_> =
            jobs.iter()
                .map(|p| {
                    let f = &f;
                    sc.spawn(move || {
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(p)))
                            .unwrap_or_else(|e| {
                                Err(e
                                    .downcast_ref::<String>()
                                    .cloned()
                                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                                    .unwrap_or_default())
                            })
                    })
                })
                .collect();
        hs.into_iter()
            .filter_map(|h| h.join().unwrap().err())
            .collect()
    });
    assert!(errors.is_empty(), "\n{}", errors.join("\n\n"));
}

fn gxx_or_skip() -> Option<&'static gxx::Gxx> {
    let g = gxx::find();
    if g.is_none() {
        eprintln!("g++ が見つからないので飛ばす（KPC_GXX で指定できる）");
    }
    g
}

/// ACL を使うテスト（`tests/programs/acl/…`）は `KPC_ACL_DIR` が無ければ飛ばす。
fn acl_files(sub: &str, g: &gxx::Gxx) -> Vec<PathBuf> {
    let files = kp_files(&format!("acl/{sub}"));
    if g.acl_dir.is_none() && !files.is_empty() {
        eprintln!("KPC_ACL_DIR が無いので ACL を使うテストを飛ばす");
        return Vec::new();
    }
    files
}

#[test]
fn run_programs() {
    let Some(g) = gxx_or_skip() else { return };
    let mut files = kp_files("run");
    files.extend(kp_files("header"));
    files.extend(acl_files("run", g));
    run_all(files, |kp| {
        let input = read_or_empty(&kp.with_extension("in"));
        let expected = read_or_empty(&kp.with_extension("out"));
        for mode in [Mode::Debug, Mode::Submit] {
            let r = build_and_run(g, kp, mode, &input);
            if r.code != Some(0) || r.stdout != expected {
                return Err(format!(
                    "{} ({mode:?}): 終了コード {:?}\n--- 期待 ---\n{}--- 実際 ---\n{}--- stderr ---\n{}",
                    kp.display(),
                    r.code,
                    s(&expected),
                    s(&r.stdout),
                    s(&r.stderr)
                ));
            }
        }
        Ok(())
    });
}

#[test]
fn runtime_errors() {
    let Some(g) = gxx_or_skip() else { return };
    let mut files = kp_files("rterr");
    files.extend(acl_files("rterr", g));
    run_all(files, |kp| {
        let input = read_or_empty(&kp.with_extension("in"));
        let out = read_or_empty(&kp.with_extension("out"));
        let err = read_or_empty(&kp.with_extension("err"));
        let r = build_and_run(g, kp, Mode::Debug, &input);
        if r.code != Some(101) || r.stdout != out || r.stderr != err {
            return Err(format!(
                "{}: 終了コード {:?}（期待 101）\n--- stdout 期待 ---\n{}--- stdout 実際 ---\n{}--- stderr 期待 ---\n{}--- stderr 実際 ---\n{}",
                kp.display(),
                r.code,
                s(&out),
                s(&r.stdout),
                s(&err),
                s(&r.stderr)
            ));
        }
        Ok(())
    });
}

/// gen / brute の根（`tests/programs/roots`）：本体は `.out`、gen は `.gen.out`、brute は
/// `.brute.out` と比べる。入力は本体と brute が `.in`、gen は無し（`@seed` で決める）。
#[test]
fn roots() {
    let Some(g) = gxx_or_skip() else { return };
    let mut jobs = Vec::new();
    for kp in kp_files("roots") {
        for (root, ext) in [
            (kpc::RootKind::Top, "out"),
            (kpc::RootKind::Gen, "gen.out"),
            (kpc::RootKind::Brute, "brute.out"),
        ] {
            for mode in [Mode::Debug, Mode::Submit] {
                jobs.push((kp.clone(), root, ext, mode));
            }
        }
    }
    run_all(jobs, |(kp, root, ext, mode)| {
        let input = match root {
            kpc::RootKind::Gen => Vec::new(),
            _ => read_or_empty(&kp.with_extension("in")),
        };
        let expected = read_or_empty(&kp.with_extension(ext));
        let r = build_and_run_root(g, kp, *mode, *root, &input);
        if r.code != Some(0) || r.stdout != expected {
            return Err(format!(
                "{} ({root:?} {mode:?}): 終了コード {:?}\n--- 期待 ---\n{}--- 実際 ---\n{}--- stderr ---\n{}",
                kp.display(),
                r.code,
                s(&expected),
                s(&r.stdout),
                s(&r.stderr)
            ));
        }
        Ok(())
    });
}

/// ドライバの `kpc test` / `kpc stress`（`tests/programs/driver`）を実行ファイルで動かす。
#[test]
fn driver() {
    if gxx_or_skip().is_none() {
        return;
    }
    // どれも別のプロセス（作業用のディレクトリも別）なので並べて動かす
    type Case = (
        &'static [&'static str],
        &'static str,
        &'static [&'static str],
        fn(Option<i32>, &str, &str),
    );
    let cases: Vec<Case> = vec![
        (&["test"], "driver/samples_ok.kp", &[], |c, out, _| {
            assert_eq!(c, Some(0), "{out}");
            assert!(out.contains("2 / 2 通過"), "{out}");
        }),
        (&["test"], "driver/samples_ng.kp", &[], |c, out, _| {
            assert_eq!(c, Some(1), "{out}");
            assert!(
                out.contains("sample 2: 不一致") && out.contains("1 / 2 通過"),
                "{out}"
            );
        }),
        (
            &["stress"],
            "roots/stress.kp",
            &["--iter", "5", "--seed", "1"],
            |c, out, _| assert_eq!(c, Some(0), "{out}"),
        ),
        (
            &["stress"],
            "driver/stress_bug.kp",
            &["--iter", "200", "--seed", "1"],
            |c, out, _| {
                assert_eq!(c, Some(1), "{out}");
                assert!(
                    out.contains("（シード 4）: 本体と brute の出力が違う"),
                    "{out}"
                );
            },
        ),
        // kpc run：標準入力はそのまま渡し、--no-input なら空。終了コードはプログラムのもの
        (&["run"], "driver/run_read.kp", &[], |c, out, _| {
            assert_eq!((c, out), (Some(0), "hello\n42\n"));
        }),
        (
            &["run", "--no-input"],
            "driver/run_read.kp",
            &[],
            |c, out, err| {
                assert_eq!((c, out), (Some(101), "hello\n"));
                assert!(
                    err.contains("run_read.kp:2:6: 実行時エラー[X0014]"),
                    "{err}"
                );
            },
        ),
    ];
    run_all(cases, |(before, file, after, check)| {
        use std::io::Write;
        let _slot = slot();
        let mut child = Command::new(env!("CARGO_BIN_EXE_kpc"))
            .args(*before)
            .arg(programs_dir(file))
            .args(*after)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // 標準入力を読まないコマンドが先に終わっていても、ここでは問題にしない
        let _ = child.stdin.take().unwrap().write_all(b"21\n");
        let o = child.wait_with_output().unwrap();
        check(o.status.code(), &s(&o.stdout), &s(&o.stderr));
        Ok(())
    });
}

fn all_programs() -> Vec<PathBuf> {
    let mut v = kp_files("run");
    v.extend(kp_files("rterr"));
    v.extend(kp_files("header"));
    v.extend(kp_files("acl/run"));
    v.extend(kp_files("acl/rterr"));
    v.extend(kp_files("roots"));
    v
}

#[test]
fn deterministic() {
    for kp in all_programs() {
        for mode in [Mode::Debug, Mode::Submit] {
            assert_eq!(to_cpp(&kp, mode), to_cpp(&kp, mode), "{}", kp.display());
        }
    }
}

/// 先頭コメントから `// `（空行は `//`）と ` (EOL)` を外すと、改行を LF にそろえた元の
/// ファイルと一致する（C++出力 9.4）。元のファイルの末尾に改行が無ければ足して比べる
/// （open-questions Q6）。
#[test]
fn header_round_trip() {
    const BEGIN: &str = "// ===== 元のコード (main.kp) =====";
    const END: &str = "// ===== 元のコードここまで =====";
    for kp in all_programs() {
        let mut expected = std::fs::read(&kp).unwrap();
        expected = s(&expected).replace("\r\n", "\n").into_bytes();
        if !expected.is_empty() && !expected.ends_with(b"\n") {
            expected.push(b'\n');
        }
        for mode in [Mode::Debug, Mode::Submit] {
            let cpp = to_cpp(&kp, mode);
            let body: Vec<&str> = cpp
                .lines()
                .skip_while(|l| *l != BEGIN)
                .skip(1)
                .take_while(|l| *l != END)
                .collect();
            let mut got = String::new();
            for l in body {
                let l = l.strip_suffix(" (EOL)").unwrap_or(l);
                let l = if l == "//" {
                    ""
                } else {
                    l.strip_prefix("// ").expect("行が `// ` で始まらない")
                };
                got.push_str(l);
                got.push('\n');
            }
            assert_eq!(got, s(&expected), "{} ({mode:?})", kp.display());
        }
    }
}
