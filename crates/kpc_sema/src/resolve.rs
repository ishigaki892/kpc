//! 名前解決（全体 6.1）。AST から HIR とシンボル表を作る。
//!
//! 今の実装は縦の一本道（CLAUDE.md 7 章の 4）の範囲：最上位の文、型注釈付きの `fn`、
//! 変数の宣言と代入（`x = v` の判定、`let`、`global`）、`if`・`while`・`for`・`break`・
//! `continue`・`return`、整数と真偽値の式、`read`、`print`。それ以外の構文には
//! 「未実装」の診断を出す。

use crate::hir::*;
use kpc_base::{Code, Diagnostic, DiagnosticSink, Interner, Span, StrTable, Sym};
use kpc_syntax::ast::{self, Ast};
use std::collections::HashMap;

pub struct ResolveResult {
    pub hir: Hir,
}

/// 名前解決のエラー（docs/errors.md の R の表）。
pub mod codes {
    use kpc_base::{Code, Stage};
    pub const UNDEFINED: Code = Code::new(Stage::R, 1);
    pub const OUTER_ASSIGN: Code = Code::new(Stage::R, 2);
    pub const BREAK_OUTSIDE_LOOP: Code = Code::new(Stage::R, 3);
    pub const UNKNOWN_LABEL: Code = Code::new(Stage::R, 4);
    pub const RETURN_OUTSIDE_FN: Code = Code::new(Stage::R, 5);
    pub const DUPLICATE_FN: Code = Code::new(Stage::R, 6);
    pub const GLOBAL_NOT_FOUND: Code = Code::new(Stage::R, 7);
}

pub fn resolve(
    ast: &Ast,
    interner: &Interner,
    strs: &StrTable,
    sink: &mut DiagnosticSink,
) -> ResolveResult {
    let mut r = Resolver {
        ast,
        interner,
        strs,
        sink,
        symbols: Vec::new(),
        fns: Vec::new(),
        fn_syms: Vec::new(),
        fn_names: HashMap::new(),
        top_vars: HashMap::new(),
        scopes: Vec::new(),
        loops: Vec::new(),
        cur_fn: None,
        globals_declared: Vec::new(),
        settings: Settings::default(),
        spans: ast.spans.clone(),
    };
    let top = r.program();
    let ids = NodeIdGen::new(ast.node_count);
    ResolveResult {
        hir: Hir {
            symbols: r.symbols,
            fns: r.fns.into_iter().map(|f| f.expect("関数の本体")).collect(),
            top,
            settings: r.settings,
            spans: r.spans,
            ids,
        },
    }
}

struct Scope {
    /// 関数（または最上位）の一番外側のスコープか。
    fn_root: bool,
    names: Vec<(Sym, SymbolId)>,
}

struct LoopEntry {
    id: NodeId,
    label: Option<Sym>,
}

/// 組み込み関数の名前（型推論 9.2）。一本道で扱うのは `print` だけ。
const BUILTIN_FNS: &[&str] = &[
    "len",
    "max",
    "min",
    "sum",
    "sorted",
    "all",
    "any",
    "prefix",
    "compress",
    "rle",
    "popcount",
    "isqrt",
    "gcd",
    "lcm",
    "floor_div",
    "ceil_div",
    "rand",
    "shuffle",
    "rand_choice",
    "lower_bound",
    "upper_bound",
    "chmin",
    "chmax",
    "is_inf",
    "yesno",
    "print",
    "dbg",
    "utf8_chars",
    "floor",
    "ceil",
    "round",
    "adj",
    "bfs",
    "toposort",
    "dijkstra",
    "enumerate",
    "zip",
    "segtree",
    "lazy_segtree",
    "dsu",
    "fenwick",
    "scc_graph",
    "max_flow",
    "mcf_graph",
    "two_sat",
];

const BUILTIN_CONSTS: &[&str] = &["INF", "INT_MIN", "INT_MAX", "I128_MIN", "I128_MAX"];

