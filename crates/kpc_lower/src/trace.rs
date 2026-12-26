//! `watch` の下げ（可視化 3.2。`kpc build --trace` だけ）。変数を登録する文と、値を JSON に
//! 書く型ごとの補助関数 `kp_json_<型>(s, x)` を作る。見比べる側は断片 `trace.cpp` と文字列化。

use crate::build::{Builder, FnCx};
use crate::helpers::tuple_get;
use crate::ir::*;
use kpc_sema::hir::*;
use kpc_sema::ty::{CollTy, OpaqueTy, Ty};
use kpc_sema::watch::View;

impl Builder<'_> {
    /// `kp_watch<T> kp_w1 = kp_watch<T>(場所, 名前, 型, 見せ方, 番地, JSON にする関数);`。
    /// 宣言した変数がスコープを出るときに外れる。
    pub(crate) fn watch_stmt(
        &mut self,
        cx: &mut FnCx,
        s: &HirStmt,
        items: &[HirWatch],
        out: &mut Vec<CStmt>,
    ) {
        for it in items {
            let HirExprKind::Var(sym) = it.var.kind else {
                panic!("変換器のバグ: watch の対象が変数でない")
            };
            let t = self.sym_ty(cx, sym);
            let mut ct = self.cty(&t);
            let mut json = self.json_fn(&t);
            if cx.bool_refs.contains(&sym) {
                ct = CType::Char;
                json = "kp_json_cbool".into();
            }
            // セグ木のグローバルは `std::optional` なので、作る前は null にする
            let opt = self.is_opt(sym);
            let var = if opt {
                CExpr::Var(self.var_name(cx, sym))
            } else {
                self.var_expr(cx, sym)
            };
            let class = if opt { "kp_watch_opt" } else { "kp_watch" };
            let ty = CType::Named(format!("{class}<{}>", ct.cpp()));
            let view = match it.view {
                Some((v, _)) => self.interner.resolve(v).to_string(),
                None => View::of(&t).name().to_string(),
            };
            let text = |s: String| CExpr::Lit(CLit::Str(s.into_bytes()));
            let shown = match &t {
                Ty::Acl(_) => "segtree".to_string(),
                _ => t.show(self.hir, self.interner).to_string(),
            };
            let line = self.pos(self.span(s.id)).line;
            let args = vec![
                CExpr::Raw(self.watches.to_string()),
                text(self.interner.resolve(self.hir.sym(sym).name).to_string()),
                text(shown),
                text(view),
                CExpr::Raw(line.to_string()),
                CExpr::Unary("&", Box::new(var)),
                CExpr::Raw(json),
            ];
            self.watches += 1;
            out.push(CStmt::Decl {
                ty: ty.clone(),
                name: self.fresh(cx, "w"),
                init: Some(CExpr::Construct { ty, args }),
                konst: false,
            });
        }
    }

    /// 式の前置きを足す。中に別の行の文があれば（複数行の値の `if` など）、続きの代入が元の文の
    /// 行で記録されるように位置を戻す。
    pub(crate) fn extend_pre(&self, s: &HirStmt, pre: Vec<CStmt>, out: &mut Vec<CStmt>) {
        let back = self.trace && has_line(&pre);
        out.extend(pre);
        if back {
            out.push(CStmt::Line(self.span(s.id)));
        }
    }

    /// 値を JSON にして `s` に足す関数の名前。
    fn json_fn(&mut self, t: &Ty) -> String {
        let scalar = match t {
            Ty::Int => Some("kp_json_int"),
            Ty::I128 => Some("kp_json_i128"),
            Ty::Float => Some("kp_json_float"),
            Ty::F80 => Some("kp_json_f80"),
            Ty::Bool => Some("kp_json_bool"),
            Ty::Char => Some("kp_json_char"),
            Ty::Str => Some("kp_json_str"),
            _ => None,
        };
        if let Some(s) = scalar {
            return s.to_string();
        }
        let ct = self.cty(t).cpp();
        if let Ty::Mint(_) | Ty::Dmint(_) = t {
            return format!("kp_json_mint<{ct}>");
        }
        let name = format!("kp_json_{}", self.mangle(t));
        if !self.helper_names.insert(name.clone()) {
            return name;
        }
        let body = match t {
            Ty::Tuple(ts) => {
                let mut b = vec!["    s += '[';".to_string()];
                for (i, e) in ts.iter().enumerate() {
                    if i > 0 {
                        b.push("    s += ',';".into());
                    }
                    let f = self.json_fn(e);
                    b.push(format!("    {f}(s, {});", tuple_get("x", i, ts.len())));
                }
                b.push("    s += ']';".into());
                b.join("\n")
            }
            Ty::Struct(sid, args) => {
                let names: Vec<String> = self.hir.structs[sid.index()]
                    .fields
                    .iter()
                    .map(|f| self.interner.resolve(f.name).to_string())
                    .collect();
                let mut b = vec!["    s += '{';".to_string()];
                for (i, (ft, member)) in self
                    .field_tys(*sid, args)
                    .iter()
                    .zip(self.field_names(*sid))
                    .enumerate()
                {
                    let sep = if i > 0 { "," } else { "" };
                    b.push(format!("    s += \"{sep}\\\"{}\\\":\";", names[i]));
                    let f = self.json_fn(ft);
                    b.push(format!("    {f}(s, x.{member});"));
                }
                b.push("    s += '}';".into());
                b.join("\n")
            }
            Ty::Enum(eid) => {
                let names: Vec<String> = self.hir.enums[eid.index()]
                    .variants
                    .iter()
                    .map(|(v, _)| format!("\"{}\"", self.interner.resolve(*v)))
                    .collect();
                format!(
                    "    static const char* const names[] = {{{}}};\n    kp_json_str(s, names[(int)x]);",
                    names.join(", ")
                )
            }
            Ty::Vec(e) => {
                let f = match **e {
                    Ty::Bool => "kp_json_cbool".to_string(),
                    _ => self.json_fn(e),
                };
                let e = self.elem_storage(e).cpp();
                json_list("x", &e, &format!("{f}(s, e);"))
            }
            Ty::Coll(k, ts) => {
                let e = self.cty(&ts[0]).cpp();
                let f = self.json_fn(&ts[0]);
                match k {
                    CollTy::Map | CollTy::HashMap => {
                        let v = self.cty(&ts[1]).cpp();
                        let g = self.json_fn(&ts[1]);
                        let e = format!("std::pair<const {e}, {v}>");
                        let item = |s: &str| {
                            format!(
                                "{s} += '['; {f}({s}, e.first); {s} += ','; {g}({s}, e.second); {s} += ']';"
                            )
                        };
                        if *k == CollTy::HashMap {
                            json_sorted(&e, &item("t"))
                        } else {
                            json_list("x", &e, &item("s"))
                        }
                    }
                    CollTy::Option => format!(
                        "    if (x.has_value()) {{\n        {f}(s, *x);\n    }} else {{\n        s += \"null\";\n    }}"
                    ),
                    CollTy::HashSet => json_sorted(&e, &format!("{f}(t, e);")),
                    // 中の配列は、位置 i の子が 2i + 1・2i + 2 の二分木
                    CollTy::MinHeap | CollTy::MaxHeap => json_list(
                        &format!("kp_heap_items<{ct}>::get(x)"),
                        &e,
                        &format!("{f}(s, e);"),
                    ),
                    _ => json_list("x", &e, &format!("{f}(s, e);")),
                }
            }
            Ty::Acl(i) => {
                let site = self.typed.acl_sites[*i as usize].s.clone();
                let f = self.json_fn(&site);
                let st = self.cty(&site).cpp();
                // `get` は遅延の作用を下ろして中を書き換えるので、写しを読む
                format!(
                    "    {ct} y = x;\n    const int n = y.max_right(0, kp_json_yes<{st}>{{}});\n    std::vector<{st}> v;\n    for (int i = 0; i < n && i < kp_json_left; i++) {{\n        v.push_back(y.get(i));\n    }}\n{}",
                    json_list("v", &st, &format!("{f}(s, e);")).replace(
                        "s += ']';",
                        "kp_json_cut |= (int)v.size() < n;\n    s += ']';"
                    )
                )
            }
            Ty::Opaque(OpaqueTy::IntervalSet) => json_list(
                "x.m",
                "std::pair<const i64, i64>",
                "s += '['; kp_json_int(s, e.first); s += ','; kp_json_int(s, e.second); s += ']';",
            ),
            Ty::Opaque(OpaqueTy::Dsu) => {
                // 頂点ごとの代表の頂点。`leader` は経路を縮めて書き換えるので、写しを読む
                let head = "    atcoder::dsu y = x;\n    std::vector<i64> v;\n    for (const std::vector<int>& g : y.groups()) {\n        for (const int& i : g) {\n            v.resize(std::max(v.size(), (std::size_t)i + 1));\n            v[(std::size_t)i] = y.leader(i);\n        }\n    }\n";
                format!("{head}{}", json_list("v", "i64", "kp_json_int(s, e);"))
            }
            _ => panic!("変換器のバグ: 記録できない型 {t}"),
        };
        let sig = format!("void {name}(std::string& s, const {ct}& x)");
        self.helpers.push(GenHelper {
            name: name.clone(),
            decl: format!("{sig};"),
            def: format!("{sig} {{\n{body}\n}}"),
            debug_def: None,
            functor: false,
            debug: false,
        });
        name
    }
}

