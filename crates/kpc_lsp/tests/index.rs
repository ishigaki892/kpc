//! 索引のテスト（LSP 6.1・6.2）。出現の表を「位置 役割 綴り -> 指す先」の行にして比べる。

use kpc_base::SourceFile;
use kpc_lsp::analysis::{Snapshot, analyze};
use kpc_lsp::index::{self, Target};
use kpc_lsp::line_index::Encoding;

pub fn describe(snap: &Snapshot, t: &Target) -> String {
    let hir = snap.front.hir.as_ref().unwrap();
    let src = SourceFile::new("main.kp", snap.index.text().to_vec());
    let at = |s: kpc_base::Span| {
        let lc = src.line_col(s.lo);
        format!("{}:{}", lc.line, lc.col)
    };
    let name = |s: kpc_base::Sym| snap.interner.resolve(s).to_string();
    match t {
        Target::Sym(s) => {
            let sy = hir.sym(*s);
            format!("{}@{}", name(sy.name), at(sy.decl))
        }
        Target::Field(s, i) => {
            let st = &hir.structs[s.index()];
            format!("{}.{}", name(st.name), name(st.fields[*i as usize].name))
        }
        Target::Variant(e, i) => {
            let en = &hir.enums[e.index()];
            format!("{}::{}", name(en.name), name(en.variants[*i as usize].0))
        }
        Target::Builtin(b) => format!("builtin {}", b.name()),
        Target::BuiltinMethod(m) => format!("method {m}"),
        Target::BuiltinConst(c) => format!("const {c:?}"),
        Target::BuiltinArg(b, n) => format!("arg {}({n})", b.name()),
        Target::Label(n) => format!("label@{}", at(hir.span(*n))),
        Target::AdjMode(d) => format!("adj directed={d}"),
    }
}

fn table(text: &str) -> String {
    let snap = analyze(text.as_bytes(), 1, Encoding::Utf16);
    let ix = index::build(&snap).expect("HIR が無い");
    let src = SourceFile::new("main.kp", text.as_bytes().to_vec());
    let mut out = String::new();
    for o in &ix.occs {
        let lc = src.line_col(o.span.lo);
        let word = &text[o.span.lo as usize..o.span.hi as usize];
        let ts: Vec<String> = o.targets.iter().map(|t| describe(&snap, t)).collect();
        out.push_str(&format!(
            "{}:{} {:?} {word} -> {}\n",
            lc.line,
            lc.col,
            o.role,
            ts.join(" | ")
        ));
    }
    out
}

#[test]
fn occurrences() {
    let text = r#"const N = 3
struct P {
    x: int,
    y: int,
}
impl P {
    fn +(self, o: P) -> P { P(self.x + o.x, self.y + o.y) }
    fn bump(ref self, d) { self.x += d }
}
enum D { U, L }
fn f(a, ref b: [int], k = 1) -> int {
    b.push(a)
    a + k
}
fn g(p) { p.x }
read n: int
v = [0]
x = f(n, v, k = 2)
x += N
q = P(1, 2) + P { x: 3, y: 4 }
q.bump(1)
q.x = g(q) + g(P(0, 0))
d = D::U
match d {
    D::U => print(1, sep = " "),
    _ => print(-INF),
}
'outer: for i in 0..n {
    if i > 1 { break 'outer }
}
chmin(x, 0)
fn h() {
    global x
    x = 1
}
h()
"#;
    insta::assert_snapshot!(table(text));
}

#[test]
fn polymorphic_field() {
    // 多相の関数の中の a.x はインスタンスごとに違う構造体のフィールドを指す
    let text = "struct A { x: int }\nstruct B { x: float }\nfn get(a) { a.x }\nprint(get(A(1)), get(B(0.5)))\n";
    let t = table(text);
    assert!(t.contains("3:15 Read x -> A.x | B.x"), "{t}");
}

#[test]
fn nodes_and_resolve_only() {
    // 名前解決で止まった版でも、シンボルの出現は作る（フィールドなどは作らない）
    let text = "struct P { x: int }\np = P(1)\nprint(p.x, zz)\n";
    let snap = analyze(text.as_bytes(), 1, Encoding::Utf16);
    assert_eq!(snap.reached(), kpc_sema::Reached::Resolved);
    let ix = index::build(&snap).unwrap();
    let t = table(text);
    assert!(t.contains("3:7 Read p -> p@2:1"), "{t}");
    assert!(!t.contains("P.x\n3"), "{t}");
    assert!(!t.contains("Read x"), "{t}");
    // ノードの位置の表：p.x の中の位置は p を含むいちばん小さい式
    let pos = text.find("p.x").unwrap() as u32;
    let n = ix.node_at(pos).unwrap();
    assert_eq!(&text[n.span.lo as usize..n.span.hi as usize], "p");
}
