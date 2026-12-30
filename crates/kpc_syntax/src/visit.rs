//! AST を読むだけでたどる Visitor。既定の実装はすべての子をソースの順にたどる。

use crate::ast::*;

pub trait Visitor: Sized {
    /// NodeId を持つノードに来るたびに呼ばれる。
    fn visit_id(&mut self, _id: NodeId) {}

    fn visit_ident(&mut self, ident: &Ident) {
        self.visit_id(ident.id);
    }
    fn visit_item(&mut self, item: &Item) {
        walk_item(self, item);
    }
    fn visit_fn(&mut self, f: &FnDecl) {
        walk_fn(self, f);
    }
    fn visit_block(&mut self, b: &Block) {
        walk_block(self, b);
    }
    fn visit_stmt(&mut self, s: &Stmt) {
        walk_stmt(self, s);
    }
    fn visit_place(&mut self, p: &Place) {
        walk_place(self, p);
    }
    fn visit_expr(&mut self, e: &Expr) {
        walk_expr(self, e);
    }
    fn visit_type(&mut self, t: &TypeExpr) {
        walk_type(self, t);
    }
    fn visit_read_type(&mut self, t: &ReadType) {
        walk_read_type(self, t);
    }
    fn visit_pat(&mut self, p: &Pat) {
        walk_pat(self, p);
    }
    fn visit_for_pat(&mut self, p: &ForPat) {
        walk_for_pat(self, p);
    }
}

pub fn walk_ast<V: Visitor>(v: &mut V, ast: &Ast) {
    for item in &ast.items {
        v.visit_item(item);
    }
}

fn walk_const_arg<V: Visitor>(v: &mut V, a: &Option<ConstArg>) {
    if let Some(ConstArg::Name(n)) = a {
        v.visit_ident(n);
    }
}

pub fn walk_item<V: Visitor>(v: &mut V, item: &Item) {
    v.visit_id(item.id);
    walk_item_kind(v, &item.kind);
}

pub fn walk_item_kind<V: Visitor>(v: &mut V, kind: &ItemKind) {
    match kind {
        ItemKind::Setting(Setting::Mod(e)) => v.visit_expr(e),
        ItemKind::Setting(Setting::Attr { name, .. }) => v.visit_ident(name),
        ItemKind::Fn(f) => v.visit_fn(f),
        ItemKind::Struct {
            name,
            params,
            fields,
        } => {
            v.visit_ident(name);
            for p in params {
                v.visit_ident(p);
            }
            for f in fields {
                v.visit_id(f.id);
                v.visit_ident(&f.name);
                v.visit_type(&f.ty);
            }
        }
        ItemKind::Enum { name, variants } => {
            v.visit_ident(name);
            for x in variants {
                v.visit_ident(x);
            }
        }
        ItemKind::Impl {
            target,
            params,
            methods,
        } => {
            v.visit_ident(target);
            for p in params {
                v.visit_ident(p);
            }
            for m in methods {
                v.visit_fn(m);
            }
        }
        ItemKind::Const { name, ty, value } => {
            v.visit_ident(name);
            if let Some(t) = ty {
                v.visit_type(t);
            }
            v.visit_expr(value);
        }
        ItemKind::Testcases { count, body } => {
            if let Some(c) = count {
                v.visit_expr(c);
            }
            v.visit_block(body);
        }
        ItemKind::Sample { .. } => {}
        ItemKind::Gen(b) | ItemKind::Brute(b) => v.visit_block(b),
        ItemKind::Stmt(s) => v.visit_stmt(s),
    }
}

