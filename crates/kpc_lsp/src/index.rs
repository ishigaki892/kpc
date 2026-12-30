//! 解析結果の索引（LSP 6.1〜6.3）：名前の出現の表、ノードの位置の表、型の引き方。
//!
//! HIR が持たない位置（呼び出し先の名前、`D::U` の各部分、ラベル、構造体リテラルの名前、
//! 型注釈の中の名前）は、AST から NodeId をキーにした横の表を作って引く。

use crate::analysis::Snapshot;
use kpc_base::{Interner, Span, Sym};
use kpc_sema::hir::*;
use kpc_sema::typed::{CallTarget, InstanceId, InstanceKind, RootKind, TypedHir};
use kpc_sema::{Reached, Ty};
use kpc_syntax::ast::{self, Ast};
use kpc_syntax::visit::{self as av, Visitor};
use kpc_syntax::{Punct, TokenKind};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// 出現が指す先（6.1）。
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Target {
    /// 変数・引数・関数（メソッド・演算子を含む）・構造体・列挙型・定数。
    Sym(SymbolId),
    /// 構造体のフィールド（構造体と番号）。
    Field(StructId, u32),
    /// 列挙子（列挙型と番号）。
    Variant(EnumId, u32),
    Builtin(Builtin),
    BuiltinMethod(&'static str),
    BuiltinConst(BuiltinConst),
    /// 組み込みの名前付き引数（`print(x, sep = " ")` の `sep`）。
    BuiltinArg(Builtin, String),
    /// ループのラベル（ループの NodeId）。
    Label(NodeId),
    /// `adj` の `directed` / `undirected`。
    AdjMode(bool),
}

/// 出現の役割（7.4 のハイライトの種類に写す）。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Role {
    Read,
    /// `nonlocal` / `global` の宣言。
    Scope,
    /// 値が入る（代入の左辺・`ref` の実引数・書き換えるメソッドの受け手）。
    Write,
    /// 定義（変数なら最初の代入・宣言）。
    Def,
}

#[derive(Clone, Debug)]
pub struct Occ {
    pub span: Span,
    pub targets: Vec<Target>,
    pub role: Role,
}

/// ノードの位置の表の 1 行（6.2）。`body` は [`Index::bodies`] の番号。
#[derive(Clone, Copy, Debug)]
pub struct NodeAt {
    pub span: Span,
    pub id: NodeId,
    pub body: u32,
}

/// HIR の本体（根・関数・testcases・定数）と、その型を引くインスタンス。
#[derive(Clone, Debug)]
pub struct Body {
    pub insts: Vec<InstanceId>,
    /// 呼ばれない関数（インスタンスが無い）なら、その関数。
    pub uncalled: Option<FnId>,
    pub span: Span,
}

pub struct Index {
    /// `Span.lo` の順。同じ位置の行は 1 つにまとめてある。
    pub occs: Vec<Occ>,
    /// 式・左辺・パターンを `(Span.lo, 逆順の Span.hi)` で並べたもの。
    pub nodes: Vec<NodeAt>,
    pub bodies: Vec<Body>,
    /// シンボルの型（インスタンスの順）。最上位の変数と定数はインスタンス None。
    pub sym_types: HashMap<SymbolId, Vec<(Option<InstanceId>, Ty)>>,
    /// 指す先 → 定義の位置。
    pub defs: BTreeMap<Target, Span>,
    /// メソッドの名前の位置（`Span.lo`）→ 受け手の式（本体の番号と NodeId）。
    pub method_recv: HashMap<u32, (u32, NodeId)>,
    /// フィールドの名前の位置（`Span.lo`）→ 受け手の式（本体の番号と NodeId）。
    pub field_base: HashMap<u32, (u32, NodeId)>,
    /// どの段階まで通った版から作ったか。
    pub reached: Reached,
}

impl Index {
    /// 位置 `pos` にある出現（名前の綴りの中か直後）。
    pub fn occ_at(&self, pos: u32) -> Option<&Occ> {
        let i = self.occs.partition_point(|o| o.span.lo <= pos);
        self.occs[..i]
            .iter()
            .rev()
            .take(4)
            .find(|o| o.span.lo <= pos && pos <= o.span.hi)
    }

    /// 位置 `pos` を含むいちばん小さい式。
    pub fn node_at(&self, pos: u32) -> Option<NodeAt> {
        let i = self.nodes.partition_point(|n| n.span.lo <= pos);
        self.nodes[..i]
            .iter()
            .filter(|n| pos <= n.span.hi)
            .min_by_key(|n| (n.span.hi - n.span.lo, std::cmp::Reverse(n.span.lo)))
            .copied()
    }

    /// 指す先が同じ出現（位置の順）。
    pub fn occs_of<'a>(&'a self, t: &'a Target) -> impl Iterator<Item = &'a Occ> + 'a {
        self.occs.iter().filter(move |o| o.targets.contains(t))
    }
}

