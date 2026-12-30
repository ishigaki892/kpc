//! 段階 A（計画と名前）と段階 B（C++ IR を作る）。C++出力 3.1・3.2・5・6 章。
//!
//! 式は「前置きの文の列＋値の式」に下げる（6.1）。評価の順番は Rust と同じ（被演算子・
//! 実引数は左から右、代入は右辺が先）で、C++ で順番が決まっていない所は一時変数で守る。

use crate::coll::{never, tuple_member, value};
use crate::ir::*;
use crate::types::by_value;
use kpc_base::{Interner, SourceFile, Span, StrTable};
use kpc_sema::hir::*;
use kpc_sema::ty::Ty;
use kpc_sema::typed::RootKind;
use kpc_sema::typed::{CallTarget, InstanceId, InstanceKind, OpMark, TypedHir};
use std::collections::BTreeMap;
use std::collections::{BTreeSet, HashMap, HashSet};

/// `<sys/types.h>` が定義していて衝突する名前（C++出力 5.1）。
const AVOID: &[&str] = &[
    "u_char",
    "u_short",
    "u_int",
    "u_long",
    "u_quad_t",
    "u_int8_t",
    "u_int16_t",
    "u_int32_t",
    "u_int64_t",
];

pub fn user_name(base: &str) -> String {
    let n = format!("u_{base}");
    if AVOID.contains(&n.as_str()) {
        n + "_"
    } else {
        n
    }
}

pub fn ctype_basic(t: &Ty) -> CType {
    match t {
        Ty::Int => CType::I64,
        Ty::I128 => CType::I128,
        Ty::Float => CType::F64,
        Ty::F80 => CType::F80,
        Ty::Bool => CType::Bool,
        Ty::Char => CType::Char,
        Ty::Str => CType::Str,
        Ty::Range => CType::Range,
        Ty::Mint(p) => CType::Mint(*p),
        Ty::Dmint(k) => CType::Dmint(*k),
        Ty::Unit => CType::Void,
        Ty::Tuple(ts) if ts.len() == 2 => {
            CType::Pair(Box::new(ctype_basic(&ts[0])), Box::new(ctype_basic(&ts[1])))
        }
        Ty::Tuple(ts) => CType::Tuple(ts.iter().map(ctype_basic).collect()),
        Ty::Vec(e) => match **e {
            Ty::Bool => CType::Vec(Box::new(CType::Char)),
            _ => CType::Vec(Box::new(ctype_basic(e))),
        },
        Ty::Never | Ty::Error => panic!("変換器のバグ: C++ の型にならない型 {t}"),
        // 下げを広げるまで（実装の順番 8）は、ドライバの事前の確かめで止める。
        _ => panic!("変換器のバグ: 下げが未対応の型 {t}"),
    }
}

/// 段階 A の計画（最上位の名前を確定させる）。
pub struct Plan {
    /// InstanceId → C++ の関数名（根は None）。
    pub inst_names: Vec<Option<String>>,
    /// グローバル変数の名前。
    pub globals: HashMap<SymbolId, String>,
    /// 最上位の名前の集合（関数の中の名前はこれを避ける）。
    pub top_names: BTreeSet<String>,
    /// 構造体の型（型引数の組ごと）→ C++ の構造体名。
    pub struct_names: BTreeMap<Ty, String>,
    /// EnumId → C++ の列挙型名。
    pub enum_names: Vec<String>,
    /// キャプチャの計画（7.1・7.2）。
    pub lift: crate::lift::Lift,
    /// 写しで渡す引数・`for` の変数（3.1 の A.8）。
    pub alias: crate::alias::Alias,
    /// どれかの本体がキャプチャする変数（巻き上げの候補）。
    pub captured: HashSet<SymbolId>,
    /// 型付きのクロージャの表の番号 → 構造体の名前（`kp_clos_<n>`）。
    pub closure_names: Vec<String>,
    /// セグ木の名前付き引数 `e`・`id` の識別子（ソースに無ければ None）。
    pub sym_e: Option<kpc_base::Sym>,
    pub sym_id: Option<kpc_base::Sym>,
    /// memo fn のインスタンス → 入れ物の名前（`kp_memo_<インスタンスの名前>`）。
    pub memo_names: HashMap<InstanceId, String>,
    /// 定数のシンボル → C++ の名前（7.5）。
    pub const_names: HashMap<SymbolId, String>,
}

pub fn plan(hir: &Hir, typed: &TypedHir, interner: &Interner) -> Plan {
    let mut top_names = BTreeSet::new();
    let take = |base: String, top: &mut BTreeSet<String>| -> String {
        // 5.4 の衝突のパス：後から来た方に `_2`・`_3` を足す。
        if top.insert(base.clone()) {
            return base;
        }
        let mut k = 2;
        loop {
            let n = format!("{base}_{k}");
            if top.insert(n.clone()) {
                return n;
            }
            k += 1;
        }
    };
    // 構造体・列挙型の名前を先に取る（関数と同じ名前の構造体を C++ で隠さないため）。
    // 型引数のある構造体は、名前の後に型引数の名前を付ける（`u_Node_int`）。
    let struct_names: BTreeMap<Ty, String> = crate::types::struct_types(hir, typed)
        .into_iter()
        .map(|t| {
            let Ty::Struct(s, args) = &t else {
                unreachable!()
            };
            let mut n = user_name(interner.resolve(hir.structs[s.index()].name));
            for a in args {
                n.push('_');
                n.push_str(&a.mangle(hir, interner));
            }
            let n = take(n, &mut top_names);
            (t, n)
        })
        .collect();
    let enum_names: Vec<String> = hir
        .enums
        .iter()
        .map(|en| take(user_name(interner.resolve(en.name)), &mut top_names))
        .collect();
    let mut inst_names: Vec<Option<String>> = Vec::new();
    for inst in &typed.instances {
        match inst.kind {
            InstanceKind::Root(_) => inst_names.push(None),
            InstanceKind::Testcases(t) => {
                // `testcases` の本体は `kp_testcases_<n>`（7.4）。
                inst_names.push(Some(take(
                    format!("kp_testcases_{}", t.index() + 1),
                    &mut top_names,
                )));
            }
            InstanceKind::Fn(f) => {
                let func = hir.func(f);
                // メソッドと演算子は `u_P__名前`・`u_P__op_add`（5.3）。
                let mut base = match &func.method {
                    Some((of, op)) => {
                        let owner = match of {
                            MethodOf::Struct(s) => interner.resolve(hir.structs[s.index()].name),
                            MethodOf::Enum(e) => interner.resolve(hir.enums[e.index()].name),
                        };
                        let m = match op {
                            Some(o) => format!("op_{}", op_name(*o)),
                            None => interner.resolve(func.name).to_string(),
                        };
                        format!("u_{owner}__{m}")
                    }
                    // ネストした関数は親の C++ の名前 + `__` + 関数名（5.3）。
                    None => match inst.parent.and_then(|p| inst_names[p.index()].clone()) {
                        Some(parent) if func.parent.is_some() => {
                            format!("{parent}__{}", interner.resolve(func.name))
                        }
                        _ => user_name(interner.resolve(func.name)),
                    },
                };
                for k in &inst.key {
                    base.push('_');
                    base.push_str(&k.mangle(hir, interner));
                }
                if inst.serial > 0 {
                    base.push_str(&format!("_{}", inst.serial + 1));
                }
                inst_names.push(Some(take(base, &mut top_names)));
            }
        }
    }
    let mut const_names = HashMap::new();
    for c in &hir.consts {
        let base = user_name(interner.resolve(c.name));
        const_names.insert(c.sym, take(base, &mut top_names));
    }
    let mut globals = HashMap::new();
    let mut gsyms: Vec<SymbolId> = typed.global_types.keys().copied().collect();
    gsyms.sort();
    for s in gsyms {
        if let SymbolKind::TopVar { global: true } = hir.sym(s).kind {
            let base = user_name(interner.resolve(hir.sym(s).name));
            globals.insert(s, take(base, &mut top_names));
        }
    }
    let closure_names: Vec<String> = (0..typed.closures.len())
        .map(|i| take(format!("kp_clos_{}", i + 1), &mut top_names))
        .collect();
    let mut memo_names = HashMap::new();
    for (i, inst) in typed.instances.iter().enumerate() {
        if let InstanceKind::Fn(f) = inst.kind
            && hir.func(f).memo.is_some()
            && let Some(n) = &inst_names[i]
        {
            memo_names.insert(
                InstanceId(i as u32),
                take(format!("kp_memo_{n}"), &mut top_names),
            );
        }
    }
    let lift = crate::lift::analyze(hir, typed);
    let alias = crate::alias::analyze(hir, typed);
    let captured = lift.caps.values().flatten().copied().collect();
    Plan {
        inst_names,
        globals,
        top_names,
        struct_names,
        enum_names,
        lift,
        alias,
        captured,
        closure_names,
        sym_e: interner.get("e"),
        sym_id: interner.get("id"),
        memo_names,
        const_names,
    }
}

pub struct Builder<'a> {
    pub hir: &'a Hir,
    pub typed: &'a TypedHir,
    pub interner: &'a Interner,
    pub strs: &'a StrTable,
    pub src: &'a SourceFile,
    pub plan: &'a Plan,
    pub runtime: std::cell::RefCell<BTreeSet<RuntimeId>>,
    /// セグ木の生成の実引数（場所の番号ごと。下げた後で `op` などを関数に切り出す）。
    pub acl_args: HashMap<u32, Vec<HirArg>>,
    pub mode: Mode,
    /// `watch` の記録を入れるか（`kpc build --trace`）。
    pub trace: bool,
    /// 下げた `watch` の変数の数（場所の番号）。
    pub watches: u32,
    /// 型ごとに生成した補助関数（C++出力 8.2）と、その名前。
    pub helpers: Vec<GenHelper>,
    pub helper_names: BTreeSet<String>,
    /// `ordset` を使ったか（pb_ds の include）。
    pub pbds: bool,
    /// 下げる前の確かめで見た構造体（再帰を止める）。
    pub prepared: Vec<Ty>,
    /// ACL の区間として直接書いた範囲 `l..r`。`l > r` はスライスと同じくエラーにする。
    pub strict_ranges: BTreeSet<NodeId>,
    /// 定数（9 段目）と、初期化付きで出した定数の名前。
    pub consts: Vec<(Span, CConst)>,
    pub const_done: HashSet<SymbolId>,
    pub const_init: HashSet<String>,
}

/// 下げた式の値（6.1）。
pub enum Val {
    Expr(CExpr),
    Unit,
    Never,
}

pub struct Lowered {
    pub pre: Vec<CStmt>,
    pub val: Val,
}

#[derive(Clone)]
pub(crate) struct LoopCx {
    pub id: NodeId,
    /// このループの本体を囲む C++ のループの深さ。
    pub depth: usize,
    pub brk: Option<String>,
    pub cont: Option<String>,
    /// `break 値` の行き先の一時変数（式としての `loop`）。
    pub value: Option<String>,
}

/// C++ の関数 1 つを下げる間の状態。
#[derive(Clone)]
pub(crate) struct FnCx {
    pub inst: InstanceId,
    pub names: HashMap<SymbolId, String>,
    pub temp: u32,
    pub label: u32,
    pub loops: Vec<LoopCx>,
    /// 今いる C++ のループの深さ。
    pub depth: usize,
    /// `for mut x in seen`（`[bool]`）の `x`：C++ では `char&` なので読むときに `(bool)` を挟む。
    pub bool_refs: HashSet<SymbolId>,
    /// クロージャの本体の中のキャプチャ：ポインタのメンバーなので `(*u_k)` で参照する（7.1）。
    pub derefs: HashSet<SymbolId>,
    /// ブロックの先頭へ巻き上げた変数：最初の代入を宣言でなく代入にする（7.2）。
    pub hoisted: HashSet<SymbolId>,
    /// memo の入れ物をポインタのメンバーで持つ（クロージャの本体）。
    pub memo_derefs: HashSet<InstanceId>,
    /// 巻き上げた memo の入れ物（定義の位置では空にし直すだけ）。
    pub hoisted_memo: HashSet<FnId>,
}

impl FnCx {
    pub(crate) fn new(inst: InstanceId, names: HashMap<SymbolId, String>) -> FnCx {
        FnCx {
            inst,
            names,
            temp: 0,
            label: 0,
            loops: Vec::new(),
            depth: 0,
            bool_refs: HashSet::new(),
            derefs: HashSet::new(),
            hoisted: HashSet::new(),
            memo_derefs: HashSet::new(),
            hoisted_memo: HashSet::new(),
        }
    }
}

