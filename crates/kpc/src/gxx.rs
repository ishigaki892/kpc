//! g++ を探して呼び出す（CLAUDE.md 1 章・6 章、C++出力 12 章）。
//!
//! - コマンド名は `KPC_GXX` で渡す。無ければ `g++-15`・`g++-16`・`g++-14`・`g++` の順に探す
//! - ACL のインクルードパスは `KPC_ACL_DIR`（あれば `-I` で渡す）
//! - デバッグ用は `-D_GLIBCXX_DEBUG -fsanitize=address,undefined` も付ける。サニタイザは
//!   使えるかを一度だけ試し、使えない環境（ライブラリが無い g++ など）と `KPC_SANITIZE=0` では外す

use crate::Mode;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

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
        let out = Command::new(&self.cmd)
            .args(self.flags(mode))
            .arg(cpp)
            .arg("-o")
            .arg(exe)
            .output()
            .map_err(|e| format!("{} を起動できない: {e}", self.cmd))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }
}