// ---------------------------------------------------------------------------
// AST の横の表

#[derive(Default)]
struct AstSide {
    /// 呼び出しの NodeId → 呼び出し先の名前の位置（`f(…)` の `f`、`P(…)` の `P`）。
    callee: HashMap<NodeId, Span>,
    /// メソッド呼び出しの NodeId → 受け手が名前 1 つならその位置（`f.clear()` の `f`）。
    method_recv: HashMap<NodeId, Span>,
    /// パスの式・列挙子のパターンの NodeId → （型の名前, 列挙子の名前）の位置。
    path: HashMap<NodeId, (Span, Span)>,
    /// 構造体リテラルの NodeId → 構造体の名前の位置。
    struct_lit: HashMap<NodeId, Span>,
    /// `break` / `continue` の NodeId → ラベルの位置（`'` を除く）。
    label_use: HashMap<NodeId, Span>,
    /// ループの NodeId → ラベルの位置（`'` を除く）。
    label_def: HashMap<NodeId, Span>,
    /// 型注釈の中の構造体・列挙型の名前。
    type_names: Vec<(Span, Sym)>,
    /// `-INF` の NodeId → `INF` の位置。
    neg_name: HashMap<NodeId, Span>,
    /// `nonlocal` / `global` の名前（位置、名前、`global` か、囲む関数の NodeId）。
    scope_decls: Vec<(Span, Sym, bool, Option<NodeId>)>,
    /// 構造体のフィールドの NodeId → 名前の位置。
    field_names: HashMap<NodeId, Span>,
    /// `impl P` の `P`。
    impl_targets: Vec<(Span, Sym)>,
}

struct SideBuilder<'a> {
    ast: &'a Ast,
    src: &'a [u8],
    side: AstSide,
    fn_stack: Vec<NodeId>,
}

impl SideBuilder<'_> {
    fn sp(&self, id: NodeId) -> Span {
        self.ast.span(id)
    }

    /// ラベルの名前の位置（先頭の `'` を除く）。
    fn label(&self, i: &ast::Ident) -> Span {
        let s = self.sp(i.id);
        if self.src.get(s.lo as usize) == Some(&b'\'') {
            Span::new(s.lo + 1, s.hi)
        } else {
            s
        }
    }
}

impl Visitor for SideBuilder<'_> {
    fn visit_item(&mut self, item: &ast::Item) {
        match &item.kind {
            ast::ItemKind::Struct { fields, .. } => {
                for f in fields {
                    let s = self.sp(f.name.id);
                    self.side.field_names.insert(f.id, s);
                }
            }
            ast::ItemKind::Impl { target, .. } => {
                let s = self.sp(target.id);
                self.side.impl_targets.push((s, target.sym));
            }
            _ => {}
        }
        av::walk_item(self, item);
    }

    fn visit_fn(&mut self, f: &ast::FnDecl) {
        self.fn_stack.push(f.id);
        av::walk_fn(self, f);
        self.fn_stack.pop();
    }

    fn visit_stmt(&mut self, s: &ast::Stmt) {
        match &s.kind {
            ast::StmtKind::Nonlocal(names) | ast::StmtKind::Global(names) => {
                let global = matches!(s.kind, ast::StmtKind::Global(_));
                for n in names {
                    let sp = self.sp(n.id);
                    self.side
                        .scope_decls
                        .push((sp, n.sym, global, self.fn_stack.last().copied()));
                }
            }
            _ => {}
        }
        av::walk_stmt(self, s);
    }

    fn visit_expr(&mut self, e: &ast::Expr) {
        use ast::ExprKind as K;
        match &e.kind {
            K::Call { callee, .. } => match &callee.kind {
                K::Name(i) => {
                    let s = self.sp(i.id);
                    self.side.callee.insert(e.id, s);
                }
                K::Path { segs, .. } if !segs.is_empty() => {
                    let s = self.sp(callee.id);
                    self.side.callee.insert(e.id, s);
                }
                _ => {}
            },
            K::MethodCall { recv, .. } => {
                if let K::Name(i) = &recv.kind {
                    let s = self.sp(i.id);
                    self.side.method_recv.insert(e.id, s);
                }
            }
            K::Path {
                head: ast::PathHead::Name(h),
                segs,
            } => {
                if let Some(last) = segs.last() {
                    let v = (self.sp(h.id), self.sp(last.id));
                    self.side.path.insert(e.id, v);
                }
            }
            K::StructLit { name, .. } => {
                let s = self.sp(name.id);
                self.side.struct_lit.insert(e.id, s);
            }
            K::Break { label: Some(l), .. } | K::Continue { label: Some(l) } => {
                let s = self.label(l);
                self.side.label_use.insert(e.id, s);
            }
            K::Loop { label: Some(l), .. }
            | K::While { label: Some(l), .. }
            | K::For { label: Some(l), .. } => {
                let s = self.label(l);
                self.side.label_def.insert(e.id, s);
            }
            K::Unary {
                op: ast::UnOp::Neg,
                expr,
            } => {
                if let K::Name(i) = &expr.kind {
                    let s = self.sp(i.id);
                    self.side.neg_name.insert(e.id, s);
                }
            }
            _ => {}
        }
        av::walk_expr(self, e);
    }

    fn visit_type(&mut self, t: &ast::TypeExpr) {
        if let ast::TypeExprKind::Named(i) | ast::TypeExprKind::App { name: i, .. } = &t.kind {
            let s = self.sp(i.id);
            self.side.type_names.push((s, i.sym));
        }
        av::walk_type(self, t);
    }

    fn visit_pat(&mut self, p: &ast::Pat) {
        if let ast::PatKind::Variant { enum_name, variant } = &p.kind {
            let v = (self.sp(enum_name.id), self.sp(variant.id));
            self.side.path.insert(p.id, v);
        }
        av::walk_pat(self, p);
    }
}