pub fn walk_fn<V: Visitor>(v: &mut V, f: &FnDecl) {
    v.visit_id(f.id);
    if let Some(Memo::Array(es)) = &f.memo {
        for e in es {
            v.visit_expr(e);
        }
    }
    if let FnName::Ident(n) = &f.name {
        v.visit_ident(n);
    }
    for p in &f.params {
        v.visit_id(p.id);
        if let ParamKind::Named {
            name, ty, default, ..
        } = &p.kind
        {
            v.visit_ident(name);
            if let Some(t) = ty {
                v.visit_type(t);
            }
            if let Some(d) = default {
                v.visit_expr(d);
            }
        }
    }
    if let Some(t) = &f.ret {
        v.visit_type(t);
    }
    v.visit_block(&f.body);
}

pub fn walk_block<V: Visitor>(v: &mut V, b: &Block) {
    v.visit_id(b.id);
    for s in &b.stmts {
        v.visit_stmt(s);
    }
    if let Some(t) = &b.tail {
        v.visit_expr(t);
    }
}

pub fn walk_stmt<V: Visitor>(v: &mut V, s: &Stmt) {
    v.visit_id(s.id);
    walk_stmt_kind(v, &s.kind);
}

pub fn walk_stmt_kind<V: Visitor>(v: &mut V, kind: &StmtKind) {
    match kind {
        StmtKind::Let { name, ty, value } => {
            v.visit_ident(name);
            if let Some(t) = ty {
                v.visit_type(t);
            }
            v.visit_expr(value);
        }
        StmtKind::LetMany { lhs, ty, rhs } => {
            for p in lhs {
                v.visit_place(p);
            }
            if let Some(t) = ty {
                v.visit_type(t);
            }
            for e in rhs {
                v.visit_expr(e);
            }
        }
        StmtKind::Assign { lhs, rhs } => {
            for p in lhs {
                v.visit_place(p);
            }
            for e in rhs {
                v.visit_expr(e);
            }
        }
        StmtKind::AnnotAssign { name, ty, value } => {
            v.visit_ident(name);
            v.visit_type(ty);
            v.visit_expr(value);
        }
        StmtKind::Compound { lhs, rhs, .. } => {
            v.visit_place(lhs);
            v.visit_expr(rhs);
        }
        StmtKind::Read(items) => {
            for it in items {
                v.visit_id(it.id);
                v.visit_ident(&it.name);
                v.visit_read_type(&it.ty);
            }
        }
        StmtKind::Nonlocal(ns) | StmtKind::Global(ns) => {
            for n in ns {
                v.visit_ident(n);
            }
        }
        StmtKind::Watch(items) => {
            for it in items {
                v.visit_id(it.id);
                v.visit_expr(&it.var);
                if let Some(n) = &it.view {
                    v.visit_ident(n);
                }
            }
        }
        StmtKind::Fn(f) => v.visit_fn(f),
        StmtKind::Expr { expr, .. } => v.visit_expr(expr),
    }
}

pub fn walk_place<V: Visitor>(v: &mut V, p: &Place) {
    v.visit_id(p.id);
    match &p.kind {
        PlaceKind::Name(n) => v.visit_ident(n),
        PlaceKind::Index { base, index } => {
            v.visit_expr(base);
            v.visit_expr(index);
        }
        PlaceKind::Field { base, name } => {
            v.visit_expr(base);
            v.visit_ident(name);
        }
        PlaceKind::TupleIndex { base, .. } => v.visit_expr(base),
        PlaceKind::Tuple(ps) => {
            for p in ps {
                v.visit_place(p);
            }
        }
        PlaceKind::Wild | PlaceKind::Error => {}
    }
}

fn walk_args<V: Visitor>(v: &mut V, args: &[Arg]) {
    for a in args {
        v.visit_id(a.id);
        if let Some(n) = &a.name {
            v.visit_ident(n);
        }
        v.visit_expr(&a.value);
    }
}