impl<'a> Builder<'a> {
    pub fn pos(&self, span: Span) -> Pos {
        let lc = self.src.line_col(span.lo);
        Pos {
            line: lc.line,
            col: lc.col,
        }
    }

    pub(crate) fn use_rt(&self, id: RuntimeId) {
        self.runtime.borrow_mut().insert(id);
    }

    /// C++ の関数の中のローカルの名前を付ける（5.2）。
    /// C++ の関数の中の名前（5.2）。`extra` はキャプチャ（引数かメンバーで受ける外の変数）。
    pub(crate) fn local_names(
        &self,
        owner: Owner,
        extra: &[SymbolId],
    ) -> HashMap<SymbolId, String> {
        let mut syms: Vec<SymbolId> = (0..self.hir.symbols.len() as u32)
            .map(SymbolId)
            .filter(|s| {
                let sym = self.hir.sym(*s);
                sym.owner == owner
                    && !matches!(
                        sym.kind,
                        SymbolKind::Fn(_) | SymbolKind::TopVar { global: true }
                    )
            })
            .collect();
        syms.extend(extra.iter().copied());
        syms.sort_by_key(|s| (self.hir.sym(*s).decl.lo, *s));
        let mut count: HashMap<String, u32> = HashMap::new();
        for s in &syms {
            *count
                .entry(user_name(self.interner.resolve(self.hir.sym(*s).name)))
                .or_default() += 1;
        }
        let mut next: HashMap<String, u32> = HashMap::new();
        let mut out = HashMap::new();
        for s in syms {
            let base = user_name(self.interner.resolve(self.hir.sym(s).name));
            let n = if count[&base] > 1 || self.plan.top_names.contains(&base) {
                let k = next.entry(base.clone()).or_insert(0);
                *k += 1;
                format!("{base}_{k}")
            } else {
                base
            };
            out.insert(s, n);
        }
        out
    }

    /// ノードの位置。型推論が足したノード（既定値の写し）も引ける（型推論 2.2）。
    pub(crate) fn span(&self, id: NodeId) -> Span {
        self.typed.span(self.hir, id)
    }

    pub(crate) fn sym_ty(&self, cx: &FnCx, s: SymbolId) -> Ty {
        self.sym_ty_in(cx.inst, s)
    }

    /// シンボルの型。キャプチャした変数は持ち主のインスタンス（親をたどる）で引く。
    pub(crate) fn sym_ty_in(&self, inst: InstanceId, s: SymbolId) -> Ty {
        let mut i = Some(inst);
        while let Some(k) = i {
            if let Some(t) = self.typed.sym_types.get(&(k, s)) {
                return t.clone();
            }
            i = self.typed.instance(k).parent;
        }
        if let Some(t) = self.typed.global_types.get(&s) {
            return t.clone();
        }
        panic!("変換器のバグ: 型の無いシンボル {s:?}")
    }

    /// 変数を参照する式（クロージャの中のキャプチャは `(*u_k)`）。
    pub(crate) fn var_expr(&self, cx: &FnCx, s: SymbolId) -> CExpr {
        let v = CExpr::Var(self.var_name(cx, s));
        if cx.derefs.contains(&s) || self.is_opt(s) {
            CExpr::Unary("*", Box::new(v))
        } else {
            v
        }
    }

    pub(crate) fn ty(&self, cx: &FnCx, id: NodeId) -> Ty {
        self.typed.expr_ty(cx.inst, id).clone()
    }

    pub(crate) fn var_name(&self, cx: &FnCx, s: SymbolId) -> String {
        if let Some(n) = self.plan.globals.get(&s) {
            return n.clone();
        }
        if let Some(n) = self.plan.const_names.get(&s) {
            return n.clone();
        }
        cx.names
            .get(&s)
            .cloned()
            .unwrap_or_else(|| panic!("変換器のバグ: 名前の無いシンボル {s:?}"))
    }

    pub(crate) fn fresh(&self, cx: &mut FnCx, kind: &str) -> String {
        cx.temp += 1;
        format!("kp_{kind}{}", cx.temp)
    }

    // ================================================================
    // 関数と main
    // ================================================================

    /// 利用者の関数のインスタンス（memo fn なら外側と本体の 2 つ）。
    pub fn build_fn(&mut self, inst: InstanceId) -> Vec<CFunc> {
        let i = self.typed.instance(inst).clone();
        let InstanceKind::Fn(fid) = i.kind else {
            unreachable!()
        };
        let f = self.hir.func(fid);
        let caps: Vec<SymbolId> = self.plan.lift.caps(Owner::Fn(fid)).to_vec();
        let mut cx = FnCx::new(inst, self.local_names(Owner::Fn(fid), &caps));
        let mut params: Vec<CParam> = f
            .params
            .iter()
            .zip(&i.params)
            .map(|(p, t)| CParam {
                ty: self.cty(t),
                kind: match p.mode {
                    // 小さい値は、元の変数が途中で変わっても影響を受けないように値で受ける
                    PassMode::Plain if by_value(t) => RefKind::Value,
                    PassMode::Plain => RefKind::ConstRef,
                    PassMode::Mut => RefKind::Value,
                    PassMode::Ref => RefKind::Ref,
                },
                name: cx.names[&p.sym].clone(),
            })
            .collect();
        if f.parent.is_some() {
            let names = cx.names.clone();
            params.extend(self.capture_params(inst, fid, &names));
        }
        let mut body = vec![CStmt::DepthGuard(self.pos(self.span(f.id)))];
        self.use_rt(RuntimeId::Depth);
        body.extend(self.fn_body_block(&mut cx, &f.body, &i.ret));
        let name = self.plan.inst_names[inst.index()].clone().unwrap();
        let span = self.span(f.id);
        if f.memo.is_some() {
            let outer = self.memo_outer(inst, params.clone(), span);
            let inner = CFunc {
                name: format!("{name}__body"),
                ret: self.cty(&i.ret),
                params,
                body,
                span,
            };
            return vec![outer, inner];
        }
        vec![CFunc {
            name,
            ret: self.cty(&i.ret),
            params,
            body,
            span,
        }]
    }

    pub fn build_main(&mut self, root: InstanceId) -> Vec<CStmt> {
        let kind = match self.typed.instance(root).kind {
            InstanceKind::Root(k) => k,
            _ => panic!("変換器のバグ: 根でないインスタンス"),
        };
        if kind != RootKind::Top {
            return self.build_gen_main(root, kind);
        }
        let mut cx = FnCx::new(root, self.local_names(Owner::Top, &[]));
        let mut out = Vec::new();
        self.stmts(&mut cx, &self.hir.top, &mut out);
        // 利用者の `fn main` があれば最後に呼ぶ（C++出力 7.5）。
        if let Some((i, _)) = self
            .hir
            .fns
            .iter()
            .enumerate()
            .find(|(_, f)| self.interner.resolve(f.name) == "main" && f.params.is_empty())
            && let Some(inst) = self.typed.instance_of_fn(FnId(i as u32))
        {
            let name = self.plan.inst_names[inst.index()].clone().unwrap();
            out.push(CStmt::Expr(CExpr::call(name, vec![])));
        }
        out
    }

    /// `dbg(x, …)`（3.4 の文の検査ノード）。提出用では引数ごと消える（3.4、14 章）。
    fn dbg(&mut self, cx: &mut FnCx, e: &HirExpr, args: &[HirArg]) -> Lowered {
        // 段階 B は両モードで同じものを作り、段階 C が空にする（CLAUDE.md 4 章の 6）。
        self.use_rt(RuntimeId::Dbg);
        let mut inner = Vec::new();
        let mut parts: Vec<CExpr> = Vec::new();
        for (i, a) in args.iter().filter(|a| a.name.is_none()).enumerate() {
            let sp = self.span(a.value.id);
            let text = String::from_utf8_lossy(&self.src.text()[sp.lo as usize..sp.hi as usize])
                .into_owned();
            let label = format!("{}{text} = ", if i > 0 { ", " } else { "" });
            parts.push(CExpr::Lit(CLit::Str(label.into_bytes())));
            let t = self.ty_of(cx, &a.value);
            let l = self.expr(cx, &a.value);
            inner.extend(l.pre);
            let Val::Expr(v) = l.val else {
                return never(vec![CStmt::DebugOnly(inner)]);
            };
            let v = self.pure_or_temp_force(cx, v, &t, &mut inner);
            let f = self.dbg_fn(&t);
            parts.push(CExpr::call(f, vec![v]));
        }
        let body = parts
            .into_iter()
            .reduce(|a, b| CExpr::Binary("+", Box::new(a), Box::new(b)))
            .unwrap_or(CExpr::Lit(CLit::Str(Vec::new())));
        let p = self.pos(self.span(e.id));
        inner.push(CStmt::Expr(CExpr::call(
            "kp_dbg",
            vec![
                CExpr::Raw(format!("kp_span{{{}, {}}}", p.line, p.col)),
                body,
            ],
        )));
        Lowered {
            pre: vec![CStmt::DebugOnly(inner)],
            val: Val::Unit,
        }
    }

    /// `gen` / `brute` の `main()`（7.5）。代入で作る定数を定義順に初期化してから本体を出す。
    fn build_gen_main(&mut self, root: InstanceId, kind: RootKind) -> Vec<CStmt> {
        let mut out = Vec::new();
        let top = self.typed.root.expect("本体の根");
        let mut kcx = FnCx::new(top, Default::default());
        let mut cs: Vec<ConstId> = (0..self.hir.consts.len() as u32).map(ConstId).collect();
        cs.sort_by_key(|c| self.hir.sym(self.hir.consts[c.index()].sym).decl.lo);
        for c in cs {
            // 最上位の変数を参照する定数は gen / brute から届かない（届けば意味検査が止める）。
            if !self.const_uses_top_var(c) {
                self.const_def(&mut kcx, c, &mut out);
            }
        }
        let (owner, body) = match kind {
            RootKind::Gen => (Owner::Gen, self.hir.gen_body.as_ref()),
            _ => (Owner::Brute, self.hir.brute_body.as_ref()),
        };
        let body = body.expect("変換器のバグ: 根の本体が無い");
        let mut cx = FnCx::new(root, self.local_names(owner, &[]));
        self.stmts(&mut cx, &body.stmts, &mut out);
        if let Some(t) = &body.tail {
            out.push(CStmt::Line(self.span(t.id)));
            let l = self.expr(&mut cx, t);
            out.extend(l.pre);
            if let Val::Expr(v) = l.val {
                self.discard(v, &mut out);
            }
        }
        out
    }

    /// 定数の右辺が最上位の変数（定数でないもの）を参照するか。
    fn const_uses_top_var(&self, c: ConstId) -> bool {
        let mut found = false;
        kpc_sema::visit::expr(self.hir, &self.hir.consts[c.index()].value, &mut |n| {
            if let kpc_sema::visit::Node::Expr(x) = n
                && let HirExprKind::Var(s) = &x.kind
                && !matches!(self.hir.sym(*s).kind, SymbolKind::Const { .. })
            {
                found = true;
            }
        });
        found
    }

    // ================================================================
    // 文
    // ================================================================

    pub(crate) fn stmts(&mut self, cx: &mut FnCx, ss: &[HirStmt], out: &mut Vec<CStmt>) {
        self.hoist(cx, ss, out);
        for s in ss {
            if matches!(s.kind, HirStmtKind::Watch(_)) && !self.trace {
                continue;
            }
            out.push(CStmt::Line(self.span(s.id)));
            self.stmt(cx, s, out);
        }
    }

    /// 定数の定義（7.5）。整数は `constexpr`、リテラルと初期化付きの定数だけでできた値は
    /// 初期化付きの `const`、それ以外は既定値で宣言してここで代入する。
    fn const_def(&mut self, cx: &mut FnCx, c: ConstId, out: &mut Vec<CStmt>) {
        let k = &self.hir.consts[c.index()];
        if !self.const_done.insert(k.sym) {
            return;
        }
        let name = self.plan.const_names[&k.sym].clone();
        let ty = self.sym_ty(cx, k.sym);
        let span = self.hir.sym(k.sym).decl;
        if let (Some(v), Ty::Int | Ty::I128) = (k.int_value, &ty) {
            let init = self.int_lit(v.unsigned_abs(), v < 0, &ty);
            self.const_init.insert(name.clone());
            self.consts.push((
                span,
                CConst {
                    ty: self.cty(&ty),
                    name,
                    init: Some(init),
                    constexpr: true,
                },
            ));
            return;
        }
        let l = self.expr(cx, &k.value);
        let ct = self.cty(&ty);
        match l.val {
            Val::Expr(v) if l.pre.is_empty() && init_const_ty(&ty) && self.foldable(&v) => {
                self.const_init.insert(name.clone());
                self.consts.push((
                    span,
                    CConst {
                        ty: ct,
                        name,
                        init: Some(v),
                        constexpr: false,
                    },
                ));
            }
            val => {
                self.consts.push((
                    span,
                    CConst {
                        ty: ct,
                        name: name.clone(),
                        init: None,
                        constexpr: false,
                    },
                ));
                out.extend(l.pre);
                if let Val::Expr(v) = val {
                    out.push(CStmt::Expr(CExpr::Binary(
                        "=",
                        Box::new(CExpr::Var(name)),
                        Box::new(v),
                    )));
                }
            }
        }
    }

