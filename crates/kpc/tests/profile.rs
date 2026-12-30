//! 行ごとの実行回数（`docs/design/visual.md` 2 章）。

use kpc::profile::{Profile, Scan, heat, parse, render, slow_notes};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// `kpc profile` を動かす。g++ が無ければ None。
fn profile(tag: &str, src: &str, args: &[&str], input: &str) -> Option<Output> {
    use std::io::Write;
    kpc::gxx::find()?;
    let dir = std::env::temp_dir().join(format!("kpc-prof-test-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file: PathBuf = dir.join("main.kp");
    std::fs::write(&file, src).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_kpc"))
        .arg("profile")
        .args(args)
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    Some(out)
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn counts_lines() {
    let src = "\
read n: int, a: [int; n]
fn f(x) {
    if x <= 1 { return x }
    f(x - 1) + f(x - 2)
}
for i in 0..n {
    for j in 0..n {
        a[i] ^= j
    }
}
b = [y for x in a for y in 0..3]
print(f(5), f(3.0), len(b))
if n > 100 {
    print(0)
}
gen {
    print(2)
    print(1, 1)
}
";
    let Some(o) = profile("count", src, &["--json"], "4\n1 2 3 4\n") else {
        return;
    };
    assert!(o.status.success(), "{}", text(&o.stderr));
    let p = parse(&text(&o.stdout)).unwrap();
    assert!(p.finished);
    // f(5) は 15 回、f(3.0) は 5 回呼ばれ、2 つのインスタンスを足す
    let want = [
        (1, 1),
        (2, 20),
        (3, 20),
        (4, 9),
        (6, 4),
        (7, 16),
        (8, 16),
        (11, 12),
        (12, 1),
        (13, 1),
        (14, 0),
    ];
    assert_eq!(p.lines, want);
    let Some(o) = profile("gen", src, &["--json", "--gen", "--seed", "3"], "") else {
        return;
    };
    let p = parse(&text(&o.stdout)).unwrap();
    assert!(p.lines.contains(&(8, 4)), "{p:?}");
}

#[test]
fn time_limit_shows_counts_so_far() {
    let src = "i = 0\nwhile true {\n    i += 1\n}\nprint(i)\n";
    let Some(o) = profile("limit", src, &["--limit", "1"], "") else {
        return;
    };
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("1 秒で終わらなかった"));
    let out = text(&o.stdout);
    let count = |k: usize| -> u64 {
        let l = out.lines().nth(k).unwrap();
        l.split('|').next().unwrap().trim().parse().unwrap()
    };
    assert_eq!(count(0), 1);
    assert!(count(2) > 1000, "{out}");
    assert_eq!(count(4), 0);
}

#[test]
fn failures() {
    let Some(o) = profile("err", "x = y\n", &[], "") else {
        return;
    };
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("エラー[R"));
    let o = profile("nogen", "print(1)\n", &["--gen"], "").unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("`gen` のブロックが無い"));
    for args in [["--limit", "0"], ["--seed", "x"]] {
        let o = profile("args", "print(1)\n", &args, "").unwrap();
        assert_eq!(o.status.code(), Some(2));
    }
}

#[test]
fn view() {
    let p = Profile {
        finished: true,
        lines: vec![(1, 1), (3, 100000), (4, 0)],
        scans: vec![],
    };
    assert_eq!(
        render(b"a\n\nb\nc\n", &p, false),
        "     1 | a\n       | \n100000 | b\n     0 | c\n"
    );
    assert!(render(b"a\n\nb\n", &p, true).contains("\x1b[48;5;124m100000\x1b[0m | b"));
    // 桁で分ける。N と N^2 が別の色になる
    let max = 1_000_000;
    let steps: Vec<usize> = [0, 1, 10, 1000, max].map(|c| heat(c, max)).to_vec();
    assert_eq!(steps, [0, 0, 0, 2, 4]);
    assert_eq!(heat(1, 1), 0);
    assert_eq!(parse("{}"), None);
    assert_eq!(parse(""), None);
}

#[test]
fn scanned_items() {
    let src = "\
a = [i for i in 0..10]
s = \"abcde\"
a.insert(7, 5)
a.remove_at(0)
print(a.index(3), a.count(2), 100 in a, 'c' in s, s.index(\"d\"))
for i in 0..2 { print(sum(a), max(a), len(a[2..6]), len(sorted(a))) }
s = s + \"x\"
n = 1
n = n + 1
print(3 in {1, 3}, s, n, len(a + a))
b = [true, false]
print(false in b)
";
    let src = src.replace("{1, 3}", "set[1, 3]");
    let Some(o) = profile("scan", &src, &["--json"], "") else {
        return;
    };
    assert!(o.status.success(), "{}", text(&o.stderr));
    let p = parse(&text(&o.stdout)).unwrap();
    let got: Vec<(u32, &str, u64, u64)> = p
        .scans
        .iter()
        .map(|s| (s.line, s.op.as_str(), s.calls, s.items))
        .collect();
    // 探すものは見つかった所まで、出し入れはずらした分だけを数える。`set` の `in` と数の足し算は数えない
    let want = [
        (3, "insert", 1, 3),
        (4, "remove_at", 1, 11),
        (5, "count", 1, 10),
        (5, "in", 2, 13),
        (5, "index", 2, 7),
        (6, "max", 2, 20),
        (6, "slice", 2, 8),
        (6, "sorted", 2, 20),
        (6, "sum", 2, 20),
        (7, "s = s +", 1, 5),
        (10, "+", 1, 20),
        (12, "in", 1, 2),
    ];
    assert_eq!(got, want);
    assert_eq!(slow_notes("main.kp", &p), "");
}

#[test]
fn slow_code_is_reported_only_when_costly() {
    let scan = |line, op: &str, calls, items| Scan {
        line,
        op: op.into(),
        calls,
        items,
    };
    let p = Profile {
        finished: true,
        lines: vec![],
        scans: vec![
            scan(3, "insert", 60000, 1_800_000_000),
            scan(4, "in", 60000, 499_999_999),
            scan(5, "sorted", 1000, 10_000_000),
            // 1 回だけなら、書き方を変えても速くならない
            scan(6, "sort", 1, 20_000_000),
        ],
    };
    let r = slow_notes("main.kp", &p);
    let heads: Vec<&str> = r.lines().filter(|l| l.starts_with("main.kp")).collect();
    assert_eq!(
        heads,
        [
            "main.kp:3: 遅い書き方: `insert` は後ろの要素を 1 つずつずらす。60,000 回で合計 1,800,000,000 個の要素を触った",
            "main.kp:5: 遅い書き方: `sorted` は毎回並べ替える。1,000 回で合計 10,000,000 個の要素を触った",
        ]
    );
    assert!(r.contains("= 直し方: 先頭と末尾だけなら `deque`"));
}