struct Resolver<'a> {
    ast: &'a Ast,
    interner: &'a Interner,
    #[allow(dead_code)]
    strs: &'a StrTable,
    sink: &'a mut DiagnosticSink,
    symbols: Vec<Symbol>,
    fns: Vec<Option<HirFn>>,
    /// FnId → (シンボル, 名前の位置)。
    fn_syms: Vec<(SymbolId, Span)>,
    /// 最上位の関数の名前 → FnId。
    fn_names: HashMap<Sym, FnId>,
    /// 最上位の（ブロックの中でない）変数の名前 → SymbolId。関数から見える（全体 6.1 の 9）。
    top_vars: HashMap<Sym, SymbolId>,
    scopes: Vec<Scope>,
    loops: Vec<LoopEntry>,
    cur_fn: Option<FnId>,
    /// 今の関数で `global` を宣言した名前。
    globals_declared: Vec<Sym>,
    settings: Settings,
    spans: Vec<Span>,
}

enum Lookup {
    Var(SymbolId),
    Fn(FnId),
    Builtin(Builtin),
    Const(BuiltinConst),
    /// プレリュードにあるが、まだ扱えない名前。
    Todo,
    None,
}

impl<'a> Resolver<'a> {
    fn span(&self, id: NodeId) -> Span {
        self.ast.span(id)
    }

    fn name(&self, s: Sym) -> &str {
        self.interner.resolve(s)
    }

    fn err(&mut self, code: Code, span: Span, msg: impl Into<String>) -> Diagnostic {
        Diagnostic::new(code, span, msg)
    }

    fn push(&mut self, d: Diagnostic) {
        self.sink.push(d);
    }

    fn todo(&mut self, span: Span, what: &str) {
        let d = Diagnostic::new(
            Code::TODO,
            span,
            format!("{what}はまだ変換器が扱えない（開発中）"),
        );
        self.sink.push(d);
    }

    fn owner(&self) -> Owner {
        match self.cur_fn {
            Some(f) => Owner::Fn(f),
            None => Owner::Top,
        }
    }

    fn new_symbol(&mut self, name: Sym, kind: SymbolKind, decl: Span) -> SymbolId {
        let id = SymbolId(self.symbols.len() as u32);
        self.symbols.push(Symbol {
            name,
            kind,
            decl,
            owner: self.owner(),
        });
        id
    }

