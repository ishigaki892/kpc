//! AST を S 式にする（スナップショットテスト用。字句・構文 11 章）。
//!
//! NodeId と位置は出さない。`strip_paren` なら `Paren` を外して出す（括弧をすべて明示した
//! 印字との比較に使う）。

use crate::ast::*;
use crate::token::quote_bytes;
use kpc_base::{Interner, StrTable};

pub struct SexprPrinter<'a> {
    pub interner: &'a Interner,
    pub strs: &'a StrTable,
    pub strip_paren: bool,
    /// 後ろに文が続く式文の `;` を区別しない（整形の確かめ用。値にも意味にも関わらない）。
    pub loose_semi: bool,
}

/// 最上位の項目を 1 行に 1 つずつ書く。
pub fn ast_to_sexpr(ast: &Ast, interner: &Interner, strs: &StrTable) -> String {
    let p = SexprPrinter {
        interner,
        strs,
        strip_paren: false,
        loose_semi: false,
    };
    p.items(&ast.items)
}

/// [`ast_to_sexpr`] と同じ。ただし文の間の `;` の有無を区別しない。
pub(crate) fn ast_to_sexpr_loose(ast: &Ast, interner: &Interner, strs: &StrTable) -> String {
    let p = SexprPrinter {
        interner,
        strs,
        strip_paren: false,
        loose_semi: true,
    };
    p.items(&ast.items)
}

