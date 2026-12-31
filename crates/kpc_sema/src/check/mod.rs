//! 意味検査（全体 6.3、型推論 8.4）。型が確定してから分かる誤りを出す。診断だけを返す。
//!
//! - 誤り型を含む式は検査しない（型推論が 1 つだけ報告しているため）
//! - インスタンスごとに本体をたどるので、同じ関数の別インスタンスの同じ誤りは
//!   （コードと位置が同じものを）1 つにまとめる
//! - コードの一覧は docs/errors.md の S の表

mod program;
mod scope;
mod types;
mod unused;
use crate::visit;

use crate::hir::*;
use crate::ty::{CollTy, Ty, strable};
use crate::typed::{CallTarget, InstanceId, InstanceKind, RootKind, TypedHir};
use kpc_base::{Code, Diagnostic, DiagnosticSink, Interner, Span};
use std::collections::HashSet;
use types::{Judge, capturing_closures, dbg_showable, printable};

/// 意味検査のエラー（docs/errors.md の S の表）。
pub mod codes {
    use kpc_base::{Code, Stage};
    pub const BAD_CONDITION: Code = Code::new(Stage::S, 1);
    pub const READ_ONLY: Code = Code::new(Stage::S, 2);
    pub const NOT_PRINTABLE: Code = Code::new(Stage::S, 3);
    pub const MAIN_WITH_TOP_STMTS: Code = Code::new(Stage::S, 4);
    pub const NON_EXHAUSTIVE: Code = Code::new(Stage::S, 5);
    pub const MATCH_NEEDS_WILD: Code = Code::new(Stage::S, 6);
    pub const BAD_COMPARE: Code = Code::new(Stage::S, 7);
    pub const NO_HASH: Code = Code::new(Stage::S, 8);
    pub const BAD_REF_ARG: Code = Code::new(Stage::S, 9);
    pub const ACL_CAPTURE: Code = Code::new(Stage::S, 10);
    pub const GLOBAL_CLOSURE: Code = Code::new(Stage::S, 11);
    pub const MEMO_SHAPE: Code = Code::new(Stage::S, 12);
    pub const CLOSURE_RETURN: Code = Code::new(Stage::S, 13);
    pub const CLOSURE_ESCAPE: Code = Code::new(Stage::S, 14);
    pub const STRUCT_CYCLE: Code = Code::new(Stage::S, 15);
    pub const MEMO_KEY: Code = Code::new(Stage::S, 16);
    pub const GEN_TOUCHES_TOP: Code = Code::new(Stage::S, 17);
    pub const FLOAT_RANGE: Code = Code::new(Stage::S, 18);
    pub const BAD_WATCH: Code = Code::new(Stage::S, 19);
    pub const BAD_FMT: Code = Code::new(Stage::S, 20);
    pub const BAD_VECTOR: Code = Code::new(Stage::S, 21);
    pub const UNUSED_VALUE: Code = Code::new(Stage::S, 1001);
    pub const UNUSED_VAR: Code = Code::new(Stage::S, 1002);
}

pub fn check(hir: &Hir, typed: &TypedHir, interner: &Interner, sink: &mut DiagnosticSink) {
    let mut c = Checker {
        hir,
        typed,
        interner,
        sink,
        seen: HashSet::new(),
        inst: InstanceId(0),
        unit: Owner::Top,
        in_gen: false,
        bool_loop_vars: HashSet::new(),
        scopes: scope::Scopes::build(hir),
        touch: program::TopTouch::default(),
    };
    c.touch = program::TopTouch::build(&c);
    for (i, inst) in typed.instances.iter().enumerate() {
        c.inst = InstanceId(i as u32);
        c.in_gen = c.root_of(c.inst).is_some_and(|r| r != RootKind::Top);
        match inst.kind {
            InstanceKind::Root(RootKind::Top) => {
                c.unit = Owner::Top;
                for s in &hir.top {
                    c.stmt(s);
                }
            }
            InstanceKind::Root(RootKind::Gen) => {
                c.unit = Owner::Gen;
                if let Some(b) = &hir.gen_body {
                    c.block(b);
                }
            }
            InstanceKind::Root(RootKind::Brute) => {
                c.unit = Owner::Brute;
                if let Some(b) = &hir.brute_body {
                    c.block(b);
                }
            }
            InstanceKind::Testcases(t) => {
                c.unit = Owner::Testcases(t);
                c.block(&hir.testcases[t.index()].body);
            }
            InstanceKind::Fn(f) => {
                c.unit = Owner::Fn(f);
                let body = &hir.func(f).body;
                c.block(body);
                if let Some(t) = &body.tail {
                    c.closure_return(t);
                }
            }
        }
    }
    c.program_checks();
    // 誤りのある式は落としてあるので、そこでの使用が数えられない。誤りが無いときだけ出す
    if !c.sink.has_errors() {
        c.unused_vars();
    }
}

pub(crate) struct Checker<'a> {
    hir: &'a Hir,
    typed: &'a TypedHir,
    interner: &'a Interner,
    sink: &'a mut DiagnosticSink,
    /// 出した診断（コードと位置）。別インスタンスの同じ誤りをまとめる。
    seen: HashSet<(Code, u32, u32)>,
    inst: InstanceId,
    /// たどっている本体（関数・クロージャ・testcases・根）。
    unit: Owner,
    /// gen / brute の根から届くインスタンスか。
    in_gen: bool,
    /// `[bool]` を `for mut` で回している変数（C++ では `char&`）。
    bool_loop_vars: HashSet<SymbolId>,
    scopes: scope::Scopes,
    touch: program::TopTouch,
}

/// 書き込みの種類（メッセージに使う）。
#[derive(Clone, Copy)]
enum Write {
    Assign,
    Compound,
    Read,
    Method,
    RefArg,
    ForMut,
    Chmin,
    Shuffle,
}

impl Write {
    fn text(self) -> &'static str {
        match self {
            Write::Assign => "代入",
            Write::Compound => "複合代入",
            Write::Read => "read での読み込み",
            Write::Method => "書き換えるメソッドの呼び出し",
            Write::RefArg => "`ref` 引数への受け渡し",
            Write::ForMut => "`for mut` での走査",
            Write::Chmin => "`chmin` / `chmax` での更新",
            Write::Shuffle => "`shuffle` での並べ替え",
        }
    }
}