    /// 9 段目で初期化できる式か（リテラル・初期化付きの定数と、検査の要らない演算だけ）。
    fn foldable(&self, e: &CExpr) -> bool {
        match e {
            CExpr::Lit(_) | CExpr::Raw(_) => true,
            CExpr::Var(n) => self.const_init.contains(n),
            CExpr::Unary(_, x) | CExpr::Cast(_, x) => self.foldable(x),
            CExpr::Binary(_, a, b) => self.foldable(a) && self.foldable(b),
            CExpr::Init { elems, .. } => elems.iter().all(|x| self.foldable(x)),
            _ => false,
        }
    }

    /// 値を捨てる。呼び出しはそのまま文に、それ以外の純粋でない式は `(void)` で文にする。
    pub(crate) fn discard(&self, e: CExpr, out: &mut Vec<CStmt>) {
        match e {
            CExpr::Call { .. } => out.push(CStmt::Expr(e)),
            e if e.is_pure() && !matches!(e, CExpr::Check { .. }) => {}
            e => out.push(CStmt::Expr(CExpr::Cast(CType::Void, Box::new(e)))),
        }
    }

    fn stmt(&mut self, cx: &mut FnCx, s: &HirStmt, out: &mut Vec<CStmt>) {
        match &s.kind {
            HirStmtKind::Expr(e) => {
                let l = self.expr(cx, e);
                out.extend(l.pre);
                if let Val::Expr(v) = l.val {
                    self.discard(v, out);
                }
            }
            HirStmtKind::Assign { lhs, rhs, .. } if lhs.len() == 1 => {
                let l = self.expr(cx, &rhs[0]);
                self.extend_pre(s, l.pre, out);
                match l.val {
                    Val::Expr(v) => self.assign(cx, &lhs[0], v, out),
                    Val::Unit => unreachable!("値なしの代入は型推論が止める"),
                    Val::Never => {}
                }
            }
            HirStmtKind::Assign { lhs, rhs, .. } if rhs.len() == 1 => {
                // `a, b = e` は `(a, b) = e` と同じ（6.4 の 3）
                let l = self.expr(cx, &rhs[0]);
                self.extend_pre(s, l.pre, out);
                if let Val::Expr(v) = l.val {
                    let ts: Vec<Ty> = lhs.iter().map(|p| self.place_ty(cx, p)).collect();
                    self.unpack(cx, lhs, &Ty::Tuple(ts), v, out);
                }
            }
            HirStmtKind::Assign { lhs, rhs, .. } => self.multi_assign(cx, lhs, rhs, out),
            HirStmtKind::Compound { op, lhs, rhs } => self.compound(cx, s, *op, lhs, rhs, out),
            HirStmtKind::Read(items) => {
                for it in items {
                    // 1 つの文から複数の宣言が出るので、項ごとに元の位置を置く（9.3 の `#line`）
                    out.push(CStmt::Line(self.span(it.id)));
                    self.use_rt(RuntimeId::In);
                    let pos = Some(self.pos(self.span(it.id)));
                    let scalar = match it.ty.kind {
                        HirReadTypeKind::Int => Some("kp_read_int"),
                        HirReadTypeKind::Int1 => Some("kp_read_int1"),
                        HirReadTypeKind::I128 => Some("kp_read_i128"),
                        HirReadTypeKind::Float => Some("kp_read_float"),
                        HirReadTypeKind::F80 => Some("kp_read_f80"),
                        HirReadTypeKind::Str => Some("kp_read_str"),
                        HirReadTypeKind::Char => Some("kp_read_char"),
                        HirReadTypeKind::Line => Some("kp_read_line"),
                        HirReadTypeKind::Mint(_) => Some("kp_read_mint"),
                        HirReadTypeKind::Dmint(_) => Some("kp_read_dmint"),
                        _ => None,
                    };
                    let rt = self.read_ty(&it.ty);
                    let call = match scalar {
                        Some(f) => CExpr::Call {
                            f: f.into(),
                            targs: self.read_targs(&rt),
                            args: vec![],
                            pos,
                        },
                        None => {
                            let f = self.read_fn(&it.ty);
                            let mut lens = Vec::new();
                            collect_lens(&it.ty, &mut lens);
                            let Some(vs) = self.operands(cx, &lens, out) else {
                                return;
                            };
                            CExpr::Call {
                                f,
                                targs: vec![],
                                args: vs,
                                pos,
                            }
                        }
                    };
                    let v = self.coerce(cx, it.ty.id, call, &rt);
                    self.assign(cx, &it.place, v, out);
                }
            }
            HirStmtKind::Const(c) => self.const_def(cx, *c, out),
            HirStmtKind::Watch(items) => self.watch_stmt(cx, s, items, out),
            HirStmtKind::Fn(f) => self.fn_def(cx, *f, out),
            HirStmtKind::Testcases(t) => self.testcases_stmt(cx, *t, out),
        }
    }

    /// 値 `v` を左辺へ入れる。新しい変数なら宣言する。
    pub(crate) fn assign(&mut self, cx: &mut FnCx, p: &HirPlace, v: CExpr, out: &mut Vec<CStmt>) {
        match &p.kind {
            HirPlaceKind::Name { sym, decl } => {
                let name = self.var_name(cx, *sym);
                let is_global = self.plan.globals.contains_key(sym);
                if *decl && !is_global && !cx.hoisted.contains(sym) {
                    let ty = self.cty(&self.sym_ty(cx, *sym));
                    out.push(CStmt::Decl {
                        ty,
                        name,
                        init: Some(v),
                        konst: false,
                    });
                } else {
                    // グローバルの ACL の変数は optional へ代入して構築する（8.4）。
                    let lv = if self.is_opt(*sym) {
                        CExpr::Var(name)
                    } else {
                        self.var_expr(cx, *sym)
                    };
                    let ty = self.sym_ty(cx, *sym);
                    self.touch(&lv, &ty, self.pos(self.span(p.id)), out);
                    out.push(CStmt::Expr(CExpr::Binary("=", Box::new(lv), Box::new(v))));
                }
            }
            HirPlaceKind::Wild => self.discard(v, out),
            HirPlaceKind::Tuple(ps) => {
                let ty = self.ty(cx, p.id);
                self.unpack(cx, ps, &ty, v, out);
            }
            _ => {
                let mut ppre = Vec::new();
                let Some(lv) = self.place_lvalue(cx, p, &mut ppre) else {
                    out.extend(ppre);
                    return;
                };
                let v = if !ppre.is_empty() && !self.is_stable(&v, cx) {
                    let ty = self.place_ty(cx, p);
                    self.pure_or_temp_force(cx, v, &ty, out)
                } else {
                    v
                };
                out.extend(ppre);
                if self.plan.alias.touch {
                    let ty = self.place_ty(cx, p);
                    self.touch(&lv, &ty, self.pos(self.span(p.id)), out);
                }
                out.push(CStmt::Expr(CExpr::Binary("=", Box::new(lv), Box::new(v))));
            }
        }
    }

    /// 分割代入 `(i, j) = e`（6.4 の 3）：1 つの一時変数に受けて要素ごとに代入する。
    fn unpack(&mut self, cx: &mut FnCx, ps: &[HirPlace], ty: &Ty, v: CExpr, out: &mut Vec<CStmt>) {
        let Ty::Tuple(ts) = ty else {
            panic!("変換器のバグ: タプルでない分割代入 {ty}")
        };
        let t = self.fresh(cx, "t");
        out.push(CStmt::Decl {
            ty: self.cty(ty),
            name: t.clone(),
            init: Some(v),
            konst: false,
        });
        for (k, sub) in ps.iter().enumerate() {
            let m = tuple_member(CExpr::var(&t), k, ts.len());
            let m = if self.cty(&ts[k]).is_small() {
                m
            } else {
                CExpr::call("std::move", vec![m])
            };
            self.assign(cx, sub, m, out);
        }
    }

    /// 複数代入（6.4）。入れ替えだけの形は `std::swap` の列、それ以外は一時変数。
    fn multi_assign(
        &mut self,
        cx: &mut FnCx,
        lhs: &[HirPlace],
        rhs: &[HirExpr],
        out: &mut Vec<CStmt>,
    ) {
        // 1. 入れ替えだけの形
        let lsyms: Vec<Option<SymbolId>> = lhs
            .iter()
            .map(|p| match p.kind {
                HirPlaceKind::Name { sym, decl: false } => Some(sym),
                _ => None,
            })
            .collect();
        let rsyms: Vec<Option<SymbolId>> = rhs
            .iter()
            .map(|e| match e.kind {
                HirExprKind::Var(s) if self.typed.coercion(cx.inst, e.id).is_none() => Some(s),
                _ => None,
            })
            .collect();
        if lsyms.iter().all(Option::is_some) && rsyms.iter().all(Option::is_some) {
            let ls: Vec<SymbolId> = lsyms.into_iter().flatten().collect();
            let rs: Vec<SymbolId> = rsyms.into_iter().flatten().collect();
            let distinct: BTreeSet<SymbolId> = ls.iter().copied().collect();
            let mut sorted_l = ls.clone();
            sorted_l.sort();
            let mut sorted_r = rs.clone();
            sorted_r.sort();
            let same_ty = ls
                .iter()
                .all(|s| self.cty(&self.sym_ty(cx, *s)) == self.cty(&self.sym_ty(cx, ls[0])));
            if distinct.len() == ls.len() && sorted_l == sorted_r && same_ty {
                // 位置 i に rs[i] の値を入れる置換を、互換の列にする。
                let mut cur: Vec<SymbolId> = ls.clone(); // cur[i] = 今 i の場所にある元の値
                for i in 0..ls.len() {
                    if cur[i] == rs[i] {
                        continue;
                    }
                    let j = (i + 1..ls.len()).find(|&j| cur[j] == rs[i]).unwrap();
                    let a = self.var_name(cx, ls[i]);
                    let b = self.var_name(cx, ls[j]);
                    for (s, k) in [(&a, i), (&b, j)] {
                        let ty = self.sym_ty(cx, ls[k]);
                        self.touch(&CExpr::var(s), &ty, self.pos(self.span(lhs[k].id)), out);
                    }
                    out.push(CStmt::Expr(CExpr::call(
                        "std::swap",
                        vec![CExpr::Var(a), CExpr::Var(b)],
                    )));
                    cur.swap(i, j);
                }
                return;
            }
        }
        // 2. それ以外：右辺を左から一時変数へ、その後で左辺に左から代入する。
        let mut temps = Vec::new();
        for e in rhs {
            let l = self.expr(cx, e);
            out.extend(l.pre);
            match l.val {
                Val::Expr(v) => {
                    let t = self.fresh(cx, "t");
                    out.push(CStmt::Decl {
                        ty: self.cty(&self.ty(cx, e.id).clone()),
                        name: t.clone(),
                        init: Some(v),
                        konst: false,
                    });
                    temps.push(t);
                }
                Val::Unit => unreachable!(),
                Val::Never => return,
            }
        }
        for (p, t) in lhs.iter().zip(temps) {
            let v = if ctype_of_place(self, cx, p).is_some_and(|c| !c.is_small()) {
                CExpr::call("std::move", vec![CExpr::Var(t)])
            } else {
                CExpr::Var(t)
            };
            self.assign(cx, p, v, out);
        }

        fn ctype_of_place(b: &Builder, cx: &FnCx, p: &HirPlace) -> Option<CType> {
            match p.kind {
                HirPlaceKind::Wild => None,
                _ => Some(b.cty(&b.place_ty(cx, p))),
            }
        }
    }

