//! 変数の移り変わり（`docs/design/visual.md` 3 章）。

use kpc::{Mode, Options, RootKind};
use std::process::{Command, Stdio};

fn opts(mode: Mode, trace: bool) -> Options {
    Options {
        mode,
        root: RootKind::Top,
        line_directives: true,
        profile: false,
        trace,
        src_name: "main.kp".into(),
        out_name: "main.cpp".into(),
    }
}

fn cpp(src: &str, mode: Mode, trace: bool) -> String {
    let o = kpc::convert(src.as_bytes(), &opts(mode, trace));
    o.emitted
        .unwrap_or_else(|| panic!("{}{:?}", o.diagnostics, o.internal))
        .cpp
}

/// `--trace` の C++ を動かし、(標準出力, 終了コード, 記録) を返す。g++ が無ければ None。
fn trace(tag: &str, src: &str) -> Option<(String, Option<i32>, Vec<String>)> {
    let g = kpc::gxx::find()?;
    let dir = std::env::temp_dir().join(format!("kpc-trace-test-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (c, exe, out) = (dir.join("main.cpp"), dir.join("main"), dir.join("t.jsonl"));
    std::fs::write(&c, cpp(src, Mode::Debug, true)).unwrap();
    g.compile(&c, &exe, Mode::Debug).unwrap();
    let r = Command::new(&exe)
        .env("KPC_TRACE_OUT", &out)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let t = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let lines: Vec<String> = t.lines().map(str::to_string).collect();
    for l in &lines {
        serde_json::from_str::<serde_json::Value>(l).unwrap_or_else(|e| panic!("{e}: {l}"));
    }
    Some((String::from_utf8(r.stdout).unwrap(), r.status.code(), lines))
}

/// 記録を「行 変数=値」にする。
fn changes(lines: &[String]) -> Vec<String> {
    let mut names = Vec::new();
    let mut out = Vec::new();
    for l in lines {
        let v: serde_json::Value = serde_json::from_str(l).unwrap();
        if let Some(n) = v["name"].as_str() {
            assert_eq!(v["var"], names.len());
            names.push(n.to_string());
        } else if let Some(i) = v["var"].as_u64() {
            out.push(format!(
                "{} {}={}",
                v["line"], names[i as usize], v["value"]
            ));
        }
    }
    out
}

/// `watch` の行は、空行にしたものと同じ C++ になる（先頭コメントを除く）。
#[test]
fn watch_disappears() {
    let a = "g = [[1], [0]]\nd = [0, 0]\nwatch g as tree, d\nfor i in 0..2 {\n    d[i] = i\n    watch i\n}\nprint(d)\n";
    let b = a
        .replace("watch g as tree, d", "")
        .replace("    watch i", "");
    let body = |s: String| {
        let end = "// ===== 元のコードここまで =====";
        s.split_once(end).unwrap().1.to_string()
    };
    for mode in [Mode::Submit, Mode::Debug] {
        // `#line <出力の行>` も同じ（元のコードの行数が同じなので）
        assert_eq!(body(cpp(a, mode, false)), body(cpp(&b, mode, false)));
        assert!(!body(cpp(a, mode, false)).contains("kp_trace"));
    }
}

#[test]
fn records_changes() {
    let src = "\
fn bump(ref a: [int], i: int) {
    a[i] += 10
}
fn fact(n: int) -> int {
    r = 1
    watch r
    if n > 0 { r = n * fact(n - 1) }
    return r
}
dist = [0, -1]
watch dist
bump(dist, 1)
dist[0] = if dist[1] == 9 {
    x = 4
    x
} else {
    0
}
print(fact(2))
for i in 0..2 {
    watch i
}
";
    let Some((out, code, t)) = trace("changes", src) else {
        return;
    };
    assert_eq!((out.as_str(), code), ("2\n", Some(0)));
    assert_eq!(t[0], "{\"version\":1}");
    assert_eq!(
        t[1],
        "{\"var\":0,\"name\":\"dist\",\"type\":\"[int]\",\"view\":\"list\",\"line\":11}"
    );
    assert_eq!(t.last().unwrap(), "{\"end\":\"finished\"}");
    assert_eq!(
        changes(&t),
        [
            "11 dist=[0,-1]",
            // `ref` で渡した先の書き換えは、書き換えた文の行
            "2 dist=[0,9]",
            // 複数行の値の if は、代入した文の行
            "13 dist=[4,9]",
            // 再帰は一番内側の変数を見る（内側の 1 と同じ値の間は書かない）
            "6 r=1",
            "7 r=2",
            "21 i=0",
            "21 i=1",
        ]
    );
}

#[test]
fn stops_and_limits() {
    let src = "a = [0; 2]\nwatch a\nfor i in 0..3 {\n    a[i] = i + 1\n}\n";
    let Some((_, code, t)) = trace("stop", src) else {
        return;
    };
    assert_eq!(code, Some(101));
    assert_eq!(changes(&t), ["2 a=[0,0]", "4 a=[1,0]", "4 a=[1,2]"]);
    assert_eq!(t.last().unwrap(), "{\"end\":\"stopped\"}");

    let src = "n = 0\nwatch n\nwhile n < 20000 {\n    n += 1\n}\nprint(n)\n";
    let (out, code, t) = trace("limit", src).unwrap();
    // 打ち切っても最後まで動く
    assert_eq!((out.as_str(), code), ("20000\n", Some(0)));
    assert_eq!(t.len(), 10000 + 3);
    assert_eq!(t.last().unwrap(), "{\"end\":\"limit\"}");

    let (_, _, t) = trace("cut", "a = [7; 3000]\nwatch a\n").unwrap();
    let v: serde_json::Value = serde_json::from_str(&t[2]).unwrap();
    assert_eq!(v["value"].as_array().unwrap().len(), 2000);
    assert_eq!(v["cut"], true);
}

#[test]
fn values_as_json() {
    let src = "\
mod 998244353
struct P { x: int, s: str }
enum C { Red, Green }
p = P { x: 1, s: \"a\\\"b日\" }
c = C::Green
m = map<int, str>[]
m[3] = \"x\"
hs = hashset[30, 4, 5]
h = minheap[5, 3, 1]
seen = [false, true]
t = (1, INF, 0.5)
i = INF
z: mint = 3
s = interval_set()
s.insert(3..7)
gr = [\"ab\", \"cd\"]
watch p, c, m, hs, h, seen, t, i, z, s, gr
";
    let Some((_, _, t)) = trace("values", src) else {
        return;
    };
    let views: Vec<String> = t
        .iter()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter_map(|v| v["view"].as_str().map(str::to_string))
        .collect();
    assert_eq!(
        views,
        [
            "value", "value", "map", "list", "heap", "list", "value", "value", "value", "list",
            "grid"
        ]
    );
    assert_eq!(
        changes(&t),
        [
            "17 p={\"s\":\"a\\\"b日\",\"x\":1}",
            "17 c=\"Green\"",
            "17 m=[[3,\"x\"]]",
            "17 hs=[4,5,30]",
            "17 h=[1,5,3]",
            "17 seen=[false,true]",
            "17 t=[1,\"2000000000000000000\",0.5]",
            "17 i=\"2000000000000000000\"",
            "17 z=3",
            "17 s=[[3,7]]",
            "17 gr=[\"ab\",\"cd\"]",
        ]
    );
}

/// ACL の型（`KPC_ACL_DIR` があるときだけ）。
#[test]
fn acl_values() {
    if kpc::gxx::find().is_none_or(|g| g.acl_dir.is_none()) {
        return;
    }
    let src = "\
d = dsu(3)
fn show() {
    watch seg
}
seg = segtree([1, 2, 3], op = |a, b| a + b, e = 0)
lz = lazy_segtree([1, 2, 3], op = |a: int, b: int| max(a, b), e = -INF, mapping = |f: int, x: int| f + x, composition = |f: int, g: int| f + g, id = 0)
watch d, lz
d.merge(0, 2)
show()
lz.apply(0..2, 5)
print(lz.prod(0..3))
";
    let (out, _, t) = trace("acl", src).unwrap();
    assert_eq!(out, "7\n");
    assert_eq!(
        changes(&t),
        [
            "7 d=[0,1,2]",
            "7 lz=[1,2,3]",
            "8 d=[0,1,0]",
            "3 seg=[1,2,3]",
            "10 lz=[6,7,3]",
        ]
    );
}