// ---------------------------------------------------------------------------
// 作る

struct Builder<'a> {
    hir: &'a Hir,
    typed: Option<&'a TypedHir>,
    interner: &'a Interner,
    tokens: &'a [kpc_syntax::Token],
    side: AstSide,
    occs: Vec<Occ>,
    nodes: Vec<NodeAt>,
    bodies: Vec<Body>,
    /// 値が入る式（`ref` の実引数・書き換えるメソッドの受け手）。
    written: HashSet<NodeId>,
    method_recv: HashMap<u32, (u32, NodeId)>,
    field_base: HashMap<u32, (u32, NodeId)>,
}

impl<'a> Builder<'a> {
    fn push(&mut self, span: Span, t: Target, role: Role) {
        if let Target::Sym(s) = &t
            && self.hir.hidden.contains(s)
        {
            return;
        }
        if span.hi > span.lo {
            self.occs.push(Occ {
                span,
                targets: vec![t],
                role,
            });
        }
    }

    fn push_many(&mut self, span: Span, ts: BTreeSet<Target>, role: Role) {
        if span.hi > span.lo && !ts.is_empty() {
            self.occs.push(Occ {
                span,
                targets: ts.into_iter().collect(),
                role,
            });
        }
    }

    fn callees(&self, body: u32, node: NodeId) -> Vec<&'a CallTarget> {
        let Some(t) = self.typed else {
            return Vec::new();
        };
        self.bodies[body as usize]
            .insts
            .iter()
            .filter_map(|i| t.callees.get(&(*i, node)))
            .collect()
    }

    fn user_fn(&self, ct: &CallTarget) -> Option<FnId> {
        match ct {
            CallTarget::User { inst, .. } => match self.typed?.instance(*inst).kind {
                InstanceKind::Fn(f) => Some(f),
                _ => None,
            },
            _ => None,
        }
    }

    /// 受け手の式の型から構造体を引く（インスタンスごと）。
    fn structs_of(&self, body: u32, node: NodeId) -> BTreeSet<StructId> {
        let mut out = BTreeSet::new();
        let Some(t) = self.typed else {
            return out;
        };
        for i in &self.bodies[body as usize].insts {
            if let Some(Ty::Struct(s, _)) = t.expr_types.get(&(*i, node)) {
                out.insert(*s);
            }
        }
        out
    }

    fn field_targets(&self, body: u32, base: NodeId, name: Sym) -> BTreeSet<Target> {
        self.structs_of(body, base)
            .into_iter()
            .filter_map(|s| {
                self.hir.structs[s.index()]
                    .fields
                    .iter()
                    .position(|f| f.name == name)
                    .map(|i| Target::Field(s, i as u32))
            })
            .collect()
    }

    /// 演算子の記号のトークンの位置（`lo..hi` の間から探す。6.1）。
    fn op_token(&self, lo: u32, hi: u32, puncts: &[Punct]) -> Option<Span> {
        self.tokens
            .iter()
            .filter(|t| t.span.lo >= lo && t.span.hi <= hi)
            .find(|t| matches!(t.kind, TokenKind::Punct(p) if puncts.contains(&p)))
            .map(|t| t.span)
    }

    fn param_named(&self, f: FnId, name: Sym) -> Option<SymbolId> {
        self.hir
            .func(f)
            .params
            .iter()
            .find(|p| self.hir.sym(p.sym).name == name)
            .map(|p| p.sym)
    }

    fn named_args(&mut self, args: &[HirArg], f: Option<FnId>, b: Option<Builtin>) {
        for a in args {
            let Some((name, span)) = a.name else { continue };
            if let Some(f) = f
                && let Some(p) = self.param_named(f, name)
            {
                self.push(span, Target::Sym(p), Role::Read);
            } else if let Some(b) = b {
                let n = self.interner.resolve(name).to_string();
                self.push(span, Target::BuiltinArg(b, n), Role::Read);
            }
        }
    }

    fn pat(&mut self, p: &HirPat) {
        match &p.kind {
            HirPatKind::Variant { enum_id, index } => {
                if let Some((h, v)) = self.side.path.get(&p.id).copied() {
                    let e = &self.hir.enums[enum_id.index()];
                    self.push(h, Target::Sym(e.sym), Role::Read);
                    self.push(v, Target::Variant(*enum_id, *index), Role::Read);
                }
            }
            HirPatKind::Tuple(ps) | HirPatKind::Or(ps) => {
                for q in ps {
                    self.pat(q);
                }
            }
            _ => {}
        }
    }

    fn node(&mut self, n: kpc_sema::visit::Node<'a>, body: u32) {
        use kpc_sema::visit::Node;
        let hir = self.hir;
        match n {
            Node::Place(p) => {
                self.nodes.push(NodeAt {
                    span: hir.span(p.id),
                    id: p.id,
                    body,
                });
                if let HirPlaceKind::Index { base, .. }
                | HirPlaceKind::Field { base, .. }
                | HirPlaceKind::TupleIndex { base, .. } = &p.kind
                {
                    self.written.insert(root_of(base).id);
                }
                match &p.kind {
                    HirPlaceKind::Name { sym, decl } => {
                        let role = if *decl { Role::Def } else { Role::Write };
                        self.push(hir.span(p.id), Target::Sym(*sym), role);
                    }
                    HirPlaceKind::Field {
                        base,
                        name,
                        name_span,
                    } => {
                        self.field_base.insert(name_span.lo, (body, base.id));
                        let ts = self.field_targets(body, base.id, *name);
                        self.push_many(*name_span, ts, Role::Write);
                    }
                    _ => {}
                }
            }
            Node::Expr(e) => {
                if e.id.index() < hir.spans.len() {
                    self.nodes.push(NodeAt {
                        span: hir.span(e.id),
                        id: e.id,
                        body,
                    });
                }
                self.expr(e, body);
            }
            Node::Stmt(_) => {}
        }
    }

    fn expr(&mut self, e: &'a HirExpr, body: u32) {
        let hir = self.hir;
        let span = hir.span(e.id);
        match &e.kind {
            HirExprKind::Var(sym) => {
                let role = if self.written.contains(&e.id) {
                    Role::Write
                } else {
                    Role::Read
                };
                self.push(span, Target::Sym(*sym), role);
            }
            HirExprKind::Const { which, neg } => {
                let s = if *neg {
                    self.side.neg_name.get(&e.id).copied().unwrap_or(span)
                } else {
                    span
                };
                self.push(s, Target::BuiltinConst(*which), Role::Read);
            }
            HirExprKind::AdjMode { directed } => {
                self.push(span, Target::AdjMode(*directed), Role::Read);
            }
            HirExprKind::Variant { enum_id, index } => {
                if let Some((h, v)) = self.side.path.get(&e.id).copied() {
                    let en = &hir.enums[enum_id.index()];
                    self.push(h, Target::Sym(en.sym), Role::Read);
                    self.push(v, Target::Variant(*enum_id, *index), Role::Read);
                }
            }
            HirExprKind::Call { callee, args } => {
                let mut name = self.side.callee.get(&e.id).copied();
                if name.is_none() && matches!(callee, Callee::User(_)) {
                    // `a.map(f)` の `f`：変換器が作った呼び出しで、式の位置が名前の位置
                    name = Some(span);
                }
                let mut user: Option<FnId> = None;
                let mut builtin: Option<Builtin> = None;
                let target = match callee {
                    Callee::User(f) => {
                        user = Some(*f);
                        Some(Target::Sym(hir.func(*f).sym))
                    }
                    Callee::Builtin(b) => {
                        builtin = Some(*b);
                        Some(Target::Builtin(*b))
                    }
                    Callee::Struct(s) => Some(Target::Sym(hir.structs[s.index()].sym)),
                    Callee::Var(s) => Some(Target::Sym(*s)),
                    _ => None,
                };
                if let (Some(n), Some(t)) = (name, target) {
                    self.push(n, t, Role::Read);
                }
                // 値が入る実引数：`ref` の仮引数と `chmin` / `chmax` の第 1 引数
                if let Some(f) = user {
                    for (p, a) in hir.func(f).params.iter().zip(args) {
                        if p.mode == PassMode::Ref && a.name.is_none() {
                            self.written.insert(a.value.id);
                        }
                    }
                }
                if matches!(builtin, Some(Builtin::Chmin | Builtin::Chmax))
                    && let Some(a) = args.first()
                {
                    self.written.insert(a.value.id);
                }
                if let Callee::Struct(s) = callee {
                    // 構造体の生成の名前付き引数はフィールド
                    for a in args {
                        if let Some((n, sp)) = a.name
                            && let Some(i) = hir.structs[s.index()]
                                .fields
                                .iter()
                                .position(|f| f.name == n)
                        {
                            self.push(sp, Target::Field(*s, i as u32), Role::Read);
                        }
                    }
                } else {
                    self.named_args(args, user, builtin);
                }
            }
            HirExprKind::MethodCall {
                recv,
                name_span,
                args,
                ..
            } => {
                let mut ts = BTreeSet::new();
                let mut user = None;
                let mut mutates = false;
                for ct in self.callees(body, e.id) {
                    match ct {
                        CallTarget::User { .. } => {
                            if let Some(f) = self.user_fn(ct) {
                                ts.insert(Target::Sym(hir.func(f).sym));
                                user = Some(f);
                                let fx = hir.func(f);
                                if fx
                                    .params
                                    .first()
                                    .is_some_and(|p| p.is_self && p.mode == PassMode::Ref)
                                {
                                    mutates = true;
                                }
                            }
                        }
                        CallTarget::Method { name, mutates: m } => {
                            ts.insert(Target::BuiltinMethod(name));
                            mutates |= *m;
                        }
                        CallTarget::Builtin(b) => {
                            ts.insert(Target::Builtin(*b));
                        }
                        _ => {}
                    }
                }
                if mutates {
                    self.written.insert(recv.id);
                }
                self.method_recv.insert(name_span.lo, (body, recv.id));
                if let Some(f) = user {
                    // メソッドの仮引数は self の分だけずれる
                    let ps: Vec<&HirParam> =
                        hir.func(f).params.iter().filter(|p| !p.is_self).collect();
                    for (p, a) in ps.iter().zip(args) {
                        if p.mode == PassMode::Ref && a.name.is_none() {
                            self.written.insert(a.value.id);
                        }
                    }
                }
                self.push_many(*name_span, ts, Role::Read);
                self.named_args(args, user, None);
            }
            HirExprKind::MemoClear(f) => {
                if let Some(r) = self.side.method_recv.get(&e.id).copied() {
                    self.push(r, Target::Sym(hir.func(*f).sym), Role::Read);
                }
            }
            HirExprKind::Field {
                base,
                name,
                name_span,
            } => {
                self.field_base.insert(name_span.lo, (body, base.id));
                let ts = self.field_targets(body, base.id, *name);
                self.push_many(*name_span, ts, Role::Read);
            }
            HirExprKind::StructLit { struct_id, fields } => {
                if let Some(n) = self.side.struct_lit.get(&e.id).copied() {
                    self.push(
                        n,
                        Target::Sym(hir.structs[struct_id.index()].sym),
                        Role::Read,
                    );
                }
                for (name, sp, _) in fields {
                    if let Some(i) = hir.structs[struct_id.index()]
                        .fields
                        .iter()
                        .position(|f| f.name == *name)
                    {
                        self.push(*sp, Target::Field(*struct_id, i as u32), Role::Read);
                    }
                }
            }
            HirExprKind::Break { target, .. } | HirExprKind::Continue { target } => {
                if let Some(l) = self.side.label_use.get(&e.id).copied() {
                    self.push(l, Target::Label(*target), Role::Read);
                }
            }
            HirExprKind::Loop { .. } | HirExprKind::While { .. } | HirExprKind::For { .. } => {
                if let Some(l) = self.side.label_def.get(&e.id).copied() {
                    self.push(l, Target::Label(e.id), Role::Def);
                }
            }
            HirExprKind::Match { arms, .. } => {
                for a in arms {
                    self.pat(&a.pat);
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => {
                self.user_op(
                    body,
                    e.id,
                    hir.span(lhs.id).hi,
                    hir.span(rhs.id).lo,
                    binop_puncts(*op),
                );
            }
            HirExprKind::Unary { .. } => {
                self.user_op(body, e.id, span.lo, span.lo + 1, &[Punct::Minus]);
            }
            _ => {}
        }
    }

    /// 利用者の演算子を呼ぶ演算子の記号（6.1）。
    fn user_op(&mut self, body: u32, node: NodeId, lo: u32, hi: u32, puncts: &[Punct]) {
        let fs: BTreeSet<Target> = self
            .callees(body, node)
            .into_iter()
            .filter_map(|c| self.user_fn(c))
            .map(|f| Target::Sym(self.hir.func(f).sym))
            .collect();
        if fs.is_empty() {
            return;
        }
        if let Some(s) = self.op_token(lo, hi, puncts) {
            self.push_many(s, fs, Role::Read);
        }
    }

    fn walk_block(&mut self, b: &'a HirBlock, body: u32) {
        let hir = self.hir;
        let mut nodes: Vec<kpc_sema::visit::Node<'a>> = Vec::new();
        kpc_sema::visit::block_in(hir, b, true, &mut |n| nodes.push(n));
        self.walk_nodes(nodes, body);
        // 複合代入の演算子（利用者の演算子を呼ぶもの）
        let mut stmts: Vec<&'a HirStmt> = Vec::new();
        collect_compounds(hir, b, &mut stmts);
        for s in stmts {
            if let HirStmtKind::Compound { op, lhs, rhs } = &s.kind {
                let (lo, hi) = (hir.span(lhs.id).hi, hir.span(rhs.id).lo);
                self.user_op(body, s.id, lo, hi, &[compound_punct(*op)]);
            }
        }
    }

    fn walk_nodes(&mut self, nodes: Vec<kpc_sema::visit::Node<'a>>, body: u32) {
        // 呼び出し・メソッド呼び出しは子より先に来るので、値が入る式の印は子に間に合う。
        for n in nodes {
            self.node(n, body);
        }
    }

    fn walk_expr(&mut self, e: &'a HirExpr, body: u32) {
        let mut nodes: Vec<kpc_sema::visit::Node<'a>> = Vec::new();
        kpc_sema::visit::expr_in(self.hir, e, true, &mut |n| nodes.push(n));
        self.walk_nodes(nodes, body);
    }

    fn new_body(&mut self, insts: Vec<InstanceId>, uncalled: Option<FnId>, span: Span) -> u32 {
        self.bodies.push(Body {
            insts,
            uncalled,
            span,
        });
        (self.bodies.len() - 1) as u32
    }
}

/// `a.b[i].c` の根の式 `a`（値が入る左辺の根）。
fn root_of(e: &HirExpr) -> &HirExpr {
    match &e.kind {
        HirExprKind::Field { base, .. }
        | HirExprKind::TupleIndex { base, .. }
        | HirExprKind::Index { base, .. }
        | HirExprKind::Paren(base) => root_of(base),
        _ => e,
    }
}

/// 宣言の位置を名前の綴りに絞る（`ref self` の `self`、`fn +(…)` の `+`）。
fn name_span(snap: &Snapshot, decl: Span, name: Sym) -> Span {
    let text = snap.index.text();
    let word = snap.interner.resolve(name).as_bytes();
    let at = |s: Span| &text[s.lo as usize..(s.hi as usize).min(text.len())];
    if at(decl) == word {
        return decl;
    }
    let inside: Vec<&kpc_syntax::Token> = snap
        .front
        .tokens
        .iter()
        .filter(|t| t.span.lo >= decl.lo && t.span.hi <= decl.hi)
        .collect();
    inside
        .iter()
        .find(|t| at(t.span) == word)
        .map(|t| t.span)
        .unwrap_or(decl)
}

/// 記号の演算子の関数（`fn +` など。`fn neg` は名前を持つので含めない）。
pub fn is_operator(f: &HirFn) -> bool {
    matches!(f.method, Some((_, Some(op))) if op != OverloadOp::Neg)
}

/// 演算子の関数の定義の位置：`fn` の次の記号。
fn op_fn_span(snap: &Snapshot, decl: Span) -> Span {
    let toks = &snap.front.tokens;
    let i = toks.partition_point(|t| t.span.lo < decl.lo);
    toks[i..]
        .iter()
        .take_while(|t| t.span.hi <= decl.hi)
        .skip_while(|t| t.kind != TokenKind::Kw(kpc_syntax::Keyword::Fn))
        .nth(1)
        .map(|t| t.span)
        .unwrap_or(decl)
}

/// ブロックの中の複合代入（クロージャの本体を含み、ネストした関数は除く）。
fn collect_compounds<'a>(hir: &'a Hir, b: &'a HirBlock, out: &mut Vec<&'a HirStmt>) {
    fn stmt<'a>(hir: &'a Hir, s: &'a HirStmt, out: &mut Vec<&'a HirStmt>) {
        if matches!(s.kind, HirStmtKind::Compound { .. }) {
            out.push(s);
        }
        let mut blocks: Vec<&'a HirBlock> = Vec::new();
        kpc_sema::visit::stmt_in(hir, s, true, &mut |n| {
            if let kpc_sema::visit::Node::Expr(e) = n {
                match &e.kind {
                    HirExprKind::Block(b) | HirExprKind::Loop { body: b } => blocks.push(b),
                    HirExprKind::If { then, .. } => blocks.push(then),
                    HirExprKind::While { body, .. } | HirExprKind::For { body, .. } => {
                        blocks.push(body)
                    }
                    _ => {}
                }
            }
        });
        for b in blocks {
            for s in &b.stmts {
                stmt(hir, s, out);
            }
        }
    }
    for s in &b.stmts {
        stmt(hir, s, out);
    }
    out.sort_by_key(|s| s.id);
    out.dedup_by_key(|s| s.id);
}

