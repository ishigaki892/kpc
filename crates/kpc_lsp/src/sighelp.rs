//! シグネチャヘルプ（LSP 7.10）。カーソルより前のトークンをさかのぼって閉じていない `(` を探し、
//! その直前のトークンで呼び出し先を決める（構文が崩れた途中の行でも動くよう、AST でなくトークンで数える）。

use crate::analysis::{self, Snapshot};
use crate::builtin_docs;
use crate::index::Target;
use crate::nav;
use crate::requests::Views;
use crate::shift::View;
use kpc_base::Span;
use kpc_sema::Ty;
use kpc_sema::hir::*;
use kpc_syntax::{Keyword, Punct, TokenKind};
use lsp_types as lt;

/// 見せる型 1 つ。
struct Sig {
    label: String,
    params: Vec<String>,
    doc: Option<String>,
}

impl Sig {
    fn new(head: &str, params: Vec<String>, tail: &str, doc: Option<String>) -> Sig {
        Sig {
            label: format!("{head}({}){tail}", params.join(", ")),
            params,
            doc,
        }
    }

    /// `print(...: any, sep: str = " ")` のような書き下しから作る。
    fn from_text(text: &str, doc: &str, skip_first: bool) -> Sig {
        let open = text.find('(').unwrap_or(text.len());
        let (params, close) = split_params(text, open);
        let mut params = params;
        if skip_first && !params.is_empty() {
            params.remove(0);
        }
        let head = &text[..open];
        let tail = text.get(close + 1..).unwrap_or("");
        Sig::new(head, params, tail, Some(doc.to_string()))
    }

    fn param_index(&self, name: &str) -> Option<usize> {
        self.params.iter().position(|p| {
            let p = p.trim_start_matches("ref ").trim_start_matches("mut ");
            let n: String = p
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            n == name
        })
    }
}