impl Checker<'_> {
    fn push(&mut self, d: Diagnostic) {
        if self.seen.insert((d.code, d.span.lo, d.span.hi)) {
            self.sink.push(d);
        }
    }

    fn span(&self, id: NodeId) -> Span {
        self.typed.span(self.hir, id)
    }

    fn ty(&self, id: NodeId) -> &Ty {
        // 型推論が誤りで本体の途中までしか型を付けていないこともある（誤り型と同じに扱う）。
        self.typed
            .expr_types
            .get(&(self.inst, id))
            .unwrap_or(&Ty::Error)
    }

    fn show(&self, t: &Ty) -> String {
        t.show(self.hir, self.interner).to_string()
    }

    fn name(&self, s: SymbolId) -> String {
        self.interner.resolve(self.hir.sym(s).name).to_string()
    }

    fn root_of(&self, mut i: InstanceId) -> Option<RootKind> {
        loop {
            let inst = self.typed.instance(i);
            if let InstanceKind::Root(r) = inst.kind {
                return Some(r);
            }
            i = inst.parent?;
        }
    }

    fn judge(&self) -> Judge<'_> {
        Judge {
            hir: self.hir,
            interner: self.interner,
        }
    }

    // ================================================================
    // 文
    // ================================================================

    fn block(&mut self, b: &HirBlock) {
        for s in &b.stmts {
            self.stmt(s);
        }
        if let Some(t) = &b.tail {
            self.expr(t);
        }
    }

    /// f 文字列の桁数の指定が値の型に合うか（S0020）。
    fn fmt_spec(&mut self, x: &HirExpr, t: &Ty, f: FmtSpec) {
        let (ok, help) = match f {
            FmtSpec::Zero(_) => (
                matches!(t, Ty::Int | Ty::I128),
                "0 を補う `:0N` は int・i128 に使う",
            ),
            FmtSpec::Prec(_) => (
                matches!(t, Ty::Float | Ty::F80),
                "小数点以下の桁数 `:.N` は float・f80 に使う。整数なら `float(x)` にする",
            ),
        };
        if !ok && !matches!(t, Ty::Error | Ty::Never) {
            let d = Diagnostic::new(
                codes::BAD_FMT,
                self.span(x.id),
                format!("桁数の指定 `{f}` は `{}` に使えない", self.show(t)),
            )
            .help(help);
            self.push(d);
        }
    }

    /// 値を返すだけの組み込みを、値を使わない式文で呼んだ（S1001）。ブロックの最後の式は
    /// `tail` なのでここには来ない。
    fn unused_value(&mut self, e: &HirExpr) {
        use Builtin as B;
        let mut call = e;
        while let HirExprKind::Paren(x) = &call.kind {
            call = x;
        }
        let name = match self.typed.callees.get(&(self.inst, call.id)) {
            // 書き換え・出力・乱数の状態を進めるものは、値を捨ててもよい
            Some(CallTarget::Builtin(
                B::Print
                | B::Dbg
                | B::Chmin
                | B::Chmax
                | B::Shuffle
                | B::NextPermutation
                | B::Rand
                | B::RandChoice,
            )) => return,
            Some(CallTarget::Builtin(b)) => b.name(),
            Some(CallTarget::Method {
                name,
                mutates: false,
            }) => name,
            _ => return,
        };
        if matches!(self.ty(call.id), Ty::Unit | Ty::Never | Ty::Error) {
            return;
        }
        let help = match name {
            "sorted" => "その場で並べ替えるなら `a.sort()`、写しが要るなら `b = sorted(a)`",
            "reversed" => "その場で逆順にするなら `a.rev()`、写しが要るなら `b = reversed(a)`",
            "yesno" => "出力するなら `print(yesno(...))`",
            "replace" | "upper" | "lower" => {
                "元の文字列は変わらない。書き換えるなら `s = s.upper()` のように代入する"
            }
            _ => "値を変数に入れるか使う。要らなければこの文を消す",
        };
        let d = Diagnostic::new(
            codes::UNUSED_VALUE,
            self.span(e.id),
            format!("`{name}` は値を返すだけなのに、その値を使っていない"),
        )
        .help(help);
        self.push(d);
    }

    fn stmt(&mut self, s: &HirStmt) {
        match &s.kind {
            HirStmtKind::Assign { lhs, rhs, .. } => {
                for e in rhs {
                    self.expr(e);
                }
                for (i, p) in lhs.iter().enumerate() {
                    self.write_place(p, Write::Assign);
                    self.place_inner(p);
                    let value = if lhs.len() == rhs.len() {
                        &rhs[i]
                    } else {
                        &rhs[0]
                    };
                    self.store_place(p, value);
                }
            }
            HirStmtKind::Compound { lhs, rhs, .. } => {
                self.expr(rhs);
                self.write_place(lhs, Write::Compound);
                self.place_inner(lhs);
                // `fs += [クロージャ]` も外側への格納になる（配列の連結）
                if matches!(self.ty(rhs.id), Ty::Vec(_)) {
                    self.store_place(lhs, rhs);
                }
            }
            HirStmtKind::Read(items) => {
                for it in items {
                    self.write_place(&it.place, Write::Read);
                    self.place_inner(&it.place);
                    self.read_ty(&it.ty);
                }
            }
            HirStmtKind::Expr(e) => {
                self.expr(e);
                self.unused_value(e);
            }
            HirStmtKind::Testcases(t) => {
                if let Some(c) = &self.hir.testcases[t.index()].count {
                    self.expr(c);
                }
            }
            HirStmtKind::Const(k) => {
                let v = &self.hir.consts[k.index()].value;
                self.expr(v);
            }
            HirStmtKind::Fn(_) => {}
            HirStmtKind::Watch(items) => {
                for it in items {
                    self.expr(&it.var);
                    self.watch(it);
                }
            }
        }
    }

    /// `watch x as view`（可視化 3.1）：変数で、値を記録できる型で、見せ方が型に合うか（S0019）。
    fn watch(&mut self, it: &HirWatch) {
        let at = self.span(it.var.id);
        let is_var = matches!(&it.var.kind, HirExprKind::Var(s)
            if !matches!(self.hir.sym(*s).kind, SymbolKind::Const(_)));
        if !is_var {
            if !self.ty(it.var.id).is_error() {
                let d = Diagnostic::new(codes::BAD_WATCH, at, "`watch` に書けるのは変数だけ")
                    .help("値の変わる変数を書く");
                self.push(d);
            }
            return;
        }
        let t = self.ty(it.var.id).clone();
        if t.is_error() {
            return;
        }
        if !crate::watch::recordable(self.hir, self.typed, &t) {
            let d = Diagnostic::new(
                codes::BAD_WATCH,
                at,
                format!("型 {} の値は `watch` で記録できない", self.show(&t)),
            )
            .help("中身を `[int]` などの変数に写して、そちらを `watch` する");
            self.push(d);
            return;
        }
        let Some((sym, id)) = it.view else {
            return;
        };
        use crate::watch::View;
        let name = self.interner.resolve(sym).to_string();
        let d = match View::from_name(&name) {
            Some(v) if v.fits(&t) => return,
            Some(v) => Diagnostic::new(
                codes::BAD_WATCH,
                self.span(id),
                format!("型 {} の値は `{name}` で見せられない", self.show(&t)),
            )
            .help(v.wants()),
            None => Diagnostic::new(
                codes::BAD_WATCH,
                self.span(id),
                format!("`{name}` という見せ方は無い"),
            )
            .help("`as` の後には list・grid・graph・tree・heap のどれかを書く。省けば型で決まる"),
        };
        self.push(d);
    }

    fn read_ty(&mut self, t: &HirReadType) {
        match &t.kind {
            HirReadTypeKind::Tuple(ts) => {
                for x in ts {
                    self.read_ty(x);
                }
            }
            HirReadTypeKind::Array { elem, len } => {
                if let HirReadLen::Expr(e) = len {
                    self.expr(e);
                }
                self.read_ty(elem);
            }
            _ => {}
        }
    }

    /// 左辺の中の式（添字・フィールドの土台）をたどる。
    fn place_inner(&mut self, p: &HirPlace) {
        match &p.kind {
            HirPlaceKind::Name { .. } | HirPlaceKind::Wild => {}
            HirPlaceKind::Index { base, index } => {
                self.expr(base);
                self.expr(index);
            }
            HirPlaceKind::Field { base, .. } | HirPlaceKind::TupleIndex { base, .. } => {
                self.expr(base)
            }
            HirPlaceKind::Tuple(ps) => {
                for q in ps {
                    self.place_inner(q);
                }
            }
        }
    }

    // ================================================================
    // 読み取り専用のものの書き換え（S0002）
    // ================================================================

    /// 左辺が書き換える変数（要素・フィールドを通したものはその土台）。
    fn write_place(&mut self, p: &HirPlace, w: Write) {
        match &p.kind {
            HirPlaceKind::Name { sym, decl: false } => self.read_only(*sym, self.span(p.id), w),
            HirPlaceKind::Name { decl: true, .. } | HirPlaceKind::Wild => {}
            HirPlaceKind::Index { base, .. }
            | HirPlaceKind::Field { base, .. }
            | HirPlaceKind::TupleIndex { base, .. } => {
                if let Some(s) = root_sym(base) {
                    self.read_only(s, self.span(p.id), w);
                } else if let Some(c) = root_const(base) {
                    self.builtin_const_write(c, self.span(p.id), w);
                }
            }
            HirPlaceKind::Tuple(ps) => {
                for q in ps {
                    self.write_place(q, w);
                }
            }
        }
    }

    /// 式が書き換えられる（受け手・`ref` の実引数・`for mut` の回す値）。
    fn write_expr(&mut self, e: &HirExpr, w: Write) {
        if let Some(s) = root_sym(e) {
            self.read_only(s, self.span(e.id), w);
        } else if let Some(c) = root_const(e) {
            self.builtin_const_write(c, self.span(e.id), w);
        }
    }

    fn builtin_const_write(&mut self, c: BuiltinConst, at: Span, w: Write) {
        let n = c.name();
        let d = Diagnostic::new(
            codes::READ_ONLY,
            at,
            format!(
                "`{n}` は書き換えられない（組み込み定数）ので、{}はできない",
                w.text()
            ),
        )
        .help(format!("書き換えるなら `d = {n}` のように変数に入れる"));
        self.push(d);
    }

    fn read_only(&mut self, sym: SymbolId, at: Span, w: Write) {
        let s = self.hir.sym(sym);
        let name = self.name(sym);
        let (reason, help) = match s.kind {
            SymbolKind::Param {
                mode: PassMode::Plain,
                ..
            } if name == "self" => (
                "`ref` の付かないメソッドの `self` は読み取り専用".to_string(),
                "自分を書き換えるメソッドなら `ref self` にする".to_string(),
            ),
            SymbolKind::Param {
                mode: PassMode::Plain,
                ..
            } => (
                "印の無い引数は読み取り専用".to_string(),
                format!(
                    "関数の中だけで書き換えるなら `mut {name}`、呼び出し元の変数を書き換えるなら `ref {name}` にする"
                ),
            ),
            SymbolKind::LoopVar { mutable: false } => (
                "`for` の変数は読み取り専用".to_string(),
                "要素を書き換えるなら `for mut` にする。別の値が要るなら `let` で新しい変数を作る"
                    .to_string(),
            ),
            SymbolKind::Const(_) => (
                "`const` は書き換えられない".to_string(),
                "書き換えるなら `const` をやめて普通の変数にする".to_string(),
            ),
            _ => return,
        };
        let d = Diagnostic::new(
            codes::READ_ONLY,
            at,
            format!(
                "`{name}` は書き換えられない（{reason}）ので、{}はできない",
                w.text()
            ),
        )
        .label(s.decl, "ここで宣言")
        .help(help);
        self.push(d);
    }

    // ================================================================
    // ref に渡せないもの（S0009）
    // ================================================================

    /// `ref` 引数・`chmin` の第 1 引数に渡す式。
    fn ref_arg(&mut self, e: &HirExpr, what: &str, w: Write) {
        let inner = strip_paren(e);
        if self.ty(inner.id).is_error() {
            return;
        }
        let at = self.span(e.id);
        match &inner.kind {
            HirExprKind::Var(s) if self.bool_loop_vars.contains(s) => {
                let d = Diagnostic::new(
                    codes::BAD_REF_ARG,
                    at,
                    format!("`for mut` で回している `[bool]` の要素は{what}に渡せない"),
                )
                .help("一時変数に写して渡し、戻ってから書き戻す");
                self.push(d);
            }
            HirExprKind::Var(_) | HirExprKind::Field { .. } | HirExprKind::TupleIndex { .. } => {
                self.write_expr(inner, w)
            }
            HirExprKind::Index { base, .. } => {
                if matches!(self.ty(base.id), Ty::Vec(t) if **t == Ty::Bool) {
                    let d = Diagnostic::new(
                        codes::BAD_REF_ARG,
                        at,
                        format!("`[bool]` の要素は{what}に渡せない"),
                    )
                    .help("一時変数に写して渡し、戻ってから書き戻す");
                    self.push(d);
                } else {
                    self.write_expr(inner, w);
                }
            }
            _ => {
                let d = Diagnostic::new(
                    codes::BAD_REF_ARG,
                    at,
                    format!("代入できる場所でないものは{what}に渡せない"),
                )
                .help("変数・要素・フィールドを渡す");
                self.push(d);
            }
        }
    }

    /// 利用者の関数の `ref` 引数（`skip` は `self` の分）。
    fn user_args(&mut self, f: FnId, skip: usize, args: &[HirArg]) {
        let params = &self.hir.func(f).params;
        let mut pos = skip;
        for a in args {
            let idx = match a.name {
                None => {
                    pos += 1;
                    Some(pos - 1)
                }
                Some((n, _)) => params.iter().position(|p| self.hir.sym(p.sym).name == n),
            };
            if let Some(p) = idx.and_then(|i| params.get(i))
                && p.mode == PassMode::Ref
            {
                self.ref_arg(&a.value, "`ref` 引数", Write::RefArg);
            }
        }
    }

    // ================================================================
    // 式
    // ================================================================

    fn cond(&mut self, e: &HirExpr) {
        let t = self.ty(e.id).clone();
        if t.is_error() {
            return;
        }
        let ok = matches!(t, Ty::Bool | Ty::Vec(_) | Ty::Coll(..) | Ty::Never)
            && !matches!(t, Ty::Coll(CollTy::Option, _));
        if !ok {
            let d = Diagnostic::new(
                codes::BAD_CONDITION,
                self.span(e.id),
                format!(
                    "条件には `bool` かコレクションを書く（`{}` が書かれている）",
                    self.show(&t)
                ),
            )
            .help(match t {
                Ty::Int | Ty::I128 => "整数なら `x != 0` のように比べる",
                Ty::Coll(CollTy::Option, _) => "値が有るかは `x.is_some()` と書く",
                Ty::Str => "空でないかは `len(s) > 0`、空かは `len(s) == 0` と書く",
                _ => "比較の式にする",
            });
            self.push(d);
        }
    }

    fn expr(&mut self, e: &HirExpr) {
        match &e.kind {
            HirExprKind::Int { .. }
            | HirExprKind::Bool(_)
            | HirExprKind::Char(_)
            | HirExprKind::Str(_)
            | HirExprKind::Const { .. }
            | HirExprKind::Continue { .. }
            | HirExprKind::Variant { .. }
            | HirExprKind::MemoClear(_)
            | HirExprKind::AdjMode { .. } => {}
            HirExprKind::Float { spelling, .. } => self.float_range(e, *spelling),
            HirExprKind::Var(s) => self.gen_const(*s, e),
            HirExprKind::FStr(parts) => {
                for p in parts {
                    if let HirFStrPart::Expr(x, spec) = p {
                        self.expr(x);
                        let t = self.ty(x.id).clone();
                        if !t.is_error() && t != Ty::Never && !strable(&t) {
                            let d = Diagnostic::new(
                                codes::NOT_PRINTABLE,
                                self.span(x.id),
                                format!("`{}` は f 文字列に入れられない", self.show(&t)),
                            )
                            .help("数値・modint・bool・char・str と、それらのタプル・配列を入れられる");
                            self.push(d);
                        } else if let Some(f) = spec {
                            self.fmt_spec(x, &t, *f);
                        }
                    }
                }
            }
            HirExprKind::Unary { op, expr } => {
                self.expr(expr);
                if *op == UnOp::Not {
                    self.cond(expr);
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => {
                self.expr(lhs);
                self.expr(rhs);
                match op {
                    BinOp::And | BinOp::Or => {
                        self.cond(lhs);
                        self.cond(rhs);
                    }
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        self.compare(*op, lhs, e)
                    }
                    BinOp::In | BinOp::NotIn => {
                        if matches!(self.ty(rhs.id), Ty::Vec(_) | Ty::Coll(CollTy::Deque, _)) {
                            self.compare(BinOp::Eq, lhs, e);
                        }
                    }
                    _ => {}
                }
            }
            HirExprKind::ChainCompare { terms, ops } => {
                for t in terms {
                    self.expr(t);
                }
                for (i, op) in ops.iter().enumerate() {
                    let b = infer_cmp_binop(*op);
                    if matches!(b, BinOp::In | BinOp::NotIn) {
                        continue;
                    }
                    self.compare(b, &terms[i], e);
                }
            }
            HirExprKind::Range { lo, hi, .. } => {
                self.expr(lo);
                self.expr(hi);
            }
            HirExprKind::Call { callee, args } => {
                if let Callee::Expr(x) = callee {
                    self.expr(x);
                }
                for a in args {
                    self.expr(&a.value);
                }
                match callee {
                    Callee::Builtin(b) => {
                        let vals: Vec<&HirExpr> = args.iter().map(|a| &a.value).collect();
                        self.builtin(*b, &vals, args, e);
                    }
                    Callee::User(f) => self.user_args(*f, 0, args),
                    _ => {}
                }
            }
            HirExprKind::MethodCall {
                recv, name, args, ..
            } => {
                self.expr(recv);
                for a in args {
                    self.expr(&a.value);
                }
                self.method(e, recv, *name, args);
            }
            HirExprKind::Paren(x) | HirExprKind::FromEnd(x) => self.expr(x),
            HirExprKind::If { cond, then, els } => {
                self.expr(cond);
                self.cond(cond);
                self.block(then);
                if let Some(x) = els {
                    self.expr(x);
                }
            }
            HirExprKind::Block(b) | HirExprKind::Loop { body: b } => self.block(b),
            HirExprKind::While { cond, body } => {
                self.expr(cond);
                self.cond(cond);
                self.block(body);
            }
            HirExprKind::For { pat, iter, body } => {
                self.expr(iter);
                let mut binds = Vec::new();
                for_binds(pat, &mut binds);
                let is_mut = binds.iter().any(|s| {
                    matches!(self.hir.sym(*s).kind, SymbolKind::LoopVar { mutable: true })
                });
                if is_mut {
                    self.write_expr(iter, Write::ForMut);
                    if matches!(self.ty(iter.id), Ty::Vec(t) if **t == Ty::Bool) {
                        self.bool_loop_vars.extend(binds);
                    }
                }
                self.block(body);
            }
            HirExprKind::Break { value, .. } => {
                if let Some(x) = value {
                    self.expr(x);
                }
            }
            HirExprKind::Return(x) => {
                if let Some(x) = x {
                    self.expr(x);
                    self.closure_return(x);
                }
            }
            HirExprKind::Match { scrut, arms } => {
                self.expr(scrut);
                for a in arms {
                    if let Some(g) = &a.guard {
                        self.expr(g);
                        self.cond(g);
                    }
                    self.expr(&a.body);
                }
                self.match_cover(e, scrut, arms);
            }
            HirExprKind::Index { base, index } => {
                self.expr(base);
                self.expr(index);
            }
            HirExprKind::Slice { base, lo, hi, .. } => {
                self.expr(base);
                for x in [lo, hi].into_iter().flatten() {
                    self.expr(x);
                }
            }
            HirExprKind::Field { base, .. } | HirExprKind::TupleIndex { base, .. } => {
                self.expr(base)
            }
            HirExprKind::Tuple(xs) | HirExprKind::Array(xs) => {
                for x in xs {
                    self.expr(x);
                }
            }
            HirExprKind::Collection { elems, .. } => {
                for x in elems {
                    self.expr(x);
                }
            }
            HirExprKind::Repeat { elem, count } => {
                self.expr(elem);
                self.expr(count);
            }
            HirExprKind::Comprehension { elem, clauses, .. } => {
                for c in clauses {
                    self.expr(&c.iter);
                    for k in &c.conds {
                        self.expr(k);
                        self.cond(k);
                    }
                }
                self.expr(elem);
            }
            HirExprKind::MapLit { entries, .. } => {
                for (k, v) in entries {
                    self.expr(k);
                    self.expr(v);
                }
            }
            HirExprKind::StructLit { fields, .. } => {
                for (_, _, v) in fields {
                    self.expr(v);
                }
            }
            HirExprKind::Closure(c) => {
                let saved = std::mem::replace(&mut self.unit, Owner::Closure(*c));
                let body = &self.hir.closure(*c).body;
                self.expr(body);
                self.closure_return(body);
                self.unit = saved;
            }
        }
        // gen / brute から最上位の変数に触れる関数を呼んだ（演算子・メソッドも含む）。
        if self.in_gen
            && let Some(CallTarget::User { inst, .. }) = self.typed.callees.get(&(self.inst, e.id))
            && let InstanceKind::Fn(f) = self.typed.instance(*inst).kind
            && self.touch.fns.contains(&f)
        {
            let name = self.interner.resolve(self.hir.func(f).name).to_string();
            let d = Diagnostic::new(
                codes::GEN_TOUCHES_TOP,
                self.span(e.id),
                format!("`gen` / `brute` から、最上位の変数を使う関数 `{name}` は呼べない"),
            )
            .label(self.hir.func(f).name_span, "ここで定義")
            .help(
                "`gen` / `brute` は別のプログラムになり、最上位の変数が無い。必要な値は引数で渡す",
            );
            self.push(d);
        }
    }

    /// 比較の演算子が使えるか（S0007）。
    fn compare(&mut self, op: BinOp, lhs: &HirExpr, at: &HirExpr) {
        let t = self.ty(lhs.id).clone();
        if t.is_error() {
            return;
        }
        let r = if matches!(op, BinOp::Eq | BinOp::Ne) {
            self.judge().eq(&t)
        } else {
            self.judge().ord(&t)
        };
        if let Err(p) = r {
            let why = self.cmp_reason(&p);
            let opname = match op {
                BinOp::Eq => "==",
                BinOp::Ne => "!=",
                BinOp::Lt => "<",
                BinOp::Le => "<=",
                BinOp::Gt => ">",
                _ => ">=",
            };
            let d = Diagnostic::new(
                codes::BAD_COMPARE,
                self.span(at.id),
                format!("`{}` は `{opname}` で比べられない（{why}）", self.show(&t)),
            )
            .help(Self::cmp_help(
                &p,
                "比べるなら `a.val() < b.val()`",
                "構造体なら `impl` に `fn <` か `fn ==` を定義する",
            ));
            self.push(d);
        }
    }

    /// 並べ替えなどで順序（`ord`）か等しさが要る値の型を確かめる。
    fn needs(&mut self, what: &str, t: &Ty, ord: bool, at: Span) {
        if t.is_error() {
            return;
        }
        let r = if ord {
            self.judge().ord(t)
        } else {
            self.judge().eq(t)
        };
        if let Err(p) = r {
            let why = self.cmp_reason(&p);
            let need = if ord {
                "大小の比較"
            } else {
                "等しさの比較"
            };
            let d = Diagnostic::new(
                codes::BAD_COMPARE,
                at,
                format!(
                    "`{what}` には{need}が要るが、`{}` は比べられない（{why}）",
                    self.show(t)
                ),
            )
            .help(Self::cmp_help(
                &p,
                "並べるなら `.val()` の値で比べる（`sort_by_key(|x| x.val())` など）",
                "構造体なら `impl` に `fn <` を定義する",
            ));
            self.push(d);
        }
    }

    /// 偏角で並べる要素は、先頭の 2 つがベクトルの (x, y) を表す `int` のタプルだけ（S0021）。
    fn vector_elem(&mut self, what: &str, t: &Ty, at: Span) {
        if t.is_error() {
            return;
        }
        let ok = matches!(t, Ty::Tuple(ts) if ts.len() >= 2 && ts[..2].iter().all(|x| *x == Ty::Int || x.is_error()));
        if ok {
            return;
        }
        let d = Diagnostic::new(
            codes::BAD_VECTOR,
            at,
            format!(
                "`{what}` の要素は `(x, y)` で始まる `int` のタプルでなければならないが、`{}` である",
                self.show(t)
            ),
        )
        .help(
            "`(x, y)` か `(x, y, 番号)` の配列にする。小数の座標なら `sort_by_key(|p| atan2(p.1, p.0))` と書く",
        );
        self.push(d);
    }

    /// クロージャの式の戻り値の型。
    fn closure_ret(&self, f: &HirExpr) -> Option<Ty> {
        match self.ty(f.id) {
            Ty::Closure(c) => Some(self.typed.closures[*c as usize].ret.clone()),
            _ => None,
        }
    }

    fn elem_ty(t: &Ty) -> Option<Ty> {
        match t {
            Ty::Vec(e) => Some((**e).clone()),
            Ty::Str => Some(Ty::Char),
            Ty::Coll(_, ts) => ts.first().cloned(),
            _ => None,
        }
    }

    /// 組み込み関数（関数の形とメソッドの形。メソッドの形は受け手が第 1 引数）。
    fn builtin(&mut self, b: Builtin, vals: &[&HirExpr], args: &[HirArg], e: &HirExpr) {
        let at = self.span(e.id);
        let first_ty = vals.first().map(|v| self.ty(v.id).clone());
        match b {
            Builtin::Print => {
                for (i, v) in vals.iter().enumerate() {
                    if args.get(i).is_some_and(|a| a.name.is_some()) {
                        continue;
                    }
                    let t = self.ty(v.id).clone();
                    if !t.is_error() && !printable(&t) {
                        let d = Diagnostic::new(
                            codes::NOT_PRINTABLE,
                            self.span(v.id),
                            format!("`{}` は `print` で出せない", self.show(&t)),
                        )
                        .help("数値・modint・bool・char・str と、それらのタプル・1〜2 次元の配列を出せる");
                        self.push(d);
                    }
                }
            }
            Builtin::Dbg => {
                for v in vals {
                    let t = self.ty(v.id).clone();
                    if !t.is_error() && !dbg_showable(self.hir, &t) {
                        let d = Diagnostic::new(
                            codes::NOT_PRINTABLE,
                            self.span(v.id),
                            format!("`{}` は `dbg` で出せない", self.show(&t)),
                        )
                        .help("クロージャ・ACL の型・値なしのほかは、すべて出せる");
                        self.push(d);
                    }
                }
            }
            Builtin::Chmin | Builtin::Chmax => {
                if let Some(v) = vals.first() {
                    self.ref_arg(v, "`chmin` / `chmax` の第 1 引数", Write::Chmin);
                }
                if let Some(t) = first_ty {
                    self.needs(b.name(), &t, true, at);
                }
            }
            Builtin::NextPermutation => {
                if let Some(v) = vals.first() {
                    self.write_expr(v, Write::Shuffle);
                }
                if let Some(t) = first_ty.as_ref().and_then(Self::elem_ty) {
                    self.needs(b.name(), &t, true, at);
                }
            }
            Builtin::Shuffle => {
                if let Some(v) = vals.first() {
                    self.write_expr(v, Write::Shuffle);
                }
            }
            Builtin::Max | Builtin::Min => {
                if let Some(t) = first_ty {
                    let t = if vals.len() == 1 {
                        Self::elem_ty(&t).unwrap_or(t)
                    } else {
                        t
                    };
                    self.needs(b.name(), &t, true, at);
                }
            }
            Builtin::Sorted
            | Builtin::Compress
            | Builtin::LowerBound
            | Builtin::UpperBound
            | Builtin::ArgMax
            | Builtin::ArgMin
            | Builtin::Lis => {
                if let Some(t) = first_ty.as_ref().and_then(Self::elem_ty) {
                    self.needs(b.name(), &t, true, at);
                }
            }
            Builtin::MaxByKey | Builtin::MinByKey => {
                if let Some(k) = vals.get(1).and_then(|f| self.closure_ret(f)) {
                    self.needs(b.name(), &k, true, at);
                }
            }
            Builtin::Rle => {
                if let Some(t) = first_ty.as_ref().and_then(Self::elem_ty) {
                    self.needs(b.name(), &t, false, at);
                }
            }
            Builtin::Segtree | Builtin::LazySegtree => self.acl_args(args),
            _ => {}
        }
    }

    fn method(&mut self, e: &HirExpr, recv: &HirExpr, name: kpc_base::Sym, args: &[HirArg]) {
        let Some(target) = self.typed.callees.get(&(self.inst, e.id)).cloned() else {
            return;
        };
        match target {
            CallTarget::Method { name, mutates } => {
                if mutates {
                    self.write_expr(recv, Write::Method);
                    let root = root_sym(recv);
                    for a in args {
                        let t = self.ty(a.value.id).clone();
                        self.store(root, &t, &a.value);
                    }
                }
                let rt = self.ty(recv.id).clone();
                if matches!(name, "sort_by_key" | "sorted_by_key")
                    && let Some(k) = args.first().and_then(|a| self.closure_ret(&a.value))
                {
                    self.needs(name, &k, true, self.span(e.id));
                }
                if let Some(el) = Self::elem_ty(&rt) {
                    match name {
                        "sort" | "sorted" | "max" | "min" | "compress" => {
                            self.needs(name, &el, true, self.span(e.id))
                        }
                        "dedup" | "rle" | "count" | "index" => {
                            self.needs(name, &el, false, self.span(e.id))
                        }
                        "sort_by_arg" | "sorted_by_arg" => {
                            self.vector_elem(name, &el, self.span(e.id))
                        }
                        _ => {}
                    }
                }
            }
            CallTarget::User { inst, ref_self } => {
                if ref_self {
                    self.write_expr(recv, Write::Method);
                }
                if let InstanceKind::Fn(f) = self.typed.instance(inst).kind {
                    let skip =
                        usize::from(self.hir.func(f).params.first().is_some_and(|p| p.is_self));
                    self.user_args(f, skip, args);
                }
            }
            CallTarget::Builtin(b) => {
                let mut vals: Vec<&HirExpr> = vec![recv];
                vals.extend(args.iter().map(|a| &a.value));
                let mut all: Vec<HirArg> = vec![HirArg {
                    name: None,
                    value: recv.clone(),
                }];
                all.extend(args.iter().cloned());
                self.builtin(b, &vals, &all, e);
            }
            _ => {}
        }
        let _ = name;
    }

    // ================================================================
    // match（S0005・S0006）
    // ================================================================

    fn match_cover(&mut self, e: &HirExpr, scrut: &HirExpr, arms: &[HirArm]) {
        let t = self.ty(scrut.id).clone();
        if t.is_error() || matches!(t, Ty::Never) {
            return;
        }
        let pats: Vec<&HirPat> = arms
            .iter()
            .filter(|a| a.guard.is_none())
            .map(|a| &a.pat)
            .collect();
        if pats.iter().any(|p| irrefutable(p)) {
            return;
        }
        if let Ty::Enum(eid) = t {
            let en = &self.hir.enums[eid.index()];
            let mut covered = vec![false; en.variants.len()];
            for p in &pats {
                cover_variants(p, &mut covered);
            }
            let missing: Vec<String> = covered
                .iter()
                .enumerate()
                .filter(|(_, c)| !**c)
                .map(|(i, _)| {
                    format!(
                        "`{}::{}`",
                        self.interner.resolve(en.name),
                        self.interner.resolve(en.variants[i].0)
                    )
                })
                .collect();
            if !missing.is_empty() {
                let d = Diagnostic::new(
                    codes::NON_EXHAUSTIVE,
                    self.span(e.id),
                    format!("`match` が列挙子 {} を扱っていない", missing.join("、")),
                )
                .help("足りない列挙子の分岐か `_ => …` を書く（ガード付きの分岐は数えない）");
                self.push(d);
            }
            return;
        }
        let et = self.ty(e.id);
        if !e.value || matches!(et, Ty::Unit | Ty::Never) {
            return;
        }
        if t == Ty::Bool {
            let mut seen = [false; 2];
            for p in &pats {
                cover_bools(p, &mut seen);
            }
            if seen == [true, true] {
                return;
            }
        }
        let d = Diagnostic::new(
            codes::MATCH_NEEDS_WILD,
            self.span(e.id),
            "値として使う `match` には、どれにも当てはまらないときの `_ => …` が要る",
        )
        .help("最後の分岐に `_ => …` を書く");
        self.push(d);
    }

    // ================================================================
    // ACL のクロージャ（S0010）
    // ================================================================

    fn acl_args(&mut self, args: &[HirArg]) {
        for a in args {
            let Some((n, _)) = a.name else { continue };
            let n = self.interner.resolve(n).to_string();
            match n.as_str() {
                "op" | "mapping" | "composition" => {
                    let Ty::Closure(idx) = self.ty(a.value.id).clone() else {
                        continue;
                    };
                    let cid = self.typed.closures[idx as usize].closure;
                    let cl = self.hir.closure(cid);
                    let mut bad = !cl.captures.is_empty();
                    if !bad {
                        let hir = self.hir;
                        visit::expr(hir, &cl.body, &mut |x| {
                            if let Some(s) = visit::named_sym(&x)
                                && is_var(hir, s)
                                && !owned_by_closure(hir, hir.sym(s).owner, cid)
                            {
                                bad = true;
                            }
                        });
                    }
                    if bad {
                        let d = Diagnostic::new(
                            codes::ACL_CAPTURE,
                            self.span(a.value.id),
                            format!("`{n}` に渡すクロージャは外側の変数を参照できない"),
                        )
                        .help("ACL はこのクロージャを名前付きの関数として受け取る。定数（`const`）は使える");
                        self.push(d);
                    }
                }
                "e" | "id" => {
                    let hir = self.hir;
                    let mut bad = false;
                    visit::expr(hir, &a.value, &mut |x| {
                        if let Some(s) = visit::named_sym(&x)
                            && is_var(hir, s)
                        {
                            bad = true;
                        }
                    });
                    if bad {
                        let d = Diagnostic::new(
                            codes::ACL_CAPTURE,
                            self.span(a.value.id),
                            format!("`{n}` の式は変数を参照できない"),
                        )
                        .help("リテラルか定数（`const`）で書く");
                        self.push(d);
                    }
                }
                _ => {}
            }
        }
    }

    // ================================================================
    // クロージャの返却と格納（S0013・S0014）
    // ================================================================

    /// 関数・クロージャが値として返す式。
    fn closure_return(&mut self, x: &HirExpr) {
        if self.unit.is_root() || matches!(self.unit, Owner::Testcases(_)) {
            return;
        }
        let t = self.ty(x.id).clone();
        let mut cs = Vec::new();
        capturing_closures(self.hir, self.typed, &t, &mut cs);
        if let Some(&c) = cs.first() {
            let cl = self.hir.closure(self.typed.closures[c as usize].closure);
            let d = Diagnostic::new(
                codes::CLOSURE_RETURN,
                self.span(x.id),
                "外側の変数をキャプチャしたクロージャは、関数やクロージャから返せない",
            )
            .label(self.span(cl.id), "このクロージャ")
            .help("キャプチャしている値を引数で受け取るクロージャにするか、`fn` で書く");
            self.push(d);
        }
    }

    /// 左辺への格納（左辺の各葉の型で見る）。
    fn store_place(&mut self, p: &HirPlace, at: &HirExpr) {
        match &p.kind {
            HirPlaceKind::Tuple(ps) => {
                for q in ps {
                    self.store_place(q, at);
                }
            }
            HirPlaceKind::Wild => {}
            HirPlaceKind::Name { sym, .. } => {
                let t = self.ty(p.id).clone();
                self.store(Some(*sym), &t, at);
            }
            HirPlaceKind::Index { base, .. }
            | HirPlaceKind::Field { base, .. }
            | HirPlaceKind::TupleIndex { base, .. } => {
                let t = self.ty(p.id).clone();
                self.store(root_sym(base), &t, at);
            }
        }
    }

    /// 型 `t` の値を変数 `root`（の中）へ入れる。キャプチャ付きのクロージャは、キャプチャ
    /// するどの変数よりも外側のスコープへ入れられない（全体 6.3）。
    fn store(&mut self, root: Option<SymbolId>, t: &Ty, value: &HirExpr) {
        let Some(v) = root else { return };
        let at = self.span(value.id);
        let mut cs = Vec::new();
        capturing_closures(self.hir, self.typed, t, &mut cs);
        for c in cs {
            // 値の式がそのクロージャを実際に運ぶときだけ（`fs = []` は運ばない）。
            if !self.carries(value, c) {
                continue;
            }
            let cl = self.hir.closure(self.typed.closures[c as usize].closure);
            let Some(inner) = self.scopes.innermost(self.hir, &cl.captures) else {
                continue;
            };
            let Some(vs) = self.scopes.of_sym(v) else {
                continue;
            };
            let sym = self.hir.sym(v);
            let is_ref = matches!(
                sym.kind,
                SymbolKind::Param {
                    mode: PassMode::Ref,
                    ..
                }
            );
            let ok = if is_ref {
                false
            } else if sym.owner == self.unit {
                // この本体のローカル変数：クロージャがこの本体の中の変数をキャプチャして
                // いるときだけ、スコープの内外を比べる。
                !self.within_unit(inner) || self.scopes.within(vs, inner)
            } else {
                self.scopes.within(vs, inner)
            };
            if !ok {
                let name = self.name(v);
                let d = Diagnostic::new(
                    codes::CLOSURE_ESCAPE,
                    at,
                    format!("外側の変数をキャプチャしたクロージャを、それより長く残る `{name}` に入れられない"),
                )
                .label(self.span(cl.id), "このクロージャ")
                .label(sym.decl, "ここで宣言")
                .help("キャプチャする変数と同じかそれより内側のスコープの変数に入れる。ループ変数をキャプチャするなら値を引数で渡す");
                self.push(d);
            }
        }
    }

    /// 式の中に、クロージャ `c` の型を持つクロージャのリテラルか変数があるか。
    fn carries(&self, value: &HirExpr, c: u32) -> bool {
        let mut hit = false;
        visit::expr(self.hir, value, &mut |n| {
            if let visit::Node::Expr(x) = n
                && matches!(x.kind, HirExprKind::Closure(_) | HirExprKind::Var(_))
            {
                let mut cs = Vec::new();
                capturing_closures(self.hir, self.typed, self.ty(x.id), &mut cs);
                hit |= cs.contains(&c);
            }
        });
        hit
    }

    fn within_unit(&self, sc: scope::ScopeId) -> bool {
        self.scopes.unit(sc) == self.unit
    }

    // ================================================================
    // gen / brute の定数（S0017）・浮動小数点リテラル（S0018）
    // ================================================================

    fn gen_const(&mut self, s: SymbolId, e: &HirExpr) {
        if self.in_gen && self.touch.consts.contains(&s) {
            let name = self.name(s);
            let d = Diagnostic::new(
                codes::GEN_TOUCHES_TOP,
                self.span(e.id),
                format!("`gen` / `brute` から、最上位の変数を使って作る定数 `{name}` は使えない"),
            )
            .label(self.hir.sym(s).decl, "ここで定義")
            .help("`gen` / `brute` には最上位の変数が無い。定数をリテラルと他の定数だけで書く");
            self.push(d);
        }
    }

    fn float_range(&mut self, e: &HirExpr, spelling: kpc_base::Sym) {
        let t = self.ty(e.id).clone();
        let text: String = self
            .interner
            .resolve(spelling)
            .chars()
            .filter(|c| *c != '_')
            .collect();
        let over = match t {
            Ty::Float => text.parse::<f64>().is_ok_and(|v| v.is_infinite()),
            Ty::F80 => log10_of(&text).is_some_and(|l| l > 4932.07),
            _ => false,
        };
        if over {
            let d = Diagnostic::new(
                codes::FLOAT_RANGE,
                self.span(e.id),
                format!(
                    "浮動小数点リテラル {text} は `{}` で表せない（大きすぎる）",
                    self.show(&t)
                ),
            )
            .help("`f80` にするか、値を小さくする");
            self.push(d);
        }
    }
}