    fn push_scope(&mut self, fn_root: bool) {
        self.scopes.push(Scope {
            fn_root,
            names: Vec::new(),
        });
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn bind(&mut self, name: Sym, sym: SymbolId) {
        self.scopes.last_mut().unwrap().names.push((name, sym));
    }

    /// 今の関数（または最上位）の中だけを内側から外側へ探す。
    fn lookup_local(&self, name: Sym) -> Option<SymbolId> {
        for sc in self.scopes.iter().rev() {
            if let Some(&(_, s)) = sc.names.iter().rev().find(|(n, _)| *n == name) {
                return Some(s);
            }
            if sc.fn_root {
                break;
            }
        }
        None
    }

    /// 読み取りの探索：今の関数 → 最上位の変数 → 最上位の関数 → プレリュード。
    fn lookup(&mut self, name: Sym) -> Lookup {
        if let Some(s) = self.lookup_local(name) {
            return Lookup::Var(s);
        }
        if self.cur_fn.is_some()
            && let Some(&s) = self.top_vars.get(&name)
        {
            self.mark_global(s);
            return Lookup::Var(s);
        }
        if let Some(&f) = self.fn_names.get(&name) {
            return Lookup::Fn(f);
        }
        let text = self.name(name);
        match text {
            "print" => Lookup::Builtin(Builtin::Print),
            "INF" => Lookup::Const(BuiltinConst::Inf),
            "INT_MIN" => Lookup::Const(BuiltinConst::IntMin),
            "INT_MAX" => Lookup::Const(BuiltinConst::IntMax),
            _ if BUILTIN_FNS.contains(&text) || BUILTIN_CONSTS.contains(&text) => Lookup::Todo,
            _ => Lookup::None,
        }
    }

    fn mark_global(&mut self, s: SymbolId) {
        if let SymbolKind::TopVar { global } = &mut self.symbols[s.index()].kind {
            *global = true;
        }
    }

    // ================================================================
    // 最上位
    // ================================================================

    fn program(&mut self) -> Vec<HirStmt> {
        // 1. 宣言を先に集める（全体 6.1 の 1）。
        for it in &self.ast.items {
            match &it.kind {
                ast::ItemKind::Fn(f) => self.declare_fn(f),
                ast::ItemKind::Setting(s) => self.setting(s),
                ast::ItemKind::Sample { .. } => {}
                ast::ItemKind::Stmt(_) => {}
                ast::ItemKind::Struct { .. } => self.todo(self.span(it.id), "struct"),
                ast::ItemKind::Enum { .. } => self.todo(self.span(it.id), "enum"),
                ast::ItemKind::Impl { .. } => self.todo(self.span(it.id), "impl"),
                ast::ItemKind::Const { .. } => self.todo(self.span(it.id), "const"),
                ast::ItemKind::Testcases { .. } => self.todo(self.span(it.id), "testcases"),
                ast::ItemKind::Gen(_) => self.todo(self.span(it.id), "gen"),
                ast::ItemKind::Brute(_) => self.todo(self.span(it.id), "brute"),
            }
        }
        // 2. 最上位の文を書かれた順に読む。
        self.push_scope(true);
        let mut top = Vec::new();
        for it in &self.ast.items {
            if let ast::ItemKind::Stmt(s) = &it.kind
                && let Some(st) = self.stmt(s)
            {
                top.push(st);
            }
        }
        self.pop_scope();
        // 3. 関数の本体を読む（最上位の変数はすべて見える）。
        for it in &self.ast.items {
            if let ast::ItemKind::Fn(f) = &it.kind {
                self.fn_body(f);
            }
        }
        top
    }

    fn setting(&mut self, s: &ast::Setting) {
        match s {
            ast::Setting::Mod(e) => self.todo(self.span(e.id), "mod"),
            ast::Setting::Attr { name, value } => {
                let text = self.name(name.sym).to_string();
                let sp = self.span(name.id);
                match (text.as_str(), value) {
                    ("precision", Some(ast::Lit::Int(v))) => {
                        self.settings.precision = Some((*v).min(u32::MAX as u128) as u32)
                    }
                    ("yes", Some(ast::Lit::Str(s))) => {
                        self.settings.yes = Some(self.strs.get(*s).to_vec())
                    }
                    ("no", Some(ast::Lit::Str(s))) => {
                        self.settings.no = Some(self.strs.get(*s).to_vec())
                    }
                    ("interactive", None) => self.settings.interactive = true,
                    // @eps はサンプルの照合だけで使う（ドライバ）。
                    ("eps", _) => {}
                    _ => self.todo(sp, &format!("設定 @{text}")),
                }
            }
        }
    }

    fn declare_fn(&mut self, f: &ast::FnDecl) {
        let name = match f.name {
            ast::FnName::Ident(i) => i,
            ast::FnName::Op(_) => unreachable!("impl の外に演算子の関数は無い"),
        };
        let fid = FnId(self.fns.len() as u32);
        let sp = self.span(name.id);
        if let Some(&prev) = self.fn_names.get(&name.sym) {
            let prev_sym = self.fns_sym_span(prev);
            let n = self.name(name.sym).to_string();
            let d = self
                .err(
                    codes::DUPLICATE_FN,
                    sp,
                    format!("関数 `{n}` が 2 回定義されている"),
                )
                .label(prev_sym, "最初の定義")
                .help("どちらかの名前を変える");
            self.push(d);
            return;
        }
        let sym = self.new_symbol(name.sym, SymbolKind::Fn(fid), sp);
        self.fn_names.insert(name.sym, fid);
        self.fns.push(None);
        self.fn_syms.push((sym, sp));
        if f.memo.is_some() {
            self.todo(self.span(f.id), "memo fn");
        }
    }

    fn fns_sym_span(&self, f: FnId) -> Span {
        self.fn_syms[f.index()].1
    }

    fn fn_body(&mut self, f: &ast::FnDecl) {
        let name = match f.name {
            ast::FnName::Ident(i) => i,
            ast::FnName::Op(_) => return,
        };
        let Some(&fid) = self.fn_names.get(&name.sym) else {
            return;
        };
        if self.fns[fid.index()].is_some() || self.fn_syms[fid.index()].1 != self.span(name.id) {
            // 重複した定義（R0006 済み）。
            return;
        }
        let (sym, _) = self.fn_syms[fid.index()];
        self.cur_fn = Some(fid);
        self.globals_declared.clear();
        self.loops.clear();
        self.push_scope(true);
        let mut params = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            match &p.kind {
                ast::ParamKind::SelfParam { .. } => {}
                ast::ParamKind::Named {
                    mode,
                    name,
                    ty,
                    default,
                } => {
                    if default.is_some() {
                        self.todo(self.span(p.id), "引数の既定値");
                    }
                    let ty = match ty {
                        Some(t) => self.ty(t),
                        None => {
                            self.todo(self.span(p.id), "型注釈の無い引数");
                            None
                        }
                    };
                    let s = self.new_symbol(
                        name.sym,
                        SymbolKind::Param {
                            mode: *mode,
                            index: i as u32,
                        },
                        self.span(name.id),
                    );
                    self.bind(name.sym, s);
                    params.push(HirParam {
                        id: p.id,
                        sym: s,
                        mode: *mode,
                        ty,
                    });
                }
            }
        }
        let ret = f.ret.as_ref().and_then(|t| self.ty(t));
        let body = self.block_in_scope(&f.body, true, true);
        self.pop_scope();
        self.cur_fn = None;
        self.fns[fid.index()] = Some(HirFn {
            id: f.id,
            sym,
            name: name.sym,
            name_span: self.span(name.id),
            params,
            ret,
            body,
            parent: None,
        });
    }

