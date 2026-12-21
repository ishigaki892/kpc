//! 言語サーバーに渡す変換と sample の実行（LSP 7.12）を本物の g++ で確かめる。

use kpc::samples::LspDriver;
use kpc_lsp::Driver;
use kpc_lsp::driver::{Converted, Progress, RunFailure, Tools, Verdict};
use std::sync::atomic::AtomicBool;

fn tools() -> Option<Tools> {
    if kpc::gxx::find().is_none() {
        eprintln!("g++ が見つからないので飛ばす（KPC_GXX で指定できる）");
        return None;
    }
    // 環境変数と同じ探し方。サニタイザは時間がかかるので外す
    Some(Tools {
        gxx: None,
        acl_dir: None,
        sanitize: false,
    })
}

fn dir(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("kpc-samples-test-{}-{name}", std::process::id()))
}

const PROGRAM: &str = r#"read n: int
a = [1, 2, 3]
print(a[n])
sample "0\n" -> "1\n"
sample "1\n" -> "9\n"
sample "5\n" -> "0\n"
"#;

#[test]
fn convert_for_commands() {
    let d = LspDriver;
    let Converted::Ok { cpp, warnings } = d.convert(PROGRAM.as_bytes(), true) else {
        panic!()
    };
    assert!(cpp.contains("int main()") && !cpp.contains("#line"));
    assert_eq!(warnings, "");
    let Converted::Ok { cpp, .. } = d.convert(PROGRAM.as_bytes(), false) else {
        panic!()
    };
    assert!(cpp.contains("#line 1 \"main.kp\""));
    let Converted::Failed { diagnostics } = d.convert(b"print(z)\n", false) else {
        panic!()
    };
    assert!(
        diagnostics.starts_with("main.kp:1:7: エラー[R"),
        "{diagnostics}"
    );
}

#[test]
fn run_samples_with_gxx() {
    let Some(t) = tools() else { return };
    let d = LspDriver;
    let dir = dir("run");
    let mut seen = Vec::new();
    let rs = d
        .run_samples(
            PROGRAM.as_bytes(),
            None,
            &t,
            &dir,
            &AtomicBool::new(false),
            &mut |p| seen.push(p),
        )
        .unwrap();
    let verdicts: Vec<(usize, Verdict)> =
        rs.iter().map(|r| (r.number, r.verdict.clone())).collect();
    assert_eq!(
        verdicts,
        [
            (1, Verdict::Ok),
            (2, Verdict::Wrong),
            (3, Verdict::RuntimeError)
        ]
    );
    assert_eq!(rs[1].actual, "2\n");
    assert!(
        rs[2].stderr.contains("main.kp:3:7: 実行時エラー[X0001]: "),
        "{}",
        rs[2].stderr
    );
    assert_eq!(seen[0], Progress::Compiling);
    assert_eq!(seen.last(), Some(&Progress::Ran { done: 3, total: 3 }));
    assert!(dir.join("main.kp").exists() && dir.join("main.cpp").exists());
    // 1 つだけ・無い番号
    let one = d
        .run_samples(
            PROGRAM.as_bytes(),
            Some(2),
            &t,
            &dir,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].number, 2);
    let none = d.run_samples(
        PROGRAM.as_bytes(),
        Some(4),
        &t,
        &dir,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert_eq!(none, Err(RunFailure::NoSuchSample(4)));
    // 変換のエラー・止められた
    let bad = d.run_samples(
        b"print(z)\n",
        None,
        &t,
        &dir,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert!(matches!(bad, Err(RunFailure::Convert(_))));
    let stop = d.run_samples(
        PROGRAM.as_bytes(),
        None,
        &t,
        &dir,
        &AtomicBool::new(true),
        &mut |_| {},
    );
    assert_eq!(stop, Err(RunFailure::Cancelled));
    // 見つからない g++
    let missing = Tools {
        gxx: Some("kpc-no-such-gxx".into()),
        ..t
    };
    let no = d.run_samples(
        PROGRAM.as_bytes(),
        None,
        &missing,
        &dir,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert!(matches!(no, Err(RunFailure::NoGxx(m)) if m.contains("kpc.gxx")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_acl_is_an_environment_error() {
    let Some(t) = tools() else { return };
    let empty = dir("noacl-empty");
    std::fs::create_dir_all(&empty).unwrap();
    let no_acl = Tools {
        acl_dir: Some(empty.to_string_lossy().into_owned()),
        ..t
    };
    // 既定の探し先に ACL がある環境では確かめられない
    let g = kpc::gxx::resolve(None, no_acl.acl_dir.as_deref(), false).unwrap();
    if g.check_acl().is_ok() {
        eprintln!("g++ の既定の探し先に ACL があるので飛ばす");
        return;
    }
    let d = LspDriver;
    let work = dir("noacl");
    let seg = "read n: int\nseg = segtree([1, 2, 3], op = |a, b| a + b, e = 0)\nprint(seg.prod(0, n))\nsample \"3\\n\" -> \"6\\n\"\n";
    let r = d.run_samples(
        seg.as_bytes(),
        None,
        &no_acl,
        &work,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert!(
        matches!(&r, Err(RunFailure::Env(m)) if m.contains("kpc.aclDir") && m.contains("KPC_ACL_DIR")),
        "{r:?}"
    );
    // ACL を使わないプログラムでは確かめない
    let r = d.run_samples(
        PROGRAM.as_bytes(),
        Some(1),
        &no_acl,
        &work,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert!(r.is_ok(), "{r:?}");
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_dir_all(&empty);
}

/// 古い g++（`-std=gnu++23` を知らない）は変換器のバグではなく環境のエラーにする。
#[cfg(unix)]
#[test]
fn old_gxx_is_an_environment_error() {
    use std::os::unix::fs::PermissionsExt;
    let work = dir("oldgxx");
    std::fs::create_dir_all(&work).unwrap();
    let fake = work.join("g++-old");
    std::fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'g++ (GCC) 9.4.0'; exit 0; fi\necho \"g++: error: unrecognized command line option '-std=gnu++23'; did you mean '-std=gnu++2a'?\" >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let old = Tools {
        gxx: Some(fake.to_string_lossy().into_owned()),
        acl_dir: None,
        sanitize: false,
    };
    let r = LspDriver.run_samples(
        PROGRAM.as_bytes(),
        None,
        &old,
        &work,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert!(
        matches!(&r, Err(RunFailure::Env(m)) if m.contains("-std=gnu++23") && m.contains("KPC_GXX")),
        "{r:?}"
    );
    let _ = std::fs::remove_dir_all(&work);
}
