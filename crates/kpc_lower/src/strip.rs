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
        CStmt::DepthGuard(_) => *s = CStmt::DebugOnly(Vec::new()),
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
        CExpr::Check { inner, .. } => {
            let mut x = std::mem::replace(&mut **inner, CExpr::Raw(String::new()));
            expr(&mut x);
            *e = x;
        }
    }
}