    fn ty(&mut self, t: &ast::TypeExpr) -> Option<HirType> {
        let kind = match &t.kind {
            ast::TypeExprKind::Prim(p) => match p {
                ast::PrimTy::Int => HirTypeKind::Int,
                ast::PrimTy::I128 => HirTypeKind::I128,
                ast::PrimTy::Float => HirTypeKind::Float,
                ast::PrimTy::F80 => HirTypeKind::F80,
                ast::PrimTy::Bool => HirTypeKind::Bool,
                ast::PrimTy::Char => HirTypeKind::Char,
                ast::PrimTy::Str => HirTypeKind::Str,
                ast::PrimTy::Range => HirTypeKind::Range,
            },
            ast::TypeExprKind::Vec(e) => HirTypeKind::Vec(Box::new(self.ty(e)?)),
            ast::TypeExprKind::Tuple(ts) => {
                let mut v = Vec::new();
                for t in ts {
                    v.push(self.ty(t)?);
                }
                HirTypeKind::Tuple(v)
            }
            _ => {
                self.todo(self.span(t.id), "この型注釈");
                return None;
            }
        };
        Some(HirType { id: t.id, kind })
    }

    // ================================================================
    // 文
    // ================================================================

    /// ブロックを新しいスコープで読む。`value` はブロックが値の位置にあるか。
    fn block(&mut self, b: &ast::Block, value: bool) -> HirBlock {
        self.block_in_scope(b, value, false)
    }

    /// `reuse_scope` なら今のスコープ（関数の本体の仮引数のスコープ）をそのまま使う。
    fn block_in_scope(&mut self, b: &ast::Block, value: bool, reuse_scope: bool) -> HirBlock {
        if !reuse_scope {
            self.push_scope(false);
        }
        let mut stmts = Vec::new();
        for s in &b.stmts {
            if let Some(st) = self.stmt(s) {
                stmts.push(st);
            }
        }
        let tail = b.tail.as_ref().map(|e| Box::new(self.expr(e, value)));
        if !reuse_scope {
            self.pop_scope();
        }
        HirBlock {
            id: b.id,
            stmts,
            tail,
        }
    }

