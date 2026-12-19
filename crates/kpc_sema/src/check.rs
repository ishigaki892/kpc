//! 意味検査（全体 6.3、型推論 8.4）。型が確定してから分かる誤りを出す。診断だけを返す。
//!
//! 誤り型を含む式は検査しない（型推論が 1 つだけ報告しているため）。
//! 一本道で扱う検査：条件の型、`!` の被演算子、読み取り専用のものの書き換え、`print` で
//! 出せない型、`fn main` と最上位の実行文。

use crate::hir::*;
use crate::ty::Ty;
use crate::typed::{InstanceId, InstanceKind, RootKind, TypedHir};
use kpc_base::{Diagnostic, DiagnosticSink, Interner};

/// 意味検査のエラー（docs/errors.md の S の表）。
pub mod codes {
    use kpc_base::{Code, Stage};
    pub const BAD_CONDITION: Code = Code::new(Stage::S, 1);
    pub const READ_ONLY: Code = Code::new(Stage::S, 2);
    pub const NOT_PRINTABLE: Code = Code::new(Stage::S, 3);
    pub const MAIN_WITH_TOP_STMTS: Code = Code::new(Stage::S, 4);
}

pub fn check(hir: &Hir, typed: &TypedHir, interner: &Interner, sink: &mut DiagnosticSink) {
    let mut c = Checker {
        hir,
        typed,
        interner,
        sink,
        inst: InstanceId(0),
    };
    for (i, inst) in typed.instances.iter().enumerate() {
        c.inst = InstanceId(i as u32);
        match inst.kind {
            InstanceKind::Root(RootKind::Top) => {
                for s in &hir.top {
                    c.stmt(s);
                }
            }
            InstanceKind::Root(RootKind::Gen) => {
                if let Some(b) = &hir.gen_body {
                    c.block(b);
                }
            }
            InstanceKind::Root(RootKind::Brute) => {
                if let Some(b) = &hir.brute_body {
                    c.block(b);
                }
            }
            InstanceKind::Testcases(t) => c.block(&hir.testcases[t.index()].body),
            InstanceKind::Fn(f) => c.block(&hir.func(f).body),
        }
    }
    c.main_rule();
}

struct Checker<'a> {
    hir: &'a Hir,
    typed: &'a TypedHir,
    interner: &'a Interner,
    sink: &'a mut DiagnosticSink,
    inst: InstanceId,
}

