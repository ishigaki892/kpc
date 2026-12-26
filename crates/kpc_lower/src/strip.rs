//! 段階 C（C++出力 3.4）：提出用のとき、式の検査ノードを `inner` に、両モードにある補助関数の
//! `_c` 版の呼び出しを素の名前に（位置の引数を落とす）置き換える。

use crate::ir::*;

pub fn strip(p: &mut CppProgram) {
    for f in &mut p.funcs {
        stmts(&mut f.body);
    }
    for c in &mut p.closures {
        stmts(&mut c.op.body);
    }
    for a in &mut p.acls {
        for f in &mut a.funcs {
            stmts(&mut f.body);
        }
    }
    stmts(&mut p.main);
    p.helpers.retain(|h| !h.debug);
    p.helpers.iter_mut().for_each(|h| h.debug_def = None);
}

fn stmts(ss: &mut [CStmt]) {
    for s in ss {
        stmt(s);
    }
}

fn stmt(s: &mut CStmt) {
    match s {
        CStmt::Decl { init, .. } => {
            if let Some(e) = init {
                expr(e);
            }
        }
        CStmt::Expr(e) => expr(e),
        CStmt::If { cond, then, els } => {
            expr(cond);
            stmts(then);
            stmts(els);
        }
        CStmt::While { cond, body } => {
            expr(cond);
            stmts(body);
        }
        CStmt::For {
            init,
            cond,
            step,
            body,
        } => {
            stmt(init);
            expr(cond);
            expr(step);
            stmts(body);
        }
        CStmt::RangeFor { iter, body, .. } => {
            expr(iter);
            stmts(body);
        }
        CStmt::Block(b) => stmts(b),
        CStmt::DebugOnly(b) => b.clear(),
        CStmt::DepthGuard(_) | CStmt::LockGuard(..) | CStmt::LockBegin(..) => {
            *s = CStmt::DebugOnly(Vec::new())
        }
        CStmt::Return(Some(e)) => expr(e),
        CStmt::Return(None)
        | CStmt::Break
        | CStmt::Continue
        | CStmt::Goto(_)
        | CStmt::Label(_)
        | CStmt::Unreachable(_)
        | CStmt::Line(_)
        | CStmt::ElseIfAt(_) => {}
    }
}

fn expr(e: &mut CExpr) {
    match e {
        CExpr::Lit(_) | CExpr::Var(_) | CExpr::Raw(_) => {}
        CExpr::Arg(_) => unreachable!("検査ノードの外に Arg がある"),
        CExpr::Get(a, _) | CExpr::Unary(_, a) | CExpr::Cast(_, a) | CExpr::Member(a, _) => expr(a),
        CExpr::Init { elems: args, .. }
        | CExpr::Construct { args, .. }
        | CExpr::ClosureNew { ptrs: args, .. } => {
            for a in args {
                expr(a);
            }
        }
        CExpr::Invoke { callee, args } => {
            expr(callee);
            for a in args {
                expr(a);
            }
        }
        CExpr::Index(a, b) | CExpr::Binary(_, a, b) => {
            expr(a);
            expr(b);
        }
        CExpr::Cond(a, b, c) => {
            expr(a);
            expr(b);
            expr(c);
        }
        CExpr::Call { args, pos, .. } => {
            *pos = None;
            for a in args {
                expr(a);
            }
        }
        CExpr::MethodCall { recv, args, .. } => {
            expr(recv);
            for a in args {
                expr(a);
            }
        }
        CExpr::Check { inner, args, .. } => {
            let mut x = std::mem::replace(&mut **inner, CExpr::Raw(String::new()));
            let mut args: Vec<Option<CExpr>> = std::mem::take(args).into_iter().map(Some).collect();
            fill(&mut x, &mut args);
            expr(&mut x);
            *e = x;
        }
    }
}

/// 検査ノードの `inner` の `Arg` を、`args` の式に置き換える（写さずに移す）。`inner` は
/// 変換器が作る小さな式で、入れた式の中へは入らない。
fn fill(e: &mut CExpr, args: &mut [Option<CExpr>]) {
    match e {
        CExpr::Arg(i) => {
            *e = args[*i]
                .take()
                .expect("変換器のバグ: 検査ノードの同じ引数を 2 回使っている");
        }
        CExpr::Unary(_, a) | CExpr::Cast(_, a) => fill(a, args),
        CExpr::Binary(_, a, b) => {
            fill(a, args);
            fill(b, args);
        }
        CExpr::Call { args: xs, .. } | CExpr::Init { elems: xs, .. } => {
            for x in xs {
                fill(x, args);
            }
        }
        CExpr::MethodCall { recv, args: xs, .. } => {
            fill(recv, args);
            for x in xs {
                fill(x, args);
            }
        }
        _ => unreachable!("変換器のバグ: 検査ノードの inner に置けない式"),
    }
}
