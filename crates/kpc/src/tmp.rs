//! 一時フォルダ。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// 新しい空のフォルダ `<一時フォルダ>/<prefix>-<番号>` を作る。自分だけが読み書きできるようにし、
/// 同じ名前が既にあれば使わない（共有の `/tmp` に他人が先に置いたものへ書かないように）。
pub fn unique_dir(prefix: &str) -> std::io::Result<PathBuf> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    loop {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("{prefix}-{}-{n}-{t:08x}", std::process::id()));
        match b.create(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unique() {
        let a = super::unique_dir("kpc-test").unwrap();
        let b = super::unique_dir("kpc-test").unwrap();
        assert!(a != b && a.is_dir() && b.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(&a).unwrap().permissions().mode();
            assert_eq!(m & 0o777, 0o700);
        }
        std::fs::remove_dir(a).unwrap();
        std::fs::remove_dir(b).unwrap();
    }
}