/// `1.5e300` のような綴りの常用対数（大きさの判定用）。
fn log10_of(text: &str) -> Option<f64> {
    let (m, e) = match text.find(['e', 'E']) {
        Some(i) => (
            &text[..i],
            text[i + 1..].trim_start_matches('+').parse::<i64>().ok()?,
        ),
        None => (text, 0),
    };
    let m: f64 = m.parse().ok()?;
    if m == 0.0 {
        return Some(f64::NEG_INFINITY);
    }
    Some(m.abs().log10() + e as f64)
}

fn strip_paren(e: &HirExpr) -> &HirExpr {
    match &e.kind {
        HirExprKind::Paren(x) => strip_paren(x),
        _ => e,
    }
}

/// 式が指す変数（要素・フィールド・スライスはその土台）。
/// 書き換えの対象の根が組み込み定数か（`DIR4[0]` など）。
fn root_const(e: &HirExpr) -> Option<BuiltinConst> {
    match &e.kind {
        HirExprKind::Const { which, .. } => Some(*which),
        HirExprKind::Index { base, .. }
        | HirExprKind::Field { base, .. }
        | HirExprKind::TupleIndex { base, .. }
        | HirExprKind::Slice { base, .. }
        | HirExprKind::Paren(base) => root_const(base),
        _ => None,
    }
}