/// `(` から対の `)` までを深さ 0 の `,` で分ける（`|…|`・`()`・`[]`・`<>` の中の `,` は分けない）。
fn split_params(text: &str, open: usize) -> (Vec<String>, usize) {
    let b = text.as_bytes();
    let mut depth = 0i32;
    let mut pipe = false;
    let mut cur = String::new();
    let mut out = Vec::new();
    let mut i = open + 1;
    while i < b.len() {
        let c = b[i] as char;
        match c {
            '(' | '[' | '<' => depth += 1,
            '>' if i > 0 && b[i - 1] == b'-' => {}
            ')' | ']' | '>' if depth > 0 => depth -= 1,
            ')' if !pipe => {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                return (out, i);
            }
            '|' => pipe = !pipe,
            ',' if depth == 0 && !pipe => {
                out.push(cur.trim().to_string());
                cur.clear();
                i += 1;
                continue;
            }
            _ => {}
        }
        let ch_len = text[i..].chars().next().map_or(1, |c| c.len_utf8());
        cur.push_str(&text[i..i + ch_len]);
        i += ch_len;
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    (out, b.len())
}

/// 呼び出しの位置：閉じていない `(` の番号、今の引数の番号、名前付き引数の名前。
struct CallAt {
    open: usize,
    arg: u32,
    named: Option<String>,
}

fn call_at(snap: &Snapshot, off: u32) -> Option<CallAt> {
    let toks = &snap.front.tokens;
    let end = toks.partition_point(|t| t.span.hi <= off);
    let mut depth = 0i32;
    let mut commas = 0u32;
    let mut arg_start: Option<usize> = None;
    let mut i = end;
    while i > 0 {
        i -= 1;
        let TokenKind::Punct(p) = toks[i].kind else {
            continue;
        };
        match p {
            Punct::RParen | Punct::RBracket | Punct::RBrace => depth += 1,
            Punct::LParen if depth == 0 => {
                let start = arg_start.unwrap_or(i + 1);
                let named = match (toks.get(start), toks.get(start + 1)) {
                    (Some(a), Some(b))
                        if matches!(a.kind, TokenKind::Ident(_))
                            && b.kind == TokenKind::Punct(Punct::Eq)
                            && b.span.hi <= off =>
                    {
                        let TokenKind::Ident(s) = a.kind else {
                            unreachable!()
                        };
                        Some(snap.interner.resolve(s).to_string())
                    }
                    _ => None,
                };
                return Some(CallAt {
                    open: i,
                    arg: commas,
                    named,
                });
            }
            Punct::LBracket if depth == 0 => {
                // 配列の中：その外側の呼び出しの引数として数え直す
                commas = 0;
                arg_start = None;
            }
            Punct::LBrace if depth == 0 => return None,
            Punct::LParen | Punct::LBracket | Punct::LBrace => depth -= 1,
            Punct::Comma if depth == 0 => {
                commas += 1;
                arg_start.get_or_insert(i + 1);
            }
            _ => {}
        }
    }
    None
}

/// `textDocument/signatureHelp`。
pub fn signature_help(views: &Views, pos: lt::Position) -> Option<lt::SignatureHelp> {
    let cur = views.cur;
    let off = cur.index.offset(pos);
    let at = call_at(cur, off)?;
    let toks = &cur.front.tokens;
    let open = &toks[at.open];
    let callee = toks.get(at.open.checked_sub(1)?)?;
    // `(` が直前のトークンと別の行なら呼び出しではない（字句・構文 4.6）
    if cur.index.position(callee.span.hi).line != cur.index.position(open.span.lo).line {
        return None;
    }
    let before = |k: usize| at.open.checked_sub(k).and_then(|i| toks.get(i));
    let sigs: Vec<Sig> = match callee.kind {
        TokenKind::Kw(k) => conversion(k).into_iter().collect(),
        TokenKind::Punct(Punct::Gt) => {
            // `mint<P>(`・`dmint<K>(`
            let k = (2..at.open.min(16))
                .filter_map(&before)
                .find_map(|t| match t.kind {
                    TokenKind::Kw(k @ (Keyword::Mint | Keyword::Dmint)) => Some(k),
                    _ => None,
                });
            k.and_then(conversion).into_iter().collect()
        }
        TokenKind::Ident(s) => {
            let name = cur.interner.resolve(s).to_string();
            let dot = before(2).is_some_and(|t| t.kind == TokenKind::Punct(Punct::Dot));
            let colons = before(2).is_some_and(|t| t.kind == TokenKind::Punct(Punct::ColonColon));
            if colons && name == "set_mod" {
                vec![Sig::new(
                    "dmint<K>::set_mod",
                    vec!["m: int".into()],
                    "",
                    Some("動的 modint の法を決める".into()),
                )]
            } else if dot {
                let recv = before(3)
                    .filter(|t| matches!(t.kind, TokenKind::Ident(_)))
                    .map(|t| t.span);
                method_sigs(views, callee.span, &name, recv, off)
            } else {
                name_sigs(views, callee.span, &name, off)
            }
        }
        _ => Vec::new(),
    };
    if sigs.is_empty() {
        return None;
    }
    let active = |s: &Sig| -> u32 {
        match &at.named {
            Some(n) => s.param_index(n).map_or(at.arg, |i| i as u32),
            None => {
                // 可変長（`...`）の仮引数から後ろの位置の引数は、すべてその仮引数
                match s.params.iter().position(|p| p.starts_with("...")) {
                    Some(v) if at.arg as usize >= v => v as u32,
                    _ => at.arg,
                }
            }
        }
    };
    let signatures: Vec<lt::SignatureInformation> = sigs
        .iter()
        .map(|s| lt::SignatureInformation {
            label: s.label.clone(),
            documentation: s.doc.clone().map(lt::Documentation::String),
            parameters: Some(
                s.params
                    .iter()
                    .map(|p| lt::ParameterInformation {
                        label: lt::ParameterLabel::Simple(p.clone()),
                        documentation: None,
                    })
                    .collect(),
            ),
            active_parameter: Some(active(s)),
        })
        .collect();
    let active_parameter = signatures[0].active_parameter;
    Some(lt::SignatureHelp {
        signatures,
        active_signature: Some(0),
        active_parameter,
    })
}

/// 型名の呼び出し（型の変換）の固定の表。
fn conversion(k: Keyword) -> Option<Sig> {
    let (t, arg, doc) = match k {
        Keyword::Int => (
            "int",
            "x: N | char | bool | enum",
            "整数にする（浮動小数点は 0 の方向に切り捨て）",
        ),
        Keyword::I128 => ("i128", "x: N | char", "128bit 整数にする"),
        Keyword::Float => ("float", "x: N | char", "浮動小数点にする"),
        Keyword::F80 => ("f80", "x: N | char", "80bit 浮動小数点にする"),
        Keyword::Char => ("char", "x: int | i128", "文字にする"),
        Keyword::Str => ("str", "x: int | i128 | char | str", "文字列にする"),
        Keyword::Mint => ("mint", "x: int | i128", "modint にする"),
        Keyword::Dmint => ("dmint", "x: int | i128", "動的 modint にする"),
        _ => return None,
    };
    Some(Sig::new(
        t,
        vec![arg.into()],
        &format!(" -> {t}"),
        Some(doc.into()),
    ))
}

/// 名前の位置の出現の指す先。今の版か古い版（位置をずらして）で引く。
fn targets_at(v: &View, span: Span) -> Vec<Target> {
    let old = if v.is_current() {
        Some(span)
    } else {
        v.cur_span_to_old(span)
    };
    let Some(ix) = v.snap.names.as_ref() else {
        return Vec::new();
    };
    old.and_then(|o| ix.occs.iter().find(|x| x.span == o))
        .map(|o| o.targets.clone())
        .unwrap_or_default()
}

/// 足りない閉じ括弧をカーソルの後ろへ補った本文の解析（7.10 の 1）。
fn with_closers(views: &Views, off: u32) -> Option<Snapshot> {
    let cur = views.cur;
    let text = cur.index.text();
    let closers = crate::complete::missing_closers(&cur.front.tokens, off);
    if closers.is_empty() {
        return None;
    }
    let mut t = text[..off as usize].to_vec();
    t.extend_from_slice(closers.as_bytes());
    t.extend_from_slice(&text[off as usize..]);
    Some(analysis::analyze(&t, 0, cur.index.encoding()))
}

/// `f(` の呼び出し先。
fn name_sigs(views: &Views, span: Span, name: &str, off: u32) -> Vec<Sig> {
    // 今の版（か名前解決まで届いた古い版）の出現の表
    if let Some(v) = views.names.as_ref() {
        let ts = targets_at(v, span);
        if !ts.is_empty() {
            let typed = views.typed.as_ref().map(|t| t.snap).unwrap_or(v.snap);
            return ts
                .iter()
                .flat_map(|t| target_sigs(v.snap, typed, t, false))
                .collect();
        }
    }
    // 1. 閉じ括弧を補った本文
    if let Some(s) = with_closers(views, off) {
        let v = View::current(&s);
        let ts = targets_at(&v, span);
        if !ts.is_empty() {
            return ts
                .iter()
                .flat_map(|t| target_sigs(&s, &s, t, false))
                .collect();
        }
    }
    // 2. 古い版で綴りで引く。無ければ組み込み
    if let Some(v) = views.typed.as_ref().or(views.names.as_ref())
        && let Some(s) = nav::sym_by_spelling(v, span.lo, name)
    {
        return target_sigs(v.snap, v.snap, &Target::Sym(s), false);
    }
    match Builtin::from_name(name) {
        Some(b) => target_sigs(views.cur, views.cur, &Target::Builtin(b), false),
        None => Vec::new(),
    }
}

/// `式.名前(` の呼び出し先。
fn method_sigs(views: &Views, span: Span, name: &str, recv: Option<Span>, off: u32) -> Vec<Sig> {
    let from_snap = |s: &Snapshot, v: &View| -> Vec<Sig> {
        let ts = targets_at(v, span);
        let old = if v.is_current() {
            Some(span)
        } else {
            v.cur_span_to_old(span)
        };
        let recv_ty = old
            .and_then(|o| s.names.as_ref()?.method_recv.get(&o.lo).copied())
            .and_then(|(b, id)| {
                let ix = s.names.as_ref()?;
                let inst = ix.bodies[b as usize].insts.first()?;
                s.front
                    .typed
                    .as_ref()?
                    .expr_types
                    .get(&(*inst, id))
                    .cloned()
            });
        ts.iter()
            .flat_map(|t| match t {
                Target::BuiltinMethod(m) => builtin_docs::method(recv_ty.as_ref(), m)
                    .map(|d| doc_sigs(d, false))
                    .unwrap_or_default(),
                _ => target_sigs(s, s, t, true),
            })
            .collect()
    };
    if let Some(v) = views.typed.as_ref() {
        let r = from_snap(v.snap, v);
        if !r.is_empty() {
            return r;
        }
    }
    if let Some(s) = with_closers(views, off) {
        let r = from_snap(&s, &View::current(&s));
        if !r.is_empty() {
            return r;
        }
    }
    // 古い版で受け手の名前の型を綴りで引く
    let (Some(r), Some(v)) = (recv, views.typed.as_ref()) else {
        return Vec::new();
    };
    let text = views.cur.index.text();
    let rname = String::from_utf8_lossy(&text[r.lo as usize..r.hi as usize]).to_string();
    let Some(ix) = v.snap.names.as_ref() else {
        return Vec::new();
    };
    let tys: Vec<Ty> = nav::sym_by_spelling(v, r.lo, &rname)
        .and_then(|s| ix.sym_types.get(&s))
        .map(|ts| ts.iter().map(|(_, t)| t.clone()).collect())
        .unwrap_or_default();
    let hir = v.snap.front.hir.as_ref();
    let mut out = Vec::new();
    for t in &tys {
        let methods: &[FnId] = match (t, hir) {
            (Ty::Struct(s, _), Some(h)) => &h.structs[s.index()].methods,
            (Ty::Enum(e), Some(h)) => &h.enums[e.index()].methods,
            _ => &[],
        };
        for f in methods {
            if hir.is_some_and(|h| v.snap.interner.resolve(h.func(*f).name) == name) {
                out.extend(fn_sig(v.snap, v.snap, *f, true));
            }
        }
        if let Some(d) = builtin_docs::method(Some(t), name) {
            out.extend(doc_sigs(d, false));
        }
    }
    out
}

/// 書き下しの型（改行で区切った多重定義）から型の列を作る。
fn doc_sigs(d: builtin_docs::Doc, skip_first: bool) -> Vec<Sig> {
    let text = d.text();
    d.sig
        .lines()
        .map(|l| Sig::from_text(l, &text, skip_first))
        .collect()
}

fn target_sigs(snap: &Snapshot, typed: &Snapshot, t: &Target, method: bool) -> Vec<Sig> {
    if let Target::Builtin(b) = t {
        return doc_sigs(builtin_docs::builtin(*b), method);
    }
    let Some(hir) = snap.front.hir.as_ref() else {
        return Vec::new();
    };
    match t {
        Target::Sym(s) => match &hir.sym(*s).kind {
            SymbolKind::Fn(f) => fn_sig(snap, typed, *f, method).into_iter().collect(),
            SymbolKind::Struct(st) => {
                let s = &hir.structs[st.index()];
                let params = s
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        let ty = nav::field_type(snap, *st, i as u32).unwrap_or_default();
                        format!("{}: {ty}", snap.interner.resolve(f.name))
                    })
                    .collect();
                vec![Sig::new(snap.interner.resolve(s.name), params, "", None)]
            }
            _ => closure_sig(snap, *s).into_iter().collect(),
        },
        _ => Vec::new(),
    }
}

