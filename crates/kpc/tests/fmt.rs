//! `kpc fmt`（`docs/design/fmt.md` 7.1）。

use std::path::PathBuf;
use std::process::{Command, Output};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("kpc-fmt-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn write(&self, s: &[u8]) -> PathBuf {
        let p = self.0.join("a.kp");
        std::fs::write(&p, s).unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn kpc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kpc"))
        .args(args)
        .output()
        .unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn rewrites_the_file() {
    let d = Dir::new("write");
    let p = d.write(b"a=1\r\nprint( a )");
    let o = kpc(&["fmt", p.to_str().unwrap()]);
    assert_eq!((o.status.code(), text(&o.stderr)), (Some(0), "".into()));
    assert_eq!(std::fs::read(&p).unwrap(), b"a = 1\r\nprint(a)\r\n");
    // 一時ファイルを残さない。変わらなければ書かない
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 1);
    let before = std::fs::metadata(&p).unwrap().modified().unwrap();
    assert_eq!(kpc(&["fmt", p.to_str().unwrap()]).status.code(), Some(0));
    assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), before);
}

#[test]
fn check_does_not_write() {
    let d = Dir::new("check");
    let p = d.write(b"a = 1\nb=2\n");
    let o = kpc(&["fmt", "--check", p.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(text(&o.stdout), "a.kp:2: 整形で変わる\n- b=2\n+ b = 2\n");
    assert_eq!(std::fs::read(&p).unwrap(), b"a = 1\nb=2\n");
    d.write(b"a = 1\n");
    let o = kpc(&["fmt", "--check", p.to_str().unwrap()]);
    assert_eq!((o.status.code(), text(&o.stdout)), (Some(0), "".into()));
    // 末尾の改行だけの違い
    d.write(b"a = 1");
    let o = kpc(&["fmt", "--check", p.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stdout).starts_with("a.kp:1: "));
}

#[test]
fn syntax_error_keeps_the_file() {
    let d = Dir::new("error");
    let p = d.write(b"a=(1\n");
    let o = kpc(&["fmt", p.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).starts_with("a.kp:"), "{}", text(&o.stderr));
    assert_eq!(std::fs::read(&p).unwrap(), b"a=(1\n");
    assert_eq!(kpc(&["fmt"]).status.code(), Some(2));
    assert_eq!(kpc(&["fmt", "--x", "a.kp"]).status.code(), Some(2));
    let none = d.0.join("none.kp");
    assert_eq!(kpc(&["fmt", none.to_str().unwrap()]).status.code(), Some(2));
}

#[cfg(unix)]
#[test]
fn keeps_symlink_and_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let d = Dir::new("link");
    let p = d.write(b"a=1\n");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    let l = d.0.join("l.kp");
    std::os::unix::fs::symlink(&p, &l).unwrap();
    assert_eq!(kpc(&["fmt", l.to_str().unwrap()]).status.code(), Some(0));
    assert!(std::fs::symlink_metadata(&l).unwrap().is_symlink());
    assert_eq!(std::fs::read(&p).unwrap(), b"a = 1\n");
    let mode = std::fs::metadata(&p).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}