fn root_sym(e: &HirExpr) -> Option<SymbolId> {
    match &e.kind {
        HirExprKind::Var(s) => Some(*s),
        HirExprKind::Index { base, .. }
        | HirExprKind::Field { base, .. }
        | HirExprKind::TupleIndex { base, .. }
        | HirExprKind::Slice { base, .. }
        | HirExprKind::Paren(base) => root_sym(base),
        _ => None,
    }
}

fn for_binds(p: &HirForPat, out: &mut Vec<SymbolId>) {
    match &p.kind {
        HirForPatKind::Bind(s) => out.push(*s),
        HirForPatKind::Wild => {}
        HirForPatKind::Tuple(ps) => ps.iter().for_each(|q| for_binds(q, out)),
    }
}

fn irrefutable(p: &HirPat) -> bool {
    match &p.kind {
        HirPatKind::Wild | HirPatKind::Bind(_) => true,
        HirPatKind::Tuple(ps) => ps.iter().all(irrefutable),
        HirPatKind::Or(ps) => ps.iter().any(irrefutable),
        _ => false,
    }
}

fn cover_variants(p: &HirPat, covered: &mut [bool]) {
    match &p.kind {
        HirPatKind::Variant { index, .. } => covered[*index as usize] = true,
        HirPatKind::Or(ps) => ps.iter().for_each(|q| cover_variants(q, covered)),
        _ => {}
    }
}

