//! 下げ（C++出力 3・6・7・8 章）。型付き HIR から C++ IR を作る。
//!
//! 段階 A（計画と最上位の名前）→ B（IR を作る）→ C（提出用のとき検査ノードを消す）→
//! D（ランタイム断片の依存を閉じる）の順に進む。診断は返さず、前提が崩れていたら
//! 内部エラー（変換器のバグ）で止まる（CLAUDE.md 4 章の 2）。

pub mod build;
mod calls;
mod coll;
pub mod helpers;
pub mod ir;
pub mod strip;
pub mod support;
mod types;
pub mod validate;

use ir::*;
use kpc_base::{Interner, SourceFile, StrTable};
use kpc_sema::hir::Hir;
use kpc_sema::typed::{InstanceKind, TypedHir};
use std::collections::BTreeSet;

pub fn lower(
    hir: &Hir,
    typed: &TypedHir,
    interner: &Interner,
    strs: &StrTable,
    src: &SourceFile,
    mode: Mode,
) -> CppProgram {
    // 段階 A
    let plan = build::plan(hir, typed, interner);
    // 段階 B
    let mut b = build::Builder {
        hir,
        typed,
        interner,
        strs,
        src,
        plan: &plan,
        runtime: BTreeSet::new(),
        mode,
        helpers: Vec::new(),
        helper_names: BTreeSet::new(),
        pbds: false,
    };
    b.prepare_types();
    let mut funcs = Vec::new();
    for (i, inst) in typed.instances.iter().enumerate() {
        if let InstanceKind::Fn(_) = inst.kind {
            funcs.push(b.build_fn(kpc_sema::typed::InstanceId(i as u32)));
        }
    }
    let main = b.build_main(typed.root.expect("根のインスタンス"));
    // 9 段目は定義順に置く（シンボルの番号の順）。
    let mut gs: Vec<_> = plan.globals.iter().collect();
    gs.sort_by_key(|(s, _)| **s);
    let globals_ordered: Vec<CGlobal> = gs
        .into_iter()
        .map(|(s, n)| CGlobal {
            ty: b.cty(&typed.global_types[s]),
            name: n.clone(),
        })
        .collect();
    let used = std::mem::take(&mut b.runtime);
    let helpers = std::mem::take(&mut b.helpers);
    let settings = CSettings {
        precision: hir.settings.precision.unwrap_or(15),
        yes: hir.settings.yes.clone().unwrap_or_else(|| b"Yes".to_vec()),
        no: hir.settings.no.clone().unwrap_or_else(|| b"No".to_vec()),
        interactive: hir.settings.interactive,
        seed: hir.settings.seed,
    };
    let mut prog = CppProgram {
        mode,
        settings,
        runtime: Vec::new(),
        globals: globals_ordered,
        helpers,
        pbds: b.pbds,
        funcs,
        main,
    };
    // 段階 C
    if mode == Mode::Submit {
        strip::strip(&mut prog);
    }
    // 段階 D：ランタイム断片の依存をモードごとに閉じる（8.1）。
    prog.runtime = close_runtime(&used, mode, &prog);
    if cfg!(debug_assertions) {
        validate::validate(&prog);
    }
    prog
}

fn close_runtime(used: &BTreeSet<RuntimeId>, mode: Mode, prog: &CppProgram) -> Vec<RuntimeId> {
    let mut set: BTreeSet<RuntimeId> = BTreeSet::new();
    let mut stack: Vec<RuntimeId> = used
        .iter()
        .copied()
        .filter(|r| mode == Mode::Debug || !r.debug_only())
        .collect();
    stack.push(RuntimeId::Core);
    if mode == Mode::Debug && has_unreachable(prog) {
        stack.push(RuntimeId::Fail);
    }
    while let Some(r) = stack.pop() {
        if !set.insert(r) {
            continue;
        }
        let (both, dbg) = r.deps();
        stack.extend(both.iter().copied());
        if mode == Mode::Debug {
            stack.extend(dbg.iter().copied());
        }
    }
    // 依存の順（依存される方が先。同じなら ID の順）。RuntimeId の並びがこの順になっている。
    RuntimeId::ALL
        .iter()
        .copied()
        .filter(|r| set.contains(r))
        .collect()
}

fn has_unreachable(prog: &CppProgram) -> bool {
    fn walk(ss: &[CStmt]) -> bool {
        ss.iter().any(|s| match s {
            CStmt::Unreachable(_) => true,
            CStmt::If { then, els, .. } => walk(then) || walk(els),
            CStmt::While { body, .. }
            | CStmt::For { body, .. }
            | CStmt::RangeFor { body, .. }
            | CStmt::Block(body) => walk(body),
            _ => false,
        })
    }
    prog.funcs.iter().any(|f| walk(&f.body)) || walk(&prog.main)
}