    fn compound(
        &mut self,
        cx: &mut FnCx,
        s: &HirStmt,
        op: kpc_syntax::ast::CompoundOp,
        lhs: &HirPlace,
        rhs: &HirExpr,
        out: &mut Vec<CStmt>,
    ) {
        use kpc_syntax::ast::CompoundOp as C;
        // 右辺を先に評価する（6.4）。
        let l = self.expr(cx, rhs);
        self.extend_pre(s, l.pre, out);
        let Val::Expr(mut rv) = l.val else { return };
        let mut ppre = Vec::new();
        let place_ty = self.place_ty(cx, lhs);
        // `m[k] <?= d`：map の書き込みの文脈なら kp_chmin_map（6.4）。右辺は先に評価済み。
        if let (C::Min | C::Max, HirPlaceKind::Index { base, index }) = (op, &lhs.kind)
            && let bt @ Ty::Coll(kpc_sema::ty::CollTy::Map | kpc_sema::ty::CollTy::HashMap, _) =
                self.ty(cx, base.id)
        {
            if !matches!(rv, CExpr::Lit(_)) {
                rv = self.pure_or_temp_force(cx, rv, &self.ty_of(cx, rhs), out);
            }
            let bl = self.lvalue_expr(cx, base);
            let parts = vec![(bl, bt.clone()), self.part(cx, index)];
            let Some(mut vs) = self.sequence_place(cx, parts, out) else {
                return;
            };
            vs.push(rv);
            self.use_rt(RuntimeId::Coll);
            out.push(CStmt::Expr(CExpr::Call {
                f: if op == C::Min {
                    "kp_chmin_map".into()
                } else {
                    "kp_chmax_map".into()
                },
                targs: vec![self.cty(&bt), CType::Named(self.map_val_less(&bt))],
                args: vs,
                pos: None,
            }));
            return;
        }
        let Some(lv) = self.place_lvalue(cx, lhs, &mut ppre) else {
            out.extend(ppre);
            return;
        };
        let place_impure = !ppre.is_empty() || !lv.is_pure();
        if !matches!(rv, CExpr::Lit(_)) && (!rv.is_pure() || place_impure) {
            let t = self.fresh(cx, "t");
            out.push(CStmt::Decl {
                ty: self.cty(&self.ty_of(cx, rhs)),
                name: t.clone(),
                init: Some(rv),
                konst: false,
            });
            rv = CExpr::Var(t);
        }
        out.extend(ppre);
        self.touch(&lv, &place_ty, self.pos(self.span(lhs.id)), out);
        let assign =
            |lv: CExpr, v: CExpr| CStmt::Expr(CExpr::Binary("=", Box::new(lv), Box::new(v)));
        if let C::Min | C::Max = op {
            self.use_rt(RuntimeId::Coll);
            let n = if op == C::Min { "kp_chmin" } else { "kp_chmax" };
            let call = if Self::has_char(&place_ty) {
                let l = self.less_ty(&place_ty);
                CExpr::Call {
                    f: format!("{n}_by"),
                    targs: vec![self.cty(&place_ty), CType::Named(l)],
                    args: vec![lv, rv],
                    pos: None,
                }
            } else {
                CExpr::Call {
                    f: n.into(),
                    targs: vec![self.cty(&place_ty)],
                    args: vec![lv, rv],
                    pos: None,
                }
            };
            out.push(CStmt::Expr(call));
            return;
        }
        let out_ty = self.ty(cx, s.id);
        if place_ty == Ty::Str {
            out.push(CStmt::Expr(CExpr::Binary("+=", Box::new(lv), Box::new(rv))));
            return;
        }
        if let Ty::Vec(el) = &place_ty {
            self.use_rt(RuntimeId::Builtin);
            out.push(CStmt::Expr(CExpr::Call {
                f: "kp_vec_extend".into(),
                targs: vec![self.elem_storage(el)],
                args: vec![lv, rv],
                pos: None,
            }));
            return;
        }
        if place_ty == Ty::Char {
            // `c += k` は `c = char(c + k)`（仕様書「文字列と char」）。
            let sum = CExpr::Binary(
                if op == C::Add { "+" } else { "-" },
                Box::new(CExpr::Cast(
                    CType::I64,
                    Box::new(CExpr::Cast(CType::UChar, Box::new(lv.clone()))),
                )),
                Box::new(rv),
            );
            self.use_rt(RuntimeId::Conv);
            let v = CExpr::Check {
                f: "kp_to_char".into(),
                inner: Box::new(CExpr::Cast(CType::Char, Box::new(CExpr::Arg(0)))),
                args: vec![sum],
                pos: self.pos(self.span(s.id)),
            };
            out.push(assign(lv, v));
            return;
        }
        if matches!(place_ty, Ty::Struct(..)) {
            // 構造体の `p += q` は `p = u_P__op_add(p, q)`（6.4）。
            let inst = self
                .user_op(cx, s.id)
                .expect("変換器のバグ: 構造体の複合代入の呼び出し先が無い");
            let v = self.op_call_expr(inst, vec![lv.clone(), rv]);
            out.push(assign(lv, v));
            return;
        }
        let read = if self.place_is_bool_elem(cx, lhs) {
            CExpr::Cast(CType::Bool, Box::new(lv.clone()))
        } else {
            lv.clone()
        };
        let read = self.coerce(cx, lhs.id, read, &place_ty);
        let bop = match op {
            C::Add => BinOp::Add,
            C::Sub => BinOp::Sub,
            C::Mul => BinOp::Mul,
            C::Div => BinOp::Div,
            C::CeilDiv => BinOp::CeilDiv,
            C::Rem => BinOp::Rem,
            C::Pow => BinOp::Pow,
            C::BitAnd => BinOp::BitAnd,
            C::BitOr => BinOp::BitOr,
            C::BitXor => BinOp::BitXor,
            C::Shl => BinOp::Shl,
            C::Shr => BinOp::Shr,
            C::Min | C::Max => unreachable!(),
        };
        let rt = self.ty_of(cx, rhs);
        let v = if bop == BinOp::Pow {
            self.pow(&out_ty, &rt, read, rv, self.span(s.id))
        } else {
            self.arith(cx, bop, s.id, &out_ty, read, rv, self.span(s.id))
        };
        let v = self.coerce(cx, s.id, v, &out_ty);
        out.push(assign(lv, v));
    }

    // ================================================================
    // 式
    // ================================================================

    /// 型推論が付けた型変換を入れる（6.3）。
    pub(crate) fn coerce(&self, cx: &FnCx, id: NodeId, e: CExpr, _from: &Ty) -> CExpr {
        match self.typed.coercion(cx.inst, id) {
            Some((Ty::Char, to)) => CExpr::Cast(
                self.cty(to),
                Box::new(CExpr::Cast(CType::UChar, Box::new(e))),
            ),
            Some((_, Ty::Dmint(k))) => {
                // 型変換はデバッグ用で値によらず法の設定を確かめる（6.3）。
                let pos = self.pos(self.span(id));
                self.use_rt(RuntimeId::Modint);
                CExpr::Call {
                    f: "kp_dmint".into(),
                    targs: vec![CType::Named(k.to_string())],
                    args: vec![e],
                    pos: Some(pos),
                }
            }
            Some((_, to)) => CExpr::Cast(self.cty(to), Box::new(e)),
            None => e,
        }
    }

    pub(crate) fn val(e: CExpr) -> Lowered {
        Lowered {
            pre: Vec::new(),
            val: Val::Expr(e),
        }
    }

    /// 一時変数にしなくてよい純粋な式か（リテラル・読み取り専用の引数・`for` の変数だけを読む）。
    pub(crate) fn is_stable(&self, e: &CExpr, cx: &FnCx) -> bool {
        match e {
            CExpr::Arg(_) | CExpr::Lit(_) | CExpr::Raw(_) => true,
            CExpr::Var(n) => {
                cx.names.iter().any(|(s, name)| {
                    name == n
                        && matches!(
                            self.hir.sym(*s).kind,
                            SymbolKind::Param {
                                mode: PassMode::Plain,
                                ..
                            } | SymbolKind::LoopVar { mutable: false }
                        )
                }) || n.starts_with("kp_t")
            }
            CExpr::Unary(_, a) | CExpr::Cast(_, a) | CExpr::Get(a, _) | CExpr::Member(a, _) => {
                self.is_stable(a, cx)
            }
            CExpr::Init { elems: xs, .. }
            | CExpr::Construct { args: xs, .. }
            | CExpr::ClosureNew { ptrs: xs, .. } => xs.iter().all(|x| self.is_stable(x, cx)),
            CExpr::Invoke { .. } => false,
            CExpr::Binary(_, a, b) | CExpr::Index(a, b) => {
                self.is_stable(a, cx) && self.is_stable(b, cx)
            }
            CExpr::Check { args, inner, .. } => {
                args.iter().all(|a| self.is_stable(a, cx)) && self.is_stable(inner, cx)
            }
            CExpr::Call { args, .. } => e.is_pure() && args.iter().all(|a| self.is_stable(a, cx)),
            CExpr::Cond(a, b, c) => {
                self.is_stable(a, cx) && self.is_stable(b, cx) && self.is_stable(c, cx)
            }
            CExpr::MethodCall { recv, args, .. } => {
                e.is_pure()
                    && self.is_stable(recv, cx)
                    && args.iter().all(|a| self.is_stable(a, cx))
            }
        }
    }

    /// 被演算子・実引数を左から右に下げる（6.1 の規則 1）。`Never` なら None。
    pub(crate) fn operands(
        &mut self,
        cx: &mut FnCx,
        es: &[&HirExpr],
        pre: &mut Vec<CStmt>,
    ) -> Option<Vec<CExpr>> {
        self.operands_with(cx, es, pre, false)
    }

    /// `raw` なら型変換を入れずに下げる（連鎖比較の項。[`Self::chain`]）。
    pub(crate) fn operands_with(
        &mut self,
        cx: &mut FnCx,
        es: &[&HirExpr],
        pre: &mut Vec<CStmt>,
        raw: bool,
    ) -> Option<Vec<CExpr>> {
        let mut parts: Vec<(Vec<CStmt>, CExpr, bool)> = Vec::new();
        for e in es {
            let l = if raw {
                self.expr_raw(cx, e)
            } else {
                self.expr(cx, e)
            };
            match l.val {
                Val::Expr(v) => {
                    let impure = !l.pre.is_empty() || !v.is_pure();
                    parts.push((l.pre, v, impure));
                }
                Val::Unit => unreachable!("値なしの被演算子は型推論が止める"),
                Val::Never => {
                    // それより左の純粋でない被演算子は評価済みにする（6.1 の Never）。
                    for (p, v, impure) in parts {
                        pre.extend(p);
                        if impure {
                            self.discard(v, pre);
                        }
                    }
                    pre.extend(l.pre);
                    return None;
                }
            }
        }
        let last_impure = parts.iter().rposition(|(_, _, imp)| *imp);
        let mut vals = Vec::new();
        for (i, (p, v, _impure)) in parts.into_iter().enumerate() {
            pre.extend(p);
            let needs_temp = matches!(last_impure, Some(k) if i < k) && !self.is_stable(&v, cx);
            if needs_temp {
                let t = self.fresh(cx, "t");
                let ty = self.cty(&self.ty_of(cx, es[i]));
                pre.push(CStmt::Decl {
                    ty,
                    name: t.clone(),
                    init: Some(v),
                    konst: false,
                });
                vals.push(CExpr::Var(t));
            } else {
                vals.push(v);
            }
        }
        Some(vals)
    }

    /// 検査ノードの引数にするため、純粋でない値を一時変数に取る（3.4）。
    pub(crate) fn pure_or_temp(
        &self,
        cx: &mut FnCx,
        v: CExpr,
        ty: &Ty,
        pre: &mut Vec<CStmt>,
    ) -> CExpr {
        if v.is_pure() {
            return v;
        }
        let t = self.fresh(cx, "t");
        pre.push(CStmt::Decl {
            ty: self.cty(ty),
            name: t.clone(),
            init: Some(v),
            konst: false,
        });
        CExpr::Var(t)
    }

    pub(crate) fn expr(&mut self, cx: &mut FnCx, e: &HirExpr) -> Lowered {
        let ty = self.ty(cx, e.id);
        let mut l = self.expr_inner(cx, e, &ty);
        if let Val::Expr(v) = l.val {
            l.val = Val::Expr(self.coerce(cx, e.id, v, &ty));
        }
        l
    }

    /// 型推論が付けた型変換を入れずに下げる。
    pub(crate) fn expr_raw(&mut self, cx: &mut FnCx, e: &HirExpr) -> Lowered {
        let ty = self.ty(cx, e.id);
        self.expr_inner(cx, e, &ty)
    }

