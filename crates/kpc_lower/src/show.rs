//! `dbg` で、`print` と同じ形にできない値（配列以外のコレクション、構造体、列挙型、範囲など）を
//! 文字列にする型ごとの補助関数 `kp_show_<型>(x)`（C++出力 8.2）。デバッグ用だけに出る。
//! 形は `{1, 2}`・`{1: "a"}`・`P { a: 1 }`・`C::Green`・`(1, 2)`・`[1, 2]`。

use crate::build::Builder;
use crate::helpers::tuple_get;
use crate::ir::*;
use kpc_sema::ty::{CollTy, OpaqueTy, Ty, strable};

impl Builder<'_> {
    /// `dbg` の値を文字列にする関数。`print` で出せる形は `print` と同じに書く。
    pub(crate) fn dbg_fn(&mut self, t: &Ty) -> String {
        if strable(t) {
            self.tostr_fn(t)
        } else {
            self.show_fn(t)
        }
    }

    /// ほかの値の中にある値。文字列と文字は引用符で囲み、入れ子の境目が分かるようにする。
    fn show_fn(&mut self, t: &Ty) -> String {
        match t {
            Ty::Str => return "kp_show_str".into(),
            Ty::Char => return "kp_show_char".into(),
            Ty::Range => {
                self.use_rt(RuntimeId::Range);
                return "kp_show_range<kp_range>".into();
            }
            Ty::Int | Ty::I128 | Ty::Float | Ty::F80 | Ty::Bool | Ty::Mint(_) | Ty::Dmint(_) => {
                return self.tostr_fn(t);
            }
            _ => {}
        }
        let name = format!("kp_show_{}", self.mangle(t));
        if !self.helper_names.insert(name.clone()) {
            return name;
        }
        let ct = self.cty(t).cpp();
        let body = match t {
            Ty::Tuple(ts) => {
                let mut parts = Vec::new();
                for (i, e) in ts.iter().enumerate() {
                    let f = self.show_fn(e);
                    parts.push(format!("{f}({})", tuple_get("x", i, ts.len())));
                }
                format!("    return \"(\" + {} + \")\";", parts.join(" + \", \" + "))
            }
            Ty::Struct(sid, args) => {
                let st = &self.hir.structs[sid.index()];
                let head = self.interner.resolve(st.name).to_string();
                let names: Vec<String> = st
                    .fields
                    .iter()
                    .map(|f| self.interner.resolve(f.name).to_string())
                    .collect();
                let mut b = vec![format!("    std::string s = \"{head} {{\";")];
                for (i, (ft, member)) in self
                    .field_tys(*sid, args)
                    .iter()
                    .zip(self.field_names(*sid))
                    .enumerate()
                {
                    let sep = if i > 0 { ", " } else { " " };
                    let f = self.show_fn(ft);
                    b.push(format!(
                        "    s += \"{sep}{}: \" + {f}(x.{member});",
                        names[i]
                    ));
                }
                b.push("    return s + \" }\";".into());
                b.join("\n")
            }
            Ty::Enum(eid) => {
                let en = &self.hir.enums[eid.index()];
                let head = self.interner.resolve(en.name).to_string();
                let names: Vec<String> = en
                    .variants
                    .iter()
                    .map(|(v, _)| format!("\"{head}::{}\"", self.interner.resolve(*v)))
                    .collect();
                format!(
                    "    static const char* const names[] = {{{}}};\n    return names[(int)x];",
                    names.join(", ")
                )
            }
            Ty::Vec(e) => {
                let f = self.show_fn(e);
                let item = if **e == Ty::Bool {
                    format!("{f}((bool)e)")
                } else {
                    format!("{f}(e)")
                };
                let e = self.elem_storage(e).cpp();
                show_list(&e, &item, "[]", false)
            }
            Ty::Coll(k, ts) => {
                let e = self.cty(&ts[0]).cpp();
                let f = self.show_fn(&ts[0]);
                match k {
                    CollTy::Map | CollTy::HashMap => {
                        let v = self.cty(&ts[1]).cpp();
                        let g = self.show_fn(&ts[1]);
                        show_list(
                            &format!("std::pair<const {e}, {v}>"),
                            &format!("{f}(e.first) + \": \" + {g}(e.second)"),
                            "{}",
                            *k == CollTy::HashMap,
                        )
                    }
                    // 取り出す順に並べる
                    CollTy::MinHeap | CollTy::MaxHeap => format!(
                        "    {ct} q = x;\n    std::vector<std::string> v;\n    while (!q.empty()) {{\n        v.push_back({f}(q.top()));\n        q.pop();\n    }}\n    return kp_show_join(v, '[', ']');"
                    ),
                    CollTy::Option => format!(
                        "    return x.has_value() ? \"some(\" + {f}(*x) + \")\" : \"none\";"
                    ),
                    CollTy::Deque | CollTy::Vec => show_list(&e, &format!("{f}(e)"), "[]", false),
                    _ => show_list(&e, &format!("{f}(e)"), "{}", *k == CollTy::HashSet),
                }
            }
            Ty::Opaque(OpaqueTy::IntervalSet) => show_list(
                "std::pair<const i64, i64>",
                "std::to_string(e.first) + \"..\" + std::to_string(e.second)",
                "{}",
                false,
            ),
            _ => panic!("変換器のバグ: dbg で出せない型 {t}"),
        };
        let sig = format!("std::string {name}(const {ct}& x)");
        self.helpers.push(GenHelper {
            name: name.clone(),
            decl: format!("{sig};"),
            def: format!("{sig} {{\n{body}\n}}"),
            debug_def: None,
            functor: false,
            debug: true,
        });
        name
    }
}

/// 要素を `, ` で区切って括弧で囲む。ハッシュの入れ物は並びが実行ごとに変わらないように並べ替える。
fn show_list(elem: &str, item: &str, brackets: &str, sort: bool) -> String {
    let (l, r) = brackets.split_at(1);
    let sort = if sort { "    kp_show_sort(v);\n" } else { "" };
    format!(
        "    std::vector<std::string> v;\n    for (const {elem}& e : x) {{\n        v.push_back({item});\n    }}\n{sort}    return kp_show_join(v, '{l}', '{r}');"
    )
}