fn cover_bools(p: &HirPat, seen: &mut [bool; 2]) {
    match &p.kind {
        HirPatKind::Bool(b) => seen[usize::from(*b)] = true,
        HirPatKind::Or(ps) => ps.iter().for_each(|q| cover_bools(q, seen)),
        _ => {}
    }
}

/// 値を持つ変数か（定数・関数・型は除く）。
fn is_var(hir: &Hir, s: SymbolId) -> bool {
    matches!(
        hir.sym(s).kind,
        SymbolKind::TopVar { .. }
            | SymbolKind::Local
            | SymbolKind::Param { .. }
            | SymbolKind::LoopVar { .. }
    )
}

/// 持ち主がクロージャ `c` か、その内側のクロージャか。
fn owned_by_closure(hir: &Hir, mut o: Owner, c: ClosureId) -> bool {
    while let Owner::Closure(x) = o {
        if x == c {
            return true;
        }
        o = hir.closure(x).parent;
    }
    false
}

fn infer_cmp_binop(op: CmpOp) -> BinOp {
    match op {
        CmpOp::Eq => BinOp::Eq,
        CmpOp::Ne => BinOp::Ne,
        CmpOp::Lt => BinOp::Lt,
        CmpOp::Le => BinOp::Le,
        CmpOp::Gt => BinOp::Gt,
        CmpOp::Ge => BinOp::Ge,
        CmpOp::In => BinOp::In,
        CmpOp::NotIn => BinOp::NotIn,
    }
}
