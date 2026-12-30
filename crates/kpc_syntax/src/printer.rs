//! AST をソースに戻す印字器（字句・構文 11.1 の往復テスト用）。
//!
//! 構文解析が作った AST は `Paren` を残しているので、優先順位のための括弧を足さずに
//! そのまま書けば同じ AST に読み戻せる。`full_parens` なら演算子の式をすべて括弧で囲む
//! （優先順位のテスト用。読み戻すと `Paren` が増えるので、`Paren` を外して比べる）。

use crate::ast::*;
use kpc_base::{Interner, StrTable};

pub struct Printer<'a> {
    interner: &'a Interner,
    strs: &'a StrTable,
    full_parens: bool,
    out: String,
    indent: usize,
    /// f 文字列の埋め込み式の中（改行を使わずに 1 行で書く）。
    inline: bool,
}

pub fn print_ast(ast: &Ast, interner: &Interner, strs: &StrTable, full_parens: bool) -> String {
    let mut p = Printer {
        interner,
        strs,
        full_parens,
        out: String::new(),
        indent: 0,
        inline: false,
    };
    for it in &ast.items {
        p.item(it);
        p.out.push('\n');
    }
    p.out
}

impl Printer<'_> {
    fn w(&mut self, s: &str) {
        self.out.push_str(s);
    }

    fn name(&mut self, i: &Ident) {
        let s = self.interner.resolve(i.sym).to_string();
        self.w(&s);
    }

    fn nl(&mut self) {
        self.out.push('\n');
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
    }

    fn sep_list<T>(&mut self, xs: &[T], sep: &str, mut f: impl FnMut(&mut Self, &T)) {
        for (i, x) in xs.iter().enumerate() {
            if i > 0 {
                self.w(sep);
            }
            f(self, x);
        }
    }

    fn item(&mut self, it: &Item) {
        match &it.kind {
            ItemKind::Setting(Setting::Mod(e)) => {
                self.w("mod ");
                self.expr(e);
            }
            ItemKind::Setting(Setting::Attr { name, value }) => {
                self.w("@");
                self.name(name);
                if let Some(v) = value {
                    self.w(" ");
                    match v {
                        Lit::Int(x) => self.w(&x.to_string()),
                        Lit::Float(s) => {
                            let s = self.interner.resolve(*s).to_string();
                            self.w(&s)
                        }
                        Lit::Str(s) => self.str_lit(*s),
                    }
                }
            }
            ItemKind::Fn(f) => self.fn_decl(f),
            ItemKind::Struct {
                name,
                params,
                fields,
            } => {
                self.w("struct ");
                self.name(name);
                self.type_params(params);
                self.w(" {");
                self.indent += 1;
                for f in fields {
                    self.nl();
                    self.name(&f.name);
                    self.w(": ");
                    self.ty(&f.ty);
                }
                self.indent -= 1;
                self.nl();
                self.w("}");
            }
            ItemKind::Enum { name, variants } => {
                self.w("enum ");
                self.name(name);
                self.w(" {");
                self.indent += 1;
                for v in variants {
                    self.nl();
                    self.name(v);
                }
                self.indent -= 1;
                self.nl();
                self.w("}");
            }
            ItemKind::Impl {
                target,
                params,
                methods,
            } => {
                self.w("impl ");
                self.name(target);
                self.type_params(params);
                self.w(" {");
                self.indent += 1;
                for m in methods {
                    self.nl();
                    self.fn_decl(m);
                }
                self.indent -= 1;
                self.nl();
                self.w("}");
            }
            ItemKind::Const { name, ty, value } => {
                self.w("const ");
                self.name(name);
                if let Some(t) = ty {
                    self.w(": ");
                    self.ty(t);
                }
                self.w(" = ");
                self.expr(value);
            }
            ItemKind::Testcases { count, body } => {
                self.w("testcases");
                if let Some(c) = count {
                    self.w("(");
                    self.expr(c);
                    self.w(")");
                }
                self.w(" ");
                self.block(body);
            }
            ItemKind::Sample { input, output } => {
                self.w("sample ");
                self.str_lit(*input);
                self.w(" -> ");
                self.str_lit(*output);
            }
            ItemKind::Gen(b) => {
                self.w("gen ");
                self.block(b);
            }
            ItemKind::Brute(b) => {
                self.w("brute ");
                self.block(b);
            }
            ItemKind::Stmt(s) => self.stmt(s),
        }
    }

    fn fn_decl(&mut self, f: &FnDecl) {
        match &f.memo {
            None => {}
            Some(Memo::Hash) => self.w("memo "),
            Some(Memo::Array(es)) => {
                self.w("memo[");
                self.sep_list(es, ", ", |p, e| p.expr(e));
                self.w("] ");
            }
        }
        self.w("fn ");
        match &f.name {
            FnName::Ident(i) => self.name(i),
            FnName::Op(op) => self.w(op.as_str()),
        }
        self.w("(");
        self.sep_list(&f.params, ", ", |p, x| p.param(x));
        self.w(")");
        if let Some(t) = &f.ret {
            self.w(" -> ");
            self.ty(t);
        }
        self.w(" ");
        self.block(&f.body);
    }

    fn param(&mut self, p: &Param) {
        match &p.kind {
            ParamKind::SelfParam { by_ref } => {
                if *by_ref {
                    self.w("ref ");
                }
                self.w("self");
            }
            ParamKind::Named {
                mode,
                name,
                ty,
                default,
            } => {
                match mode {
                    PassMode::Plain => {}
                    PassMode::Mut => self.w("mut "),
                    PassMode::Ref => self.w("ref "),
                }
                self.name(name);
                if let Some(t) = ty {
                    self.w(": ");
                    self.ty(t);
                }
                if let Some(d) = default {
                    self.w(" = ");
                    self.expr(d);
                }
            }
        }
    }

    fn block(&mut self, b: &Block) {
        if self.inline {
            self.w("{ ");
            let n = b.stmts.len();
            for (i, s) in b.stmts.iter().enumerate() {
                if i > 0 {
                    self.w("; ");
                }
                self.stmt_inner(s, false);
                let last = i + 1 == n;
                if last && b.tail.is_none() && matches!(s.kind, StmtKind::Expr { semi: true, .. }) {
                    self.w(";");
                }
            }
            if let Some(t) = &b.tail {
                if n > 0 {
                    self.w("; ");
                }
                self.expr(t);
            }
            self.w(" }");
            return;
        }
        self.w("{");
        self.indent += 1;
        for s in &b.stmts {
            self.nl();
            self.stmt(s);
        }
        if let Some(t) = &b.tail {
            self.nl();
            self.expr(t);
        }
        self.indent -= 1;
        self.nl();
        self.w("}");
    }

    fn stmt(&mut self, s: &Stmt) {
        self.stmt_inner(s, true);
    }

    fn stmt_inner(&mut self, s: &Stmt, write_semi: bool) {
        match &s.kind {
            StmtKind::Let { name, ty, value } => {
                self.w("let ");
                self.name(name);
                if let Some(t) = ty {
                    self.w(": ");
                    self.ty(t);
                }
                self.w(" = ");
                self.expr(value);
            }
            StmtKind::LetMany { lhs, ty, rhs } => {
                self.w("let ");
                self.sep_list(lhs, ", ", |p, x| p.place(x));
                if let Some(t) = ty {
                    self.w(": ");
                    self.ty(t);
                }
                self.w(" = ");
                self.sep_list(rhs, ", ", |p, x| p.expr(x));
            }
            StmtKind::Assign { lhs, rhs } => {
                self.sep_list(lhs, ", ", |p, x| p.place(x));
                self.w(" = ");
                self.sep_list(rhs, ", ", |p, x| p.expr(x));
            }
            StmtKind::AnnotAssign { name, ty, value } => {
                self.name(name);
                self.w(": ");
                self.ty(ty);
                self.w(" = ");
                self.expr(value);
            }
            StmtKind::Compound { op, lhs, rhs } => {
                self.place(lhs);
                self.w(" ");
                self.w(op.as_str());
                self.w(" ");
                self.expr(rhs);
            }
            StmtKind::Read(items) => {
                self.w("read ");
                self.sep_list(items, ", ", |p, it| {
                    p.name(&it.name);
                    p.w(": ");
                    p.read_ty(&it.ty);
                });
            }
            StmtKind::Nonlocal(ns) => {
                self.w("nonlocal ");
                self.sep_list(ns, ", ", |p, n| p.name(n));
            }
            StmtKind::Global(ns) => {
                self.w("global ");
                self.sep_list(ns, ", ", |p, n| p.name(n));
            }
            StmtKind::Watch(items) => {
                self.w("watch ");
                self.sep_list(items, ", ", |p, it| {
                    // 最初の項目の前に括弧があると、関数の呼び出しに読まれる
                    if let ExprKind::Name(n) = &it.var.kind {
                        p.name(n);
                    }
                    if let Some(v) = &it.view {
                        p.w(" as ");
                        p.name(v);
                    }
                });
            }
            StmtKind::Fn(f) => self.fn_decl(f),
            StmtKind::Expr { expr, semi } => {
                self.expr(expr);
                if *semi && write_semi {
                    self.w(";");
                }
            }
        }
    }

    fn place(&mut self, p: &Place) {
        match &p.kind {
            PlaceKind::Name(n) => self.name(n),
            PlaceKind::Index { base, index } => {
                self.expr(base);
                self.w("[");
                self.expr(index);
                self.w("]");
            }
            PlaceKind::Field { base, name } => {
                self.expr(base);
                self.w(".");
                self.name(name);
            }
            PlaceKind::TupleIndex { base, index } => {
                self.member_base(base);
                self.w(".");
                self.w(&index.to_string());
            }
            PlaceKind::Tuple(ps) => {
                self.w("(");
                self.sep_list(ps, ", ", |p, x| p.place(x));
                self.w(")");
            }
            PlaceKind::Wild => self.w("_"),
            PlaceKind::Error => self.w("<error>"),
        }
    }

    /// `.0` の前の式。整数リテラルの直後の `.0` は小数点として読まれるので空白を挟む。
    fn member_base(&mut self, base: &Expr) {
        self.expr(base);
        if matches!(base.kind, ExprKind::Int(_)) {
            self.w(" ");
        }
    }

    fn args(&mut self, args: &[Arg]) {
        self.w("(");
        self.sep_list(args, ", ", |p, a| {
            if let Some(n) = &a.name {
                p.name(n);
                p.w(" = ");
            }
            p.expr(&a.value);
        });
        self.w(")");
    }

    fn const_arg(&mut self, a: &ConstArg) {
        match a {
            ConstArg::Int(v) => self.w(&v.to_string()),
            ConstArg::Name(n) => self.name(n),
        }
    }

    fn label(&mut self, l: &Option<Ident>) {
        if let Some(l) = l {
            self.w("'");
            self.name(l);
            self.w(": ");
        }
    }

    fn str_lit(&mut self, id: kpc_base::StrId) {
        let bytes = self.strs.get(id).to_vec();
        self.w("\"");
        self.escaped(&bytes, false);
        self.w("\"");
    }

    /// 文字列の中身を書く。`fstr` なら `{`・`}` を二重にする。
    fn escaped(&mut self, bytes: &[u8], fstr: bool) {
        for chunk in bytes.utf8_chunks() {
            for c in chunk.valid().chars() {
                match c {
                    '\n' => self.w("\\n"),
                    '\t' => self.w("\\t"),
                    '\r' => self.w("\\r"),
                    '\\' => self.w("\\\\"),
                    '"' => self.w("\\\""),
                    '\0' => self.w("\\0"),
                    '{' if fstr => self.w("{{"),
                    '}' if fstr => self.w("}}"),
                    c => self.out.push(c),
                }
            }
            for _ in chunk.invalid() {
                self.out.push('\u{FFFD}');
            }
        }
    }

    fn expr(&mut self, e: &Expr) {
        let wrap = self.full_parens
            && matches!(
                e.kind,
                ExprKind::Unary { .. }
                    | ExprKind::Binary { .. }
                    | ExprKind::ChainCompare { .. }
                    | ExprKind::Range { .. }
            );
        if wrap {
            self.w("(");
        }
        self.expr_inner(e);
        if wrap {
            self.w(")");
        }
    }

    fn expr_inner(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Int(v) => self.w(&v.to_string()),
            ExprKind::Float(s) => {
                let s = self.interner.resolve(*s).to_string();
                self.w(&s);
            }
            ExprKind::Char(c) => {
                let s = char_lit(*c);
                self.w(&s);
            }
            ExprKind::Str(s) => self.str_lit(*s),
            ExprKind::Bool(b) => self.w(if *b { "true" } else { "false" }),
            ExprKind::FStr(parts) => {
                self.w("f\"");
                for part in parts {
                    match part {
                        FStrPart::Text(s) => {
                            let bytes = self.strs.get(*s).to_vec();
                            self.escaped(&bytes, true);
                        }
                        FStrPart::Expr(x, spec) => {
                            let saved = std::mem::replace(&mut self.inline, true);
                            let start = self.out.len();
                            self.w("{");
                            self.expr(x);
                            if let Some(s) = spec {
                                self.w(&s.to_string());
                            }
                            self.w("}");
                            // `{{`・`}}` と読まれないよう、波括弧の内側の波括弧の前後に空白を挟む。
                            let body = self.out[start + 1..self.out.len() - 1].to_string();
                            if body.starts_with('{') || body.ends_with('}') {
                                self.out.truncate(start);
                                self.w("{ ");
                                self.w(&body);
                                self.w(" }");
                            }
                            self.inline = saved;
                        }
                    }
                }
                self.w("\"");
            }
            ExprKind::Name(n) => self.name(n),
            ExprKind::SelfValue => self.w("self"),
            ExprKind::Underscore => self.w("_"),
            ExprKind::Path { head, segs } => {
                match head {
                    PathHead::Name(n) => self.name(n),
                    PathHead::Modint { name, arg } => {
                        self.w(name.as_str());
                        if let Some(a) = arg {
                            self.w("<");
                            self.const_arg(a);
                            self.w(">");
                        }
                    }
                }
                for s in segs {
                    self.w("::");
                    self.name(s);
                }
            }
            ExprKind::TypeName { name, arg } => {
                self.w(name.as_str());
                if let Some(a) = arg {
                    self.w("<");
                    self.const_arg(a);
                    self.w(">");
                }
            }
            ExprKind::Unary { op, expr } => {
                self.w(match op {
                    UnOp::Neg => "-",
                    UnOp::Not => "!",
                    UnOp::BitNot => "~",
                });
                self.expr(expr);
            }
            ExprKind::Binary { op, lhs, rhs } => {
                self.expr(lhs);
                self.w(" ");
                self.w(op.as_str());
                self.w(" ");
                self.expr(rhs);
            }
            ExprKind::ChainCompare { terms, ops } => {
                self.expr(&terms[0]);
                for (op, t) in ops.iter().zip(&terms[1..]) {
                    self.w(" ");
                    self.w(op.as_str());
                    self.w(" ");
                    self.expr(t);
                }
            }
            ExprKind::Range { lo, hi, inclusive } => {
                self.expr(lo);
                self.w(if *inclusive { "..=" } else { ".." });
                self.expr(hi);
            }
            ExprKind::FromEnd(x) => {
                self.w("^");
                self.expr(x);
            }
            ExprKind::Index { base, index } => {
                self.expr(base);
                self.w("[");
                self.expr(index);
                self.w("]");
            }
            ExprKind::Slice {
                base,
                lo,
                hi,
                inclusive,
            } => {
                self.expr(base);
                self.w("[");
                if let Some(lo) = lo {
                    self.expr(lo);
                }
                self.w(if *inclusive { "..=" } else { ".." });
                if let Some(hi) = hi {
                    self.expr(hi);
                }
                self.w("]");
            }
            ExprKind::Field { base, name } => {
                self.expr(base);
                self.w(".");
                self.name(name);
            }
            ExprKind::TupleIndex { base, index } => {
                self.member_base(base);
                self.w(".");
                self.w(&index.to_string());
            }
            ExprKind::MethodCall { recv, name, args } => {
                self.expr(recv);
                self.w(".");
                self.name(name);
                self.args(args);
            }
            ExprKind::Call { callee, args } => {
                self.expr(callee);
                self.args(args);
            }
            ExprKind::Paren(x) => {
                self.w("(");
                self.expr(x);
                self.w(")");
            }
            ExprKind::Tuple(es) => {
                self.w("(");
                self.sep_list(es, ", ", |p, x| p.expr(x));
                self.w(")");
            }
            ExprKind::Array(es) => {
                self.w("[");
                self.sep_list(es, ", ", |p, x| p.expr(x));
                self.w("]");
            }
            ExprKind::Repeat { elem, count } => {
                self.w("[");
                self.expr(elem);
                self.w("; ");
                self.expr(count);
                self.w("]");
            }
            ExprKind::Comprehension {
                elem,
                clauses,
                bare,
            } => {
                self.w(if *bare { "" } else { "[" });
                self.expr(elem);
                for c in clauses {
                    self.w(" for ");
                    self.for_pat(&c.pat);
                    self.w(" in ");
                    self.expr(&c.iter);
                    for cond in &c.conds {
                        self.w(" if ");
                        self.expr(cond);
                    }
                }
                self.w(if *bare { "" } else { "]" });
            }
            ExprKind::Collection { kind, args, elems } => {
                self.w(kind.as_str());
                self.type_args(args);
                self.w("[");
                self.sep_list(elems, ", ", |p, x| p.expr(x));
                self.w("]");
            }
            ExprKind::MapLit {
                kind,
                args,
                entries,
            } => {
                self.w(kind.as_str());
                self.type_args(args);
                self.w("[");
                self.sep_list(entries, ", ", |p, (k, v)| {
                    p.expr(k);
                    p.w(": ");
                    p.expr(v);
                });
                self.w("]");
            }
            ExprKind::StructLit { name, fields } => {
                self.name(name);
                self.w(" { ");
                self.sep_list(fields, ", ", |p, (n, v)| {
                    p.name(n);
                    p.w(": ");
                    p.expr(v);
                });
                self.w(" }");
            }
            ExprKind::Closure { params, body } => {
                if params.is_empty() {
                    self.w("||");
                } else {
                    self.w("|");
                    self.sep_list(params, ", ", |p, x| {
                        p.for_pat(&x.pat);
                        if let Some(t) = &x.ty {
                            p.w(": ");
                            p.ty(t);
                        }
                    });
                    self.w("|");
                }
                self.w(" ");
                self.expr(body);
            }
            ExprKind::If { cond, then, els } => {
                self.w("if ");
                self.expr(cond);
                self.w(" ");
                self.block(then);
                if let Some(e) = els {
                    self.w(" else ");
                    match &e.kind {
                        ExprKind::Block(b) => self.block(b),
                        _ => self.expr(e),
                    }
                }
            }
            ExprKind::Match { scrut, arms } => {
                self.w("match ");
                self.expr(scrut);
                self.w(" {");
                if self.inline {
                    self.w(" ");
                }
                self.indent += 1;
                for (i, a) in arms.iter().enumerate() {
                    if self.inline {
                        if i > 0 {
                            self.w(", ");
                        }
                    } else {
                        self.nl();
                    }
                    self.pat(&a.pat);
                    if let Some(g) = &a.guard {
                        self.w(" if ");
                        self.expr(g);
                    }
                    self.w(" => ");
                    match &a.body {
                        ArmBody::Expr(x) => self.expr(x),
                        ArmBody::Assign { lhs, rhs } => {
                            self.place(lhs);
                            self.w(" = ");
                            self.expr(rhs);
                        }
                        ArmBody::Compound { op, lhs, rhs } => {
                            self.place(lhs);
                            self.w(" ");
                            self.w(op.as_str());
                            self.w(" ");
                            self.expr(rhs);
                        }
                    }
                }
                self.indent -= 1;
                if self.inline {
                    self.w(" }");
                } else {
                    self.nl();
                    self.w("}");
                }
            }
            ExprKind::Block(b) => self.block(b),
            ExprKind::Loop { label, body } => {
                self.label(label);
                self.w("loop ");
                self.block(body);
            }
            ExprKind::While { label, cond, body } => {
                self.label(label);
                self.w("while ");
                self.expr(cond);
                self.w(" ");
                self.block(body);
            }
            ExprKind::For {
                label,
                pat,
                iter,
                body,
            } => {
                self.label(label);
                self.w("for ");
                self.for_pat(pat);
                self.w(" in ");
                self.expr(iter);
                self.w(" ");
                self.block(body);
            }
            ExprKind::Break { label, value } => {
                self.w("break");
                if let Some(l) = label {
                    self.w(" '");
                    self.name(l);
                }
                if let Some(v) = value {
                    self.w(" ");
                    self.expr(v);
                }
            }
            ExprKind::Continue { label } => {
                self.w("continue");
                if let Some(l) = label {
                    self.w(" '");
                    self.name(l);
                }
            }
            ExprKind::Return(v) => {
                self.w("return");
                if let Some(v) = v {
                    self.w(" ");
                    self.expr(v);
                }
            }
            ExprKind::Error => self.w("<error>"),
        }
    }

    fn type_args(&mut self, args: &[TypeExpr]) {
        if !args.is_empty() {
            self.w("<");
            self.sep_list(args, ", ", |p, t| p.ty(t));
            self.w(">");
        }
    }

    fn ty(&mut self, t: &TypeExpr) {
        match &t.kind {
            TypeExprKind::Prim(p) => self.w(p.as_str()),
            TypeExprKind::Mint(a) | TypeExprKind::Dmint(a) => {
                self.w(if matches!(t.kind, TypeExprKind::Mint(_)) {
                    "mint"
                } else {
                    "dmint"
                });
                if let Some(a) = a {
                    self.w("<");
                    self.const_arg(a);
                    self.w(">");
                }
            }
            TypeExprKind::Vec(x) => {
                self.w("[");
                self.ty(x);
                self.w("]");
            }
            TypeExprKind::Tuple(ts) => {
                self.w("(");
                self.sep_list(ts, ", ", |p, t| p.ty(t));
                self.w(")");
            }
            TypeExprKind::Coll { kind, args } => {
                self.w(kind.as_str());
                self.type_args(args);
            }
            TypeExprKind::Named(n) => self.name(n),
            TypeExprKind::App { name, args } => {
                self.name(name);
                self.type_args(args);
            }
            TypeExprKind::Error => self.w("<error>"),
        }
    }

    fn type_params(&mut self, ps: &[Ident]) {
        if !ps.is_empty() {
            self.w("<");
            self.sep_list(ps, ", ", |p, n| p.name(n));
            self.w(">");
        }
    }

    fn read_ty(&mut self, t: &ReadType) {
        match &t.kind {
            ReadTypeKind::Prim(p) => self.w(p.as_str()),
            ReadTypeKind::Mint(a) | ReadTypeKind::Dmint(a) => {
                self.w(if matches!(t.kind, ReadTypeKind::Mint(_)) {
                    "mint"
                } else {
                    "dmint"
                });
                if let Some(a) = a {
                    self.w("<");
                    self.const_arg(a);
                    self.w(">");
                }
            }
            ReadTypeKind::Tuple(ts) => {
                self.w("(");
                self.sep_list(ts, ", ", |p, t| p.read_ty(t));
                self.w(")");
            }
            ReadTypeKind::Array { elem, len } => {
                self.w("[");
                self.read_ty(elem);
                match len {
                    ReadLen::Expr(e) => {
                        self.w("; ");
                        self.expr(e);
                    }
                    ReadLen::ToEof => self.w("; *"),
                    ReadLen::Prefixed => {}
                }
                self.w("]");
            }
            ReadTypeKind::Error => self.w("<error>"),
        }
    }

    fn pat(&mut self, p: &Pat) {
        let range_lit = |r: &RangeLit| match r {
            RangeLit::Int(v) => v.to_string(),
            RangeLit::Char(c) => char_lit(*c),
        };
        match &p.kind {
            PatKind::Int(v) => self.w(&v.to_string()),
            PatKind::Char(c) => self.w(&char_lit(*c)),
            PatKind::Str(s) => self.str_lit(*s),
            PatKind::Bool(b) => self.w(if *b { "true" } else { "false" }),
            PatKind::Range { lo, hi, inclusive } => {
                let s = format!(
                    "{}{}{}",
                    range_lit(lo),
                    if *inclusive { "..=" } else { ".." },
                    range_lit(hi)
                );
                self.w(&s);
            }
            PatKind::Tuple(ps) => {
                self.w("(");
                self.sep_list(ps, ", ", |pr, x| pr.pat(x));
                self.w(")");
            }
            PatKind::Variant { enum_name, variant } => {
                self.name(enum_name);
                self.w("::");
                self.name(variant);
            }
            PatKind::Name(n) => self.name(n),
            PatKind::Wild => self.w("_"),
            PatKind::Or(ps) => self.sep_list(ps, " | ", |pr, x| pr.pat(x)),
            PatKind::Error => self.w("<error>"),
        }
    }

    fn for_pat(&mut self, p: &ForPat) {
        match p {
            ForPat::Name { name, mutable } => {
                if *mutable {
                    self.w("mut ");
                }
                self.name(name);
            }
            ForPat::Wild(_) => self.w("_"),
            ForPat::Tuple(_, ps) => {
                self.w("(");
                self.sep_list(ps, ", ", |pr, x| pr.for_pat(x));
                self.w(")");
            }
            ForPat::Error(_) => self.w("<error>"),
        }
    }
}

fn char_lit(c: u8) -> String {
    match c {
        b'\n' => "'\\n'".into(),
        b'\t' => "'\\t'".into(),
        b'\r' => "'\\r'".into(),
        b'\\' => "'\\\\'".into(),
        b'\'' => "'\\''".into(),
        0 => "'\\0'".into(),
        c => format!("'{}'", c as char),
    }
}