pub fn walk_expr<V: Visitor>(v: &mut V, e: &Expr) {
    v.visit_id(e.id);
    match &e.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Char(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::SelfValue
        | ExprKind::Underscore
        | ExprKind::Error => {}
        ExprKind::FStr(parts) => {
            for p in parts {
                if let FStrPart::Expr(e, _) = p {
                    v.visit_expr(e);
                }
            }
        }
        ExprKind::Name(n) => v.visit_ident(n),
        ExprKind::Path { head, segs } => {
            match head {
                PathHead::Name(n) => v.visit_ident(n),
                PathHead::Modint { arg, .. } => walk_const_arg(v, arg),
            }
            for s in segs {
                v.visit_ident(s);
            }
        }
        ExprKind::TypeName { arg, .. } => walk_const_arg(v, arg),
        ExprKind::Unary { expr, .. } => v.visit_expr(expr),
        ExprKind::Binary { lhs, rhs, .. } => {
            v.visit_expr(lhs);
            v.visit_expr(rhs);
        }
        ExprKind::ChainCompare { terms, .. } => {
            for t in terms {
                v.visit_expr(t);
            }
        }
        ExprKind::Range { lo, hi, .. } => {
            v.visit_expr(lo);
            v.visit_expr(hi);
        }
        ExprKind::FromEnd(e) | ExprKind::Paren(e) => v.visit_expr(e),
        ExprKind::Index { base, index } => {
            v.visit_expr(base);
            v.visit_expr(index);
        }
        ExprKind::Slice { base, lo, hi, .. } => {
            v.visit_expr(base);
            if let Some(lo) = lo {
                v.visit_expr(lo);
            }
            if let Some(hi) = hi {
                v.visit_expr(hi);
            }
        }
        ExprKind::Field { base, name } => {
            v.visit_expr(base);
            v.visit_ident(name);
        }
        ExprKind::TupleIndex { base, .. } => v.visit_expr(base),
        ExprKind::MethodCall { recv, name, args } => {
            v.visit_expr(recv);
            v.visit_ident(name);
            walk_args(v, args);
        }
        ExprKind::Call { callee, args } => {
            v.visit_expr(callee);
            walk_args(v, args);
        }
        ExprKind::Tuple(es) | ExprKind::Array(es) => {
            for e in es {
                v.visit_expr(e);
            }
        }
        ExprKind::Repeat { elem, count } => {
            v.visit_expr(elem);
            v.visit_expr(count);
        }
        ExprKind::Comprehension { elem, clauses, .. } => {
            v.visit_expr(elem);
            for c in clauses {
                v.visit_id(c.id);
                v.visit_for_pat(&c.pat);
                v.visit_expr(&c.iter);
                for e in &c.conds {
                    v.visit_expr(e);
                }
            }
        }
        ExprKind::Collection { args, elems, .. } => {
            for t in args {
                v.visit_type(t);
            }
            for e in elems {
                v.visit_expr(e);
            }
        }
        ExprKind::MapLit { args, entries, .. } => {
            for t in args {
                v.visit_type(t);
            }
            for (k, x) in entries {
                v.visit_expr(k);
                v.visit_expr(x);
            }
        }
        ExprKind::StructLit { name, fields } => {
            v.visit_ident(name);
            for (n, e) in fields {
                v.visit_ident(n);
                v.visit_expr(e);
            }
        }
        ExprKind::Closure { params, body } => {
            for p in params {
                v.visit_id(p.id);
                v.visit_for_pat(&p.pat);
                if let Some(t) = &p.ty {
                    v.visit_type(t);
                }
            }
            v.visit_expr(body);
        }
        ExprKind::If { cond, then, els } => {
            v.visit_expr(cond);
            v.visit_block(then);
            if let Some(e) = els {
                v.visit_expr(e);
            }
        }
        ExprKind::Match { scrut, arms } => {
            v.visit_expr(scrut);
            for a in arms {
                v.visit_id(a.id);
                v.visit_pat(&a.pat);
                if let Some(g) = &a.guard {
                    v.visit_expr(g);
                }
                match &a.body {
                    ArmBody::Expr(e) => v.visit_expr(e),
                    ArmBody::Assign { lhs, rhs } | ArmBody::Compound { lhs, rhs, .. } => {
                        v.visit_place(lhs);
                        v.visit_expr(rhs);
                    }
                }
            }
        }
        ExprKind::Block(b) => v.visit_block(b),
        ExprKind::Loop { label, body } => {
            if let Some(l) = label {
                v.visit_ident(l);
            }
            v.visit_block(body);
        }
        ExprKind::While { label, cond, body } => {
            if let Some(l) = label {
                v.visit_ident(l);
            }
            v.visit_expr(cond);
            v.visit_block(body);
        }
        ExprKind::For {
            label,
            pat,
            iter,
            body,
        } => {
            if let Some(l) = label {
                v.visit_ident(l);
            }
            v.visit_for_pat(pat);
            v.visit_expr(iter);
            v.visit_block(body);
        }
        ExprKind::Break { label, value } => {
            if let Some(l) = label {
                v.visit_ident(l);
            }
            if let Some(x) = value {
                v.visit_expr(x);
            }
        }
        ExprKind::Continue { label } => {
            if let Some(l) = label {
                v.visit_ident(l);
            }
        }
        ExprKind::Return(x) => {
            if let Some(x) = x {
                v.visit_expr(x);
            }
        }
    }
}

