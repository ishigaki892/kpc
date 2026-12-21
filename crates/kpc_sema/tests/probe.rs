//! 名前解決の探り（LSP 8 章）のテスト。

use kpc_base::{DiagnosticSink, StrTable};
use kpc_sema::resolve::VisibleKind;

/// `$0` の位置で探り、(組, 名前) の列を返す（組み込みは数だけ）。
fn probe(src: &str) -> (Vec<(u8, String)>, usize) {
    let pos = src.find("$0").unwrap() as u32;
    let text = src.replace("$0", "");
    let mut interner = kpc_syntax::new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let (_, vis) = kpc_sema::front_probe(
        text.as_bytes(),
        &mut interner,
        &mut strs,
        &mut sink,
        Some(pos),
    );
    let vis = vis.expect("探りが記録されない");
    let user: Vec<(u8, String)> = vis
        .iter()
        .filter(|v| v.group < 3)
        .map(|v| (v.group, v.name.clone()))
        .collect();
    let builtins = vis
        .iter()
        .filter(|v| {
            matches!(
                v.what,
                VisibleKind::Builtin(_) | VisibleKind::BuiltinConst(_)
            )
        })
        .count();
    (user, builtins)
}

#[test]
fn visible_names_inner_to_outer() {
    let (names, builtins) = probe(
        "const N = 3\nstruct P { x: int }\nfn outer(a) {\n    b = 1\n    fn inner(c) {\n        d = 2\n        print(kp$0_complete)\n        e = 3\n    }\n    inner(a)\n}\nz = 0\nouter(1)\n",
    );
    let s = |g: u8, n: &str| (g, n.to_string());
    assert_eq!(
        names,
        [
            s(0, "d"),
            s(0, "c"),
            s(1, "b"),
            s(1, "inner"),
            s(1, "a"),
            s(2, "N"),
            s(2, "P"),
            s(2, "outer"),
            s(2, "z"),
        ]
    );
    // 組み込み関数と組み込みの定数（`print` は利用者の名前に隠されない）
    assert_eq!(
        builtins,
        kpc_sema::hir::Builtin::ALL.len() + kpc_sema::hir::BuiltinConst::ALL.len()
    );
}

#[test]
fn shadowing_and_gen() {
    // 内側の同じ綴りが外側を隠す。gen の中では最上位の変数が見えない
    let (names, _) = probe("x = 1\nfn f(x) { x$0 }\nf(2)\n");
    assert_eq!(names, [(0, "x".to_string()), (2, "f".to_string())]);
    let (names, _) = probe("x = 1\ngen {\n    y = 2\n    print(y$0)\n}\n");
    assert_eq!(names, [(0, "y".to_string())]);
    // 利用者の関数が組み込みの名前を隠す
    let (_, builtins) = probe("fn len(a) { a }\nprint(len$0(1))\n");
    assert_eq!(
        builtins,
        kpc_sema::hir::Builtin::ALL.len() + kpc_sema::hir::BuiltinConst::ALL.len() - 1
    );
}
