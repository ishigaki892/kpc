//! g++ を探して呼び出す（CLAUDE.md 1 章・6 章、C++出力 12 章）。
//!
//! - コマンド名は `KPC_GXX` で渡す。無ければ `g++-15`・`g++-16`・`g++-14`・`g++` の順に探す
//! - ACL のインクルードパスは `KPC_ACL_DIR`（あれば `-I` で渡す）
//! - デバッグ用は `-D_GLIBCXX_DEBUG -fsanitize=address,undefined` も付ける。サニタイザは
//!   使えるかを一度だけ試し、使えない環境（ライブラリが無い g++ など）と `KPC_SANITIZE=0` では外す

use crate::Mode;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// 探す g++ の名前の順（`KPC_GXX` が無いとき）。
const CANDIDATES: &[&str] = &["g++-15", "g++-16", "g++-14", "g++"];

/// 両モードに付けるフラグ（C++出力 12 章）。
const BASE_FLAGS: &[&str] = &["-std=gnu++23", "-Wall", "-Wextra", "-Werror=return-type"];
const SANITIZE_FLAGS: &[&str] = &["-fsanitize=address,undefined"];

#[derive(Clone, Debug)]
pub struct Gxx {
    pub cmd: String,
    pub acl_dir: Option<PathBuf>,
    /// デバッグ用でサニタイザを付けるか。
    pub sanitize: bool,
}

/// 使える g++ を探す（結果はプロセスの中で覚えておく）。見つからなければ None。
pub fn find() -> Option<&'static Gxx> {
    static CACHE: OnceLock<Option<Gxx>> = OnceLock::new();
    CACHE.get_or_init(detect).as_ref()
}

fn detect() -> Option<Gxx> {
    let cmd = match std::env::var("KPC_GXX") {
        Ok(c) if !c.is_empty() => c,
        _ => CANDIDATES
            .iter()
            .find(|c| is_gnu(c))
            .map(|c| c.to_string())?,
    };
    let acl_dir = std::env::var_os("KPC_ACL_DIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let sanitize = std::env::var("KPC_SANITIZE").map_or(true, |v| v != "0") && probe_sanitize(&cmd);
    Some(Gxx {
        cmd,
        acl_dir,
        sanitize,
    })
}

/// 設定（LSP 7.13 の `kpc.gxx`・`kpc.aclDir`・`kpc.sanitize`）から g++ を決める。設定が空なら
/// 環境変数 `KPC_GXX`・`KPC_ACL_DIR`、それも無ければ [`find`] と同じ探し方。サニタイザは
/// `sanitize` が真で、その g++ で使えるときだけ付ける。g++ ごとの確かめの結果は覚えておく。
pub fn resolve(cmd: Option<&str>, acl_dir: Option<&str>, sanitize: bool) -> Option<Gxx> {
    /// g++ ごとの（GCC か, サニタイザが使えるか（まだ試していなければ None））。
    type Probed = Mutex<HashMap<String, (bool, Option<bool>)>>;
    static PROBED: OnceLock<Probed> = OnceLock::new();
    let probed = PROBED.get_or_init(|| Mutex::new(HashMap::new()));
    let gnu = |c: &str| {
        let mut m = probed.lock().unwrap();
        m.entry(c.to_string())
            .or_insert_with(|| (is_gnu(c), None))
            .0
    };
    let cmd = match cmd.filter(|c| !c.is_empty()) {
        Some(c) => c.to_string(),
        None => match std::env::var("KPC_GXX") {
            Ok(c) if !c.is_empty() => c,
            _ => CANDIDATES.iter().find(|c| gnu(c)).map(|c| c.to_string())?,
        },
    };
    if !gnu(&cmd) {
        return None;
    }
    let acl_dir = match acl_dir.filter(|d| !d.is_empty()) {
        Some(d) => Some(PathBuf::from(d)),
        None => std::env::var_os("KPC_ACL_DIR")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
    };
    let sanitize = sanitize && {
        let cached = probed.lock().unwrap().get(&cmd).and_then(|e| e.1);
        cached.unwrap_or_else(|| {
            let ok = probe_sanitize(&cmd);
            probed
                .lock()
                .unwrap()
                .entry(cmd.clone())
                .or_insert((true, None))
                .1 = Some(ok);
            ok
        })
    };
    Some(Gxx {
        cmd,
        acl_dir,
        sanitize,
    })
}

/// GCC か（Apple clang の `g++` は `<bits/stdc++.h>` を持たないので外す）。
fn is_gnu(cmd: &str) -> bool {
    Command::new(cmd)
        .arg("--version")
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).contains("clang"))
}

