//! IR の検証パス（CLAUDE.md 4 章の 8）。開発用ビルドで文字列化の前に動かす。
//! 崩れていたら変換器のバグとして止める。
//!
//! 今確かめること：宣言していない名前を使っていないか、ラベルの `goto` に行き先があるか、
//! 値を返す関数の末尾が `return` か到達しない印か、検査ノードの引数が純粋か。

use crate::ir::*;
use std::collections::BTreeSet;

pub fn validate(p: &CppProgram) {
    let mut globals: BTreeSet<String> = p.globals.iter().map(|g| g.name.clone()).collect();
    globals.extend(p.consts.iter().map(|c| c.name.clone()));
    for f in &p.funcs {
        globals.insert(f.name.clone());
    }
    for a in &p.acls {
        for f in &a.funcs {
            globals.insert(f.name.clone());
        }
    }
    let members: Vec<BTreeSet<String>> = p
        .closures
        .iter()
        .map(|c| c.members.iter().map(|(_, n)| n.clone()).collect())
        .collect();
    let mut all: Vec<(&CFunc, Option<&BTreeSet<String>>)> =
        p.funcs.iter().map(|f| (f, None)).collect();
    all.extend(p.acls.iter().flat_map(|a| &a.funcs).map(|f| (f, None)));
    all.extend(
        p.closures
            .iter()
            .zip(&members)
            .map(|(c, m)| (&c.op, Some(m))),
    );
    for (f, mem) in all {
        let mut scope = vec![globals.clone()];
        if let Some(m) = mem {
            scope.push(m.clone());
        }
        let top: BTreeSet<String> = f.params.iter().map(|x| x.name.clone()).collect();
        scope.push(top);
        let mut labels = BTreeSet::new();
        collect_labels(&f.body, &mut labels);
        block(&f.body, &mut scope, &labels, &f.name);
        if f.ret != CType::Void {
            let last = f.body.iter().rev().find(|s| !matches!(s, CStmt::Line(_)));
            assert!(
                matches!(last, Some(CStmt::Return(_)) | Some(CStmt::Unreachable(_))),
                "変換器のバグ: 値を返す関数 {} の末尾が return でない",
                f.name
            );
        }
    }
    let mut scope = vec![globals];
    let mut labels = BTreeSet::new();
    collect_labels(&p.main, &mut labels);
    block(&p.main, &mut scope, &labels, "main");
}

fn collect_labels(ss: &[CStmt], out: &mut BTreeSet<String>) {
    for s in ss {
        match s {
            CStmt::Label(l) => {
                out.insert(l.clone());
            }
            CStmt::If { then, els, .. } => {
                collect_labels(then, out);
                collect_labels(els, out);
            }
            CStmt::While { body, .. }
            | CStmt::For { body, .. }
            | CStmt::RangeFor { body, .. }
            | CStmt::Block(body)
            | CStmt::DebugOnly(body) => collect_labels(body, out),
            _ => {}
        }
    }
}

fn block(ss: &[CStmt], scope: &mut Vec<BTreeSet<String>>, labels: &BTreeSet<String>, f: &str) {
    scope.push(BTreeSet::new());
    for s in ss {
        stmt(s, scope, labels, f);
    }
    scope.pop();
}

fn stmt(s: &CStmt, scope: &mut Vec<BTreeSet<String>>, labels: &BTreeSet<String>, f: &str) {
    match s {
        CStmt::Decl { name, init, .. } => {
            if let Some(e) = init {
                expr(e, scope, f);
            }
            scope.last_mut().unwrap().insert(name.clone());
        }
        CStmt::Expr(e) => expr(e, scope, f),
        CStmt::If { cond, then, els } => {
            expr(cond, scope, f);
            block(then, scope, labels, f);
            block(els, scope, labels, f);
        }
        CStmt::While { cond, body } => {
            expr(cond, scope, f);
            block(body, scope, labels, f);
        }
        CStmt::For {
            init,
            cond,
            step,
            body,
        } => {
            scope.push(BTreeSet::new());
            stmt(init, scope, labels, f);
            expr(cond, scope, f);
            expr(step, scope, f);
            block(body, scope, labels, f);
            scope.pop();
        }
        CStmt::RangeFor {
            var, iter, body, ..
        } => {
            expr(iter, scope, f);
            scope.push(BTreeSet::from([var.clone()]));
            block(body, scope, labels, f);
            scope.pop();
        }
        CStmt::Block(b) | CStmt::DebugOnly(b) => block(b, scope, labels, f),
        CStmt::Goto(l) => assert!(labels.contains(l), "変換器のバグ: {f} のラベル {l} が無い"),
        CStmt::Return(Some(e)) => expr(e, scope, f),
        CStmt::LockGuard(ps, _) | CStmt::LockBegin(ps, _) => {
            for p in ps {
                expr(p, scope, f);
            }
        }
        _ => {}
    }
}

fn expr(e: &CExpr, scope: &[BTreeSet<String>], f: &str) {
    match e {
        CExpr::Var(n) => {
            assert!(
                scope.iter().any(|s| s.contains(n)),
                "変換器のバグ: {f} で宣言していない名前 {n} を使っている"
            );
        }
        CExpr::Lit(_) | CExpr::Raw(_) | CExpr::Arg(_) => {}
        CExpr::Get(a, _) | CExpr::Unary(_, a) | CExpr::Cast(_, a) | CExpr::Member(a, _) => {
            expr(a, scope, f)
        }
        CExpr::Init { elems: args, .. }
        | CExpr::Construct { args, .. }
        | CExpr::ClosureNew { ptrs: args, .. } => {
            for a in args {
                expr(a, scope, f);
            }
        }
        CExpr::Invoke { callee, args } => {
            expr(callee, scope, f);
            for a in args {
                expr(a, scope, f);
            }
        }
        CExpr::Index(a, b) | CExpr::Binary(_, a, b) => {
            expr(a, scope, f);
            expr(b, scope, f);
        }
        CExpr::Cond(a, b, c) => {
            expr(a, scope, f);
            expr(b, scope, f);
            expr(c, scope, f);
        }
        CExpr::Call { args, .. } => {
            for a in args {
                expr(a, scope, f);
            }
        }
        CExpr::MethodCall { recv, args, .. } => {
            expr(recv, scope, f);
            for a in args {
                expr(a, scope, f);
            }
        }
        CExpr::Check { inner, args, .. } => {
            for a in args {
                // 引数が 1 つなら、どちらのモードでも 1 回だけ同じ順に評価される
                assert!(
                    args.len() == 1 || a.is_pure(),
                    "変換器のバグ: {f} の検査ノードの引数が純粋でない"
                );
                expr(a, scope, f);
            }
            expr(inner, scope, f);
        }
    }
}