    pub(crate) fn int_lit(&mut self, mag: u128, neg: bool, ty: &Ty) -> CExpr {
        match ty {
            Ty::Int => {
                if neg && mag == 1u128 << 63 {
                    return CExpr::Lit(CLit::Named("kp_INT_MIN".into()));
                }
                let v = mag as i64;
                CExpr::Lit(CLit::Int(if neg { -v } else { v }))
            }
            Ty::I128 => {
                let v: i128 = if neg {
                    (mag as i128).wrapping_neg()
                } else {
                    mag as i128
                };
                if let Ok(x) = i64::try_from(v) {
                    CExpr::Cast(CType::I128, Box::new(CExpr::Lit(CLit::Int(x))))
                } else {
                    let u = v as u128;
                    CExpr::Lit(CLit::I128 {
                        hi: (u >> 64) as u64,
                        lo: u as u64,
                    })
                }
            }
            Ty::Float | Ty::F80 => {
                let s = format!("{}{mag}.0", if neg { "-" } else { "" });
                if *ty == Ty::Float {
                    CExpr::Lit(CLit::F64(s))
                } else {
                    CExpr::Lit(CLit::F80(s))
                }
            }
            Ty::Mint(p) => {
                self.use_rt(RuntimeId::Modint);
                let v = self.int_lit(mag, neg, &Ty::Int);
                CExpr::Cast(CType::Mint(*p), Box::new(v))
            }
            Ty::Dmint(k) => {
                // 値 0 は法の設定の前でも作れる（仕様書「最上位の文と変数の変換」）。
                let v = self.int_lit(mag, neg, &Ty::Int);
                self.dmint_of(*k, v, None)
            }
            _ => panic!("変換器のバグ: 整数リテラルの型 {ty}"),
        }
    }

    /// `int` の値から `dmint<K>` を作る。`pos` があればデバッグ用は法の設定を確かめる（3.4）。
    pub(crate) fn dmint_of(&self, k: i32, v: CExpr, pos: Option<Pos>) -> CExpr {
        self.use_rt(RuntimeId::Modint);
        if matches!(v, CExpr::Lit(CLit::Int(0))) || pos.is_none() {
            return CExpr::Cast(CType::Dmint(k), Box::new(v));
        }
        CExpr::Call {
            f: "kp_dmint".into(),
            targs: vec![CType::Named(k.to_string())],
            args: vec![v],
            pos,
        }
    }