/// サニタイザ付きでリンクして動くかを小さなプログラムで試す。
fn probe_sanitize(cmd: &str) -> bool {
    let dir = std::env::temp_dir().join(format!("kpc-probe-{}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let src = dir.join("p.cpp");
    let exe = dir.join("p");
    let ok = std::fs::write(&src, "int main() { return 0; }\n").is_ok()
        && Command::new(cmd)
            .args(SANITIZE_FLAGS)
            .arg(&src)
            .arg("-o")
            .arg(&exe)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        && Command::new(&exe).status().is_ok_and(|s| s.success());
    let _ = std::fs::remove_dir_all(&dir);
    ok
}

impl Gxx {
    /// g++ に渡す引数（入力と出力を除く）。
    pub fn flags(&self, mode: Mode) -> Vec<String> {
        let mut v: Vec<String> = BASE_FLAGS.iter().map(|s| s.to_string()).collect();
        if let Some(d) = &self.acl_dir {
            v.push(format!("-I{}", d.display()));
        }
        if mode == Mode::Debug {
            v.push("-D_GLIBCXX_DEBUG".into());
            if self.sanitize {
                v.extend(SANITIZE_FLAGS.iter().map(|s| s.to_string()));
            }
        } else {
            v.push("-O2".into());
        }
        v
    }

    /// `cpp` をコンパイルして `exe` を作る。失敗したら g++ のメッセージ全文を返す。
    pub fn compile(&self, cpp: &Path, exe: &Path, mode: Mode) -> Result<(), String> {
        self.compile_cancellable(cpp, exe, mode, &AtomicBool::new(false))
            .map_err(|e| match e {
                CompileError::Failed(m) | CompileError::Env(m) => m,
                CompileError::Cancelled => unreachable!(),
            })
    }

    /// [`Gxx::compile`] と同じ。`cancel` が立ったら g++ を止めて `Cancelled` を返す。
    pub fn compile_cancellable(
        &self,
        cpp: &Path,
        exe: &Path,
        mode: Mode,
        cancel: &AtomicBool,
    ) -> Result<(), CompileError> {
        // ACL を含む C++ だけ、先に ACL があるかを確かめる（無いのは環境の問題で、変換器のバグではない）
        if std::fs::read_to_string(cpp).is_ok_and(|t| uses_acl(&t)) {
            self.check_acl().map_err(CompileError::Env)?;
        }
        let mut child = Command::new(&self.cmd)
            .args(self.flags(mode))
            .arg(cpp)
            .arg("-o")
            .arg(exe)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                CompileError::Env(format!(
                    "g++（{}）を起動できません: {e}。設定 kpc.gxx か環境変数 KPC_GXX に g++（GCC）のコマンドを指定してください",
                    self.cmd
                ))
            })?;
        let mut err = child.stderr.take().unwrap();
        let reader = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = err.read_to_end(&mut b);
            b
        });
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(CompileError::Cancelled);
            }
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => {
                    return Err(CompileError::Failed(format!(
                        "{} を待てない: {e}",
                        self.cmd
                    )));
                }
            }
        };
        let stderr = reader.join().unwrap_or_default();
        if status.success() {
            Ok(())
        } else {
            let msg = String::from_utf8_lossy(&stderr).into_owned();
            Err(if rejects_std(&msg) {
                CompileError::Env(format!(
                    "g++（{}）が古く、-std=gnu++23 を受け付けません。設定 kpc.gxx か環境変数 KPC_GXX に新しい g++（GCC 15 など）のコマンドを指定してください",
                    self.cmd
                ))
            } else {
                CompileError::Failed(msg)
            })
        }
    }
}

