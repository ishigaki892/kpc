//! 型ごとに生成する補助関数（C++出力 8.2）。print・tostr・read・比較（less・eq）。
//!
//! 要求された型の補助関数の宣言と本体を C++ の文字列で作り、名前を返す。本体が別の補助関数を
//! 要求したら（タプルの print が要素の print を要求するなど）その場で作る。名前は `kp_` と
//! 型の名前（5.3）から組み立てるので、型ごとに一意になる。read の補助関数はデバッグ用では
//! `_c` 付きの名前で、最後に位置を受け取り、読み込みの検査付きの版を呼ぶ（3.4）。

use crate::build::{Builder, user_name};
use crate::ir::*;
use kpc_sema::hir::{HirReadLen, HirReadType, HirReadTypeKind, OverloadOp, StructId};
use kpc_sema::ty::{CollTy, Ty};
use kpc_sema::typed::InstanceKind;

impl Builder<'_> {
    fn add_helper(&mut self, name: &str, decl: String, def: String, functor: bool) {
        self.helpers.push(GenHelper {
            name: name.to_string(),
            decl,
            def,
            debug_def: None,
            functor,
            debug: false,
        });
    }

    // ================================================================
    // print
    // ================================================================

    /// `print` で 1 つの値を出す関数の名前と、区切りの引数を取るか（配列）。
    pub(crate) fn print_fn(&mut self, t: &Ty) -> (String, bool) {
        self.use_rt(RuntimeId::Out);
        let scalar = match t {
            Ty::Int => Some("kp_print_int"),
            Ty::I128 => Some("kp_print_i128"),
            Ty::Float => Some("kp_print_float"),
            Ty::F80 => Some("kp_print_f80"),
            Ty::Bool => Some("kp_print_bool"),
            Ty::Char => Some("kp_print_char"),
            Ty::Str => Some("kp_print_str"),
            _ => None,
        };
        if let Some(s) = scalar {
            return (s.to_string(), false);
        }
        if let Ty::Mint(_) | Ty::Dmint(_) = t {
            return (format!("kp_print_mint<{}>", self.cty(t).cpp()), false);
        }
        let name = format!("kp_print_{}", self.mangle(t));
        let is_vec = matches!(t, Ty::Vec(_));
        if self.helper_names.insert(name.clone()) {
            let ct = self.cty(t).cpp();
            let (decl, def) = match t {
                Ty::Tuple(ts) => {
                    let mut body = Vec::new();
                    for (i, e) in ts.iter().enumerate() {
                        if i > 0 {
                            body.push("    kp_out_char(' ');".to_string());
                        }
                        let get = tuple_get("x", i, ts.len());
                        body.push(format!("    {};", self.print_call(e, &get, "\" \"")));
                    }
                    let sig = format!("void {name}(const {ct}& x)");
                    (
                        format!("{sig};"),
                        format!("{sig} {{\n{}\n}}", body.join("\n")),
                    )
                }
                Ty::Vec(e) => {
                    let elem = if **e == Ty::Bool {
                        "(bool)v[i]".to_string()
                    } else {
                        "v[i]".to_string()
                    };
                    let (between, call, uses_sep) = match &**e {
                        Ty::Vec(_) => (
                            "kp_out_char('\\n');",
                            self.print_call(e, &elem, "\" \""),
                            false,
                        ),
                        Ty::Tuple(_) => (
                            "kp_out_char('\\n');",
                            self.print_call(e, &elem, "\" \""),
                            false,
                        ),
                        _ => ("kp_out_str(sep);", self.print_call(e, &elem, "sep"), true),
                    };
                    let sep = if uses_sep { " sep" } else { "" };
                    let sig = format!("void {name}(const {ct}& v, const std::string&{sep})");
                    (
                        format!("{sig};"),
                        format!(
                            "{sig} {{\n    for (std::size_t i = 0; i < v.size(); i++) {{\n        if (i > 0) {{\n            {between}\n        }}\n        {call};\n    }}\n}}"
                        ),
                    )
                }
                _ => panic!("変換器のバグ: print できない型 {t}"),
            };
            self.add_helper(&name, decl, def, false);
        }
        (name, is_vec)
    }

    /// 値 `x`（C++ の式の文字列）を出す呼び出し。
    fn print_call(&mut self, t: &Ty, x: &str, sep: &str) -> String {
        let (f, takes_sep) = self.print_fn(t);
        if takes_sep {
            format!("{f}({x}, {sep})")
        } else {
            format!("{f}({x})")
        }
    }

    // ================================================================
    // tostr（f 文字列・str(x)）
    // ================================================================

    pub(crate) fn tostr_fn(&mut self, t: &Ty) -> String {
        self.use_rt(RuntimeId::Out);
        let scalar = match t {
            Ty::Int => Some("kp_tostr_int"),
            Ty::I128 => Some("kp_tostr_i128"),
            Ty::Float => Some("kp_tostr_float"),
            Ty::F80 => Some("kp_tostr_f80"),
            Ty::Bool => Some("kp_tostr_bool"),
            Ty::Char => Some("kp_tostr_char"),
            Ty::Str => Some("kp_tostr_str"),
            _ => None,
        };
        if let Some(s) = scalar {
            return s.to_string();
        }
        if let Ty::Mint(_) | Ty::Dmint(_) = t {
            return format!("kp_tostr_mint<{}>", self.cty(t).cpp());
        }
        let name = format!("kp_tostr_{}", self.mangle(t));
        if self.helper_names.insert(name.clone()) {
            let ct = self.cty(t).cpp();
            let mut body = vec!["    std::string s;".to_string()];
            match t {
                Ty::Tuple(ts) => {
                    for (i, e) in ts.iter().enumerate() {
                        if i > 0 {
                            body.push("    s += ' ';".into());
                        }
                        let f = self.tostr_fn(e);
                        body.push(format!("    s += {f}({});", tuple_get("x", i, ts.len())));
                    }
                }
                Ty::Vec(e) => {
                    let f = self.tostr_fn(e);
                    let between = match &**e {
                        Ty::Vec(_) | Ty::Tuple(_) => "'\\n'",
                        _ => "' '",
                    };
                    let elem = if **e == Ty::Bool {
                        "(bool)x[i]"
                    } else {
                        "x[i]"
                    };
                    body.push(format!(
                        "    for (std::size_t i = 0; i < x.size(); i++) {{\n        if (i > 0) {{\n            s += {between};\n        }}\n        s += {f}({elem});\n    }}"
                    ));
                }
                _ => panic!("変換器のバグ: 文字列にできない型 {t}"),
            }
            body.push("    return s;".into());
            let sig = format!("std::string {name}(const {ct}& x)");
            self.add_helper(
                &name,
                format!("{sig};"),
                format!("{sig} {{\n{}\n}}", body.join("\n")),
                false,
            );
        }
        name
    }

    // ================================================================
    // read
    // ================================================================

    /// read の型の名前（5.3）。
    fn read_name(rt: &HirReadType) -> String {
        match &rt.kind {
            HirReadTypeKind::Int => "int".into(),
            HirReadTypeKind::Int1 => "int1".into(),
            HirReadTypeKind::I128 => "i128".into(),
            HirReadTypeKind::Float => "float".into(),
            HirReadTypeKind::F80 => "f80".into(),
            HirReadTypeKind::Str => "str".into(),
            HirReadTypeKind::Char => "char".into(),
            HirReadTypeKind::Line => "line".into(),
            HirReadTypeKind::Mint(p) => {
                format!("mint{}", p.map_or("_mod".into(), |v| v.to_string()))
            }
            HirReadTypeKind::Dmint(k) => format!("dmint{}", k.unwrap_or(0)),
            HirReadTypeKind::Tuple(ts) => {
                let mut s = "tup".to_string();
                for t in ts {
                    s.push('_');
                    s.push_str(&Self::read_name(t));
                }
                s + "_end"
            }
            HirReadTypeKind::Array { elem, len } => {
                let head = match len {
                    HirReadLen::Expr(_) => "vec",
                    HirReadLen::Prefixed => "pvec",
                    HirReadLen::ToEof => "evec",
                };
                format!("{head}_{}", Self::read_name(elem))
            }
        }
    }

    /// 読み込んだ値の型（`int1` は `int`、`line` は `str`）。
    pub(crate) fn read_ty(&self, rt: &HirReadType) -> Ty {
        match &rt.kind {
            HirReadTypeKind::Int | HirReadTypeKind::Int1 => Ty::Int,
            HirReadTypeKind::I128 => Ty::I128,
            HirReadTypeKind::Float => Ty::Float,
            HirReadTypeKind::F80 => Ty::F80,
            HirReadTypeKind::Str | HirReadTypeKind::Line => Ty::Str,
            HirReadTypeKind::Char => Ty::Char,
            HirReadTypeKind::Mint(p) => {
                Ty::Mint(p.or(self.hir.settings.modulus).unwrap_or(0) as u32)
            }
            HirReadTypeKind::Dmint(k) => Ty::Dmint(k.unwrap_or(0) as i32),
            HirReadTypeKind::Tuple(ts) => Ty::Tuple(ts.iter().map(|t| self.read_ty(t)).collect()),
            HirReadTypeKind::Array { elem, .. } => Ty::Vec(Box::new(self.read_ty(elem))),
        }
    }

    /// 型の中の長さの式の数（外側から順に引数で渡す）。
    pub(crate) fn read_len_count(rt: &HirReadType) -> usize {
        match &rt.kind {
            HirReadTypeKind::Tuple(ts) => ts.iter().map(Self::read_len_count).sum(),
            HirReadTypeKind::Array { elem, len } => {
                usize::from(matches!(len, HirReadLen::Expr(_))) + Self::read_len_count(elem)
            }
            _ => 0,
        }
    }

    /// 1 つの値を読む C++ の式。`lens` は残りの長さの引数の名前（先頭から使う）。
    fn read_expr(&mut self, rt: &HirReadType, lens: &mut std::slice::Iter<String>) -> String {
        let dbg = self.mode == Mode::Debug;
        let scalar = match &rt.kind {
            HirReadTypeKind::Int => Some("kp_read_int"),
            HirReadTypeKind::Int1 => Some("kp_read_int1"),
            HirReadTypeKind::I128 => Some("kp_read_i128"),
            HirReadTypeKind::Float => Some("kp_read_float"),
            HirReadTypeKind::F80 => Some("kp_read_f80"),
            HirReadTypeKind::Str => Some("kp_read_str"),
            HirReadTypeKind::Char => Some("kp_read_char"),
            HirReadTypeKind::Line => Some("kp_read_line"),
            _ => None,
        };
        if let Some(f) = scalar {
            return if dbg {
                format!("{f}_c(sp)")
            } else {
                format!("{f}()")
            };
        }
        if let HirReadTypeKind::Mint(_) | HirReadTypeKind::Dmint(_) = rt.kind {
            let t = self.read_ty(rt);
            let ta = self.read_targs(&t)[0].cpp();
            let f = if matches!(t, Ty::Mint(_)) {
                "kp_read_mint"
            } else {
                "kp_read_dmint"
            };
            return if dbg {
                format!("{f}_c<{ta}>(sp)")
            } else {
                format!("{f}<{ta}>()")
            };
        }
        let name = self.read_fn(rt);
        let n = Self::read_len_count(rt);
        let mut args: Vec<String> = lens.by_ref().take(n).cloned().collect();
        if dbg {
            args.push("sp".into());
            format!("{name}_c({})", args.join(", "))
        } else {
            format!("{name}({})", args.join(", "))
        }
    }

    /// modint を読む補助関数の型引数（`mint` は型、`dmint` は `K`）。
    pub(crate) fn read_targs(&self, t: &Ty) -> Vec<CType> {
        match t {
            Ty::Mint(_) => vec![self.cty(t)],
            Ty::Dmint(k) => {
                self.use_rt(RuntimeId::Modint);
                vec![CType::Named(k.to_string())]
            }
            _ => vec![],
        }
    }

    /// タプル・配列を読む補助関数の名前（素の名前。デバッグ用の定義は `_c` 付き）。
    pub(crate) fn read_fn(&mut self, rt: &HirReadType) -> String {
        self.use_rt(RuntimeId::In);
        let name = format!("kp_read_{}", Self::read_name(rt));
        if !self.helper_names.insert(name.clone()) {
            return name;
        }
        let dbg = self.mode == Mode::Debug;
        if dbg {
            self.use_rt(RuntimeId::Conv);
        }
        let t = self.read_ty(rt);
        let ct = self.cty(&t).cpp();
        let n = Self::read_len_count(rt);
        let lens: Vec<String> = (0..n).map(|i| format!("n{i}")).collect();
        let mut params: Vec<String> = lens.iter().map(|l| format!("i64 {l}")).collect();
        if dbg {
            params.push("kp_span sp".into());
        }
        let body = match &rt.kind {
            HirReadTypeKind::Tuple(ts) => {
                let mut it = lens.iter();
                let elems: Vec<String> = ts.iter().map(|x| self.read_expr(x, &mut it)).collect();
                format!("    return {ct}{{{}}};", elems.join(", "))
            }
            HirReadTypeKind::Array { elem, len } => {
                let mut it = lens.iter();
                let count = match len {
                    HirReadLen::Expr(_) => Some(it.next().unwrap().clone()),
                    HirReadLen::Prefixed => Some(if dbg {
                        "kp_read_int_c(sp)".to_string()
                    } else {
                        "kp_read_int()".to_string()
                    }),
                    HirReadLen::ToEof => None,
                };
                let rest: Vec<String> = it.cloned().collect();
                let ex = self.read_expr(elem, &mut rest.iter());
                match count {
                    Some(c) => {
                        let len = if dbg {
                            "kp_len(k, sp)".to_string()
                        } else {
                            "(std::size_t)k".to_string()
                        };
                        format!(
                            "    i64 k = {c};\n    {ct} v;\n    v.reserve({len});\n    for (i64 i = 0; i < k; i++) {{\n        v.push_back({ex});\n    }}\n    return v;"
                        )
                    }
                    None => {
                        let more = if matches!(elem.kind, HirReadTypeKind::Line) {
                            "kp_in_has_line()"
                        } else {
                            "kp_in_has_token()"
                        };
                        format!(
                            "    {ct} v;\n    while ({more}) {{\n        v.push_back({ex});\n    }}\n    return v;"
                        )
                    }
                }
            }
            _ => unreachable!(),
        };
        let fname = if dbg {
            format!("{name}_c")
        } else {
            name.clone()
        };
        let sig = format!("{ct} {fname}({})", params.join(", "));
        self.add_helper(
            &fname,
            format!("{sig};"),
            format!("{sig} {{\n{body}\n}}"),
            false,
        );
        name
    }

    // ================================================================
    // 比較とハッシュ（4.3）
    // ================================================================

    /// 型が `char` を含むか（含めば生成した比較を使う）。
    pub(crate) fn has_char(t: &Ty) -> bool {
        Self::needs_gen_cmp(t)
    }

    /// 順序の比較の関数オブジェクトの型名（`std::less<T>` か生成した `kp_less_<型>`）。
    pub(crate) fn less_ty(&mut self, t: &Ty) -> String {
        self.cmp_ty(t, false)
    }

    /// map の値の型の比較（`kp_chmin_map<M, C>` の `C`）。
    pub(crate) fn map_val_less(&mut self, mt: &Ty) -> String {
        let Ty::Coll(_, ts) = mt else {
            panic!("変換器のバグ: map でない型 {mt}")
        };
        self.less_ty(&ts[1].clone())
    }

    /// 逆順の比較（`minheap`）の関数オブジェクトの型名。
    pub(crate) fn greater_ty(&mut self, t: &Ty) -> String {
        self.cmp_ty(t, true)
    }

    fn cmp_ty(&mut self, t: &Ty, greater: bool) -> String {
        if *t == Ty::Char {
            self.use_rt(RuntimeId::Builtin);
        }
        let name = if greater {
            self.greater_name(t)
        } else {
            self.less_name(t)
        };
        if *t == Ty::Char || !Self::needs_gen_cmp(t) {
            return name;
        }
        if !self.helper_names.insert(name.clone()) {
            return name;
        }
        let ct = self.cty(t).cpp();
        let sig = format!("bool {name}::operator()(const {ct}& a, const {ct}& b) const");
        let (x, y) = if greater { ("b", "a") } else { ("a", "b") };
        let mut debug_body = None;
        let body = match t {
            Ty::Tuple(ts) => {
                let mut lines = Vec::new();
                for (i, e) in ts.iter().enumerate() {
                    let l = self.less_ty(e);
                    let ga = tuple_get(x, i, ts.len());
                    let gb = tuple_get(y, i, ts.len());
                    lines.push(format!(
                        "    if ({l}{{}}({ga}, {gb})) {{\n        return true;\n    }}\n    if ({l}{{}}({gb}, {ga})) {{\n        return false;\n    }}"
                    ));
                }
                lines.push("    return false;".into());
                lines.join("\n")
            }
            // 値の無いものを一番小さいとみなす（C++ の `std::optional` と同じ）。
            Ty::Coll(CollTy::Option, ts) => {
                let l = self.less_ty(&ts[0]);
                format!(
                    "    if (!{x}.has_value() || !{y}.has_value()) {{\n        return {y}.has_value() && !{x}.has_value();\n    }}\n    return {l}{{}}(*{x}, *{y});"
                )
            }
            Ty::Vec(_) | Ty::Coll(..) => {
                let el = match t {
                    Ty::Vec(e) => (**e).clone(),
                    Ty::Coll(_, ts) => ts[0].clone(),
                    _ => unreachable!(),
                };
                let l = self.less_ty(&el);
                format!(
                    "    return std::lexicographical_compare({x}.begin(), {x}.end(), {y}.begin(), {y}.end(), {l}{{}});"
                )
            }
            Ty::Struct(sid, args) => {
                if let Some(f) = self.struct_op(t, Some(OverloadOp::Lt)) {
                    // デバッグ用は、両方の向きで true になる比較を見つける（X0023）
                    self.use_rt(RuntimeId::Less);
                    let sp = self.less_pos(*sid);
                    debug_body = Some(format!(
                        "    const bool r = {f}({x}, {y});\n    if (r && {f}({y}, {x})) {{\n        kp_less_fail(kp_span{{{}, {}}});\n    }}\n    return r;",
                        sp.line, sp.col
                    ));
                    format!("    return {f}({x}, {y});")
                } else {
                    // フィールドの定義順の辞書順（仕様書の表）。
                    let names = self.field_names(*sid);
                    let tys = self.field_tys(*sid, args);
                    let mut lines = Vec::new();
                    for (n, ft) in names.iter().zip(&tys) {
                        let l = self.less_ty(ft);
                        let ga = format!("{x}.{n}");
                        let gb = format!("{y}.{n}");
                        lines.push(format!(
                            "    if ({l}{{}}({ga}, {gb})) {{\n        return true;\n    }}\n    if ({l}{{}}({gb}, {ga})) {{\n        return false;\n    }}"
                        ));
                    }
                    lines.push("    return false;".into());
                    lines.join("\n")
                }
            }
            _ => panic!("変換器のバグ（型推論が通さない型）: {t} の比較"),
        };
        self.add_helper(
            &name,
            format!(
                "struct {name} {{\n    bool operator()(const {ct}& a, const {ct}& b) const;\n}};"
            ),
            format!("{sig} {{\n{body}\n}}"),
            true,
        );
        self.helpers.last_mut().unwrap().debug_def =
            debug_body.map(|b| format!("{sig} {{\n{b}\n}}"));
        name
    }

    /// 構造体の `fn <` の名前の位置。
    fn less_pos(&self, sid: StructId) -> Pos {
        let f = self.hir.structs[sid.index()]
            .methods
            .iter()
            .map(|&f| self.hir.func(f))
            .find(|f| f.method.is_some_and(|(_, x)| x == Some(OverloadOp::Lt)))
            .expect("変換器のバグ: `fn <` が無い");
        self.pos(f.name_span)
    }

    /// 比較に利用者の `fn <` が関わる型か。等しいとみなされる要素どうしが区別できるので、
    /// `sort()`・`sorted()` は安定な並べ替えにする（7.1）。
    pub(crate) fn user_less(&self, t: &Ty) -> bool {
        self.user_less_in(t, &mut Vec::new())
    }

    /// `seen` は調べた構造体（`[T]` を通して自分を含む構造体で止まるように）。
    fn user_less_in(&self, t: &Ty, seen: &mut Vec<Ty>) -> bool {
        match t {
            Ty::Struct(sid, args) => {
                if seen.contains(t) {
                    return false;
                }
                seen.push(t.clone());
                self.struct_op(t, Some(OverloadOp::Lt)).is_some()
                    || self
                        .field_tys(*sid, args)
                        .iter()
                        .any(|f| self.user_less_in(f, seen))
            }
            Ty::Tuple(ts) | Ty::Coll(_, ts) => ts.iter().any(|x| self.user_less_in(x, seen)),
            Ty::Vec(e) => self.user_less_in(e, seen),
            _ => false,
        }
    }

    /// 構造体の利用者の演算子（`fn ==`・`fn <`）か `fn hash` のインスタンスの C++ の名前。
    /// 仮引数がすべてその構造体の版を探す（型推論が必ず作る）。
    pub(crate) fn struct_op(&self, ty: &Ty, op: Option<OverloadOp>) -> Option<String> {
        let Ty::Struct(sid, _) = ty else {
            return None;
        };
        let st = &self.hir.structs[sid.index()];
        let fid = st.methods.iter().copied().find(|&f| {
            let func = self.hir.func(f);
            match op {
                Some(o) => func.method.is_some_and(|(_, x)| x == Some(o)),
                None => {
                    func.method.is_some_and(|(_, x)| x.is_none())
                        && self.interner.resolve(func.name) == "hash"
                }
            }
        })?;
        let (i, _) = self.typed.instances.iter().enumerate().find(|(_, inst)| {
            inst.kind == InstanceKind::Fn(fid) && inst.params.iter().all(|t| t == ty)
        })?;
        self.plan.inst_names[i].clone()
    }

    /// 等しさの式（構造体を含む型は生成した関数オブジェクト）。`a`・`b` は C++ の式の文字列。
    fn eq_str(&mut self, t: &Ty, a: &str, b: &str) -> String {
        if Self::has_struct(t) {
            let e = self.eq_ty(t);
            format!("{e}{{}}({a}, {b})")
        } else if *t == Ty::Char {
            format!("(unsigned char){a} == (unsigned char){b}")
        } else {
            format!("{a} == {b}")
        }
    }

    /// 等しさの関数オブジェクトの型名（4.3・8.2）。構造体を含まない型は `std::equal_to<T>`。
    pub(crate) fn eq_ty(&mut self, t: &Ty) -> String {
        let name = self.eq_name(t);
        if !Self::has_struct(t) || !self.helper_names.insert(name.clone()) {
            return name;
        }
        let ct = self.cty(t).cpp();
        let sig = format!("bool {name}::operator()(const {ct}& a, const {ct}& b) const");
        let body = match t {
            Ty::Struct(sid, args) => {
                if let Some(f) = self.struct_op(t, Some(OverloadOp::Eq)) {
                    format!("    return {f}(a, b);")
                } else if let Some(f) = self.struct_op(t, Some(OverloadOp::Lt)) {
                    format!("    return !{f}(a, b) && !{f}(b, a);")
                } else {
                    let names = self.field_names(*sid);
                    let tys = self.field_tys(*sid, args);
                    let mut parts = Vec::new();
                    for (n, ft) in names.iter().zip(&tys) {
                        parts.push(self.eq_str(ft, &format!("a.{n}"), &format!("b.{n}")));
                    }
                    if parts.is_empty() {
                        "    return true;".to_string()
                    } else {
                        format!("    return {};", parts.join(" && "))
                    }
                }
            }
            Ty::Coll(CollTy::Option, ts) => {
                let e = self.eq_str(&ts[0], "*a", "*b");
                format!("    return a.has_value() == b.has_value() && (!a.has_value() || ({e}));")
            }
            Ty::Tuple(ts) => {
                let mut parts = Vec::new();
                for (i, e) in ts.iter().enumerate() {
                    let ga = tuple_get("a", i, ts.len());
                    let gb = tuple_get("b", i, ts.len());
                    parts.push(self.eq_str(e, &ga, &gb));
                }
                format!("    return {};", parts.join(" && "))
            }
            Ty::Vec(_)
            | Ty::Coll(CollTy::Deque | CollTy::Set | CollTy::MultiSet | CollTy::OrdSet, _) => {
                let inner = match t {
                    Ty::Vec(e) => (**e).clone(),
                    Ty::Coll(_, ts) => ts[0].clone(),
                    _ => unreachable!(),
                };
                let e = self.eq_ty(&inner);
                format!("    return std::ranges::equal(a, b, {e}{{}});")
            }
            _ => panic!("変換器のバグ（型推論が通さない型）: {t} の等しさ"),
        };
        self.add_helper(
            &name,
            format!(
                "struct {name} {{\n    bool operator()(const {ct}& a, const {ct}& b) const;\n}};"
            ),
            format!("{sig} {{\n{body}\n}}"),
            true,
        );
        name
    }

    /// 構造体のフィールドの C++ の名前（定義順）。
    pub(crate) fn field_names(&self, sid: StructId) -> Vec<String> {
        self.hir.structs[sid.index()]
            .fields
            .iter()
            .map(|f| user_name(self.interner.resolve(f.name)))
            .collect()
    }

    /// ハッシュの関数オブジェクトの型名（4.3）。
    pub(crate) fn hash_ty(&mut self, t: &Ty) -> String {
        self.use_rt(RuntimeId::Hash);
        let name = self.hash_name(t);
        if matches!(t, Ty::Int | Ty::I128 | Ty::Char | Ty::Bool | Ty::Str) {
            return name;
        }
        if !self.helper_names.insert(name.clone()) {
            return name;
        }
        let ct = self.cty(t).cpp();
        let sig = format!("std::size_t {name}::operator()(const {ct}& x) const");
        let mut lines = vec!["    u64 h = kp_hash_seed;".to_string()];
        match t {
            Ty::Tuple(ts) => {
                for (i, e) in ts.iter().enumerate() {
                    let h = self.hash_ty(e);
                    lines.push(format!(
                        "    h = kp_hash_mix(h, (u64){h}{{}}({}));",
                        tuple_get("x", i, ts.len())
                    ));
                }
            }
            Ty::Vec(e) => {
                let h = self.hash_ty(e);
                let st = self.elem_storage(e).cpp();
                let el = if **e == Ty::Bool { "(bool)y" } else { "y" };
                lines.push(format!(
                    "    for (const {st}& y : x) {{\n        h = kp_hash_mix(h, (u64){h}{{}}({el}));\n    }}"
                ));
            }
            Ty::Coll(CollTy::Option, ts) => {
                let h = self.hash_ty(&ts[0]);
                lines.push(format!(
                    "    if (x.has_value()) {{\n        h = kp_hash_mix(h, (u64){h}{{}}(*x));\n    }}"
                ));
            }
            Ty::Struct(sid, args) => {
                if let Some(f) = self.struct_op(t, None) {
                    // 利用者の `fn hash` も splitmix64 に通す（4.3）。
                    lines.push(format!(
                        "    h = kp_splitmix64((u64){f}(x) ^ kp_hash_seed);"
                    ));
                } else {
                    let names = self.field_names(*sid);
                    let tys = self.field_tys(*sid, args);
                    for (n, ft) in names.iter().zip(&tys) {
                        let h = self.hash_ty(ft);
                        lines.push(format!("    h = kp_hash_mix(h, (u64){h}{{}}(x.{n}));"));
                    }
                }
            }
            Ty::Enum(_) => {
                lines.push("    h = kp_hash_mix(h, (u64)(i64)x);".into());
            }
            _ => panic!("変換器のバグ（型推論が通さない型）: {t} のハッシュ"),
        }
        lines.push("    return (std::size_t)h;".into());
        self.add_helper(
            &name,
            format!("struct {name} {{\n    std::size_t operator()(const {ct}& x) const;\n}};"),
            format!("{sig} {{\n{}\n}}", lines.join("\n")),
            true,
        );
        name
    }
}

/// タプルの i 番目の要素（`std::pair` は `.first` / `.second`）。
pub(crate) fn tuple_get(x: &str, i: usize, n: usize) -> String {
    if n == 2 {
        format!("{x}.{}", if i == 0 { "first" } else { "second" })
    } else {
        format!("std::get<{i}>({x})")
    }
}
