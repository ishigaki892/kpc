//! 下げ（C++出力 3・6・7・8 章）。型付き HIR から C++ IR を作る。
//!
//! 段階 A（計画と最上位の名前）→ B（IR を作る）→ C（提出用のとき検査ノードを消す）→
//! D（ランタイム断片の依存を閉じる）の順に進む。診断は返さず、前提が崩れていたら
//! 内部エラー（変換器のバグ）で止まる（CLAUDE.md 4 章の 2）。

pub mod acl;
pub mod alias;
pub mod build;
mod calls;
mod closures;
mod coll;
pub mod helpers;
pub mod ir;
pub mod lift;
mod show;
pub mod strip;
mod structs;
mod trace;
mod types;
pub mod validate;

use ir::*;
use kpc_base::{Interner, SourceFile, StrTable};
use kpc_sema::hir::Hir;
use kpc_sema::typed::{InstanceKind, TypedHir};
use std::collections::BTreeSet;

/// 再帰のあるプログラムをデバッグ用で動かすときのスタック（MiB）。使った分しかメモリは減らない。
const DEBUG_STACK_MIB: u32 = 1024;

/// `trace` は `watch` の記録を入れるか（`kpc build --trace`。可視化 3.2）。偽なら `watch` は消える。
#[allow(clippy::too_many_arguments)]
pub fn lower(
    hir: &Hir,
    typed: &TypedHir,
    interner: &Interner,
    strs: &StrTable,
    src: &SourceFile,
    mode: Mode,
    root: kpc_sema::typed::InstanceId,
    trace: bool,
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
        runtime: Default::default(),
        acl_args: Default::default(),
        mode,
        trace,
        watches: 0,
        helpers: Vec::new(),
        helper_names: BTreeSet::new(),
        pbds: false,
        prepared: Vec::new(),
        strict_ranges: Default::default(),
        consts: Vec::new(),
        const_done: Default::default(),
        const_init: Default::default(),
    };
    b.prepare_types();
    let mut funcs = Vec::new();
    for (i, inst) in typed.instances.iter().enumerate() {
        let id = kpc_sema::typed::InstanceId(i as u32);
        match inst.kind {
            InstanceKind::Fn(_) => funcs.extend(b.build_fn(id)),
            InstanceKind::Testcases(_) => funcs.push(b.build_testcases(id)),
            InstanceKind::Root(_) => {}
        }
    }
    let main = b.build_main(root);
    // クロージャは本体が別のクロージャを作りうるので、全部の関数の後で作る。
    let closures: Vec<CClosure> = (0..typed.closures.len())
        .map(|i| b.build_closure(i as u32))
        .collect();
    let mut sites: Vec<u32> = b.acl_args.keys().copied().collect();
    sites.sort();
    let acls: Vec<acl::CAcl> = sites.into_iter().map(|i| b.build_acl(i)).collect();
    let enums = hir
        .enums
        .iter()
        .enumerate()
        .map(|(i, en)| CEnum {
            name: plan.enum_names[i].clone(),
            variants: en
                .variants
                .iter()
                .map(|(v, _)| build::user_name(interner.resolve(*v)))
                .collect(),
        })
        .collect();
    let structs = struct_order(hir, &plan)
        .into_iter()
        .map(|(t, sid, args)| CStruct {
            name: plan.struct_names[&t].clone(),
            fields: b
                .field_tys(sid, &args)
                .iter()
                .zip(b.field_names(sid))
                .map(|(t, n)| (b.cty(t), n))
                .collect(),
        })
        .collect();
    // 9 段目は定義順に置く（シンボルの番号の順）。
    let mut gs: Vec<_> = plan.globals.iter().collect();
    gs.sort_by_key(|(s, _)| **s);
    let mut globals_ordered: Vec<CGlobal> = gs
        .into_iter()
        .map(|(s, n)| CGlobal {
            ty: if b.is_opt(*s) {
                CType::Named(format!(
                    "std::optional<{}>",
                    b.cty(&typed.global_types[s]).cpp()
                ))
            } else {
                b.cty(&typed.global_types[s])
            },
            name: n.clone(),
        })
        .collect();
    // 最上位の memo fn の入れ物は常にグローバル（3.1 の A.3）。インスタンスの順。
    let mut memos: Vec<_> = plan.memo_names.iter().collect();
    memos.sort_by_key(|(m, _)| **m);
    for (m, n) in memos {
        if typed.instance(*m).parent.is_none() {
            globals_ordered.push(CGlobal {
                ty: b.memo_ty(*m),
                name: n.clone(),
            });
        }
    }
    let mut consts = std::mem::take(&mut b.consts);
    consts.sort_by_key(|(sp, c)| (sp.lo, c.name.clone()));
    let consts: Vec<CConst> = consts.into_iter().map(|(_, c)| c).collect();
    // デバッグ用は 1 段に使うスタックが大きく、提出用より浅い再帰で落ちるので、再帰があれば
    // いつも広げる（9.1）
    let stack = match mode {
        Mode::Debug if plan.alias.recursive => {
            Some(hir.settings.stack.unwrap_or(0).max(DEBUG_STACK_MIB))
        }
        _ => hir.settings.stack,
    };
    if stack.is_some() {
        b.use_rt(RuntimeId::Stack);
    }
    let used = b.runtime.take();
    let helpers = std::mem::take(&mut b.helpers);
    let settings = CSettings {
        precision: hir.settings.precision.unwrap_or(15),
        yes: hir.settings.yes.clone().unwrap_or_else(|| b"Yes".to_vec()),
        no: hir.settings.no.clone().unwrap_or_else(|| b"No".to_vec()),
        interactive: hir.settings.interactive,
        seed: hir.settings.seed,
        stack,
    };
    let mut prog = CppProgram {
        mode,
        settings,
        enums,
        structs,
        runtime: Vec::new(),
        consts,
        globals: globals_ordered,
        helpers,
        pbds: b.pbds,
        is_gen: matches!(
            typed.instance(root).kind,
            InstanceKind::Root(kpc_sema::typed::RootKind::Gen)
        ),
        acl: used.contains(&RuntimeId::Modint) || used.contains(&RuntimeId::Acl),
        funcs,
        closures,
        acls,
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

/// 構造体のトポロジカル順（9.1 の 6 段目）。フィールドの型に値として含む構造体を先に置く。
/// `[T]`（`std::vector`）の中は未完成の型でよいので数えない（意味検査が循環を `[T]` 経由だけに
/// 限っている）。同じ順位なら定義順。
fn struct_order(
    hir: &Hir,
    plan: &build::Plan,
) -> Vec<(
    kpc_sema::ty::Ty,
    kpc_sema::hir::StructId,
    Vec<kpc_sema::ty::Ty>,
)> {
    use kpc_sema::ty::Ty;
    use std::collections::BTreeSet;
    fn deps(t: &Ty, out: &mut Vec<Ty>) {
        match t {
            Ty::Struct(..) => out.push(t.clone()),
            Ty::Tuple(ts) | Ty::Coll(_, ts) => ts.iter().for_each(|x| deps(x, out)),
            _ => {}
        }
    }
    fn visit(hir: &Hir, t: &Ty, seen: &mut BTreeSet<Ty>, out: &mut Vec<Ty>) {
        let Ty::Struct(s, args) = t else { return };
        if !seen.insert(t.clone()) {
            return;
        }
        let mut ds = Vec::new();
        for f in Ty::fields(hir, *s, args) {
            deps(&f, &mut ds);
        }
        for d in ds {
            visit(hir, &d, seen, out);
        }
        out.push(t.clone());
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for t in plan.struct_names.keys() {
        visit(hir, t, &mut seen, &mut out);
    }
    out.into_iter()
        .map(|t| match &t {
            Ty::Struct(s, args) => (t.clone(), *s, args.clone()),
            _ => unreachable!(),
        })
        .collect()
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
            | CStmt::Block(body)
            | CStmt::DebugOnly(body) => walk(body),
            _ => false,
        })
    }
    prog.funcs.iter().any(|f| walk(&f.body))
        || prog.closures.iter().any(|c| walk(&c.op.body))
        || prog
            .acls
            .iter()
            .flat_map(|a| &a.funcs)
            .any(|f| walk(&f.body))
        || walk(&prog.main)
}
