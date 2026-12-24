//! 読む機能（LSP 7.2〜7.4）：ホバー、定義・型の定義へ移動、参照、ハイライト。
//! どれも索引（6.1〜6.3）だけで答える。

use crate::analysis::Snapshot;
use crate::builtin_docs::{self, Doc};
use crate::index::{Index, Occ, Role, Target};
use crate::shift::View;
use kpc_base::Span;
use kpc_sema::hir::*;
use kpc_sema::typed::{InstanceId, TypedHir};
use kpc_sema::{Reached, Ty};
use lsp_types as lt;
use std::collections::BTreeSet;

/// ホバーで並べるインスタンスの数の上限（7.2）。
const MAX_GROUPS: usize = 8;

struct Cx<'a> {
    snap: &'a Snapshot,
    ix: &'a Index,
    hir: &'a Hir,
    typed: Option<&'a TypedHir>,
}

impl<'a> Cx<'a> {
    fn new(snap: &'a Snapshot) -> Option<Cx<'a>> {
        Some(Cx {
            snap,
            ix: snap.names.as_ref()?,
            hir: snap.front.hir.as_ref()?,
            typed: snap.front.typed.as_ref(),
        })
    }

    fn name(&self, s: kpc_base::Sym) -> &str {
        self.snap.interner.resolve(s)
    }

    fn ty(&self, t: &Ty) -> String {
        t.show(self.hir, &self.snap.interner).to_string()
    }

    fn inst_name(&self, i: InstanceId) -> String {
        kpc_sema::instance_name(self.hir, self.typed.unwrap(), &self.snap.interner, i)
    }

    /// 型注釈を書かれたとおりに文字列にする。
    fn hir_ty(&self, t: &HirType) -> String {
        match &t.kind {
            HirTypeKind::Int => "int".into(),
            HirTypeKind::I128 => "i128".into(),
            HirTypeKind::Float => "float".into(),
            HirTypeKind::F80 => "f80".into(),
            HirTypeKind::Bool => "bool".into(),
            HirTypeKind::Char => "char".into(),
            HirTypeKind::Str => "str".into(),
            HirTypeKind::Range => "range".into(),
            HirTypeKind::Mint(None) => "mint".into(),
            HirTypeKind::Mint(Some(p)) => format!("mint<{p}>"),
            HirTypeKind::Dmint(None) => "dmint".into(),
            HirTypeKind::Dmint(Some(k)) => format!("dmint<{k}>"),
            HirTypeKind::Vec(e) => format!("[{}]", self.hir_ty(e)),
            HirTypeKind::Tuple(ts) => {
                let v: Vec<String> = ts.iter().map(|t| self.hir_ty(t)).collect();
                format!("({})", v.join(", "))
            }
            HirTypeKind::Coll { kind, args } => {
                let v: Vec<String> = args.iter().map(|t| self.hir_ty(t)).collect();
                format!("{}<{}>", kind.as_str(), v.join(", "))
            }
            HirTypeKind::Struct(s, args) => {
                let n = self.name(self.hir.structs[s.index()].name);
                if args.is_empty() {
                    return n.to_string();
                }
                let v: Vec<String> = args.iter().map(|t| self.hir_ty(t)).collect();
                format!("{n}<{}>", v.join(", "))
            }
            HirTypeKind::Param(_, n) => self.name(*n).to_string(),
            HirTypeKind::Enum(e) => self.name(self.hir.enums[e.index()].name).to_string(),
        }
    }

    /// 型ごとにインスタンスをまとめた行（7.2）。1 種類だけなら型だけを返す。
    fn grouped(
        &self,
        rows: Vec<(Option<InstanceId>, String)>,
        line: &dyn Fn(&str) -> String,
    ) -> String {
        let mut groups: Vec<(String, Vec<Option<InstanceId>>)> = Vec::new();
        for (i, t) in rows {
            match groups.iter_mut().find(|(g, _)| *g == t) {
                Some((_, is)) => is.push(i),
                None => groups.push((t, vec![i])),
            }
        }
        if groups.len() == 1 {
            return line(&groups[0].0);
        }
        let mut out = Vec::new();
        let total: usize = groups.iter().map(|(_, is)| is.len()).sum();
        let mut shown = 0;
        for (t, is) in groups.iter() {
            for i in is {
                if shown == MAX_GROUPS {
                    break;
                }
                let n = i.map(|i| self.inst_name(i)).unwrap_or_default();
                out.push(format!("{} — {n}", line(t)));
                shown += 1;
            }
        }
        if total > shown {
            out.push(format!("// ほか {} 個のインスタンス", total - shown));
        }
        out.join("\n")
    }

    fn uncalled_note(&self, owner: Owner) -> Option<String> {
        self.typed?;
        let mut o = owner;
        loop {
            match o {
                Owner::Fn(f) => {
                    if self.typed?.instance_of_fn(f).is_none() {
                        return Some("この関数は呼ばれていないので型が無い（T1001）".into());
                    }
                    o = self.hir.func(f).parent.unwrap_or(Owner::Top);
                }
                Owner::Closure(c) => o = self.hir.closure(c).parent,
                _ => return None,
            }
        }
    }

    fn sym_hover(&self, id: SymbolId) -> (String, Vec<String>) {
        let s = self.hir.sym(id);
        let name = self.name(s.name).to_string();
        let mut notes = Vec::new();
        let code = match &s.kind {
            SymbolKind::Fn(f) => return self.fn_hover(*f),
            SymbolKind::Struct(st) => return (self.struct_text(*st), notes),
            SymbolKind::Enum(e) => return (self.enum_text(*e), notes),
            SymbolKind::Const(c) => {
                let hc = &self.hir.consts[c.index()];
                let t = self
                    .ix
                    .sym_types
                    .get(&id)
                    .and_then(|v| v.first())
                    .map(|(_, t)| self.ty(t))
                    .or_else(|| hc.ty.as_ref().map(|t| self.hir_ty(t)))
                    .or_else(|| hc.int_value.map(|_| "int".to_string()));
                let mut x = format!("const {name}");
                if let Some(t) = t {
                    x.push_str(&format!(": {t}"));
                }
                if let Some(v) = hc.int_value {
                    x.push_str(&format!(" = {v}"));
                }
                x
            }
            kind => {
                let label = match kind {
                    SymbolKind::TopVar { global: true } => "最上位の変数（グローバル）",
                    SymbolKind::TopVar { global: false } => "最上位の変数",
                    SymbolKind::Local => "ローカル変数",
                    SymbolKind::Param {
                        mode: PassMode::Ref,
                        ..
                    } => "`ref` の引数",
                    SymbolKind::Param {
                        mode: PassMode::Mut,
                        ..
                    } => "`mut` の引数",
                    SymbolKind::Param { .. } => "引数",
                    SymbolKind::LoopVar { mutable: true } => "`for mut` の束縛",
                    SymbolKind::LoopVar { mutable: false } => "`for` の束縛",
                    _ => "",
                };
                notes.push(label.to_string());
                if let Some(n) = self.uncalled_note(s.owner) {
                    notes.push(n);
                }
                match self.ix.sym_types.get(&id) {
                    Some(v) if !v.is_empty() => {
                        let rows = v.iter().map(|(i, t)| (*i, self.ty(t))).collect();
                        self.grouped(rows, &|t| format!("{name}: {t}"))
                    }
                    _ => name,
                }
            }
        };
        (code, notes)
    }

    fn fn_display_name(&self, f: FnId) -> String {
        let func = self.hir.func(f);
        let base = match func.method {
            Some((_, Some(op))) => match op {
                OverloadOp::Add => "+",
                OverloadOp::Sub => "-",
                OverloadOp::Mul => "*",
                OverloadOp::Div => "/",
                OverloadOp::Rem => "%",
                OverloadOp::Eq => "==",
                OverloadOp::Lt => "<",
                OverloadOp::Neg => "neg",
            }
            .to_string(),
            _ => self.name(func.name).to_string(),
        };
        match func.method {
            Some((MethodOf::Struct(s), _)) => {
                format!("{}::{base}", self.name(self.hir.structs[s.index()].name))
            }
            Some((MethodOf::Enum(e), _)) => {
                format!("{}::{base}", self.name(self.hir.enums[e.index()].name))
            }
            None => base,
        }
    }

    fn param_prefix(p: &HirParam) -> &'static str {
        match p.mode {
            PassMode::Ref => "ref ",
            PassMode::Mut => "mut ",
            _ => "",
        }
    }