    fn stmt(&mut self, s: &ast::Stmt) -> Option<HirStmt> {
        let kind = match &s.kind {
            ast::StmtKind::Let { name, ty, value } => {
                let rhs = self.expr(value, true);
                let ty = ty.as_ref().and_then(|t| self.ty(t));
                let sym = self.declare_var(name.sym, self.span(name.id));
                HirStmtKind::Assign {
                    lhs: vec![HirPlace {
                        id: name.id,
                        kind: HirPlaceKind::Name { sym, decl: true },
                    }],
                    ty,
                    rhs: vec![rhs],
                }
            }
            ast::StmtKind::Assign { lhs, rhs } => {
                if lhs.len() != rhs.len() {
                    self.todo(self.span(s.id), "分割代入");
                    return None;
                }
                let rhs: Vec<HirExpr> = rhs.iter().map(|e| self.expr(e, true)).collect();
                let lhs: Vec<HirPlace> = lhs.iter().map(|p| self.assign_place(p)).collect();
                HirStmtKind::Assign { lhs, ty: None, rhs }
            }
            ast::StmtKind::AnnotAssign { name, ty, value } => {
                let rhs = self.expr(value, true);
                let ty = self.ty(ty);
                let place = self.assign_name(*name);
                HirStmtKind::Assign {
                    lhs: vec![place],
                    ty,
                    rhs: vec![rhs],
                }
            }
            ast::StmtKind::Compound { op, lhs, rhs } => {
                if matches!(op, ast::CompoundOp::Min | ast::CompoundOp::Max) {
                    self.todo(self.span(s.id), "`<?=` / `>?=`");
                    return None;
                }
                let rhs = self.expr(rhs, true);
                let lhs = self.use_place(lhs)?;
                HirStmtKind::Compound { op: *op, lhs, rhs }
            }
            ast::StmtKind::Read(items) => {
                let mut v = Vec::new();
                for it in items {
                    let ty = self.read_ty(&it.ty)?;
                    let place = self.assign_name(it.name);
                    v.push(HirReadItem {
                        id: it.id,
                        place,
                        ty,
                    });
                }
                HirStmtKind::Read(v)
            }
            ast::StmtKind::Global(names) => {
                if self.cur_fn.is_none() {
                    // 最上位の global は意味が無い。名前の検査だけする。
                }
                for n in names {
                    if self.top_vars.contains_key(&n.sym) {
                        self.globals_declared.push(n.sym);
                    } else {
                        let text = self.name(n.sym).to_string();
                        let d = self
                            .err(
                                codes::GLOBAL_NOT_FOUND,
                                self.span(n.id),
                                format!("`global {text}` の `{text}` が最上位の変数に無い"),
                            )
                            .help("最上位で代入している変数の名前を書く");
                        self.push(d);
                    }
                }
                return None;
            }
            ast::StmtKind::Nonlocal(_) => {
                self.todo(self.span(s.id), "nonlocal");
                return None;
            }
            ast::StmtKind::Fn(_) => {
                self.todo(self.span(s.id), "ネストした関数");
                return None;
            }
            ast::StmtKind::Expr { expr, .. } => HirStmtKind::Expr(self.expr(expr, false)),
        };
        Some(HirStmt { id: s.id, kind })
    }

    fn read_ty(&mut self, t: &ast::ReadType) -> Option<HirReadType> {
        let kind = match &t.kind {
            ast::ReadTypeKind::Prim(p) => match p {
                ast::ReadPrim::Int => HirReadTypeKind::Int,
                ast::ReadPrim::Int1 => HirReadTypeKind::Int1,
                ast::ReadPrim::I128 => HirReadTypeKind::I128,
                ast::ReadPrim::Float => HirReadTypeKind::Float,
                ast::ReadPrim::F80 => HirReadTypeKind::F80,
                ast::ReadPrim::Str => HirReadTypeKind::Str,
                ast::ReadPrim::Char => HirReadTypeKind::Char,
                ast::ReadPrim::Line => HirReadTypeKind::Line,
            },
            _ => {
                self.todo(self.span(t.id), "この read の型");
                return None;
            }
        };
        Some(HirReadType { id: t.id, kind })
    }

    /// 新しい変数を今のブロックで宣言する。
    fn declare_var(&mut self, name: Sym, span: Span) -> SymbolId {
        let at_top_root = self.cur_fn.is_none() && self.scopes.len() == 1;
        let kind = if at_top_root {
            SymbolKind::TopVar { global: false }
        } else {
            SymbolKind::Local
        };
        let s = self.new_symbol(name, kind, span);
        self.bind(name, s);
        if at_top_root {
            self.top_vars.insert(name, s);
        }
        s
    }