/// g++ が `-std=gnu++23` を知らないと言っているか（GCC 10 以前の
/// `g++: error: unrecognized command line option '-std=gnu++23'`）。
fn rejects_std(msg: &str) -> bool {
    msg.lines()
        .any(|l| l.contains("unrecognized command") && l.contains(BASE_FLAGS[0]))
}

/// コンパイルの失敗。
#[derive(Debug)]
pub enum CompileError {
    /// g++ のメッセージ全文。
    Failed(String),
    /// 環境のエラー：C++ が ACL を含むのに `atcoder/all` が見つからない、g++ が
    /// `-std=gnu++23` を受け付けない、g++ を起動できない（設定の仕方を含む文）。
    Env(String),
    Cancelled,
}

/// 出力した C++ が ACL を含むか（C++出力 3 章の include の判定の結果を見る）。
pub fn uses_acl(cpp: &str) -> bool {
    cpp.lines().any(|l| l.trim() == "#include <atcoder/all>")
}

impl Gxx {
    /// `atcoder/all` が g++ のインクルードの探し先（`-I` の ACL の場所、`CPLUS_INCLUDE_PATH`、
    /// g++ の既定の場所）のどこかにあるか。無ければ設定の仕方を含む文を返す。
    /// 結果は g++・ACL の場所・`CPLUS_INCLUDE_PATH` の組ごとに覚えておく。
    pub fn check_acl(&self) -> Result<(), String> {
        type Key = (String, Option<PathBuf>, Option<std::ffi::OsString>);
        static FOUND: OnceLock<Mutex<HashMap<Key, bool>>> = OnceLock::new();
        let key = (
            self.cmd.clone(),
            self.acl_dir.clone(),
            std::env::var_os("CPLUS_INCLUDE_PATH"),
        );
        let found = FOUND.get_or_init(|| Mutex::new(HashMap::new()));
        let cached = found.lock().unwrap().get(&key).copied();
        let ok = cached.unwrap_or_else(|| {
            let ok = self
                .include_dirs()
                .iter()
                .any(|d| d.join("atcoder").join("all").is_file());
            found.lock().unwrap().insert(key, ok);
            ok
        });
        if ok {
            return Ok(());
        }
        let place = match &self.acl_dir {
            Some(d) => format!("（指定された場所: {}）", d.display()),
            None => String::new(),
        };
        Err(format!(
            "ACL（ac-library）が見つかりません{place}。設定 kpc.aclDir か環境変数 KPC_ACL_DIR に ac-library の場所（atcoder/all がある親のディレクトリ）を指定してください"
        ))
    }

    /// g++ が `#include <...>` を探すディレクトリ（`g++ -E -v` の表示から読む）。
    fn include_dirs(&self) -> Vec<PathBuf> {
        let mut cmd = Command::new(&self.cmd);
        cmd.args(["-x", "c++", "-E", "-v", "-"]);
        if let Some(d) = &self.acl_dir {
            cmd.arg(format!("-I{}", d.display()));
        }
        let Ok(out) = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        else {
            return self.acl_dir.iter().cloned().collect();
        };
        let text = String::from_utf8_lossy(&out.stderr);
        let mut dirs: Vec<PathBuf> = text
            .lines()
            .skip_while(|l| !l.starts_with("#include <...>"))
            .skip(1)
            .take_while(|l| !l.starts_with("End of search list"))
            .map(|l| PathBuf::from(l.trim().trim_end_matches(" (framework directory)")))
            .collect();
        if let Some(d) = &self.acl_dir {
            dirs.push(d.clone());
        }
        dirs
    }
}
