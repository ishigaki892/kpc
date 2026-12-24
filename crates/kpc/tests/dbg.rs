//! `dbg` の表示（仕様書「dbg」、open-questions Q28）。標準エラー出力を見る。

use kpc::{Mode, Options, RootKind};
use std::process::{Command, Stdio};

fn cpp(src: &str, mode: Mode) -> String {
    let o = kpc::convert(
        src.as_bytes(),
        &Options {
            mode,
            root: RootKind::Top,
            line_directives: true,
            profile: false,
            trace: false,
            src_name: "main.kp".into(),
            out_name: "main.cpp".into(),
        },
    );
    o.emitted
        .unwrap_or_else(|| panic!("{}{:?}", o.diagnostics, o.internal))
        .cpp
}

const SRC: &str = r#"
struct P { a: int, name: str }
struct T { v: int, kids: [T] }
enum C { Red, Green }
s = set[3, 1, 2]
m = map[2: "b", 1: "a"]
hs = hashset[10, 9, 200]
hm = hashmap["x": 1.5]
q = deque[1, 2]
lo = minheap[3, 1, 2]
hi = maxheap[3, 1, 2]
p = P { a: 1, name: "x" }
t = T { v: 1, kids: [T { v: 2, kids: [] }] }
iv = interval_set()
iv.insert(1..3)
iv.insert(5..=5)
r = (0..10).step(3)
dbg(s, m)
dbg(hs, hm)
dbg(q, lo, hi)
dbg(p)
dbg(t)
dbg(C::Green, iv, 0..5, r, (0..4).rev())
dbg([set[1], set[2]], (p, 'c', [true, false]))
dbg([1, 2], (1, "a"))
print(s.len())
"#;

#[test]
fn shows_every_kind() {
    let Some(g) = kpc::gxx::find() else {
        eprintln!("g++ が見つからないので飛ばす");
        return;
    };
    let dir = std::env::temp_dir().join(format!("kpc-dbg-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (c, exe) = (dir.join("main.cpp"), dir.join("main"));
    std::fs::write(&c, cpp(SRC, Mode::Debug)).unwrap();
    g.compile(&c, &exe, Mode::Debug).unwrap();
    let r = Command::new(&exe).stdin(Stdio::null()).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let err = String::from_utf8(r.stderr).unwrap();
    let got: Vec<&str> = err
        .lines()
        .map(|l| l.split_once(": dbg: ").map_or(l, |x| x.1))
        .collect();
    assert_eq!(
        got,
        [
            r#"s = {1, 2, 3}, m = {1: "a", 2: "b"}"#,
            r#"hs = {9, 10, 200}, hm = {"x": 1.500000000000000}"#,
            "q = [1, 2], lo = [1, 2, 3], hi = [3, 2, 1]",
            r#"p = P { a: 1, name: "x" }"#,
            "t = T { v: 1, kids: [T { v: 2, kids: [] }] }",
            "C::Green = C::Green, iv = {1..3, 5..6}, 0..5 = 0..5, r = [0, 3, ..., 9], (0..4).rev() = [3, 2, ..., 0]",
            r#"[set[1], set[2]] = [{1}, {2}], (p, 'c', [true, false]) = (P { a: 1, name: "x" }, 'c', [true, false])"#,
            // `print` で出せる形は `print` と同じ
            r#"[1, 2] = 1 2, (1, "a") = 1 a"#,
        ]
    );
    assert_eq!(r.stdout, b"3\n");
    assert_eq!(r.status.code(), Some(0));
}

#[test]
fn shows_options_and_generics() {
    let src = "struct P<T> { a: T }\no = [some(1), none]\np = P(some(\"x\"))\ndbg(o, p)\n";
    let c = cpp(src, Mode::Debug);
    assert!(c.contains("u_P_opt_"), "{c}");
}

/// 提出用には、`dbg` のための補助関数も残らない。
#[test]
fn submit_has_no_helper() {
    assert!(!cpp(SRC, Mode::Submit).split("int main()").any(|p| {
        p.lines()
            .any(|l| !l.starts_with("//") && l.contains("kp_show_"))
    }));
}