    /// 代入の左辺の名前（全体 6.1 の 3）。
    fn assign_name(&mut self, name: ast::Ident) -> HirPlace {
        let sp = self.span(name.id);
        if let Some(s) = self.lookup_local(name.sym) {
            return HirPlace {
                id: name.id,
                kind: HirPlaceKind::Name {
                    sym: s,
                    decl: false,
                },
            };
        }
        if self.cur_fn.is_some()
            && let Some(&s) = self.top_vars.get(&name.sym)
        {
            if self.globals_declared.contains(&name.sym) {
                self.mark_global(s);
                return HirPlace {
                    id: name.id,
                    kind: HirPlaceKind::Name {
                        sym: s,
                        decl: false,
                    },
                };
            }
            let text = self.name(name.sym).to_string();
            let decl = self.symbols[s.index()].decl;
            let d = self
                .err(
                    codes::OUTER_ASSIGN,
                    sp,
                    format!("関数の中から最上位の変数 `{text}` を代入し直すには `global {text}` が要る"),
                )
                .label(decl, "最上位の変数")
                .help(format!(
                    "書き換えるなら関数の先頭に `global {text}` と書く。新しい変数にするなら `let {text} = …` と書く"
                ));
            self.push(d);
            return HirPlace {
                id: name.id,
                kind: HirPlaceKind::Name {
                    sym: s,
                    decl: false,
                },
            };
        }
        let s = self.declare_var(name.sym, sp);
        HirPlace {
            id: name.id,
            kind: HirPlaceKind::Name { sym: s, decl: true },
        }
    }

    fn assign_place(&mut self, p: &ast::Place) -> HirPlace {
        match &p.kind {
            ast::PlaceKind::Name(n) => self.assign_name(*n),
            ast::PlaceKind::Wild => HirPlace {
                id: p.id,
                kind: HirPlaceKind::Wild,
            },
            _ => {
                self.todo(self.span(p.id), "この左辺");
                HirPlace {
                    id: p.id,
                    kind: HirPlaceKind::Wild,
                }
            }
        }
    }

    /// 複合代入の左辺：既にある場所を指す（宣言しない）。
    fn use_place(&mut self, p: &ast::Place) -> Option<HirPlace> {
        match &p.kind {
            ast::PlaceKind::Name(n) => match self.lookup(n.sym) {
                Lookup::Var(s) => Some(HirPlace {
                    id: p.id,
                    kind: HirPlaceKind::Name {
                        sym: s,
                        decl: false,
                    },
                }),
                _ => {
                    self.undefined(n.sym, self.span(n.id));
                    None
                }
            },
            _ => {
                self.todo(self.span(p.id), "この左辺");
                None
            }
        }
    }

    fn undefined(&mut self, name: Sym, span: Span) {
        let text = self.name(name).to_string();
        let d = self
            .err(codes::UNDEFINED, span, format!("`{text}` が見つからない"))
            .help("名前の綴りと、使う前に代入しているかを確かめる");
        self.push(d);
    }

    // ================================================================
    // 式
    // ================================================================

    fn dummy(&self, id: NodeId, value: bool) -> HirExpr {
        HirExpr {
            id,
            kind: HirExprKind::Int { mag: 0, neg: false },
            value,
        }
    }

