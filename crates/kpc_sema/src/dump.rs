//! 型のダンプ（型推論 14 章）。インスタンスごとに見出しを立て、その下に
//! 「行:列 名前または式: 型」を位置の順に並べる。型変換は `(int -> float)` を添える。

use crate::hir::*;
use crate::typed::{InstanceId, InstanceKind, RootKind, TypedHir};
use kpc_base::{Interner, SourceFile};
use std::collections::BTreeSet;

/// インスタンスの表示名（`outer::inner<key>#serial`、本体・gen・brute・testcases）。
/// 型のダンプの見出しと言語サーバーのホバーが共有する（LSP 6.3）。
pub fn instance_name(hir: &Hir, typed: &TypedHir, interner: &Interner, id: InstanceId) -> String {
    let inst = typed.instance(id);
    match inst.kind {
        InstanceKind::Root(RootKind::Top) => "本体".to_string(),
        InstanceKind::Root(RootKind::Gen) => "gen".to_string(),
        InstanceKind::Root(RootKind::Brute) => "brute".to_string(),
        InstanceKind::Testcases(_) => "testcases".to_string(),
        InstanceKind::Fn(f) => {
            let func = hir.func(f);
            let mut s = String::new();
            if let Some(p) = inst.parent
                && let InstanceKind::Fn(pf) = typed.instance(p).kind
            {
                s.push_str(interner.resolve(hir.func(pf).name));
                s.push_str("::");
            }
            s.push_str(interner.resolve(func.name));
            if !inst.key.is_empty() {
                let k: Vec<String> = inst
                    .key
                    .iter()
                    .map(|t| t.show(hir, interner).to_string())
                    .collect();
                s.push_str(&format!("<{}>", k.join(", ")));
            }
            if inst.serial > 0 {
                s.push_str(&format!("#{}", inst.serial + 1));
            }
            s
        }
    }
}

/// 型のダンプの見出し（関数なら表示名に仮引数と戻り値の型を足す）。
pub fn instance_title(hir: &Hir, typed: &TypedHir, interner: &Interner, id: InstanceId) -> String {
    let name = instance_name(hir, typed, interner, id);
    let inst = typed.instance(id);
    match inst.kind {
        InstanceKind::Fn(_) => {
            let ps: Vec<String> = inst
                .params
                .iter()
                .map(|t| t.show(hir, interner).to_string())
                .collect();
            format!(
                "{name}({}) -> {}",
                ps.join(", "),
                inst.ret.show(hir, interner)
            )
        }
        _ => name,
    }
}

pub fn dump_types(hir: &Hir, typed: &TypedHir, interner: &Interner, src: &SourceFile) -> String {
    let mut out = String::new();
    for (i, inst) in typed.instances.iter().enumerate() {
        let id = InstanceId(i as u32);
        let title = instance_title(hir, typed, interner, id);
        out.push_str(&format!("== {title}\n"));
        // (lo, 長い方が先, 行の文字列) で並べる。
        let mut lines: BTreeSet<(u32, std::cmp::Reverse<u32>, String)> = BTreeSet::new();
        for ((inst_id, sym), t) in &typed.sym_types {
            if *inst_id != id {
                continue;
            }
            let s = hir.sym(*sym);
            let lc = src.line_col(s.decl.lo);
            let name = interner.resolve(s.name);
            let t = t.show(hir, interner);
            lines.insert((
                s.decl.lo,
                std::cmp::Reverse(s.decl.hi),
                format!("{}:{} {name}: {t}", lc.line, lc.col),
            ));
        }
        if inst.kind == InstanceKind::Root(RootKind::Top) {
            for (sym, t) in &typed.global_types {
                let s = hir.sym(*sym);
                let lc = src.line_col(s.decl.lo);
                let name = interner.resolve(s.name);
                let g = match s.kind {
                    SymbolKind::TopVar { global: true } => " (グローバル)",
                    _ => "",
                };
                let t = t.show(hir, interner);
                lines.insert((
                    s.decl.lo,
                    std::cmp::Reverse(s.decl.hi),
                    format!("{}:{} {name}: {t}{g}", lc.line, lc.col),
                ));
            }
        }
        for ((inst_id, node), t) in &typed.expr_types {
            if *inst_id != id {
                continue;
            }
            let sp = typed.span(hir, *node);
            if sp.is_empty() {
                continue;
            }
            let text = String::from_utf8_lossy(&src.text()[sp.lo as usize..sp.hi as usize])
                .replace('\n', "⏎");
            let text: String = if text.chars().count() > 40 {
                text.chars().take(37).collect::<String>() + "..."
            } else {
                text
            };
            let lc = src.line_col(sp.lo);
            let mut line = format!("{}:{} {text}: {}", lc.line, lc.col, t.show(hir, interner));
            if let Some((a, b)) = typed.coercion(id, *node) {
                line.push_str(&format!(
                    " ({} -> {})",
                    a.show(hir, interner),
                    b.show(hir, interner)
                ));
            }
            lines.insert((sp.lo, std::cmp::Reverse(sp.hi), line));
        }
        for (_, _, l) in lines {
            out.push_str(&l);
            out.push('\n');
        }
    }
    out
}