    fn fn_hover(&self, f: FnId) -> (String, Vec<String>) {
        let func = self.hir.func(f);
        let name = self.fn_display_name(f);
        let memo = if func.memo.is_some() { "memo " } else { "" };
        let typed_rows: Vec<(Option<InstanceId>, String)> = self
            .typed
            .map(|t| {
                t.instances
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| i.kind == kpc_sema::typed::InstanceKind::Fn(f))
                    .map(|(n, i)| {
                        let ps: Vec<String> = func
                            .params
                            .iter()
                            .zip(&i.params)
                            .map(|(p, t)| {
                                let pn = self.name(self.hir.sym(p.sym).name);
                                if p.is_self {
                                    format!("{}self", Self::param_prefix(p))
                                } else {
                                    format!("{}{pn}: {}", Self::param_prefix(p), self.ty(t))
                                }
                            })
                            .collect();
                        let ret = match &i.ret {
                            Ty::Unit => String::new(),
                            t => format!(" -> {}", self.ty(t)),
                        };
                        (
                            Some(InstanceId(n as u32)),
                            format!("{memo}fn {name}({}){ret}", ps.join(", ")),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut notes = Vec::new();
        if !typed_rows.is_empty() {
            return (self.grouped(typed_rows, &|t| t.to_string()), notes);
        }
        // 型が無い（名前解決で止まった版か、呼ばれない関数）：注釈だけで書く
        let ps: Vec<String> = func
            .params
            .iter()
            .map(|p| {
                let pn = self.name(self.hir.sym(p.sym).name);
                if p.is_self {
                    return format!("{}self", Self::param_prefix(p));
                }
                match &p.ty {
                    Some(t) => format!("{}{pn}: {}", Self::param_prefix(p), self.hir_ty(t)),
                    None => format!("{}{pn}", Self::param_prefix(p)),
                }
            })
            .collect();
        let ret = func
            .ret
            .as_ref()
            .map(|t| format!(" -> {}", self.hir_ty(t)))
            .unwrap_or_default();
        if let Some(n) = self.uncalled_note(Owner::Fn(f)) {
            notes.push(n);
        }
        (format!("{memo}fn {name}({}){ret}", ps.join(", ")), notes)
    }

    fn struct_text(&self, s: StructId) -> String {
        let st = &self.hir.structs[s.index()];
        let ps: Vec<&str> = st.params.iter().map(|p| self.name(*p)).collect();
        let ps = if ps.is_empty() {
            String::new()
        } else {
            format!("<{}>", ps.join(", "))
        };
        let mut x = format!("struct {}{ps} {{\n", self.name(st.name));
        for f in &st.fields {
            x.push_str(&format!(
                "    {}: {},\n",
                self.name(f.name),
                self.hir_ty(&f.ty)
            ));
        }
        x.push('}');
        x
    }

    fn enum_text(&self, e: EnumId) -> String {
        let en = &self.hir.enums[e.index()];
        let vs: Vec<&str> = en.variants.iter().map(|(n, _)| self.name(*n)).collect();
        format!("enum {} {{ {} }}", self.name(en.name), vs.join(", "))
    }

    fn doc(d: Doc) -> (String, Vec<String>) {
        (d.sig.to_string(), vec![d.text()])
    }

    fn target_hover(&self, t: &Target) -> Option<(String, Vec<String>)> {
        Some(match t {
            Target::Sym(s) => self.sym_hover(*s),
            Target::Field(s, i) => {
                let st = &self.hir.structs[s.index()];
                let f = &st.fields[*i as usize];
                (
                    format!(
                        "{}.{}: {}",
                        self.name(st.name),
                        self.name(f.name),
                        self.hir_ty(&f.ty)
                    ),
                    vec!["フィールド".into()],
                )
            }
            Target::Variant(e, i) => {
                let en = &self.hir.enums[e.index()];
                (
                    format!(
                        "{}::{}",
                        self.name(en.name),
                        self.name(en.variants[*i as usize].0)
                    ),
                    vec![format!("```kp\n{}\n```", self.enum_text(*e))],
                )
            }
            Target::Builtin(b) => Self::doc(builtin_docs::builtin(*b)),
            Target::BuiltinMethod(m) => {
                let d = builtin_docs::method(None, m)?;
                Self::doc(d)
            }
            Target::BuiltinConst(c) => Self::doc(builtin_docs::constant(*c)),
            Target::BuiltinArg(b, n) => Self::doc(builtin_docs::named_arg(*b, n)?),
            Target::AdjMode(d) => Self::doc(builtin_docs::adj_mode(*d)),
            Target::Label(_) => return None,
        })
    }

    /// 本体 `body` の式 `id` の型（インスタンスごと）と型変換。
    fn expr_rows(&self, body: u32, id: NodeId) -> Vec<(Option<InstanceId>, String)> {
        let Some(t) = self.typed else {
            return Vec::new();
        };
        self.ix.bodies[body as usize]
            .insts
            .iter()
            .filter_map(|i| {
                let ty = t.expr_types.get(&(*i, id))?;
                let mut s = self.ty(ty);
                if let Some((a, b)) = t.coercion(*i, id) {
                    s.push_str(&format!(" ({} -> {})", self.ty(a), self.ty(b)));
                }
                Some((Some(*i), s))
            })
            .collect()
    }

    /// 定義のすぐ上に続けて書いた `///` の行（7.2）。1 行を 1 段落にする。
    fn doc_comment(&self, def: Span) -> Vec<String> {
        let head = self.span_text(Span::new(0, def.lo));
        let mut lines: Vec<&str> = head.split('\n').collect();
        lines.pop(); // 定義のある行
        let mut out: Vec<String> = lines
            .iter()
            .rev()
            .map_while(|l| l.trim().strip_prefix("///"))
            .map(|l| l.trim().to_string())
            .collect();
        out.reverse();
        out.retain(|l| !l.is_empty());
        out
    }

    fn span_text(&self, s: Span) -> &str {
        std::str::from_utf8(&self.snap.index.text()[s.lo as usize..s.hi as usize]).unwrap_or("")
    }
}

fn markdown(code: &str, notes: &[String]) -> String {
    let mut s = format!("```kp\n{code}\n```");
    for n in notes {
        if !n.is_empty() {
            s.push_str("\n\n");
            s.push_str(n);
        }
    }
    s
}

/// ホバー（7.2）。
pub fn hover(v: &View, pos: lt::Position) -> Option<lt::Hover> {
    let snap = v.snap;
    let cx = Cx::new(snap)?;
    let (off, cur) = v.cursor(pos)?;
    if let Some(o) = cx.ix.occ_at(off).filter(|o| v.covers(o.span, cur)) {
        let mut parts: Vec<(String, Vec<String>)> = Vec::new();
        for t in &o.targets {
            let h = match t {
                Target::BuiltinMethod(m) => {
                    let recv = cx.ix.method_recv.get(&o.span.lo).and_then(|(b, id)| {
                        let inst = cx.ix.bodies[*b as usize].insts.first()?;
                        cx.typed?.expr_types.get(&(*inst, *id))
                    });
                    builtin_docs::method(recv, m).map(Cx::doc)
                }
                _ => cx.target_hover(t).map(|(c, mut n)| {
                    if let Some(d) = cx.ix.defs.get(t) {
                        n.splice(0..0, cx.doc_comment(*d));
                    }
                    (c, n)
                }),
            };
            if let Some(h) = h {
                parts.push(h);
            }
        }
        if !parts.is_empty() {
            let texts: Vec<String> = parts.iter().map(|(c, n)| markdown(c, n)).collect();
            return Some(lt::Hover {
                contents: lt::HoverContents::Markup(lt::MarkupContent {
                    kind: lt::MarkupKind::Markdown,
                    value: texts.join("\n\n---\n\n"),
                }),
                range: Some(v.lsp_range(o.span)?),
            });
        }
    }
    let n = cx.ix.node_at(off).filter(|n| v.covers(n.span, cur))?;
    let body = &cx.ix.bodies[n.body as usize];
    let (code, notes) = if body.uncalled.is_some() {
        (
            cx.span_text(n.span).to_string(),
            vec!["この関数は呼ばれていないので型が無い（T1001）".to_string()],
        )
    } else {
        let rows = cx.expr_rows(n.body, n.id);
        if rows.is_empty() {
            return None;
        }
        (cx.grouped(rows, &|t| t.to_string()), Vec::new())
    };
    if snap.reached() == Reached::Resolved && body.uncalled.is_none() {
        return None;
    }
    Some(lt::Hover {
        contents: lt::HoverContents::Markup(lt::MarkupContent {
            kind: lt::MarkupKind::Markdown,
            value: markdown(&code, &notes),
        }),
        range: Some(v.lsp_range(n.span)?),
    })
}

fn location(v: &View, uri: &lt::Uri, s: Span) -> Option<lt::Location> {
    Some(lt::Location {
        uri: uri.clone(),
        range: v.lsp_range(s)?,
    })
}

/// 定義へ移動（7.3）。
pub fn definition(v: &View, uri: &lt::Uri, pos: lt::Position) -> Vec<lt::Location> {
    let snap = v.snap;
    let Some((off, cur)) = v.cursor(pos) else {
        return Vec::new();
    };
    let Some(cx) = Cx::new(snap) else {
        return Vec::new();
    };
    let Some(o) = cx.ix.occ_at(off).filter(|o| v.covers(o.span, cur)) else {
        return Vec::new();
    };
    let spans: BTreeSet<(u32, u32)> = o
        .targets
        .iter()
        .filter_map(|t| cx.ix.defs.get(t))
        .map(|s| (s.lo, s.hi))
        .collect();
    spans
        .into_iter()
        .filter_map(|(lo, hi)| location(v, uri, Span::new(lo, hi)))
        .collect()
}

fn collect_named(t: &Ty, out: &mut BTreeSet<Target>, hir: &Hir) {
    match t {
        Ty::Struct(s, _) => {
            out.insert(Target::Sym(hir.structs[s.index()].sym));
        }
        Ty::Enum(e) => {
            out.insert(Target::Sym(hir.enums[e.index()].sym));
        }
        Ty::Vec(e) => collect_named(e, out, hir),
        Ty::Tuple(ts) | Ty::Coll(_, ts) => {
            for x in ts {
                collect_named(x, out, hir);
            }
        }
        _ => {}
    }
}

/// 型の定義へ移動（7.3）。式の型に出てくる構造体・列挙型の定義のすべて。
pub fn type_definition(v: &View, uri: &lt::Uri, pos: lt::Position) -> Vec<lt::Location> {
    let snap = v.snap;
    let Some((off, cur)) = v.cursor(pos) else {
        return Vec::new();
    };
    let Some(cx) = Cx::new(snap) else {
        return Vec::new();
    };
    let Some(typed) = cx.typed else {
        return Vec::new();
    };
    let mut tys: Vec<&Ty> = Vec::new();
    match cx.ix.occ_at(off).filter(|o| v.covers(o.span, cur)) {
        Some(o) if o.targets.iter().any(|t| matches!(t, Target::Sym(_))) => {
            for t in &o.targets {
                if let Target::Sym(s) = t {
                    match cx.hir.sym(*s).kind {
                        SymbolKind::Struct(_) | SymbolKind::Enum(_) => {}
                        _ => {
                            if let Some(v) = cx.ix.sym_types.get(s) {
                                tys.extend(v.iter().map(|(_, t)| t));
                            }
                        }
                    }
                }
            }
        }
        _ => {
            if let Some(n) = cx.ix.node_at(off).filter(|n| v.covers(n.span, cur)) {
                for i in &cx.ix.bodies[n.body as usize].insts {
                    if let Some(t) = typed.expr_types.get(&(*i, n.id)) {
                        tys.push(t);
                    }
                }
            }
        }
    }
    let mut named = BTreeSet::new();
    for t in tys {
        collect_named(t, &mut named, cx.hir);
    }
    let spans: BTreeSet<(u32, u32)> = named
        .iter()
        .filter_map(|t| cx.ix.defs.get(t))
        .map(|s| (s.lo, s.hi))
        .collect();
    spans
        .into_iter()
        .filter_map(|(lo, hi)| location(v, uri, Span::new(lo, hi)))
        .collect()
}

/// カーソルの下の出現と同じ指す先を持つ出現（位置の順）。ラベル以外の組み込みも含む。
fn same_targets<'a>(v: &View, ix: &'a Index, off: u32, cur: u32) -> Vec<&'a Occ> {
    let Some(o) = ix.occ_at(off).filter(|o| v.covers(o.span, cur)) else {
        return Vec::new();
    };
    let ts: BTreeSet<&Target> = o.targets.iter().collect();
    ix.occs
        .iter()
        .filter(|x| x.targets.iter().any(|t| ts.contains(t)))
        .collect()
}

/// 参照（7.4）。
pub fn references(
    v: &View,
    uri: &lt::Uri,
    pos: lt::Position,
    include_decl: bool,
) -> Vec<lt::Location> {
    let Some((off, cur)) = v.cursor(pos) else {
        return Vec::new();
    };
    let Some(ix) = v.snap.names.as_ref() else {
        return Vec::new();
    };
    same_targets(v, ix, off, cur)
        .into_iter()
        .filter(|o| include_decl || o.role != Role::Def)
        .filter_map(|o| location(v, uri, o.span))
        .collect()
}

/// ハイライト（7.4）。
pub fn highlight(v: &View, pos: lt::Position) -> Vec<lt::DocumentHighlight> {
    let Some((off, cur)) = v.cursor(pos) else {
        return Vec::new();
    };
    let Some(cx) = Cx::new(v.snap) else {
        return Vec::new();
    };
    same_targets(v, cx.ix, off, cur)
        .into_iter()
        .filter_map(|o| {
            let kind = match o.role {
                Role::Read => lt::DocumentHighlightKind::READ,
                Role::Write => lt::DocumentHighlightKind::WRITE,
                Role::Scope => lt::DocumentHighlightKind::TEXT,
                Role::Def => {
                    let var = o.targets.iter().any(|t| match t {
                        Target::Sym(s) => matches!(
                            cx.hir.sym(*s).kind,
                            SymbolKind::TopVar { .. }
                                | SymbolKind::Local
                                | SymbolKind::Param { .. }
                                | SymbolKind::LoopVar { .. }
                        ),
                        _ => false,
                    });
                    if var {
                        lt::DocumentHighlightKind::WRITE
                    } else {
                        lt::DocumentHighlightKind::TEXT
                    }
                }
            };
            Some(lt::DocumentHighlight {
                range: v.lsp_range(o.span)?,
                kind: Some(kind),
            })
        })
        .collect()
}

/// 今の本文のトークンの範囲 `span` の名前の種類と修飾。古い版なら位置を戻して引く（4.3）。
pub fn name_kind_in(v: &View, span: Span) -> Option<(u32, u32)> {
    if v.is_current() {
        return name_kind(v.snap, span);
    }
    name_kind(v.snap, v.cur_span_to_old(span)?)
}

/// セマンティックトークンの名前の種類と修飾（7.8）。`syntax::TOKEN_TYPES` と
/// `syntax::TOKEN_MODIFIERS` の番号で返す。
pub fn name_kind(snap: &Snapshot, span: Span) -> Option<(u32, u32)> {
    use crate::syntax::{modifier, token_type};
    let cx = Cx::new(snap)?;
    let i = cx.ix.occs.partition_point(|o| o.span.lo < span.lo);
    let o = cx.ix.occs.get(i).filter(|o| o.span == span)?;
    let t = o.targets.first()?;
    let decl = if o.role == Role::Def {
        modifier("declaration")
    } else {
        0
    };
    Some(match t {
        Target::Sym(s) => {
            let sy = cx.hir.sym(*s);
            match &sy.kind {
                SymbolKind::Fn(f) => {
                    let ty = if cx.hir.func(*f).method.is_some() {
                        "method"
                    } else {
                        "function"
                    };
                    (token_type(ty), decl)
                }
                SymbolKind::Struct(_) => (token_type("struct"), decl),
                SymbolKind::Enum(_) => (token_type("enum"), decl),
                SymbolKind::Const(_) => (
                    token_type("variable"),
                    decl | modifier("readonly") | modifier("global"),
                ),
                SymbolKind::Param { mode, .. } => {
                    let m = match mode {
                        PassMode::Ref => modifier("mutable"),
                        PassMode::Mut => 0,
                        _ => modifier("readonly"),
                    };
                    (token_type("parameter"), decl | m)
                }
                SymbolKind::TopVar { .. } => (token_type("variable"), decl | modifier("global")),
                SymbolKind::Local => (token_type("variable"), decl),
                SymbolKind::LoopVar { mutable } => {
                    let m = if *mutable {
                        modifier("mutable")
                    } else {
                        modifier("readonly")
                    };
                    (token_type("variable"), decl | m)
                }
            }
        }
        Target::Field(..) => (token_type("property"), decl),
        Target::Variant(..) => (token_type("enumMember"), decl),
        Target::Builtin(_) => (token_type("function"), modifier("defaultLibrary")),
        Target::BuiltinMethod(_) => (token_type("method"), modifier("defaultLibrary")),
        Target::BuiltinConst(_) => (
            token_type("variable"),
            modifier("readonly") | modifier("defaultLibrary"),
        ),
        Target::BuiltinArg(..) => (token_type("parameter"), modifier("defaultLibrary")),
        Target::AdjMode(_) => (token_type("keyword"), 0),
        // ラベルは字句のトークンで色を付ける（7.8）
        Target::Label(_) => return None,
    })
}

/// 補完の `detail` に使う 1 行（ホバーのコードの最初の行）。
fn first_line(s: String) -> String {
    s.lines().next().unwrap_or("").to_string()
}

/// シンボルの説明の 1 行（変数なら `x: int`、関数なら `fn f(a: int) -> int`）。
pub fn sym_detail(snap: &Snapshot, s: SymbolId) -> Option<String> {
    let cx = Cx::new(snap)?;
    Some(first_line(cx.sym_hover(s).0))
}

/// 関数・メソッドの説明の 1 行。
pub fn fn_detail(snap: &Snapshot, f: FnId) -> Option<String> {
    let cx = Cx::new(snap)?;
    Some(first_line(cx.fn_hover(f).0))
}

/// フィールドの型（型注釈の綴り）。
pub fn field_type(snap: &Snapshot, s: StructId, i: u32) -> Option<String> {
    let cx = Cx::new(snap)?;
    let f = cx.hir.structs.get(s.index())?.fields.get(i as usize)?;
    Some(cx.hir_ty(&f.ty))
}

/// 今の本文の範囲 `cur` にある名前の説明の 1 行（古い版なら位置を戻して引く）。
pub fn detail_at(v: &View, cur: Span) -> Option<String> {
    let old = if v.is_current() {
        cur
    } else {
        v.cur_span_to_old(cur)?
    };
    let ix = v.snap.names.as_ref()?;
    let o = ix.occs.iter().find(|o| o.span == old)?;
    match o.targets.first()? {
        Target::Sym(s) => sym_detail(v.snap, *s),
        _ => None,
    }
}

/// 古い版で、位置でなく綴りで名前を引く（7.9・7.10 の 2）。カーソルを古い版の位置に戻し
/// （編集で入った本文の中なら、その手前の戻せる位置に寄せる）、そこを含む関数の仮引数・
/// ローカルから同じ綴りのものを内側から探す。無ければ最上位の定義から探す。
pub fn sym_by_spelling(v: &View, cur: u32, name: &str) -> Option<SymbolId> {
    let hir = v.snap.front.hir.as_ref()?;
    let pos = (0..=cur).rev().take(1 << 16).find_map(|k| v.to_old(k))?;
    let mut chain: Vec<FnId> = (0..hir.fns.len())
        .map(|i| FnId(i as u32))
        .filter(|f| {
            let s = hir.span(hir.func(*f).id);
            s.lo <= pos && pos <= s.hi
        })
        .collect();
    chain.sort_by_key(|f| {
        let s = hir.span(hir.func(*f).id);
        s.hi - s.lo
    });
    let named = |s: &Symbol| v.snap.interner.resolve(s.name) == name;
    for f in &chain {
        let found = hir
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.owner == Owner::Fn(*f) && named(s) && s.decl.lo <= pos)
            .max_by_key(|(_, s)| s.decl.lo);
        if let Some((i, _)) = found {
            return Some(SymbolId(i as u32));
        }
    }
    hir.symbols
        .iter()
        .position(|s| {
            named(s)
                && match &s.kind {
                    SymbolKind::TopVar { .. }
                    | SymbolKind::Const(_)
                    | SymbolKind::Struct(_)
                    | SymbolKind::Enum(_) => true,
                    SymbolKind::Fn(f) => {
                        hir.func(*f).parent.is_none() && hir.func(*f).method.is_none()
                    }
                    _ => false,
                }
        })
        .map(|i| SymbolId(i as u32))
}