    fn expr(&mut self, e: &ast::Expr, value: bool) -> HirExpr {
        let kind = match &e.kind {
            ast::ExprKind::Int(v) => HirExprKind::Int {
                mag: *v,
                neg: false,
            },
            ast::ExprKind::Float(s) => HirExprKind::Float {
                spelling: *s,
                neg: false,
            },
            ast::ExprKind::Bool(b) => HirExprKind::Bool(*b),
            ast::ExprKind::Str(s) => HirExprKind::Str(*s),
            ast::ExprKind::Name(n) => match self.lookup(n.sym) {
                Lookup::Var(s) => HirExprKind::Var(s),
                Lookup::Const(c) => HirExprKind::Const {
                    which: c,
                    neg: false,
                },
                Lookup::Fn(_) | Lookup::Builtin(_) => {
                    self.todo(self.span(e.id), "関数を値として使うこと");
                    return self.dummy(e.id, value);
                }
                Lookup::Todo => {
                    let t = format!("組み込みの `{}`", self.name(n.sym));
                    self.todo(self.span(e.id), &t);
                    return self.dummy(e.id, value);
                }
                Lookup::None => {
                    self.undefined(n.sym, self.span(n.id));
                    return self.dummy(e.id, value);
                }
            },
            ast::ExprKind::Unary { op, expr } => {
                // 単項 `-` の直下の整数リテラルと INF は 1 つのリテラルに畳む（型推論 5.1）。
                if *op == ast::UnOp::Neg {
                    if let ast::ExprKind::Int(v) = expr.kind {
                        return HirExpr {
                            id: e.id,
                            kind: HirExprKind::Int { mag: v, neg: true },
                            value,
                        };
                    }
                    if let ast::ExprKind::Float(sp) = expr.kind {
                        return HirExpr {
                            id: e.id,
                            kind: HirExprKind::Float {
                                spelling: sp,
                                neg: true,
                            },
                            value,
                        };
                    }
                    if let ast::ExprKind::Name(n) = &expr.kind
                        && let Lookup::Const(BuiltinConst::Inf) = self.lookup(n.sym)
                    {
                        return HirExpr {
                            id: e.id,
                            kind: HirExprKind::Const {
                                which: BuiltinConst::Inf,
                                neg: true,
                            },
                            value,
                        };
                    }
                }
                HirExprKind::Unary {
                    op: *op,
                    expr: Box::new(self.expr(expr, true)),
                }
            }
            ast::ExprKind::Binary { op, lhs, rhs } => match op {
                ast::BinOp::In | ast::BinOp::NotIn | ast::BinOp::Pow => {
                    self.todo(self.span(e.id), &format!("演算子 `{}`", op.as_str()));
                    return self.dummy(e.id, value);
                }
                _ => HirExprKind::Binary {
                    op: *op,
                    lhs: Box::new(self.expr(lhs, true)),
                    rhs: Box::new(self.expr(rhs, true)),
                },
            },
            ast::ExprKind::ChainCompare { terms, ops } => {
                if ops
                    .iter()
                    .any(|o| matches!(o, ast::CmpOp::In | ast::CmpOp::NotIn))
                {
                    self.todo(self.span(e.id), "`in` の連鎖比較");
                    return self.dummy(e.id, value);
                }
                HirExprKind::ChainCompare {
                    terms: terms.iter().map(|t| self.expr(t, true)).collect(),
                    ops: ops.clone(),
                }
            }
            ast::ExprKind::Range { lo, hi, inclusive } => HirExprKind::Range {
                lo: Box::new(self.expr(lo, true)),
                hi: Box::new(self.expr(hi, true)),
                inclusive: *inclusive,
            },
            ast::ExprKind::Call { callee, args } => return self.call(e, callee, args, value),
            ast::ExprKind::Paren(x) => HirExprKind::Paren(Box::new(self.expr(x, value))),
            ast::ExprKind::If { cond, then, els } => {
                let cond = Box::new(self.expr(cond, true));
                let then = self.block(then, value);
                let els = els.as_ref().map(|x| Box::new(self.expr(x, value)));
                HirExprKind::If { cond, then, els }
            }
            ast::ExprKind::Block(b) => HirExprKind::Block(self.block(b, value)),
            ast::ExprKind::While { label, cond, body } => {
                let cond = Box::new(self.expr(cond, true));
                self.loops.push(LoopEntry {
                    id: e.id,
                    label: label.map(|l| l.sym),
                });
                let body = self.block(body, false);
                self.loops.pop();
                HirExprKind::While { cond, body }
            }
            ast::ExprKind::For {
                label,
                pat,
                iter,
                body,
            } => {
                let iter = Box::new(self.expr(iter, true));
                self.push_scope(false);
                let (var, pat_id) = match pat {
                    ast::ForPat::Name { name, mutable } => {
                        let s = self.new_symbol(
                            name.sym,
                            SymbolKind::LoopVar { mutable: *mutable },
                            self.span(name.id),
                        );
                        self.bind(name.sym, s);
                        (Some(s), name.id)
                    }
                    ast::ForPat::Wild(id) => (None, *id),
                    other => {
                        self.todo(self.span(other.id()), "タプルの for の束縛");
                        (None, other.id())
                    }
                };
                self.loops.push(LoopEntry {
                    id: e.id,
                    label: label.map(|l| l.sym),
                });
                let body = self.block(body, false);
                self.loops.pop();
                self.pop_scope();
                HirExprKind::For {
                    var,
                    pat_id,
                    iter,
                    body,
                }
            }
            ast::ExprKind::Break { label, value: v } => {
                if v.is_some() {
                    self.todo(self.span(e.id), "`break 値`");
                    return self.dummy(e.id, value);
                }
                match self.loop_target(e.id, *label, "break") {
                    Some(target) => HirExprKind::Break { target },
                    None => return self.dummy(e.id, value),
                }
            }
            ast::ExprKind::Continue { label } => match self.loop_target(e.id, *label, "continue") {
                Some(target) => HirExprKind::Continue { target },
                None => return self.dummy(e.id, value),
            },
            ast::ExprKind::Return(v) => {
                if self.cur_fn.is_none() {
                    let d = self
                        .err(
                            codes::RETURN_OUTSIDE_FN,
                            self.span(e.id),
                            "関数の外に `return` は書けない",
                        )
                        .help("プログラムを途中で終えるときは、処理を関数に分けて `return` する");
                    self.push(d);
                    return self.dummy(e.id, value);
                }
                HirExprKind::Return(v.as_ref().map(|x| Box::new(self.expr(x, true))))
            }
            ast::ExprKind::Error => unreachable!("構文エラーがあれば名前解決に来ない"),
            _ => {
                self.todo(self.span(e.id), "この式");
                return self.dummy(e.id, value);
            }
        };
        HirExpr {
            id: e.id,
            kind,
            value,
        }
    }