/// 利用者の関数・メソッド：仮引数の名前、渡し方、型注釈か推論した型（すべてのインスタンスで同じとき）、既定値。
fn fn_sig(snap: &Snapshot, typed: &Snapshot, f: FnId, method: bool) -> Option<Sig> {
    let hir = snap.front.hir.as_ref()?;
    let func = hir.func(f);
    let detail = nav::fn_detail(snap, f)?;
    let head_end = detail.find('(').unwrap_or(detail.len());
    let head = &detail[..head_end];
    let text = snap.index.text();
    // 型：注釈か、すべてのインスタンスで同じ推論の型
    let th = typed.front.typed.as_ref();
    let same_hir = std::ptr::eq(snap, typed);
    let inferred = |i: usize| -> Option<String> {
        let t = th.filter(|_| same_hir)?;
        let mut tys = t
            .instances
            .iter()
            .filter(|x| x.kind == kpc_sema::typed::InstanceKind::Fn(f))
            .map(|x| x.params.get(i).cloned());
        let first = tys.next()??;
        if first == Ty::Error {
            return None;
        }
        tys.all(|x| x.as_ref() == Some(&first))
            .then(|| first.show(hir, &snap.interner).to_string())
    };
    let mut params = Vec::new();
    for (i, p) in func.params.iter().enumerate() {
        if p.is_self {
            if method {
                continue;
            }
            params.push("self".to_string());
            continue;
        }
        let mode = match p.mode {
            PassMode::Ref => "ref ",
            PassMode::Mut => "mut ",
            _ => "",
        };
        let name = snap.interner.resolve(hir.sym(p.sym).name);
        let ty = match &p.ty {
            Some(t) => Some(
                String::from_utf8_lossy(
                    &text[hir.span(t.id).lo as usize..hir.span(t.id).hi as usize],
                )
                .to_string(),
            ),
            None => inferred(i),
        };
        let mut s = format!("{mode}{name}");
        if let Some(t) = ty {
            s.push_str(&format!(": {t}"));
        }
        if let Some(d) = &p.default {
            let sp = hir.span(d.id);
            s.push_str(&format!(
                " = {}",
                String::from_utf8_lossy(&text[sp.lo as usize..sp.hi as usize])
            ));
        }
        params.push(s);
    }
    let tail = detail.rfind(')').map(|i| &detail[i + 1..]).unwrap_or("");
    let tail = tail.split(" — ").next().unwrap_or("");
    Some(Sig::new(head, params, tail, None))
}

/// クロージャを持つ変数：仮引数と戻り値の型。
fn closure_sig(snap: &Snapshot, s: SymbolId) -> Option<Sig> {
    let hir = snap.front.hir.as_ref()?;
    let typed = snap.front.typed.as_ref()?;
    let ix = snap.names.as_ref()?;
    let (_, ty) = ix.sym_types.get(&s)?.first()?;
    let Ty::Closure(c) = ty else { return None };
    let tc = typed.closures.get(*c as usize)?;
    let hc = hir.closure(tc.closure);
    let params = hc
        .params
        .iter()
        .zip(&tc.params)
        .map(|(p, t)| {
            let n = snap.interner.resolve(hir.sym(p.sym).name);
            match t {
                Ty::Error => n.to_string(),
                t => format!("{n}: {}", t.show(hir, &snap.interner)),
            }
        })
        .collect();
    let name = snap.interner.resolve(hir.sym(s).name);
    Some(Sig::new(
        name,
        params,
        &format!(" -> {}", tc.ret.show(hir, &snap.interner)),
        None,
    ))
}