pub fn walk_type<V: Visitor>(v: &mut V, t: &TypeExpr) {
    v.visit_id(t.id);
    match &t.kind {
        TypeExprKind::Prim(_) | TypeExprKind::Error => {}
        TypeExprKind::Mint(a) | TypeExprKind::Dmint(a) => walk_const_arg(v, a),
        TypeExprKind::Vec(t) => v.visit_type(t),
        TypeExprKind::Tuple(ts) | TypeExprKind::Coll { args: ts, .. } => {
            for t in ts {
                v.visit_type(t);
            }
        }
        TypeExprKind::Named(n) => v.visit_ident(n),
        TypeExprKind::App { name, args } => {
            v.visit_ident(name);
            for t in args {
                v.visit_type(t);
            }
        }
    }
}

pub fn walk_read_type<V: Visitor>(v: &mut V, t: &ReadType) {
    v.visit_id(t.id);
    match &t.kind {
        ReadTypeKind::Prim(_) | ReadTypeKind::Error => {}
        ReadTypeKind::Mint(a) | ReadTypeKind::Dmint(a) => walk_const_arg(v, a),
        ReadTypeKind::Tuple(ts) => {
            for t in ts {
                v.visit_read_type(t);
            }
        }
        ReadTypeKind::Array { elem, len } => {
            v.visit_read_type(elem);
            if let ReadLen::Expr(e) = len {
                v.visit_expr(e);
            }
        }
    }
}

pub fn walk_pat<V: Visitor>(v: &mut V, p: &Pat) {
    v.visit_id(p.id);
    match &p.kind {
        PatKind::Int(_)
        | PatKind::Char(_)
        | PatKind::Str(_)
        | PatKind::Bool(_)
        | PatKind::Range { .. }
        | PatKind::Wild
        | PatKind::Error => {}
        PatKind::Tuple(ps) | PatKind::Or(ps) => {
            for p in ps {
                v.visit_pat(p);
            }
        }
        PatKind::Variant { enum_name, variant } => {
            v.visit_ident(enum_name);
            v.visit_ident(variant);
        }
        PatKind::Name(n) => v.visit_ident(n),
    }
}

pub fn walk_for_pat<V: Visitor>(v: &mut V, p: &ForPat) {
    match p {
        ForPat::Name { name, .. } => v.visit_ident(name),
        ForPat::Wild(id) | ForPat::Error(id) => v.visit_id(*id),
        ForPat::Tuple(id, ps) => {
            v.visit_id(*id);
            for p in ps {
                v.visit_for_pat(p);
            }
        }
    }
}