    fn loop_target(&mut self, id: NodeId, label: Option<ast::Ident>, kw: &str) -> Option<NodeId> {
        match label {
            None => match self.loops.last() {
                Some(l) => Some(l.id),
                None => {
                    let d = self
                        .err(
                            codes::BREAK_OUTSIDE_LOOP,
                            self.span(id),
                            format!("ループの外に `{kw}` は書けない"),
                        )
                        .help("`for`・`while`・`loop` の中に書く");
                    self.push(d);
                    None
                }
            },
            Some(l) => match self.loops.iter().rev().find(|x| x.label == Some(l.sym)) {
                Some(x) => Some(x.id),
                None => {
                    let text = self.name(l.sym).to_string();
                    let d = self
                        .err(
                            codes::UNKNOWN_LABEL,
                            self.span(l.id),
                            format!("ラベル `'{text}` のループが外側に無い"),
                        )
                        .help("ループの前に `'名前:` を付けて、その中から使う");
                    self.push(d);
                    None
                }
            },
        }
    }

    fn call(
        &mut self,
        e: &ast::Expr,
        callee: &ast::Expr,
        args: &[ast::Arg],
        value: bool,
    ) -> HirExpr {
        let ast::ExprKind::Name(n) = &callee.kind else {
            self.todo(self.span(callee.id), "この呼び出し");
            return self.dummy(e.id, value);
        };
        let callee = match self.lookup(n.sym) {
            Lookup::Fn(f) => Callee::User(f),
            Lookup::Builtin(b) => Callee::Builtin(b),
            Lookup::Var(_) => {
                self.todo(self.span(n.id), "変数の呼び出し（クロージャ）");
                return self.dummy(e.id, value);
            }
            Lookup::Const(_) | Lookup::None => {
                self.undefined(n.sym, self.span(n.id));
                return self.dummy(e.id, value);
            }
            Lookup::Todo => {
                let t = format!("組み込みの `{}`", self.name(n.sym));
                self.todo(self.span(n.id), &t);
                return self.dummy(e.id, value);
            }
        };
        let mut hargs = Vec::new();
        for a in args {
            if a.name.is_some() && matches!(callee, Callee::User(_)) {
                self.todo(self.span(a.value.id), "名前付きの実引数");
            }
            hargs.push(HirArg {
                name: a.name.map(|n| (n.sym, self.span(n.id))),
                value: self.expr(&a.value, true),
            });
        }
        HirExpr {
            id: e.id,
            kind: HirExprKind::Call {
                callee,
                args: hargs,
            },
            value,
        }
    }
}