/// `iter` の要素を `[...]` にする。要素の上限（断片の `kp_json_left`）で打ち切る。
fn json_list(iter: &str, elem: &str, item: &str) -> String {
    format!(
        "    s += '[';\n    bool first = true;\n    for (const {elem}& e : {iter}) {{\n        if (kp_json_stop(s, first)) {{\n            break;\n        }}\n        {}\n    }}\n    kp_json_left -= first;\n    s += ']';",
        item.replace("; ", ";\n        ")
    )
}

/// ハッシュの入れ物の要素。並びが実行ごとに変わらないよう、JSON の文字列の順に並べる。
fn json_sorted(elem: &str, item: &str) -> String {
    format!(
        "    std::vector<std::string> v;\n    const int left = kp_json_left;\n    for (const {elem}& e : x) {{\n        kp_json_left = left;\n        std::string t;\n        {}\n        v.push_back(t);\n    }}\n    kp_json_left = left;\n    kp_json_sorted(s, v);",
        item.replace("; ", ";\n        ")
    )
}

/// 文の位置を含むか（中に別の文があるか）。
fn has_line(ss: &[CStmt]) -> bool {
    ss.iter().any(|s| match s {
        CStmt::Line(_) => true,
        CStmt::If { then, els, .. } => has_line(then) || has_line(els),
        CStmt::While { body, .. }
        | CStmt::For { body, .. }
        | CStmt::RangeFor { body, .. }
        | CStmt::Block(body)
        | CStmt::DebugOnly(body) => has_line(body),
        _ => false,
    })
}