    fn expr_inner(&mut self, cx: &mut FnCx, e: &HirExpr, ty: &Ty) -> Lowered {
        let span = self.span(e.id);
        match &e.kind {
            HirExprKind::Int { mag, neg } => Self::val(self.int_lit(*mag, *neg, ty)),
            HirExprKind::Float { spelling, neg } => {
                let mut s = self.interner.resolve(*spelling).replace('_', "");
                if *neg {
                    s.insert(0, '-');
                }
                Self::val(CExpr::Lit(match ty {
                    Ty::F80 => CLit::F80(s),
                    _ => CLit::F64(s),
                }))
            }
            HirExprKind::Bool(b) => Self::val(CExpr::Lit(CLit::Bool(*b))),
            HirExprKind::Str(s) => Self::val(CExpr::Lit(CLit::Str(self.strs.get(*s).to_vec()))),
            HirExprKind::Var(s) if self.is_opt(*s) => Self::val(self.opt_read(cx, *s, e.id)),
            HirExprKind::Var(s) => {
                let v = self.var_expr(cx, *s);
                Self::val(if cx.bool_refs.contains(s) {
                    CExpr::Cast(CType::Bool, Box::new(v))
                } else {
                    v
                })
            }
            HirExprKind::Const { which, neg } => {
                let base = match (which, ty) {
                    (BuiltinConst::Inf, Ty::Int) => {
                        self.use_rt(RuntimeId::Inf);
                        CExpr::Lit(CLit::Named("kp_INF_i64".into()))
                    }
                    (BuiltinConst::Inf, Ty::I128) => {
                        self.use_rt(RuntimeId::Inf);
                        CExpr::Lit(CLit::Named("kp_INF_i128".into()))
                    }
                    (BuiltinConst::Inf, Ty::Float) => {
                        CExpr::Raw("std::numeric_limits<double>::infinity()".into())
                    }
                    (BuiltinConst::Inf, Ty::F80) => {
                        CExpr::Raw("std::numeric_limits<long double>::infinity()".into())
                    }
                    (BuiltinConst::IntMin, _) => CExpr::Lit(CLit::Named("kp_INT_MIN".into())),
                    (BuiltinConst::IntMax, _) => CExpr::Lit(CLit::Named("kp_INT_MAX".into())),
                    (BuiltinConst::I128Min, _) => CExpr::Lit(CLit::Named("kp_I128_MIN".into())),
                    (BuiltinConst::I128Max, _) => CExpr::Lit(CLit::Named("kp_I128_MAX".into())),
                    (BuiltinConst::Nothing, _) => CExpr::Init {
                        ty: self.cty(ty),
                        elems: vec![],
                    },
                    // 断片 `dir` の定数。写しを作らないよう名前のまま使う
                    (BuiltinConst::Dir4 | BuiltinConst::Dir8, _) => {
                        self.use_rt(RuntimeId::Dir);
                        CExpr::Raw(format!("kp_{}", which.name()))
                    }
                    (BuiltinConst::Pi | BuiltinConst::E, Ty::Float | Ty::F80) => {
                        let n = if *which == BuiltinConst::Pi {
                            "pi"
                        } else {
                            "e"
                        };
                        CExpr::Raw(if *ty == Ty::Float {
                            format!("std::numbers::{n}")
                        } else {
                            format!("std::numbers::{n}_v<long double>")
                        })
                    }
                    (BuiltinConst::Inf | BuiltinConst::Pi | BuiltinConst::E, _) => {
                        panic!("変換器のバグ: 組み込み定数の型 {ty}")
                    }
                };
                Self::val(if *neg {
                    CExpr::Unary("-", Box::new(base))
                } else {
                    base
                })
            }
            HirExprKind::Paren(x) => self.expr(cx, x),
            HirExprKind::Unary { op, expr } => {
                let l = self.expr(cx, expr);
                let mut pre = l.pre;
                let Val::Expr(v) = l.val else {
                    return Lowered { pre, val: l.val };
                };
                let r = match op {
                    UnOp::Not
                        if matches!(self.ty(cx, expr.id), Ty::Vec(_) | Ty::Str | Ty::Coll(..)) =>
                    {
                        CExpr::MethodCall {
                            recv: Box::new(v),
                            name: "empty".into(),
                            args: vec![],
                        }
                    }
                    UnOp::Not => CExpr::Unary("!", Box::new(v)),
                    UnOp::BitNot => CExpr::Unary("~", Box::new(v)),
                    UnOp::Neg if matches!(ty, Ty::Struct(..)) => {
                        let inst = self
                            .user_op(cx, e.id)
                            .expect("変換器のバグ: neg の呼び出し先が無い");
                        let vs = self.detach(cx, &[expr], vec![v], &mut pre);
                        self.op_call_expr(inst, vs)
                    }
                    UnOp::Neg => match ty {
                        Ty::Int | Ty::I128 => {
                            let v = self.pure_or_temp(cx, v, ty, &mut pre);
                            self.use_rt(RuntimeId::Ovf);
                            CExpr::Check {
                                f: format!("kp_neg_{}", int_suffix(ty)),
                                inner: Box::new(CExpr::Unary("-", Box::new(CExpr::Arg(0)))),
                                args: vec![v],
                                pos: self.pos(span),
                            }
                        }
                        _ => CExpr::Unary("-", Box::new(v)),
                    },
                };
                Lowered {
                    pre,
                    val: Val::Expr(r),
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => self.binary(cx, e, *op, lhs, rhs, ty),
            HirExprKind::ChainCompare { terms, ops } => self.chain(cx, terms, ops),
            HirExprKind::Range { lo, hi, inclusive } => {
                let mut pre = Vec::new();
                let Some(vs) = self.operands(cx, &[lo, hi], &mut pre) else {
                    return Lowered {
                        pre,
                        val: Val::Never,
                    };
                };
                self.use_rt(RuntimeId::Range);
                let f = if *inclusive {
                    "kp_range_incl"
                } else {
                    "kp_range_excl"
                };
                Lowered {
                    pre,
                    val: Val::Expr(CExpr::Call {
                        f: f.into(),
                        targs: vec![],
                        args: vs,
                        pos: self
                            .strict_ranges
                            .contains(&e.id)
                            .then(|| self.pos(self.span(e.id))),
                    }),
                }
            }
            HirExprKind::Call { callee, args } => self.call(cx, e, callee, args),
            HirExprKind::If { cond, then, els } => self.if_expr(cx, e, cond, then, els.as_deref()),
            HirExprKind::Block(b) => {
                if e.value && !matches!(ty, Ty::Unit | Ty::Never) {
                    let t = self.fresh(cx, "v");
                    let mut pre = vec![CStmt::Decl {
                        ty: self.cty(ty),
                        name: t.clone(),
                        init: None,
                        konst: false,
                    }];
                    let body = self.block_assign(cx, b, &t);
                    pre.push(CStmt::Block(body));
                    Lowered {
                        pre,
                        val: Val::Expr(CExpr::Var(t)),
                    }
                } else {
                    let body = self.block_stmts(cx, b);
                    Lowered {
                        pre: vec![CStmt::Block(body)],
                        val: if *ty == Ty::Never {
                            Val::Never
                        } else {
                            Val::Unit
                        },
                    }
                }
            }
            HirExprKind::While { cond, body } => {
                let mut out = Vec::new();
                self.while_loop(cx, e.id, cond, body, &mut out);
                Lowered {
                    pre: out,
                    val: Val::Unit,
                }
            }
            HirExprKind::For { pat, iter, body } => {
                let mut out = Vec::new();
                self.for_loop(cx, e.id, pat, iter, body, &mut out);
                Lowered {
                    pre: out,
                    val: Val::Unit,
                }
            }
            HirExprKind::Break { target, value: bv } => {
                let mut pre = Vec::new();
                if let Some(x) = bv {
                    let l = self.expr(cx, x);
                    pre.extend(l.pre);
                    let Val::Expr(v) = l.val else {
                        return never(pre);
                    };
                    let slot = cx
                        .loops
                        .iter()
                        .rev()
                        .find(|l| l.id == *target)
                        .and_then(|l| l.value.clone());
                    match slot {
                        Some(t) => pre.push(CStmt::Expr(CExpr::Binary(
                            "=",
                            Box::new(CExpr::Var(t)),
                            Box::new(v),
                        ))),
                        None => self.discard(v, &mut pre),
                    }
                }
                pre.push(self.jump(cx, *target, true));
                never(pre)
            }
            HirExprKind::Loop { body } => {
                let mut pre = Vec::new();
                let slot = if e.value && !matches!(ty, Ty::Unit | Ty::Never) {
                    let t = self.fresh(cx, "v");
                    pre.push(CStmt::Decl {
                        ty: self.cty(ty),
                        name: t.clone(),
                        init: None,
                        konst: false,
                    });
                    Some(t)
                } else {
                    None
                };
                let (b, brk) =
                    self.loop_body_with(cx, Some(e.id), Vec::new(), slot.clone(), &mut |b, cx| {
                        b.block_stmts(cx, body)
                    });
                pre.push(CStmt::While {
                    cond: CExpr::Lit(CLit::Bool(true)),
                    body: b,
                });
                if let Some(l) = brk {
                    pre.push(CStmt::Label(l));
                }
                match slot {
                    Some(t) => value(pre, CExpr::Var(t)),
                    None if *ty == Ty::Never => never(pre),
                    None => Lowered {
                        pre,
                        val: Val::Unit,
                    },
                }
            }
            HirExprKind::Char(c) => Self::val(CExpr::Lit(CLit::Char(*c))),
            HirExprKind::FStr(parts) => self.fstr(cx, parts),
            HirExprKind::Index { base, index } => {
                let l = self.index(cx, e.id, base, index, false);
                let bool_elem = matches!(self.ty(cx, base.id), Ty::Vec(ref t) if **t == Ty::Bool)
                    && self.ty(cx, index.id) != Ty::Range;
                match l.val {
                    Val::Expr(v) if bool_elem => {
                        value(l.pre, CExpr::Cast(CType::Bool, Box::new(v)))
                    }
                    _ => l,
                }
            }
            HirExprKind::Slice {
                base,
                lo,
                hi,
                inclusive,
            } => self.slice(cx, e.id, base, lo.as_deref(), hi.as_deref(), *inclusive),
            HirExprKind::TupleIndex { base, index } => {
                let n = match self.ty(cx, base.id) {
                    Ty::Tuple(ts) => ts.len(),
                    t => panic!("変換器のバグ: タプルでない {t} の添字"),
                };
                let l = self.expr(cx, base);
                match l.val {
                    Val::Expr(v) => value(l.pre, tuple_member(v, *index as usize, n)),
                    _ => l,
                }
            }
            HirExprKind::Tuple(elems) | HirExprKind::Array(elems) => self.braced(cx, ty, elems),
            HirExprKind::Repeat { elem, count } => self.repeat(cx, e.id, ty, elem, count),
            HirExprKind::Comprehension { elem, clauses, .. } => {
                self.comprehension(cx, ty, elem, clauses)
            }
            HirExprKind::MethodCall { recv, args, .. } => {
                let l = self.method_call(cx, e, recv, args);
                self.lock_closure_call(cx, e, l)
            }
            HirExprKind::Collection { elems, .. } => self.coll_lit(cx, ty, elems),
            HirExprKind::MapLit { entries, .. } => self.map_lit(cx, ty, entries),
            HirExprKind::StructLit { struct_id, fields } => {
                self.struct_lit(cx, e, *struct_id, fields)
            }
            HirExprKind::Field { base, name, .. } => self.field(cx, base, *name),
            HirExprKind::Variant { enum_id, index } => Self::val(self.variant(*enum_id, *index)),
            HirExprKind::Match { scrut, arms } => self.match_expr(cx, e, scrut, arms),
            HirExprKind::Closure(c) => self.closure_new(cx, e, *c),
            HirExprKind::AdjMode { directed } => value(vec![], CExpr::Lit(CLit::Bool(!directed))),
            HirExprKind::MemoClear(_) => self.memo_clear(cx, e),
            HirExprKind::Continue { target } => {
                let s = self.jump(cx, *target, false);
                Lowered {
                    pre: vec![s],
                    val: Val::Never,
                }
            }
            HirExprKind::Return(v) => {
                let mut pre = Vec::new();
                match v {
                    None => pre.push(CStmt::Return(None)),
                    Some(x) => {
                        let l = self.expr(cx, x);
                        pre.extend(l.pre);
                        match l.val {
                            Val::Expr(v) => pre.push(CStmt::Return(Some(v))),
                            Val::Unit => pre.push(CStmt::Return(None)),
                            Val::Never => {}
                        }
                    }
                }
                Lowered {
                    pre,
                    val: Val::Never,
                }
            }
            _ => unreachable!("変換器のバグ: 添字の外の FromEnd"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn arith(
        &mut self,
        cx: &mut FnCx,
        op: BinOp,
        node: NodeId,
        ty: &Ty,
        a: CExpr,
        b: CExpr,
        span: Span,
    ) -> CExpr {
        let pos = self.pos(span);
        let is_int = matches!(ty, Ty::Int | Ty::I128);
        let bin = |s: &'static str, a: CExpr, b: CExpr| CExpr::Binary(s, Box::new(a), Box::new(b));
        // 浮動小数点は、結果が NaN になったら止める（比較と並べ替えが壊れるため）
        if matches!(ty, Ty::Float | Ty::F80) {
            let sym = match op {
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Div => "/",
                _ => unreachable!("浮動小数点に使えない演算子 {op:?}"),
            };
            self.use_rt(RuntimeId::Nan);
            return CExpr::Check {
                f: format!("kp_num<{}>", self.cty(ty).cpp()),
                inner: Box::new(CExpr::Arg(0)),
                args: vec![bin(sym, a, b)],
                pos,
            };
        }
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul if is_int => {
                self.use_rt(RuntimeId::Ovf);
                let (name, sym) = match op {
                    BinOp::Add => ("add", "+"),
                    BinOp::Sub => ("sub", "-"),
                    _ => ("mul", "*"),
                };
                CExpr::Check {
                    f: format!("kp_{name}_{}", int_suffix(ty)),
                    inner: Box::new(bin(sym, CExpr::Arg(0), CExpr::Arg(1))),
                    args: vec![a, b],
                    pos,
                }
            }
            BinOp::Add if matches!(ty, Ty::Vec(_)) => {
                let Ty::Vec(el) = ty else { unreachable!() };
                self.use_rt(RuntimeId::Builtin);
                CExpr::Call {
                    f: "kp_vec_concat".into(),
                    targs: vec![self.elem_storage(el)],
                    args: vec![a, b],
                    pos: None,
                }
            }
            BinOp::Add => bin("+", a, b),
            BinOp::Sub => bin("-", a, b),
            BinOp::Mul => bin("*", a, b),
            BinOp::Div | BinOp::Rem | BinOp::CeilDiv => {
                match self.typed.op_marks.get(&(cx.inst, node)) {
                    Some(OpMark::IntDiv) => {
                        self.use_rt(RuntimeId::Div);
                        let f = match op {
                            BinOp::Div => "kp_floor_div",
                            BinOp::Rem => "kp_mod_floor",
                            _ => "kp_ceil_div",
                        };
                        CExpr::Call {
                            f: format!("{f}_{}", int_suffix(ty)),
                            targs: vec![],
                            args: vec![a, b],
                            pos: Some(pos),
                        }
                    }
                    _ if matches!(ty, Ty::Mint(_) | Ty::Dmint(_)) => {
                        // 割る数に逆元の検査を通す（3.4）。`b` は純粋。
                        self.use_rt(RuntimeId::Modint);
                        let m = self.cty(ty);
                        let chk = CExpr::Check {
                            f: format!("kp_minv_check<{}>", m.cpp()),
                            inner: Box::new(CExpr::Arg(0)),
                            args: vec![b],
                            pos,
                        };
                        bin("/", a, chk)
                    }
                    _ => bin("/", a, b),
                }
            }
            BinOp::BitAnd => bin("&", a, b),
            BinOp::BitOr => bin("|", a, b),
            BinOp::BitXor => bin("^", a, b),
            BinOp::Shl | BinOp::Shr => {
                self.use_rt(RuntimeId::Ovf);
                let (name, sym) = if op == BinOp::Shl {
                    ("shl", "<<")
                } else {
                    ("shr", ">>")
                };
                CExpr::Check {
                    f: format!("kp_{name}_{}", int_suffix(ty)),
                    inner: Box::new(bin(sym, CExpr::Arg(0), CExpr::Arg(1))),
                    args: vec![a, b],
                    pos,
                }
            }
            _ => unreachable!("算術でない演算子 {op:?}"),
        }
    }

    fn binary(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        op: BinOp,
        lhs: &HirExpr,
        rhs: &HirExpr,
        ty: &Ty,
    ) -> Lowered {
        let span = self.span(e.id);
        if matches!(op, BinOp::And | BinOp::Or) {
            return self.short_circuit(cx, op, lhs, rhs);
        }
        if matches!(op, BinOp::In | BinOp::NotIn) {
            return self.in_expr(cx, op == BinOp::NotIn, lhs, rhs);
        }
        let mut pre = Vec::new();
        let Some(mut vs) = self.operands(cx, &[lhs, rhs], &mut pre) else {
            return Lowered {
                pre,
                val: Val::Never,
            };
        };
        let b = vs.pop().unwrap();
        let a = vs.pop().unwrap();
        let lt0 = self.ty(cx, lhs.id);
        if matches!(lt0, Ty::Struct(..))
            && !matches!(
                op,
                BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
            )
        {
            // 構造体の演算子は `u_P__op_add(a, b)`（6.4）。
            let inst = self
                .user_op(cx, e.id)
                .expect("変換器のバグ: 構造体の演算子の呼び出し先が無い");
            let vs = self.detach(cx, &[lhs, rhs], vec![a, b], &mut pre);
            return value(pre, self.op_call_expr(inst, vs));
        }
        let v = match op {
            BinOp::Pow => {
                let rt = self.ty_of(cx, rhs);
                let a = self.pure_or_temp(cx, a, ty, &mut pre);
                let b = self.pure_or_temp(cx, b, &rt, &mut pre);
                self.pow(ty, &rt, a, b, span)
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let lt = self.ty(cx, lhs.id);
                self.compare(op_cmp(op), &lt, a, b)
            }
            _ => {
                let checked = (matches!(ty, Ty::Int | Ty::I128)
                    && matches!(
                        op,
                        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Shl | BinOp::Shr
                    ))
                    || (matches!(ty, Ty::Mint(_) | Ty::Dmint(_)) && op == BinOp::Div);
                let (a, b) = if checked {
                    let a = self.pure_or_temp(cx, a, ty, &mut pre);
                    let b = self.pure_or_temp(cx, b, &self.ty(cx, rhs.id), &mut pre);
                    (a, b)
                } else {
                    (a, b)
                };
                self.arith(cx, op, e.id, ty, a, b, span)
            }
        };
        Lowered {
            pre,
            val: Val::Expr(v),
        }
    }

    /// `a ** b`（6.4）。`a`・`b` は純粋。
    fn pow(&mut self, ty: &Ty, _rt: &Ty, a: CExpr, b: CExpr, span: Span) -> CExpr {
        match ty {
            Ty::Int | Ty::I128 => {
                self.use_rt(RuntimeId::Pow);
                CExpr::Call {
                    f: format!("kp_ipow_{}", int_suffix(ty)),
                    targs: vec![],
                    args: vec![a, b],
                    pos: Some(self.pos(span)),
                }
            }
            Ty::Float | Ty::F80 => CExpr::call("std::pow", vec![a, b]),
            Ty::Mint(_) | Ty::Dmint(_) => {
                self.use_rt(RuntimeId::Modint);
                CExpr::Call {
                    f: "kp_mpow".into(),
                    targs: vec![self.cty(ty)],
                    args: vec![a, b],
                    pos: Some(self.pos(span)),
                }
            }
            _ => panic!("変換器のバグ（型推論が通さない型）: {ty} の **"),
        }
    }

    /// `x in s` / `x not in s`（6.4）。
    fn in_expr(&mut self, cx: &mut FnCx, negate: bool, lhs: &HirExpr, rhs: &HirExpr) -> Lowered {
        let mut pre = Vec::new();
        let v = if let HirExprKind::Range { lo, hi, inclusive } = &rhs.kind
            && self.typed.coercion(cx.inst, rhs.id).is_none()
        {
            // 直接書いた範囲は `(l <= x && x < r)`。
            let Some(mut vs) = self.operands(cx, &[lhs, lo, hi], &mut pre) else {
                return never(pre);
            };
            let h = vs.pop().unwrap();
            let l = vs.pop().unwrap();
            let x = vs.pop().unwrap();
            let x = self.pure_or_temp(cx, x, &Ty::Int, &mut pre);
            let upper = if *inclusive { "<=" } else { "<" };
            CExpr::Binary(
                "&&",
                Box::new(CExpr::Binary("<=", Box::new(l), Box::new(x.clone()))),
                Box::new(CExpr::Binary(upper, Box::new(x), Box::new(h))),
            )
        } else {
            let Some(mut vs) = self.operands(cx, &[lhs, rhs], &mut pre) else {
                return never(pre);
            };
            let s = vs.pop().unwrap();
            let x = vs.pop().unwrap();
            let st = self.ty(cx, rhs.id);
            self.contains(&st, x, s)
        };
        value(
            pre,
            if negate {
                CExpr::Unary("!", Box::new(v))
            } else {
                v
            },
        )
    }

    pub(crate) fn compare(&mut self, op: CmpOp, lt: &Ty, a: CExpr, b: CExpr) -> CExpr {
        if Self::has_struct(lt) && matches!(op, CmpOp::Eq | CmpOp::Ne) {
            // 構造体を含む型の等しさは生成した `kp_eq_<型>`（4.3）。
            let e = self.eq_ty(lt);
            let c = crate::coll::functor_call(&e, vec![a, b]);
            return if op == CmpOp::Eq {
                c
            } else {
                CExpr::Unary("!", Box::new(c))
            };
        }
        if *lt != Ty::Char
            && Self::has_char(lt)
            && matches!(op, CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge)
        {
            return self.ordered_cmp(op, lt, a, b);
        }
        let sym = match op {
            CmpOp::Eq => "==",
            CmpOp::Ne => "!=",
            CmpOp::Lt => "<",
            CmpOp::Le => "<=",
            CmpOp::Gt => ">",
            CmpOp::Ge => ">=",
            CmpOp::In | CmpOp::NotIn => unreachable!(),
        };
        let (a, b) = if *lt == Ty::Char {
            let uc = |e| CExpr::Cast(CType::UChar, Box::new(e));
            (uc(a), uc(b))
        } else {
            (a, b)
        };
        CExpr::Binary(sym, Box::new(a), Box::new(b))
    }

    /// `&&` / `||`。右辺に前置きの文があれば短絡評価を保つため if 文に展開する（6.1）。
    fn short_circuit(&mut self, cx: &mut FnCx, op: BinOp, lhs: &HirExpr, rhs: &HirExpr) -> Lowered {
        let l = self.expr(cx, lhs);
        let mut pre = l.pre;
        let Val::Expr(a) = l.val else {
            return Lowered { pre, val: l.val };
        };
        let r = self.expr(cx, rhs);
        let sym = if op == BinOp::And { "&&" } else { "||" };
        match r.val {
            Val::Expr(b) if r.pre.is_empty() => Lowered {
                pre,
                val: Val::Expr(CExpr::Binary(sym, Box::new(a), Box::new(b))),
            },
            rv => {
                let t = self.fresh(cx, "v");
                pre.push(CStmt::Decl {
                    ty: CType::Bool,
                    name: t.clone(),
                    init: Some(a),
                    konst: false,
                });
                let mut then = r.pre;
                if let Val::Expr(b) = rv {
                    then.push(CStmt::Expr(CExpr::Binary(
                        "=",
                        Box::new(CExpr::var(&t)),
                        Box::new(b),
                    )));
                }
                let cond = if op == BinOp::And {
                    CExpr::var(&t)
                } else {
                    CExpr::Unary("!", Box::new(CExpr::var(&t)))
                };
                pre.push(CStmt::If {
                    cond,
                    then,
                    els: vec![],
                });
                Lowered {
                    pre,
                    val: Val::Expr(CExpr::Var(t)),
                }
            }
        }
    }

    /// 連鎖比較（6.4）：`(a < b && b <= c)`。各項は 1 回だけ評価し、3 項目以降は短絡評価する。
    /// 連鎖比較（6.1 の表）。`a < b <= c` → `(a < b) && (b <= c)`。中央の項は 2 回使うので、
    /// 安定でなければ一時変数に取る。途中の項に前置きの文があれば、短絡評価を保つため
    /// 残りを if の入れ子に展開する。
    ///
    /// 型変換：中央の項は左右で行き先の型が違いうる（`n < x < f` の x は左で int、右で
    /// float）が、型変換の表は 1 ノードに 1 つしか持てない（open-questions Q4）。そこで項は
    /// 型変換を入れずに下げ、隣り合う 2 項ごとに広い方の型へそろえる（[`Self::chain_cmp`]）。
    fn chain(&mut self, cx: &mut FnCx, terms: &[HirExpr], ops: &[CmpOp]) -> Lowered {
        let mut pre = Vec::new();
        let tys: Vec<Ty> = terms.iter().map(|t| self.ty(cx, t.id)).collect();
        // 最初の 2 項は必ず評価する。
        let Some(mut vs) = self.operands_with(cx, &[&terms[0], &terms[1]], &mut pre, true) else {
            return Lowered {
                pre,
                val: Val::Never,
            };
        };
        // 3 項目以降も先に下げておく（前置きの文は短絡評価の位置に置く）。
        let rest: Vec<Lowered> = terms[2..].iter().map(|t| self.expr_raw(cx, t)).collect();
        let impure = |l: &Lowered| match &l.val {
            Val::Expr(v) => !l.pre.is_empty() || !v.is_pure(),
            _ => true,
        };
        // later[k]：項 k より後ろに副作用のありうる項があるか。
        let mut later = vec![false; terms.len()];
        for k in (0..terms.len().saturating_sub(1)).rev() {
            later[k] = later[k + 1] || (k + 1 >= 2 && impure(&rest[k + 1 - 2]));
        }
        // 中央の項は 2 回読むので、純粋でないか、後ろの項の副作用で値が変わりうるなら
        // 一時変数に取る。
        let hold = |b: &mut Self, cx: &mut FnCx, k: usize, v: CExpr, pre: &mut Vec<CStmt>| {
            if k + 1 < terms.len() && !b.is_stable(&v, cx) && (!v.is_pure() || later[k]) {
                b.pure_or_temp_force(cx, v, &tys[k], pre)
            } else {
                v
            }
        };
        let second = vs.pop().unwrap();
        let first = vs.pop().unwrap();
        let mut prev = hold(self, cx, 1, second, &mut pre);
        let mut conj = self.chain_cmp(ops[0], &tys[0], &tys[1], first, prev.clone());
        let mut rest = rest.into_iter();
        let mut i = 2;
        while let Some(l) = rest.next() {
            match l.val {
                // 前置きの文が無く純粋なら `&&` でつなぐ。
                Val::Expr(v) if l.pre.is_empty() && v.is_pure() => {
                    let v = hold(self, cx, i, v, &mut pre);
                    let c = self.chain_cmp(ops[i - 1], &tys[i - 1], &tys[i], prev, v.clone());
                    conj = CExpr::Binary("&&", Box::new(conj), Box::new(c));
                    prev = v;
                    i += 1;
                }
                val => {
                    // 残りを if の入れ子に展開する：
                    //   bool kp_v = conj;
                    //   if (kp_v) {
                    //       <項 i の前置き>; T kp_t = 項 i; kp_v = prev op kp_t;
                    //       if (kp_v) { … 項 i+1 … }
                    //   }
                    // 一時変数は次の段で使うので、if は兄弟でなく入れ子にする。
                    let t = self.fresh(cx, "v");
                    pre.push(CStmt::Decl {
                        ty: CType::Bool,
                        name: t.clone(),
                        init: Some(conj),
                        konst: false,
                    });
                    let mut levels: Vec<Vec<CStmt>> = Vec::new();
                    let first_rest = Lowered { pre: l.pre, val };
                    for (j, lj) in (i..).zip(std::iter::once(first_rest).chain(rest)) {
                        let mut body = lj.pre;
                        let Val::Expr(vj) = lj.val else {
                            // Never：前置きの文が制御を移すので、ここで終わる。
                            levels.push(body);
                            break;
                        };
                        let vj = if j + 1 < terms.len() && !self.is_stable(&vj, cx) {
                            self.pure_or_temp_force(cx, vj, &tys[j], &mut body)
                        } else {
                            vj
                        };
                        let c = self.chain_cmp(ops[j - 1], &tys[j - 1], &tys[j], prev, vj.clone());
                        body.push(CStmt::Expr(CExpr::Binary(
                            "=",
                            Box::new(CExpr::var(&t)),
                            Box::new(c),
                        )));
                        levels.push(body);
                        prev = vj;
                    }
                    let mut nested: Option<CStmt> = None;
                    while let Some(mut body) = levels.pop() {
                        body.extend(nested.take());
                        nested = Some(CStmt::If {
                            cond: CExpr::var(&t),
                            then: body,
                            els: vec![],
                        });
                    }
                    pre.extend(nested);
                    return Lowered {
                        pre,
                        val: Val::Expr(CExpr::Var(t)),
                    };
                }
            }
        }
        Lowered {
            pre,
            val: Val::Expr(conj),
        }
    }

    /// 連鎖比較の隣り合う 2 項の比較。型が違う数値なら広い方（数値の束の上限）へそろえる。
    fn chain_cmp(&mut self, op: CmpOp, lt: &Ty, rt: &Ty, a: CExpr, b: CExpr) -> CExpr {
        // `in` は隣り合う 2 項ごとに `in` の規則を当てる（字句・構文 12 章の提案）。
        if let CmpOp::In | CmpOp::NotIn = op {
            let c = self.contains(rt, a, b);
            return if op == CmpOp::NotIn {
                CExpr::Unary("!", Box::new(c))
            } else {
                c
            };
        }
        if lt == rt {
            return self.compare(op, lt, a, b);
        }
        let to = num_join(lt, rt)
            .unwrap_or_else(|| panic!("変換器のバグ: 連鎖比較の項の型 {lt} と {rt}"));
        let cast = |t: &Ty, e: CExpr| {
            if *t == to {
                e
            } else {
                CExpr::Cast(self.cty(&to), Box::new(e))
            }
        };
        let (a, b) = (cast(lt, a), cast(rt, b));
        self.compare(op, &to, a, b)
    }
    pub(crate) fn pure_or_temp_force(
        &self,
        cx: &mut FnCx,
        v: CExpr,
        ty: &Ty,
        pre: &mut Vec<CStmt>,
    ) -> CExpr {
        if let CExpr::Lit(_) | CExpr::Raw(_) = v {
            return v;
        }
        let t = self.fresh(cx, "t");
        pre.push(CStmt::Decl {
            ty: self.cty(ty),
            name: t.clone(),
            init: Some(v),
            konst: false,
        });
        CExpr::Var(t)
    }

    pub(crate) fn call(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        callee: &Callee,
        args: &[HirArg],
    ) -> Lowered {
        match callee {
            Callee::Builtin(Builtin::Print) => self.print(cx, args),
            Callee::Builtin(Builtin::Dbg) => self.dbg(cx, e, args),
            Callee::Builtin(Builtin::Segtree | Builtin::LazySegtree) => self.acl_new(cx, e, args),
            Callee::Builtin(b) => {
                let vals: Vec<&HirExpr> = args.iter().map(|a| &a.value).collect();
                let l = self.builtin_call(cx, e, *b, &vals);
                self.lock_closure_call(cx, e, l)
            }
            Callee::TypeConv(_) => self.conv_call(cx, e, args),
            Callee::User(_) => {
                let target = match self.typed.callees.get(&(cx.inst, e.id)) {
                    Some(CallTarget::User { inst, .. }) => *inst,
                    _ => panic!("変換器のバグ: 呼び出し先が無い"),
                };
                self.user_call(cx, e, target, None, args)
            }
            Callee::Struct(_) => self.struct_new(cx, e, args),
            Callee::SetMod(_) => {
                let k = match self.typed.callees.get(&(cx.inst, e.id)) {
                    Some(CallTarget::SetMod(k)) => *k,
                    _ => panic!("変換器のバグ: set_mod の呼び出し先が無い"),
                };
                let l = self.expr(cx, &args[0].value);
                let mut pre = l.pre;
                let Val::Expr(m) = l.val else {
                    return never(pre);
                };
                self.use_rt(RuntimeId::Modint);
                pre.push(CStmt::Expr(CExpr::Call {
                    f: "kp_dmint_set_mod".into(),
                    targs: vec![CType::Named(k.to_string())],
                    args: vec![m],
                    pos: Some(self.pos(self.span(e.id))),
                }));
                Lowered {
                    pre,
                    val: Val::Unit,
                }
            }
            Callee::Var(s) => {
                let f = Self::val(self.var_expr(cx, *s));
                self.closure_call(cx, e, f, args)
            }
            Callee::Expr(x) => {
                let f = self.expr(cx, x);
                self.closure_call(cx, e, f, args)
            }
        }
    }

    /// `print`（6.8）。実引数をすべて評価してから出力を始める。
    pub(crate) fn print(&mut self, cx: &mut FnCx, args: &[HirArg]) -> Lowered {
        let mut pre = Vec::new();
        let refs: Vec<&HirExpr> = args.iter().map(|a| &a.value).collect();
        let Some(mut vs) = self.operands(cx, &refs, &mut pre) else {
            return Lowered {
                pre,
                val: Val::Never,
            };
        };
        // 純粋でない実引数があれば、最後の純粋でないものまでを一時変数に取る。
        if let Some(k) = vs.iter().rposition(|v| !v.is_pure()) {
            for (i, v) in vs.iter_mut().enumerate().take(k + 1) {
                if !self.is_stable(v, cx) {
                    let t = self.fresh(cx, "t");
                    pre.push(CStmt::Decl {
                        ty: self.cty(&self.ty(cx, args[i].value.id)),
                        name: t.clone(),
                        init: Some(v.clone()),
                        konst: false,
                    });
                    *v = CExpr::Var(t);
                }
            }
        }
        self.use_rt(RuntimeId::Out);
        let mut sep: Option<CExpr> = None;
        let mut end: Option<CExpr> = None;
        let mut items = Vec::new();
        for (a, v) in args.iter().zip(vs) {
            match a.name.map(|(n, _)| self.interner.resolve(n)) {
                Some("sep") => sep = Some(v),
                Some("end") => end = Some(v),
                _ => items.push((self.ty_of(cx, &a.value), v)),
            }
        }
        let sep_stmt = |sep: &Option<CExpr>| match sep {
            None => CExpr::call("kp_out_char", vec![CExpr::Lit(CLit::Char(b' '))]),
            Some(s) => CExpr::call("kp_out_str", vec![s.clone()]),
        };
        for (i, (t, v)) in items.into_iter().enumerate() {
            if i > 0 {
                pre.push(CStmt::Expr(sep_stmt(&sep)));
            }
            let (f, takes_sep) = self.print_fn(&t);
            let mut a = vec![v];
            if takes_sep {
                a.push(
                    sep.clone()
                        .unwrap_or_else(|| CExpr::Lit(CLit::Str(b" ".to_vec()))),
                );
            }
            pre.push(CStmt::Expr(CExpr::call(f, a)));
        }
        pre.push(CStmt::Expr(match end {
            None => CExpr::call("kp_out_char", vec![CExpr::Lit(CLit::Char(b'\n'))]),
            Some(s) => CExpr::call("kp_out_str", vec![s]),
        }));
        if self.settings_interactive() {
            pre.push(CStmt::Expr(CExpr::call("std::cout.flush", vec![])));
        }
        Lowered {
            pre,
            val: Val::Unit,
        }
    }

    fn settings_interactive(&self) -> bool {
        self.hir.settings.interactive
    }

    // ================================================================
    // 制御（6.6）
    // ================================================================

    pub(crate) fn block_stmts(&mut self, cx: &mut FnCx, b: &HirBlock) -> Vec<CStmt> {
        let mut out = Vec::new();
        self.stmts(cx, &b.stmts, &mut out);
        if let Some(t) = &b.tail {
            out.push(CStmt::Line(self.span(t.id)));
            let l = self.expr(cx, t);
            out.extend(l.pre);
            if let Val::Expr(v) = l.val {
                self.discard(v, &mut out);
            }
        }
        out
    }

    /// ブロックを下げ、末尾の値を `target` に代入する。
    pub(crate) fn block_assign(&mut self, cx: &mut FnCx, b: &HirBlock, target: &str) -> Vec<CStmt> {
        let mut out = Vec::new();
        self.stmts(cx, &b.stmts, &mut out);
        if let Some(t) = &b.tail {
            out.push(CStmt::Line(self.span(t.id)));
            let l = self.expr(cx, t);
            out.extend(l.pre);
            if let Val::Expr(v) = l.val {
                out.push(CStmt::Expr(CExpr::Binary(
                    "=",
                    Box::new(CExpr::var(target)),
                    Box::new(v),
                )));
            }
        }
        out
    }

    /// 分岐の値を `target` に入れる（`else` の式は `If` か `Block`）。
    pub(crate) fn branch_assign(&mut self, cx: &mut FnCx, e: &HirExpr, target: &str) -> Vec<CStmt> {
        match &e.kind {
            HirExprKind::Block(b) => self.block_assign(cx, b, target),
            _ => {
                let l = self.expr(cx, e);
                let mut out = l.pre;
                if let Val::Expr(v) = l.val {
                    out.push(CStmt::Expr(CExpr::Binary(
                        "=",
                        Box::new(CExpr::var(target)),
                        Box::new(v),
                    )));
                }
                self.else_if_at(e, &mut out);
                out
            }
        }
    }

    /// `else` の中身が `else if` のとき、その位置を先頭に付ける（デバッグで止まる行のため）。
    fn else_if_at(&self, e: &HirExpr, out: &mut Vec<CStmt>) {
        if matches!(e.kind, HirExprKind::If { .. }) && !out.is_empty() {
            out.insert(0, CStmt::ElseIfAt(self.span(e.id)));
        }
    }

    pub(crate) fn cond(&mut self, cx: &mut FnCx, c: &HirExpr) -> (Vec<CStmt>, Option<CExpr>) {
        let l = self.expr(cx, c);
        match l.val {
            Val::Expr(v) => {
                let v = match self.ty(cx, c.id) {
                    Ty::Vec(_) | Ty::Str | Ty::Coll(..) => CExpr::Unary(
                        "!",
                        Box::new(CExpr::MethodCall {
                            recv: Box::new(v),
                            name: "empty".into(),
                            args: vec![],
                        }),
                    ),
                    _ => v,
                };
                (l.pre, Some(v))
            }
            _ => (l.pre, None),
        }
    }

    fn if_expr(
        &mut self,
        cx: &mut FnCx,
        e: &HirExpr,
        cond: &HirExpr,
        then: &HirBlock,
        els: Option<&HirExpr>,
    ) -> Lowered {
        let ty = self.ty(cx, e.id);
        let (mut pre, c) = self.cond(cx, cond);
        let Some(c) = c else {
            return Lowered {
                pre,
                val: Val::Never,
            };
        };
        let as_value = e.value && !matches!(ty, Ty::Unit | Ty::Never);
        if as_value {
            let els = els.expect("値の if には else がある");
            // 両方の分岐が前置きの文なしで下がるなら `c ? a : b`。
            if then.stmts.is_empty()
                && let Some(t) = &then.tail
            {
                let mut probe = cx.clone();
                let lt = self.expr(&mut probe, t);
                let le = match &els.kind {
                    HirExprKind::Block(b) if b.stmts.is_empty() && b.tail.is_some() => {
                        Some(self.expr(&mut probe, b.tail.as_ref().unwrap()))
                    }
                    _ => None,
                };
                if let (
                    Val::Expr(a),
                    Some(Lowered {
                        pre: pe,
                        val: Val::Expr(b),
                    }),
                ) = (&lt.val, &le)
                    && lt.pre.is_empty()
                    && pe.is_empty()
                {
                    cx.temp = probe.temp;
                    return Lowered {
                        pre,
                        val: Val::Expr(CExpr::Cond(
                            Box::new(c),
                            Box::new(a.clone()),
                            Box::new(b.clone()),
                        )),
                    };
                }
            }
            let t = self.fresh(cx, "v");
            pre.push(CStmt::Decl {
                ty: self.cty(&ty),
                name: t.clone(),
                init: None,
                konst: false,
            });
            let then_s = self.block_assign(cx, then, &t);
            let els_s = self.branch_assign(cx, els, &t);
            pre.push(CStmt::If {
                cond: c,
                then: then_s,
                els: els_s,
            });
            return Lowered {
                pre,
                val: Val::Expr(CExpr::Var(t)),
            };
        }
        let then_s = self.block_stmts(cx, then);
        let els_s = match els {
            None => Vec::new(),
            Some(x) => match &x.kind {
                HirExprKind::Block(b) => self.block_stmts(cx, b),
                _ => {
                    let l = self.expr(cx, x);
                    let mut v = l.pre;
                    if let Val::Expr(x) = l.val {
                        self.discard(x, &mut v);
                    }
                    self.else_if_at(els.expect("else がある"), &mut v);
                    v
                }
            },
        };
        pre.push(CStmt::If {
            cond: c,
            then: then_s,
            els: els_s,
        });
        Lowered {
            pre,
            val: if ty == Ty::Never {
                Val::Never
            } else {
                Val::Unit
            },
        }
    }

    pub(crate) fn jump(&mut self, cx: &mut FnCx, target: NodeId, is_break: bool) -> CStmt {
        let depth = cx.depth;
        let idx = cx
            .loops
            .iter()
            .rposition(|l| l.id == target)
            .expect("変換器のバグ: break の行き先が無い");
        let innermost = cx.loops[idx].depth == depth;
        if innermost {
            return if is_break {
                CStmt::Break
            } else {
                CStmt::Continue
            };
        }
        cx.label += 1;
        let n = cx.label;
        let lp = &mut cx.loops[idx];
        let slot = if is_break { &mut lp.brk } else { &mut lp.cont };
        let name = slot
            .get_or_insert_with(|| {
                if is_break {
                    format!("kp_brk{n}")
                } else {
                    format!("kp_cont{n}")
                }
            })
            .clone();
        CStmt::Goto(name)
    }

    /// ループの本体を下げ、`continue` のラベルが要れば `{ { 本体 } kp_cont:; }` にする。
    pub(crate) fn loop_body(
        &mut self,
        cx: &mut FnCx,
        id: NodeId,
        body: &HirBlock,
        head: Vec<CStmt>,
    ) -> (Vec<CStmt>, Option<String>) {
        self.loop_body_with(cx, Some(id), head, None, &mut |b, cx| {
            b.block_stmts(cx, body)
        })
    }

    /// ループの本体を `body` で作る。`id` が None なら下げが作ったループ（内包表記）で、
    /// C++ のループの深さだけを数える。`value` は `break 値` の行き先の一時変数。
    pub(crate) fn loop_body_with(
        &mut self,
        cx: &mut FnCx,
        id: Option<NodeId>,
        head: Vec<CStmt>,
        value: Option<String>,
        body: &mut dyn FnMut(&mut Self, &mut FnCx) -> Vec<CStmt>,
    ) -> (Vec<CStmt>, Option<String>) {
        cx.depth += 1;
        if let Some(id) = id {
            cx.loops.push(LoopCx {
                id,
                depth: cx.depth,
                brk: None,
                cont: None,
                value,
            });
        }
        let mut b = head;
        b.extend(body(self, cx));
        let lp = id.map(|_| cx.loops.pop().unwrap());
        cx.depth -= 1;
        let Some(lp) = lp else { return (b, None) };
        if let Some(c) = lp.cont {
            b = vec![CStmt::Block(b), CStmt::Label(c)];
        }
        (b, lp.brk)
    }

    fn while_loop(
        &mut self,
        cx: &mut FnCx,
        id: NodeId,
        cond: &HirExpr,
        body: &HirBlock,
        out: &mut Vec<CStmt>,
    ) {
        let (cpre, c) = self.cond(cx, cond);
        let Some(c) = c else {
            out.extend(cpre);
            return;
        };
        if cpre.is_empty() {
            let (b, brk) = self.loop_body(cx, id, body, Vec::new());
            out.push(CStmt::While { cond: c, body: b });
            if let Some(l) = brk {
                out.push(CStmt::Label(l));
            }
        } else {
            // 条件に前置きの文があれば `while (true) { 前置き; if (!(c)) break; … }`。
            let mut head = cpre;
            head.push(CStmt::If {
                cond: CExpr::Unary("!", Box::new(c)),
                then: vec![CStmt::Break],
                els: vec![],
            });
            let (b, brk) = self.loop_body(cx, id, body, head);
            out.push(CStmt::While {
                cond: CExpr::Lit(CLit::Bool(true)),
                body: b,
            });
            if let Some(l) = brk {
                out.push(CStmt::Label(l));
            }
        }
    }

    fn for_loop(
        &mut self,
        cx: &mut FnCx,
        id: NodeId,
        pat: &HirForPat,
        iter: &HirExpr,
        body: &HirBlock,
        out: &mut Vec<CStmt>,
    ) {
        self.for_each(cx, Some(id), pat, iter, out, &mut |b, cx| {
            b.block_stmts(cx, body)
        });
    }
}

/// 初期化付きの `const` にできる型（7.5）：浮動小数点・modint・bool・char・str とそのタプル。
fn init_const_ty(t: &Ty) -> bool {
    match t {
        Ty::Float | Ty::F80 | Ty::Mint(_) | Ty::Bool | Ty::Char | Ty::Str => true,
        Ty::Tuple(ts) => ts.iter().all(init_const_ty),
        _ => false,
    }
}

/// 演算子の名前（5.3）。
pub fn op_name(o: OverloadOp) -> &'static str {
    match o {
        OverloadOp::Add => "add",
        OverloadOp::Sub => "sub",
        OverloadOp::Mul => "mul",
        OverloadOp::Div => "div",
        OverloadOp::Rem => "rem",
        OverloadOp::Eq => "eq",
        OverloadOp::Lt => "lt",
        OverloadOp::Neg => "neg",
    }
}

/// read の型の中の長さの式（外側から順。生成する read の補助関数の引数の順）。
fn collect_lens<'h>(rt: &'h HirReadType, out: &mut Vec<&'h HirExpr>) {
    match &rt.kind {
        HirReadTypeKind::Tuple(ts) => {
            for t in ts {
                collect_lens(t, out);
            }
        }
        HirReadTypeKind::Array { elem, len } => {
            if let HirReadLen::Expr(e) = len {
                out.push(e);
            }
            collect_lens(elem, out);
        }
        _ => {}
    }
}

fn int_suffix(t: &Ty) -> &'static str {
    match t {
        Ty::Int => "i64",
        Ty::I128 => "i128",
        _ => panic!("変換器のバグ: 整数でない型 {t}"),
    }
}

fn op_cmp(op: BinOp) -> CmpOp {
    match op {
        BinOp::Eq => CmpOp::Eq,
        BinOp::Ne => CmpOp::Ne,
        BinOp::Lt => CmpOp::Lt,
        BinOp::Le => CmpOp::Le,
        BinOp::Gt => CmpOp::Gt,
        BinOp::Ge => CmpOp::Ge,
        _ => unreachable!(),
    }
}

/// 数値の束（型推論 3.3）の上限。`int < i128`、`int < float < f80`、`i128 < float`。
fn num_join(a: &Ty, b: &Ty) -> Option<Ty> {
    fn rank(t: &Ty) -> Option<u8> {
        match t {
            Ty::Int => Some(0),
            Ty::I128 => Some(1),
            Ty::Float => Some(2),
            Ty::F80 => Some(3),
            _ => None,
        }
    }
    let (ra, rb) = (rank(a)?, rank(b)?);
    Some(if ra >= rb { a.clone() } else { b.clone() })
}