impl SexprPrinter<'_> {
    pub fn items(&self, items: &[Item]) -> String {
        let mut out = String::new();
        for (i, it) in items.iter().enumerate() {
            match &it.kind {
                ItemKind::Stmt(s) => out.push_str(&self.stmt_at(s, i + 1 == items.len())),
                _ => out.push_str(&self.item(it)),
            }
            out.push('\n');
        }
        out
    }

    fn name(&self, i: &Ident) -> String {
        self.interner.resolve(i.sym).to_string()
    }

    fn list(&self, head: &str, parts: Vec<String>) -> String {
        let mut s = format!("({head}");
        for p in parts {
            s.push(' ');
            s.push_str(&p);
        }
        s.push(')');
        s
    }

    fn paren_list(&self, parts: Vec<String>) -> String {
        format!("({})", parts.join(" "))
    }

    pub fn item(&self, it: &Item) -> String {
        match &it.kind {
            ItemKind::Setting(Setting::Mod(e)) => self.list("setting mod", vec![self.expr(e)]),
            ItemKind::Setting(Setting::Attr { name, value }) => {
                let mut v = vec![format!("@{}", self.name(name))];
                if let Some(l) = value {
                    v.push(match l {
                        Lit::Int(x) => x.to_string(),
                        Lit::Float(s) => self.interner.resolve(*s).to_string(),
                        Lit::Str(s) => quote_bytes(self.strs.get(*s)),
                    });
                }
                self.list("setting", v)
            }
            ItemKind::Fn(f) => self.fn_decl(f),
            ItemKind::Struct {
                name,
                params,
                fields,
            } => {
                let mut v = vec![self.name(name)];
                v.extend(self.type_params(params));
                for f in fields {
                    v.push(self.paren_list(vec![self.name(&f.name), self.ty(&f.ty)]));
                }
                self.list("struct", v)
            }
            ItemKind::Enum { name, variants } => {
                let mut v = vec![self.name(name)];
                v.extend(variants.iter().map(|x| self.name(x)));
                self.list("enum", v)
            }
            ItemKind::Impl {
                target,
                params,
                methods,
            } => {
                let mut v = vec![self.name(target)];
                v.extend(self.type_params(params));
                v.extend(methods.iter().map(|m| self.fn_decl(m)));
                self.list("impl", v)
            }
            ItemKind::Const { name, ty, value } => {
                let mut v = vec![self.name(name)];
                if let Some(t) = ty {
                    v.push(format!(":ty {}", self.ty(t)));
                }
                v.push(self.expr(value));
                self.list("const", v)
            }
            ItemKind::Testcases { count, body } => {
                let mut v = Vec::new();
                if let Some(c) = count {
                    v.push(format!(":count {}", self.expr(c)));
                }
                v.push(self.block(body));
                self.list("testcases", v)
            }
            ItemKind::Sample { input, output } => self.list(
                "sample",
                vec![
                    quote_bytes(self.strs.get(*input)),
                    quote_bytes(self.strs.get(*output)),
                ],
            ),
            ItemKind::Gen(b) => self.list("gen", vec![self.block(b)]),
            ItemKind::Brute(b) => self.list("brute", vec![self.block(b)]),
            ItemKind::Stmt(s) => self.stmt(s),
        }
    }

    /// 定義の型引数 `(tparams T U)`。無ければ書かない。
    fn type_params(&self, ps: &[Ident]) -> Option<String> {
        (!ps.is_empty()).then(|| self.list("tparams", ps.iter().map(|p| self.name(p)).collect()))
    }

    fn fn_decl(&self, f: &FnDecl) -> String {
        let head = match &f.memo {
            None => "fn".to_string(),
            Some(Memo::Hash) => "memo-fn".to_string(),
            Some(Memo::Array(es)) => {
                let dims: Vec<String> = es.iter().map(|e| self.expr(e)).collect();
                format!("memo-fn [{}]", dims.join(" "))
            }
        };
        let name = match &f.name {
            FnName::Ident(i) => self.name(i),
            FnName::Op(op) => op.as_str().to_string(),
        };
        let params: Vec<String> = f.params.iter().map(|p| self.param(p)).collect();
        let mut v = vec![name, self.paren_list(params)];
        if let Some(t) = &f.ret {
            v.push(format!(":ret {}", self.ty(t)));
        }
        v.push(self.block(&f.body));
        self.list(&head, v)
    }

    fn param(&self, p: &Param) -> String {
        match &p.kind {
            ParamKind::SelfParam { by_ref: false } => "self".into(),
            ParamKind::SelfParam { by_ref: true } => "ref-self".into(),
            ParamKind::Named {
                mode,
                name,
                ty,
                default,
            } => {
                if *mode == PassMode::Plain && ty.is_none() && default.is_none() {
                    return self.name(name);
                }
                let mut v = vec![self.name(name)];
                match mode {
                    PassMode::Plain => {}
                    PassMode::Mut => v.push(":mut".into()),
                    PassMode::Ref => v.push(":ref".into()),
                }
                if let Some(t) = ty {
                    v.push(format!(":ty {}", self.ty(t)));
                }
                if let Some(d) = default {
                    v.push(format!(":default {}", self.expr(d)));
                }
                self.paren_list(v)
            }
        }
    }

    pub fn block(&self, b: &Block) -> String {
        let mut v: Vec<String> = b
            .stmts
            .iter()
            .enumerate()
            .map(|(i, s)| self.stmt_at(s, b.tail.is_none() && i + 1 == b.stmts.len()))
            .collect();
        if let Some(t) = &b.tail {
            v.push(format!(":tail {}", self.expr(t)));
        }
        self.list("block", v)
    }

    fn stmt_at(&self, s: &Stmt, last: bool) -> String {
        match &s.kind {
            StmtKind::Expr { expr, .. } if self.loose_semi && !last => {
                self.list("expr", vec![self.expr(expr)])
            }
            _ => self.stmt(s),
        }
    }

    pub fn stmt(&self, s: &Stmt) -> String {
        match &s.kind {
            StmtKind::Let { name, ty, value } => {
                let mut v = vec![self.name(name)];
                if let Some(t) = ty {
                    v.push(format!(":ty {}", self.ty(t)));
                }
                v.push(self.expr(value));
                self.list("let", v)
            }
            StmtKind::LetMany { lhs, ty, rhs } => {
                let mut v = vec![self.paren_list(lhs.iter().map(|p| self.place(p)).collect())];
                if let Some(t) = ty {
                    v.push(format!(":ty {}", self.ty(t)));
                }
                v.push(self.paren_list(rhs.iter().map(|e| self.expr(e)).collect()));
                self.list("let-many", v)
            }
            StmtKind::Assign { lhs, rhs } => {
                if lhs.len() == 1 && rhs.len() == 1 {
                    self.list("assign", vec![self.place(&lhs[0]), self.expr(&rhs[0])])
                } else {
                    self.list(
                        "assign",
                        vec![
                            self.paren_list(lhs.iter().map(|p| self.place(p)).collect()),
                            self.paren_list(rhs.iter().map(|e| self.expr(e)).collect()),
                        ],
                    )
                }
            }
            StmtKind::AnnotAssign { name, ty, value } => self.list(
                "annot-assign",
                vec![self.name(name), self.ty(ty), self.expr(value)],
            ),
            StmtKind::Compound { op, lhs, rhs } => self.list(
                "compound",
                vec![compound_name(*op), self.place(lhs), self.expr(rhs)],
            ),
            StmtKind::Read(items) => self.list(
                "read",
                items
                    .iter()
                    .map(|it| self.paren_list(vec![self.name(&it.name), self.read_ty(&it.ty)]))
                    .collect(),
            ),
            StmtKind::Nonlocal(ns) => {
                self.list("nonlocal", ns.iter().map(|n| self.name(n)).collect())
            }
            StmtKind::Global(ns) => self.list("global", ns.iter().map(|n| self.name(n)).collect()),
            StmtKind::Watch(items) => self.list(
                "watch",
                items
                    .iter()
                    .map(|it| {
                        let mut v = vec![self.expr(&it.var)];
                        v.extend(it.view.as_ref().map(|n| self.name(n)));
                        self.paren_list(v)
                    })
                    .collect(),
            ),
            StmtKind::Fn(f) => self.fn_decl(f),
            StmtKind::Expr { expr, semi } => {
                self.list(if *semi { "expr;" } else { "expr" }, vec![self.expr(expr)])
            }
        }
    }

    pub fn place(&self, p: &Place) -> String {
        match &p.kind {
            PlaceKind::Name(n) => self.name(n),
            PlaceKind::Index { base, index } => {
                self.list("index-place", vec![self.expr(base), self.expr(index)])
            }
            PlaceKind::Field { base, name } => {
                self.list("field-place", vec![self.expr(base), self.name(name)])
            }
            PlaceKind::TupleIndex { base, index } => {
                self.list("tidx-place", vec![self.expr(base), index.to_string()])
            }
            PlaceKind::Tuple(ps) => {
                self.list("tuple-place", ps.iter().map(|p| self.place(p)).collect())
            }
            PlaceKind::Wild => "_".into(),
            PlaceKind::Error => "error".into(),
        }
    }

    fn args(&self, args: &[Arg]) -> Vec<String> {
        args.iter()
            .map(|a| match &a.name {
                Some(n) => self.list("named", vec![self.name(n), self.expr(&a.value)]),
                None => self.expr(&a.value),
            })
            .collect()
    }

    fn const_arg(&self, a: &ConstArg) -> String {
        match a {
            ConstArg::Int(v) => v.to_string(),
            ConstArg::Name(n) => self.name(n),
        }
    }

    fn label_part(&self, label: &Option<Ident>, v: &mut Vec<String>) {
        if let Some(l) = label {
            v.push(format!(":label {}", self.name(l)));
        }
    }

    pub fn expr(&self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(v) => v.to_string(),
            ExprKind::Float(s) => self.interner.resolve(*s).to_string(),
            ExprKind::Char(c) => format!("(char {c})"),
            ExprKind::Str(s) => quote_bytes(self.strs.get(*s)),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::FStr(parts) => self.list(
                "fstr",
                parts
                    .iter()
                    .map(|p| match p {
                        FStrPart::Text(s) => quote_bytes(self.strs.get(*s)),
                        FStrPart::Expr(e, None) => self.expr(e),
                        FStrPart::Expr(e, Some(f)) => {
                            let v = vec![self.expr(e), quote_bytes(f.to_string().as_bytes())];
                            self.list("fmt", v)
                        }
                    })
                    .collect(),
            ),
            ExprKind::Name(n) => self.name(n),
            ExprKind::SelfValue => "self".into(),
            ExprKind::Underscore => "_".into(),
            ExprKind::Path { head, segs } => {
                let h = match head {
                    PathHead::Name(n) => self.name(n),
                    PathHead::Modint { name, arg } => {
                        let mut v = vec![name.as_str().to_string()];
                        if let Some(a) = arg {
                            v.push(self.const_arg(a));
                        }
                        self.list("modint", v)
                    }
                };
                let mut v = vec![h];
                v.extend(segs.iter().map(|s| self.name(s)));
                self.list("path", v)
            }
            ExprKind::TypeName { name, arg } => {
                let mut v = vec![name.as_str().to_string()];
                if let Some(a) = arg {
                    v.push(self.const_arg(a));
                }
                self.list("type", v)
            }
            ExprKind::Unary { op, expr } => {
                let h = match op {
                    UnOp::Neg => "neg",
                    UnOp::Not => "not",
                    UnOp::BitNot => "bitnot",
                };
                self.list(h, vec![self.expr(expr)])
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let h = match op {
                    BinOp::In => "in",
                    BinOp::NotIn => "not-in",
                    _ => op.as_str(),
                };
                self.list(h, vec![self.expr(lhs), self.expr(rhs)])
            }
            ExprKind::ChainCompare { terms, ops } => {
                let mut v = vec![self.expr(&terms[0])];
                for (op, t) in ops.iter().zip(&terms[1..]) {
                    v.push(op.as_str().replace(' ', "-"));
                    v.push(self.expr(t));
                }
                self.list("chain", v)
            }
            ExprKind::Range { lo, hi, inclusive } => self.list(
                if *inclusive { "range-incl" } else { "range" },
                vec![self.expr(lo), self.expr(hi)],
            ),
            ExprKind::FromEnd(x) => self.list("from-end", vec![self.expr(x)]),
            ExprKind::Index { base, index } => {
                self.list("index", vec![self.expr(base), self.expr(index)])
            }
            ExprKind::Slice {
                base,
                lo,
                hi,
                inclusive,
            } => self.list(
                if *inclusive { "slice-incl" } else { "slice" },
                vec![
                    self.expr(base),
                    lo.as_ref().map_or("_".into(), |x| self.expr(x)),
                    hi.as_ref().map_or("_".into(), |x| self.expr(x)),
                ],
            ),
            ExprKind::Field { base, name } => {
                self.list("field", vec![self.expr(base), self.name(name)])
            }
            ExprKind::TupleIndex { base, index } => {
                self.list("tidx", vec![self.expr(base), index.to_string()])
            }
            ExprKind::MethodCall { recv, name, args } => {
                let mut v = vec![self.expr(recv), self.name(name)];
                v.extend(self.args(args));
                self.list("method", v)
            }
            ExprKind::Call { callee, args } => {
                let mut v = vec![self.expr(callee)];
                v.extend(self.args(args));
                self.list("call", v)
            }
            ExprKind::Paren(x) => {
                if self.strip_paren {
                    self.expr(x)
                } else {
                    self.list("paren", vec![self.expr(x)])
                }
            }
            ExprKind::Tuple(es) => self.list("tuple", es.iter().map(|x| self.expr(x)).collect()),
            ExprKind::Array(es) => self.list("array", es.iter().map(|x| self.expr(x)).collect()),
            ExprKind::Repeat { elem, count } => {
                self.list("repeat", vec![self.expr(elem), self.expr(count)])
            }
            ExprKind::Comprehension {
                elem,
                clauses,
                bare,
            } => {
                let mut v = vec![self.expr(elem)];
                for c in clauses {
                    let mut cv = vec![self.for_pat(&c.pat), self.expr(&c.iter)];
                    for cond in &c.conds {
                        cv.push(self.list("if", vec![self.expr(cond)]));
                    }
                    v.push(self.list("for", cv));
                }
                self.list(if *bare { "gen" } else { "comp" }, v)
            }
            ExprKind::Collection { kind, args, elems } => {
                let mut v = vec![kind.as_str().to_string()];
                if !args.is_empty() {
                    v.push(self.paren_list(args.iter().map(|t| self.ty(t)).collect()));
                }
                v.extend(elems.iter().map(|x| self.expr(x)));
                self.list("coll", v)
            }
            ExprKind::MapLit {
                kind,
                args,
                entries,
            } => {
                let mut v = vec![kind.as_str().to_string()];
                if !args.is_empty() {
                    v.push(self.paren_list(args.iter().map(|t| self.ty(t)).collect()));
                }
                v.extend(
                    entries
                        .iter()
                        .map(|(k, x)| self.paren_list(vec![self.expr(k), self.expr(x)])),
                );
                self.list("map-lit", v)
            }
            ExprKind::StructLit { name, fields } => {
                let mut v = vec![self.name(name)];
                v.extend(
                    fields
                        .iter()
                        .map(|(n, x)| self.paren_list(vec![self.name(n), self.expr(x)])),
                );
                self.list("struct", v)
            }
            ExprKind::Closure { params, body } => {
                let ps = params
                    .iter()
                    .map(|p| match &p.ty {
                        None => self.for_pat(&p.pat),
                        Some(t) => self.paren_list(vec![self.for_pat(&p.pat), self.ty(t)]),
                    })
                    .collect();
                self.list("closure", vec![self.paren_list(ps), self.expr(body)])
            }
            ExprKind::If { cond, then, els } => {
                let mut v = vec![self.expr(cond), self.block(then)];
                if let Some(e) = els {
                    v.push(self.expr(e));
                }
                self.list("if", v)
            }
            ExprKind::Match { scrut, arms } => {
                let mut v = vec![self.expr(scrut)];
                for a in arms {
                    let mut av = vec![self.pat(&a.pat)];
                    if let Some(g) = &a.guard {
                        av.push(format!(":guard {}", self.expr(g)));
                    }
                    av.push(match &a.body {
                        ArmBody::Expr(e) => self.expr(e),
                        ArmBody::Assign { lhs, rhs } => {
                            self.list("assign", vec![self.place(lhs), self.expr(rhs)])
                        }
                        ArmBody::Compound { op, lhs, rhs } => self.list(
                            "compound",
                            vec![compound_name(*op), self.place(lhs), self.expr(rhs)],
                        ),
                    });
                    v.push(self.list("arm", av));
                }
                self.list("match", v)
            }
            ExprKind::Block(b) => self.block(b),
            ExprKind::Loop { label, body } => {
                let mut v = Vec::new();
                self.label_part(label, &mut v);
                v.push(self.block(body));
                self.list("loop", v)
            }
            ExprKind::While { label, cond, body } => {
                let mut v = Vec::new();
                self.label_part(label, &mut v);
                v.push(self.expr(cond));
                v.push(self.block(body));
                self.list("while", v)
            }
            ExprKind::For {
                label,
                pat,
                iter,
                body,
            } => {
                let mut v = Vec::new();
                self.label_part(label, &mut v);
                v.push(self.for_pat(pat));
                v.push(self.expr(iter));
                v.push(self.block(body));
                self.list("for", v)
            }
            ExprKind::Break { label, value } => {
                let mut v = Vec::new();
                self.label_part(label, &mut v);
                if let Some(x) = value {
                    v.push(self.expr(x));
                }
                self.list("break", v)
            }
            ExprKind::Continue { label } => {
                let mut v = Vec::new();
                self.label_part(label, &mut v);
                self.list("continue", v)
            }
            ExprKind::Return(x) => self.list("return", x.iter().map(|x| self.expr(x)).collect()),
            ExprKind::Error => "error".into(),
        }
    }

    pub fn ty(&self, t: &TypeExpr) -> String {
        match &t.kind {
            TypeExprKind::Prim(p) => p.as_str().into(),
            TypeExprKind::Mint(None) => "mint".into(),
            TypeExprKind::Mint(Some(a)) => self.list("mint", vec![self.const_arg(a)]),
            TypeExprKind::Dmint(None) => "dmint".into(),
            TypeExprKind::Dmint(Some(a)) => self.list("dmint", vec![self.const_arg(a)]),
            TypeExprKind::Vec(t) => self.list("vec", vec![self.ty(t)]),
            TypeExprKind::Tuple(ts) => {
                self.list("tuple-ty", ts.iter().map(|t| self.ty(t)).collect())
            }
            TypeExprKind::Coll { kind, args } => {
                self.list(kind.as_str(), args.iter().map(|t| self.ty(t)).collect())
            }
            TypeExprKind::Named(n) => self.name(n),
            TypeExprKind::App { name, args } => {
                self.list(&self.name(name), args.iter().map(|t| self.ty(t)).collect())
            }
            TypeExprKind::Error => "error".into(),
        }
    }

    pub fn read_ty(&self, t: &ReadType) -> String {
        match &t.kind {
            ReadTypeKind::Prim(p) => p.as_str().into(),
            ReadTypeKind::Mint(None) => "mint".into(),
            ReadTypeKind::Mint(Some(a)) => self.list("mint", vec![self.const_arg(a)]),
            ReadTypeKind::Dmint(None) => "dmint".into(),
            ReadTypeKind::Dmint(Some(a)) => self.list("dmint", vec![self.const_arg(a)]),
            ReadTypeKind::Tuple(ts) => {
                self.list("tuple", ts.iter().map(|t| self.read_ty(t)).collect())
            }
            ReadTypeKind::Array { elem, len } => {
                let l = match len {
                    ReadLen::Expr(e) => self.expr(e),
                    ReadLen::ToEof => "*".into(),
                    ReadLen::Prefixed => "prefixed".into(),
                };
                self.list("array", vec![self.read_ty(elem), l])
            }
            ReadTypeKind::Error => "error".into(),
        }
    }

    pub fn pat(&self, p: &Pat) -> String {
        match &p.kind {
            PatKind::Int(v) => v.to_string(),
            PatKind::Char(c) => format!("(char {c})"),
            PatKind::Str(s) => quote_bytes(self.strs.get(*s)),
            PatKind::Bool(b) => b.to_string(),
            PatKind::Range { lo, hi, inclusive } => {
                let f = |r: &RangeLit| match r {
                    RangeLit::Int(v) => v.to_string(),
                    RangeLit::Char(c) => format!("(char {c})"),
                };
                self.list(
                    if *inclusive { "prange-incl" } else { "prange" },
                    vec![f(lo), f(hi)],
                )
            }
            PatKind::Tuple(ps) => self.list("ptuple", ps.iter().map(|p| self.pat(p)).collect()),
            PatKind::Variant { enum_name, variant } => {
                self.list("variant", vec![self.name(enum_name), self.name(variant)])
            }
            PatKind::Name(n) => self.name(n),
            PatKind::Wild => "_".into(),
            PatKind::Or(ps) => self.list("or", ps.iter().map(|p| self.pat(p)).collect()),
            PatKind::Error => "error".into(),
        }
    }

    pub fn for_pat(&self, p: &ForPat) -> String {
        match p {
            ForPat::Name {
                name,
                mutable: false,
            } => self.name(name),
            ForPat::Name {
                name,
                mutable: true,
            } => self.list("mut", vec![self.name(name)]),
            ForPat::Wild(_) => "_".into(),
            ForPat::Tuple(_, ps) => {
                self.list("tuple-pat", ps.iter().map(|p| self.for_pat(p)).collect())
            }
            ForPat::Error(_) => "error".into(),
        }
    }
}

fn compound_name(op: CompoundOp) -> String {
    match op {
        CompoundOp::Min => "min".into(),
        CompoundOp::Max => "max".into(),
        _ => op.as_str().trim_end_matches('=').to_string(),
    }
}