fn binop_puncts(op: BinOp) -> &'static [Punct] {
    match op {
        BinOp::Add => &[Punct::Plus],
        BinOp::Sub => &[Punct::Minus],
        BinOp::Mul => &[Punct::Star],
        BinOp::Div => &[Punct::Slash],
        BinOp::Rem => &[Punct::Percent],
        BinOp::Eq => &[Punct::EqEq],
        BinOp::Ne => &[Punct::Ne],
        BinOp::Lt => &[Punct::Lt],
        BinOp::Le => &[Punct::Le],
        BinOp::Gt => &[Punct::Gt],
        BinOp::Ge => &[Punct::Ge],
        _ => &[],
    }
}

fn compound_punct(op: CompoundOp) -> Punct {
    match op {
        CompoundOp::Add => Punct::PlusEq,
        CompoundOp::Sub => Punct::MinusEq,
        CompoundOp::Mul => Punct::StarEq,
        CompoundOp::Div => Punct::SlashEq,
        CompoundOp::Rem => Punct::PercentEq,
        _ => Punct::Eq,
    }
}

/// スナップショットから索引を作る。HIR が無い（構文エラーの）版なら None。
pub fn build(snap: &Snapshot) -> Option<Index> {
    let hir = snap.front.hir.as_ref()?;
    let typed = snap.front.typed.as_ref();
    let ast = &snap.front.ast;
    let mut sb = SideBuilder {
        ast,
        src: snap.index.text(),
        side: AstSide::default(),
        fn_stack: Vec::new(),
    };
    av::walk_ast(&mut sb, ast);
    let mut b = Builder {
        hir,
        typed,
        interner: &snap.interner,
        tokens: &snap.front.tokens,
        side: sb.side,
        occs: Vec::new(),
        nodes: Vec::new(),
        bodies: Vec::new(),
        written: HashSet::new(),
        method_recv: HashMap::new(),
        field_base: HashMap::new(),
    };
    // 定義：シンボル・フィールド・列挙子
    for (i, s) in hir.symbols.iter().enumerate() {
        let sp = match s.kind {
            SymbolKind::Fn(f) if is_operator(hir.func(f)) => op_fn_span(snap, s.decl),
            _ => name_span(snap, s.decl, s.name),
        };
        b.push(sp, Target::Sym(SymbolId(i as u32)), Role::Def);
    }
    for (si, st) in hir.structs.iter().enumerate() {
        for (fi, f) in st.fields.iter().enumerate() {
            if let Some(sp) = b.side.field_names.get(&f.id).copied() {
                b.push(sp, Target::Field(StructId(si as u32), fi as u32), Role::Def);
            }
        }
    }
    for (ei, en) in hir.enums.iter().enumerate() {
        for (vi, (_, sp)) in en.variants.iter().enumerate() {
            b.push(
                *sp,
                Target::Variant(EnumId(ei as u32), vi as u32),
                Role::Def,
            );
        }
    }
    // 本体ごとに式をたどる
    let insts_of = |pred: &dyn Fn(InstanceKind) -> bool| -> Vec<InstanceId> {
        typed
            .map(|t| {
                t.instances
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| pred(x.kind))
                    .map(|(i, _)| InstanceId(i as u32))
                    .collect()
            })
            .unwrap_or_default()
    };
    let whole = Span::new(0, snap.index.text().len() as u32);
    let top = b.new_body(
        insts_of(&|k| k == InstanceKind::Root(RootKind::Top)),
        None,
        whole,
    );
    for s in &hir.top {
        let mut nodes = Vec::new();
        kpc_sema::visit::stmt_in(hir, s, true, &mut |n| nodes.push(n));
        b.walk_nodes(nodes, top);
    }
    let top_block = HirBlock {
        id: NodeId(u32::MAX),
        stmts: hir.top.clone(),
        tail: None,
    };
    let mut comp = Vec::new();
    collect_compounds(hir, &top_block, &mut comp);
    for s in comp {
        if let HirStmtKind::Compound { op, lhs, rhs } = &s.kind {
            let (lo, hi) = (hir.span(lhs.id).hi, hir.span(rhs.id).lo);
            b.user_op(top, s.id, lo, hi, &[compound_punct(*op)]);
        }
    }
    for (kind, body) in [
        (RootKind::Gen, &hir.gen_body),
        (RootKind::Brute, &hir.brute_body),
    ] {
        if let Some(blk) = body {
            let id = b.new_body(
                insts_of(&|k| k == InstanceKind::Root(kind)),
                None,
                hir.span(blk.id),
            );
            b.walk_block(blk, id);
        }
    }
    for (i, f) in hir.fns.iter().enumerate() {
        let fid = FnId(i as u32);
        let insts = insts_of(&|k| k == InstanceKind::Fn(fid));
        let uncalled = if typed.is_some() && insts.is_empty() {
            Some(fid)
        } else {
            None
        };
        let id = b.new_body(insts, uncalled, hir.span(f.id));
        for p in &f.params {
            if let Some(d) = &p.default {
                b.walk_expr(d, id);
            }
        }
        b.walk_block(&f.body, id);
    }
    for (i, tc) in hir.testcases.iter().enumerate() {
        let tid = TcId(i as u32);
        let id = b.new_body(
            insts_of(&|k| k == InstanceKind::Testcases(tid)),
            None,
            hir.span(tc.body.id),
        );
        b.walk_block(&tc.body, id);
    }
    for c in &hir.consts {
        b.walk_expr(&c.value, top);
    }
    // 型注釈の中の構造体・列挙型の名前
    let names: HashMap<Sym, SymbolId> = hir
        .structs
        .iter()
        .map(|s| (s.name, s.sym))
        .chain(hir.enums.iter().map(|e| (e.name, e.sym)))
        .collect();
    let mut tn = std::mem::take(&mut b.side.type_names);
    tn.append(&mut b.side.impl_targets);
    for (sp, name) in tn {
        if let Some(s) = names.get(&name) {
            b.push(sp, Target::Sym(*s), Role::Read);
        }
    }
    // nonlocal / global の宣言
    for (sp, name, global, fnode) in std::mem::take(&mut b.side.scope_decls) {
        if let Some(s) = scope_target(hir, name, global, fnode) {
            b.push(sp, Target::Sym(s), Role::Scope);
        }
    }
    // 同じ位置の行をまとめる
    let mut merged: BTreeMap<(u32, u32), (BTreeSet<Target>, Role)> = BTreeMap::new();
    for o in b.occs {
        let e = merged
            .entry((o.span.lo, o.span.hi))
            .or_insert_with(|| (BTreeSet::new(), o.role));
        e.0.extend(o.targets);
        e.1 = e.1.max(o.role);
    }
    let occs: Vec<Occ> = merged
        .into_iter()
        .map(|((lo, hi), (ts, role))| Occ {
            span: Span::new(lo, hi),
            targets: ts.into_iter().collect(),
            role,
        })
        .collect();
    let mut nodes = b.nodes;
    nodes.retain(|n| n.span.hi > n.span.lo);
    nodes.sort_by_key(|n| (n.span.lo, std::cmp::Reverse(n.span.hi), n.id));
    nodes.dedup_by_key(|n| (n.span, n.id));
    // シンボルの型
    let mut sym_types: HashMap<SymbolId, Vec<(Option<InstanceId>, Ty)>> = HashMap::new();
    if let Some(t) = typed {
        for ((inst, sym), ty) in &t.sym_types {
            sym_types
                .entry(*sym)
                .or_default()
                .push((Some(*inst), ty.clone()));
        }
        for (sym, ty) in &t.global_types {
            sym_types.entry(*sym).or_default().push((None, ty.clone()));
        }
        for v in sym_types.values_mut() {
            v.sort_by_key(|(i, _)| *i);
        }
    }
    let mut defs = BTreeMap::new();
    for o in &occs {
        if o.role == Role::Def {
            for t in &o.targets {
                defs.entry(t.clone()).or_insert(o.span);
            }
        }
    }
    Some(Index {
        defs,
        method_recv: b.method_recv,
        field_base: b.field_base,
        occs,
        nodes,
        bodies: b.bodies,
        sym_types,
        reached: snap.reached(),
    })
}

/// `nonlocal x` / `global x` の指す変数。
fn scope_target(hir: &Hir, name: Sym, global: bool, fnode: Option<NodeId>) -> Option<SymbolId> {
    let find = |pred: &dyn Fn(&Symbol) -> bool| {
        hir.symbols
            .iter()
            .position(|s| s.name == name && pred(s))
            .map(|i| SymbolId(i as u32))
    };
    if global {
        return find(&|s| matches!(s.kind, SymbolKind::TopVar { .. }));
    }
    // 外側の関数を内側から順に探す
    let cur = hir.fns.iter().position(|f| Some(f.id) == fnode)?;
    let mut owner = hir.fns[cur].parent;
    while let Some(Owner::Fn(f)) = owner {
        if let Some(s) = find(&|s| s.owner == Owner::Fn(f) && !matches!(s.kind, SymbolKind::Fn(_)))
        {
            return Some(s);
        }
        owner = hir.func(f).parent;
    }
    None
}