impl Checker<'_> {
    fn ty(&self, id: NodeId) -> &Ty {
        // 型推論が誤りで本体の途中までしか型を付けていないこともある（誤り型と同じに扱う）。
        self.typed
            .expr_types
            .get(&(self.inst, id))
            .unwrap_or(&Ty::Error)
    }

    fn main_rule(&mut self) {
        let Some(main) = self
            .hir
            .fns
            .iter()
            .find(|f| self.interner.resolve(f.name) == "main")
        else {
            return;
        };
        if let Some(first) = self.hir.top.first() {
            let d = Diagnostic::new(
                codes::MAIN_WITH_TOP_STMTS,
                self.hir.span(first.id),
                "`fn main` があるので、最上位に実行文は書けない",
            )
            .label(main.name_span, "`fn main` の定義")
            .help("この文を `fn main` の中へ移すか、`fn main` をやめて最上位に書く");
            self.sink.push(d);
        }
    }

    fn block(&mut self, b: &HirBlock) {
        for s in &b.stmts {
            self.stmt(s);
        }
        if let Some(t) = &b.tail {
            self.expr(t);
        }
    }

    fn stmt(&mut self, s: &HirStmt) {
        match &s.kind {
            HirStmtKind::Assign { lhs, rhs, .. } => {
                for e in rhs {
                    self.expr(e);
                }
                for p in lhs {
                    self.write_place(p, "代入");
                }
            }
            HirStmtKind::Compound { lhs, rhs, .. } => {
                self.expr(rhs);
                self.write_place(lhs, "複合代入");
            }
            HirStmtKind::Read(items) => {
                for it in items {
                    self.write_place(&it.place, "read での読み込み");
                }
            }
            HirStmtKind::Expr(e) => self.expr(e),
            // まだ型推論が扱えない（未実装の診断が出ている）。
            HirStmtKind::Testcases(_) | HirStmtKind::Const(_) | HirStmtKind::Fn(_) => {}
        }
    }

    fn write_place(&mut self, p: &HirPlace, what: &str) {
        let HirPlaceKind::Name { sym, decl: false } = p.kind else {
            return;
        };
        let s = self.hir.sym(sym);
        let reason = match s.kind {
            SymbolKind::Param {
                mode: PassMode::Plain,
                ..
            } => "印の無い引数は読み取り専用",
            SymbolKind::LoopVar { mutable: false } => "`for` の変数は読み取り専用",
            _ => return,
        };
        let name = self.interner.resolve(s.name).to_string();
        let help = match s.kind {
            SymbolKind::Param { .. } => format!(
                "関数の中だけで書き換えるなら `mut {name}`、呼び出し元の変数を書き換えるなら `ref {name}` にする"
            ),
            _ => "要素を書き換えるなら `for mut` にする。別の値が要るなら `let` で新しい変数を作る"
                .to_string(),
        };
        let d = Diagnostic::new(
            codes::READ_ONLY,
            self.hir.span(p.id),
            format!("`{name}` は書き換えられない（{reason}）ので{what}できない"),
        )
        .label(s.decl, "ここで宣言")
        .help(help);
        self.sink.push(d);
    }

    fn cond(&mut self, e: &HirExpr) {
        let t = self.ty(e.id).clone();
        if t.is_error() {
            return;
        }
        let ok = matches!(
            t,
            Ty::Bool | Ty::Vec(_) | Ty::Coll(..) | Ty::Str | Ty::Never
        );
        if !ok {
            let d = Diagnostic::new(
                codes::BAD_CONDITION,
                self.hir.span(e.id),
                format!("条件には `bool` かコレクションを書く（`{t}` が書かれている）"),
            )
            .help(match t {
                Ty::Int | Ty::I128 => "整数なら `x != 0` のように比べる",
                _ => "比較の式にする",
            });
            self.sink.push(d);
        }
    }

    fn expr(&mut self, e: &HirExpr) {
        match &e.kind {
            HirExprKind::Int { .. }
            | HirExprKind::Float { .. }
            | HirExprKind::Bool(_)
            | HirExprKind::Str(_)
            | HirExprKind::Var(_)
            | HirExprKind::Const { .. }
            | HirExprKind::Break { .. }
            | HirExprKind::Continue { .. } => {}
            HirExprKind::Unary { op, expr } => {
                self.expr(expr);
                if *op == UnOp::Not {
                    self.cond(expr);
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => {
                self.expr(lhs);
                self.expr(rhs);
                if matches!(op, BinOp::And | BinOp::Or) {
                    self.cond(lhs);
                    self.cond(rhs);
                }
            }
            HirExprKind::ChainCompare { terms, .. } => {
                for t in terms {
                    self.expr(t);
                }
            }
            HirExprKind::Range { lo, hi, .. } => {
                self.expr(lo);
                self.expr(hi);
            }
            HirExprKind::Call { callee, args } => {
                for a in args {
                    self.expr(&a.value);
                }
                if let Callee::Builtin(Builtin::Print) = callee {
                    for a in args.iter().filter(|a| a.name.is_none()) {
                        let t = self.ty(a.value.id).clone();
                        if !t.is_error() && !printable(&t) {
                            let d = Diagnostic::new(
                                codes::NOT_PRINTABLE,
                                self.hir.span(a.value.id),
                                format!("`{t}` は `print` で出せない"),
                            )
                            .help(
                                "数値・bool・char・str と、それらのタプル・1〜2 次元の配列を出せる",
                            );
                            self.sink.push(d);
                        }
                    }
                }
            }
            HirExprKind::Paren(x) => self.expr(x),
            HirExprKind::If { cond, then, els } => {
                self.expr(cond);
                self.cond(cond);
                self.block(then);
                if let Some(x) = els {
                    self.expr(x);
                }
            }
            HirExprKind::Block(b) => self.block(b),
            HirExprKind::While { cond, body } => {
                self.expr(cond);
                self.cond(cond);
                self.block(body);
            }
            HirExprKind::For { iter, body, .. } => {
                self.expr(iter);
                self.block(body);
            }
            HirExprKind::Return(Some(x)) => self.expr(x),
            HirExprKind::Return(None) => {}
            // まだ型推論が扱えない（未実装の診断が出ている）。
            _ => {}
        }
    }
}

/// `print` に渡せる型（全体 6.3）。
fn printable(t: &Ty) -> bool {
    fn scalar(t: &Ty) -> bool {
        matches!(
            t,
            Ty::Int | Ty::I128 | Ty::Float | Ty::F80 | Ty::Bool | Ty::Char | Ty::Str
        )
    }
    fn tuple(t: &Ty) -> bool {
        match t {
            Ty::Tuple(ts) => ts.iter().all(|x| scalar(x) || tuple(x)),
            _ => false,
        }
    }
    match t {
        t if scalar(t) || tuple(t) => true,
        Ty::Vec(e) => match &**e {
            e if scalar(e) || tuple(e) => true,
            Ty::Vec(e2) => scalar(e2),
            _ => false,
        },
        _ => false,
    }
}
