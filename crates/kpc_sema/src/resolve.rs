//! 名前解決（全体 6.1）。AST から HIR とシンボル表を作る。
//!
//! 手順（全体 6.1 の番号）：
//! 1. 最上位の定義（`fn`・`struct`・`enum`・`const`・impl のメソッド）を先に集める。
//!    ブロックの中の `fn` もブロックの先頭で登録する（前方参照・相互再帰）
//! 2. 整数の `const` と `mod` を符号付き 128bit で評価する（10。型の `mint<P>` に要るので先に）
//! 3. 本体の最上位の文を書かれた順に読む（`testcases`・`const` の右辺・最上位の memo[N, M] の
//!    大きさもその位置で読む）。`x = v` の判定（3）、外側の変数の参照の記録（4）、
//!    呼び出しの種類と値の位置の印（5）、制御の位置の検査（8）
//! 4. `gen` / `brute` を別の根として読む（最上位の文と変数は共有しない。未決事項 16）
//! 5. 最上位の関数とメソッドの本体を読む（最上位の変数がすべて見える）。ネストした関数の
//!    本体は、定義したブロックの終わりで読む（後で代入する外側の変数も見える。巻き上げ、7）
//! 6. キャプチャを呼び出し先まで合わせて不動点まで求め（6）、memo[N, M] の定義より前の
//!    呼び出しを探す（7）。最上位の変数は関数・testcases から参照されたらグローバル（9）

use crate::hir::*;
use kpc_base::{Code, Diagnostic, DiagnosticSink, Interner, Span, StrTable, Sym};
use kpc_syntax::ast::{self, Ast};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub struct ResolveResult {
    pub hir: Hir,
    /// 探り（LSP 8 章）：位置を渡したとき、その位置の識別子を解決する時点で見えていた名前。
    pub probe: Option<Vec<Visible>>,
}

/// 探りで記録した、見えている名前 1 つ。
#[derive(Clone, PartialEq, Debug)]
pub struct Visible {
    /// 綴り（組み込みの名前は本文に無ければ識別子の表に無いので、文字列で持つ）。
    pub name: String,
    pub what: VisibleKind,
    /// 0：今の本体のスコープ、1：外側の本体のスコープ、2：最上位、3：プレリュード（組み込み）。
    pub group: u8,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum VisibleKind {
    Var(SymbolId),
    Fn(FnId),
    Struct(StructId),
    Enum(EnumId),
    Const(ConstId),
    Builtin(Builtin),
    BuiltinConst(BuiltinConst),
}

/// 名前解決のエラー（docs/errors.md の R の表）。
pub mod codes {
    use kpc_base::{Code, Stage};
    pub const UNDEFINED: Code = Code::new(Stage::R, 1);
    pub const OUTER_ASSIGN: Code = Code::new(Stage::R, 2);
    pub const BREAK_OUTSIDE_LOOP: Code = Code::new(Stage::R, 3);
    pub const UNKNOWN_LABEL: Code = Code::new(Stage::R, 4);
    pub const RETURN_OUTSIDE_FN: Code = Code::new(Stage::R, 5);
    pub const DUPLICATE: Code = Code::new(Stage::R, 6);
    pub const GLOBAL_NOT_FOUND: Code = Code::new(Stage::R, 7);
    pub const FN_AS_VALUE: Code = Code::new(Stage::R, 8);
    pub const NONLOCAL_NOT_FOUND: Code = Code::new(Stage::R, 9);
    pub const DEFAULT_ORDER: Code = Code::new(Stage::R, 10);
    pub const DEFAULT_NOT_CONST: Code = Code::new(Stage::R, 11);
    pub const MEMO_BEFORE_DEF: Code = Code::new(Stage::R, 12);
    pub const CONST_OVERFLOW: Code = Code::new(Stage::R, 13);
    pub const MODULUS_RANGE: Code = Code::new(Stage::R, 14);
    pub const CONST_CYCLE: Code = Code::new(Stage::R, 15);
    pub const NOT_CALLABLE: Code = Code::new(Stage::R, 16);
    pub const BREAK_VALUE: Code = Code::new(Stage::R, 17);
    pub const SELF_OUTSIDE: Code = Code::new(Stage::R, 18);
    pub const OR_BINDINGS: Code = Code::new(Stage::R, 19);
    pub const NOT_INT_CONST: Code = Code::new(Stage::R, 20);
    pub const DUPLICATE_ROOT: Code = Code::new(Stage::R, 21);
    pub const BAD_SETTING: Code = Code::new(Stage::R, 22);
    pub const TYPE_ARGS: Code = Code::new(Stage::R, 23);
    pub const TYPE_GROWS: Code = Code::new(Stage::R, 24);
    pub const BARE_COMP: Code = Code::new(Stage::R, 25);
}

pub fn resolve(
    ast: &Ast,
    interner: &Interner,
    strs: &StrTable,
    sink: &mut DiagnosticSink,
) -> ResolveResult {
    resolve_probe(ast, interner, strs, sink, None)
}

/// 探り付きの名前解決（LSP 8 章）。`probe` の位置を含む識別子を解決するときに、そこで見える名前を
/// 内側のスコープから順に記録する。結果の HIR と診断は `resolve` と同じ。
pub fn resolve_probe(
    ast: &Ast,
    interner: &Interner,
    strs: &StrTable,
    sink: &mut DiagnosticSink,
    probe: Option<u32>,
) -> ResolveResult {
    let mut r = Resolver {
        probe,
        probed: None,
        ast,
        interner,
        strs,
        sink,
        symbols: Vec::new(),
        fns: Vec::new(),
        fn_decls: Vec::new(),
        closures: Vec::new(),
        testcases: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        consts: Vec::new(),
        const_vals: Vec::new(),
        items: HashMap::new(),
        top_vars: HashMap::new(),
        bare_ok: None,
        scopes: Vec::new(),
        units: Vec::new(),
        uses: BTreeMap::new(),
        calls: BTreeMap::new(),
        pending_memo: Vec::new(),
        settings: Settings::default(),
        spans: ast.spans.clone(),
        ids: NodeIdGen::new(ast.node_count),
        self_sym: interner.get("self"),
        hidden: interner
            .get(kpc_syntax::token::HIDDEN_PARAM)
            .expect("new_interner が入れている"),
        hidden_syms: BTreeSet::new(),
        gen_body: None,
        brute_body: None,
        fn_syms: Vec::new(),
        item_parent: BTreeMap::new(),
        method_of: BTreeMap::new(),
        impl_params: BTreeMap::new(),
        ty_params: Vec::new(),
        memo_sizes: BTreeMap::new(),
        const_syms: Vec::new(),
    };
    let top = r.program();
    let user_main = interner.get("main").and_then(|m| match r.items.get(&m) {
        Some(Item::Fn(f)) => Some(*f),
        _ => None,
    });
    let captures = r.close_captures();
    r.check_memo_before_def();
    let mut fns: Vec<HirFn> = r
        .fns
        .into_iter()
        .map(|f| f.expect("変換器のバグ: 関数の本体が無い"))
        .collect();
    let mut closures: Vec<HirClosure> = r
        .closures
        .into_iter()
        .map(|c| c.expect("変換器のバグ: クロージャが無い"))
        .collect();
    for (o, cs) in captures {
        match o {
            Owner::Fn(f) => fns[f.index()].captures = cs,
            Owner::Closure(c) => closures[c.index()].captures = cs,
            _ => {}
        }
    }
    let consts = r
        .consts
        .into_iter()
        .map(|c| c.expect("変換器のバグ: 定数が無い"))
        .collect();
    ResolveResult {
        hir: Hir {
            symbols: r.symbols,
            hidden: r.hidden_syms,
            fns,
            closures,
            testcases: r
                .testcases
                .into_iter()
                .map(|t| t.expect("変換器のバグ: testcases が無い"))
                .collect(),
            structs: r.structs,
            enums: r.enums,
            consts,
            top,
            gen_body: r.gen_body,
            brute_body: r.brute_body,
            user_main,
            settings: r.settings,
            spans: r.spans,
            ids: r.ids,
        },
        probe: r.probed,
    }
}

/// 最上位の名前空間の定義。
#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    Fn(FnId),
    Struct(StructId),
    Enum(EnumId),
    Const(ConstId),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Binding {
    Var(SymbolId),
    /// ブロックの中の関数。
    Fn(FnId),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum ScopeKind {
    /// 関数と同じスコープになる本体（関数・クロージャ・testcases）か、根の一番外側。
    UnitRoot(Owner),
    Block,
}

struct Scope<'a> {
    kind: ScopeKind,
    names: Vec<(Sym, Binding)>,
    /// このブロックで定義した関数（終わりで本体を読む）。
    deferred: Vec<(FnId, &'a ast::FnDecl)>,
}

struct LoopEntry {
    id: NodeId,
    label: Option<Sym>,
    /// `loop`（`break 値` を書ける）。
    is_loop: bool,
}

/// 関数と同じスコープになる本体ごとの状態。
struct Unit {
    owner: Owner,
    nonlocals: Vec<Sym>,
    globals: Vec<Sym>,
    loops: Vec<LoopEntry>,
    /// 実行中の文ごとの呼び出しの記録（memo[N, M] の定義前の呼び出しを探すため）。
    logs: Vec<Vec<(Owner, Span)>>,
    /// メソッドなら `self` のシンボル。
    self_sym: Option<SymbolId>,
}

/// 見つからなかった名前が、どの種類の名前を書く所にあったか（打ち間違いの候補を絞る）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    Value,
    Call,
    Type,
    Struct,
    Enum,
    Const,
}

/// memo[N, M] の関数 `f` の定義より前の文が呼ぶもの（終わりに呼び出しをたどって調べる）。
struct PendingMemo {
    f: FnId,
    calls: Vec<(Owner, Span)>,
}

enum Lookup {
    Var(SymbolId),
    Fn(FnId),
    Struct(StructId),
    Enum,
    Const(ConstId),
    Builtin(Builtin),
    BuiltinConst(BuiltinConst),
    None,
}

struct Resolver<'a> {
    ast: &'a Ast,
    interner: &'a Interner,
    strs: &'a StrTable,
    sink: &'a mut DiagnosticSink,
    symbols: Vec<Symbol>,
    fns: Vec<Option<HirFn>>,
    /// FnId → 定義（重複で捨てたものは None）。
    fn_decls: Vec<Option<&'a ast::FnDecl>>,
    closures: Vec<Option<HirClosure>>,
    testcases: Vec<Option<HirTestcases>>,
    structs: Vec<HirStruct>,
    enums: Vec<HirEnum>,
    consts: Vec<Option<HirConst>>,
    /// 定数の評価の状態（ConstId ごと）。
    const_vals: Vec<ConstEval>,
    items: HashMap<Sym, Item>,
    /// 本体の最上位の（ブロックの中でない）変数（全体 6.1 の 9）。
    top_vars: HashMap<Sym, SymbolId>,
    /// `[ ]` の無い内包表記を書いてよい引数（`sum(…)` などの唯一の引数）。
    bare_ok: Option<NodeId>,
    scopes: Vec<Scope<'a>>,
    units: Vec<Unit>,
    /// 本体ごとの、外側の変数の直接の参照（キャプチャの種）。
    uses: BTreeMap<Owner, BTreeSet<Capture>>,
    /// 本体ごとの呼び出し先（関数・作ったクロージャ・testcases）。
    calls: BTreeMap<Owner, BTreeSet<Owner>>,
    pending_memo: Vec<PendingMemo>,
    settings: Settings,
    spans: Vec<Span>,
    ids: NodeIdGen,
    self_sym: Option<Sym>,
    gen_body: Option<HirBlock>,
    brute_body: Option<HirBlock>,
    /// FnId → シンボル。
    fn_syms: Vec<SymbolId>,
    /// ソースに名前の無い仮引数の名前と、その名前のシンボル。
    hidden: Sym,
    hidden_syms: BTreeSet<SymbolId>,
    /// FnId → 定義した本体（最上位の関数・メソッドは None）。
    item_parent: BTreeMap<FnId, Option<Owner>>,
    /// メソッド・演算子の印。
    method_of: BTreeMap<FnId, (MethodOf, Option<OverloadOp>)>,
    /// `impl Node<T>` のメソッドの型引数の名前。
    impl_params: BTreeMap<FnId, Vec<Sym>>,
    /// 今読んでいる構造体の定義かメソッドの型引数の名前。
    ty_params: Vec<Sym>,
    /// memo[N, M] の大きさの式（定義の位置で読んだもの）。
    memo_sizes: BTreeMap<FnId, Vec<HirExpr>>,
    /// ConstId → シンボル。
    const_syms: Vec<SymbolId>,
    /// 探りの位置と、記録した見えている名前。
    probe: Option<u32>,
    probed: Option<Vec<Visible>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum ConstEval {
    NotYet,
    InProgress,
    /// 整数の定数なら値。評価できない（整数の定数式でない）なら None。
    Done(Option<i128>),
    /// エラーを報告済み。
    Failed,
}

/// 最上位の文と、その文が呼ぶもの（memo[N, M] の定義前の呼び出しを探すため）。
type TopEntry = (Option<HirStmt>, Vec<(Owner, Span)>);

/// `|` の 2 つ目以降の候補を読むときの、1 つ目の候補の束縛と、この候補で束縛した名前。
type OrAlt<'x> = Option<(&'x [(Sym, SymbolId)], &'x mut Vec<Sym>)>;

/// 定数式の評価の結果。`Ok(None)` は整数の定数式でない（評価しない）。
type EvalResult = Result<Option<i128>, ()>;

/// 関数の名前をクロージャの代わりに渡せるメソッド。
const FN_ARG_METHODS: &[&str] = &[
    "map",
    "sort_by_key",
    "sorted_by_key",
    "max_by_key",
    "min_by_key",
    "find",
    "fold",
    "max_right",
    "min_left",
];

/// クロージャの仮引数の分解を、必ず合うパターンにする。
fn for_pat_as_pat(p: &ast::ForPat) -> ast::Pat {
    ast::Pat {
        id: p.id(),
        kind: match p {
            ast::ForPat::Name { name, .. } => ast::PatKind::Name(*name),
            ast::ForPat::Tuple(_, ps) => {
                ast::PatKind::Tuple(ps.iter().map(for_pat_as_pat).collect())
            }
            _ => ast::PatKind::Wild,
        },
    }
}

impl<'a> Resolver<'a> {
    fn span(&self, id: NodeId) -> Span {
        self.spans[id.index()]
    }

    fn name(&self, s: Sym) -> &str {
        self.interner.resolve(s)
    }

    fn err(&mut self, code: Code, span: Span, msg: impl Into<String>) -> Diagnostic {
        Diagnostic::new(code, span, msg)
    }

    fn push(&mut self, d: Diagnostic) {
        self.sink.push(d);
    }

    fn fresh_id(&mut self, span: Span) -> NodeId {
        self.ids.fresh(&mut self.spans, span)
    }

    fn unit(&self) -> &Unit {
        self.units.last().expect("本体の中")
    }

    fn unit_mut(&mut self) -> &mut Unit {
        self.units.last_mut().expect("本体の中")
    }

    fn owner(&self) -> Owner {
        self.unit().owner
    }

    fn new_symbol(&mut self, name: Sym, kind: SymbolKind, decl: Span) -> SymbolId {
        let id = SymbolId(self.symbols.len() as u32);
        let owner = self.units.last().map_or(Owner::Top, |u| u.owner);
        self.symbols.push(Symbol {
            name,
            kind,
            decl,
            owner,
        });
        id
    }

    fn push_scope(&mut self, kind: ScopeKind) {
        self.scopes.push(Scope {
            kind,
            names: Vec::new(),
            deferred: Vec::new(),
        });
    }

    /// スコープを閉じる。ブロックで定義した関数の本体をここで読む。
    fn pop_scope(&mut self) {
        let deferred = std::mem::take(&mut self.scopes.last_mut().unwrap().deferred);
        for (fid, f) in deferred {
            self.fn_body(fid, f);
        }
        self.scopes.pop();
    }

    fn bind(&mut self, name: Sym, b: Binding) {
        self.scopes.last_mut().unwrap().names.push((name, b));
    }

    fn enter_unit(&mut self, owner: Owner, self_sym: Option<SymbolId>) {
        self.units.push(Unit {
            owner,
            nonlocals: Vec::new(),
            globals: Vec::new(),
            loops: Vec::new(),
            logs: Vec::new(),
            self_sym,
        });
        self.push_scope(ScopeKind::UnitRoot(owner));
    }

    fn leave_unit(&mut self) {
        self.pop_scope();
        self.units.pop();
    }

    /// 本体の最上位の変数が見えるか（gen / brute の中では見えない）。
    fn top_visible(&self) -> bool {
        !self
            .units
            .iter()
            .any(|u| matches!(u.owner, Owner::Gen | Owner::Brute))
    }

    // ================================================================
    // 名前の探索
    // ================================================================

    /// 変数・ブロックの関数をスコープの内から外へ探す。見つかれば束縛と、越えた本体。
    fn find_scoped(&self, name: Sym) -> Option<(Binding, Vec<Owner>)> {
        let mut crossed = Vec::new();
        for sc in self.scopes.iter().rev() {
            if let Some(&(_, b)) = sc.names.iter().rev().find(|(n, _)| *n == name) {
                return Some((b, crossed));
            }
            if let ScopeKind::UnitRoot(o) = sc.kind {
                crossed.push(o);
            }
        }
        None
    }

    /// 探り（LSP 8 章）：識別子 `n` が探りの位置を含めば、見えている名前を内側から記録する。
    /// 内側の名前が外側の同じ綴りを隠すので、綴りごとに最初の 1 つだけを残す。
    fn probe_name(&mut self, n: &ast::Ident) {
        let Some(pos) = self.probe else { return };
        let sp = self.span(n.id);
        if self.probed.is_some() || pos < sp.lo || pos > sp.hi {
            return;
        }
        let mut out: Vec<Visible> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut push = |out: &mut Vec<Visible>, name: &str, what: VisibleKind, group: u8| {
            if seen.insert(name.to_string()) {
                out.push(Visible {
                    name: name.to_string(),
                    what,
                    group,
                });
            }
        };
        let mut group = 0u8;
        for sc in self.scopes.iter().rev() {
            for &(name, b) in sc.names.iter().rev() {
                let what = match b {
                    Binding::Var(s) => VisibleKind::Var(s),
                    Binding::Fn(f) => VisibleKind::Fn(f),
                };
                push(&mut out, self.interner.resolve(name), what, group);
            }
            if let ScopeKind::UnitRoot(_) = sc.kind {
                group = 1;
            }
        }
        let mut top: Vec<(Sym, VisibleKind)> = Vec::new();
        if self.top_visible() {
            top.extend(
                self.top_vars
                    .iter()
                    .map(|(n, s)| (*n, VisibleKind::Var(*s))),
            );
        }
        top.extend(self.items.iter().map(|(n, it)| {
            let what = match it {
                Item::Fn(f) => VisibleKind::Fn(*f),
                Item::Struct(s) => VisibleKind::Struct(*s),
                Item::Enum(e) => VisibleKind::Enum(*e),
                Item::Const(c) => VisibleKind::Const(*c),
            };
            (*n, what)
        }));
        top.sort_by(|a, b| self.name(a.0).cmp(self.name(b.0)));
        for (n, w) in top {
            push(&mut out, self.interner.resolve(n), w, 2);
        }
        for (name, b) in Builtin::ALL {
            push(&mut out, name, VisibleKind::Builtin(*b), 3);
        }
        for (name, c) in BuiltinConst::ALL {
            push(&mut out, name, VisibleKind::BuiltinConst(*c), 3);
        }
        self.probed = Some(out);
    }

    /// 識別子の読み取りの探索（探りの位置なら見えている名前も記録する）。
    fn lookup_ident(&mut self, n: &ast::Ident) -> Lookup {
        self.probe_name(n);
        self.lookup(n.sym)
    }

    /// 読み取りの探索：スコープ → 最上位の変数 → 最上位の定義 → プレリュード。
    /// 変数なら外側の参照を記録する。
    fn lookup(&mut self, name: Sym) -> Lookup {
        if let Some((b, crossed)) = self.find_scoped(name) {
            return match b {
                Binding::Var(s) => {
                    self.note_outer(s, &crossed);
                    Lookup::Var(s)
                }
                Binding::Fn(f) => Lookup::Fn(f),
            };
        }
        if self.top_visible()
            && let Some(&s) = self.top_vars.get(&name)
        {
            let crossed: Vec<Owner> = self.units.iter().rev().map(|u| u.owner).collect();
            self.note_outer(s, &crossed);
            return Lookup::Var(s);
        }
        match self.items.get(&name) {
            Some(Item::Fn(f)) => return Lookup::Fn(*f),
            Some(Item::Struct(s)) => return Lookup::Struct(*s),
            Some(Item::Enum(_)) => return Lookup::Enum,
            Some(Item::Const(c)) => return Lookup::Const(*c),
            None => {}
        }
        let text = self.name(name);
        if let Some(b) = Builtin::from_name(text) {
            return Lookup::Builtin(b);
        }
        if let Some(c) = BuiltinConst::from_name(text) {
            return Lookup::BuiltinConst(c);
        }
        Lookup::None
    }

    /// 外側の変数の参照を記録する（全体 6.1 の 4・6・9）。最上位の変数は、関数か testcases を
    /// 越えて参照されたらグローバルにし（キャプチャしない）、クロージャだけを越えたなら
    /// キャプチャする。
    fn note_outer(&mut self, s: SymbolId, crossed: &[Owner]) {
        if crossed.is_empty() {
            return;
        }
        let is_top = matches!(self.symbols[s.index()].kind, SymbolKind::TopVar { .. });
        if is_top
            && crossed
                .iter()
                .any(|o| matches!(o, Owner::Fn(_) | Owner::Testcases(_)))
        {
            self.mark_global(s);
            return;
        }
        let owner = self.symbols[s.index()].owner;
        for o in crossed {
            if *o == owner {
                break;
            }
            self.uses.entry(*o).or_default().insert(Capture::Var(s));
        }
    }

    fn mark_global(&mut self, s: SymbolId) {
        if let SymbolKind::TopVar { global } = &mut self.symbols[s.index()].kind {
            *global = true;
        }
    }

    /// 呼び出し（作ったクロージャ・testcases を含む）を記録する。
    fn note_call(&mut self, callee: Owner, span: Span) {
        let Some(u) = self.units.last_mut() else {
            return;
        };
        let o = u.owner;
        for log in &mut u.logs {
            log.push((callee, span));
        }
        self.calls.entry(o).or_default().insert(callee);
    }

    fn undefined(&mut self, name: Sym, span: Span, want: Want) {
        let text = self.name(name).to_string();
        let help = match self.typo_of(&text, want) {
            Some(c) => format!("もしかして `{c}`"),
            None => "名前の綴りと、使う前に代入しているかを確かめる".into(),
        };
        let d = self
            .err(codes::UNDEFINED, span, format!("`{text}` が見つからない"))
            .help(help);
        self.push(d);
    }

    /// 見えている名前のうち、`text` の打ち間違いらしいもの（内側の名前を先に見る）。
    fn typo_of(&self, text: &str, want: Want) -> Option<String> {
        let mut names: Vec<&str> = Vec::new();
        if matches!(want, Want::Value | Want::Call) {
            for sc in self.scopes.iter().rev() {
                for &(n, b) in sc.names.iter().rev() {
                    if matches!(b, Binding::Var(_)) || want == Want::Call {
                        names.push(self.interner.resolve(n));
                    }
                }
            }
            if self.top_visible() {
                let mut top: Vec<&str> = self
                    .top_vars
                    .keys()
                    .map(|n| self.interner.resolve(*n))
                    .collect();
                top.sort_unstable();
                names.extend(top);
            }
        }
        let mut items: Vec<&str> = self
            .items
            .iter()
            .filter(|(_, it)| {
                matches!(
                    (want, it),
                    (Want::Value, Item::Const(_))
                        | (Want::Call, Item::Fn(_) | Item::Struct(_))
                        | (Want::Type, Item::Struct(_) | Item::Enum(_))
                        | (Want::Struct, Item::Struct(_))
                        | (Want::Enum, Item::Enum(_))
                        | (Want::Const, Item::Const(_))
                )
            })
            .map(|(n, _)| self.interner.resolve(*n))
            .collect();
        items.sort_unstable();
        names.extend(items);
        match want {
            Want::Value => names.extend(BuiltinConst::ALL.iter().map(|(n, _)| *n)),
            Want::Call => names.extend(Builtin::ALL.iter().map(|(n, _)| *n)),
            Want::Type => names.push("option"),
            _ => {}
        }
        kpc_base::similar(text, names).map(str::to_string)
    }

    fn duplicate(&mut self, name: Sym, span: Span, prev: Span) {
        let text = self.name(name).to_string();
        let d = self
            .err(
                codes::DUPLICATE,
                span,
                format!("`{text}` が同じ場所で 2 回定義されている"),
            )
            .label(prev, "最初の定義")
            .help("どちらかの名前を変える");
        self.push(d);
    }

    // ================================================================
    // 最上位
    // ================================================================

    fn program(&mut self) -> Vec<HirStmt> {
        let ast = self.ast;
        // 1. 定義を先に集める。
        let mut impls = Vec::new();
        for it in &ast.items {
            match &it.kind {
                ast::ItemKind::Fn(f) => {
                    if let Some(fid) = self.declare_item_fn(f) {
                        self.fn_decls[fid.index()] = Some(f);
                    }
                }
                ast::ItemKind::Struct { name, params, .. } => {
                    self.declare_struct(it.id, *name, params)
                }
                ast::ItemKind::Enum { name, variants } => self.declare_enum(it.id, *name, variants),
                ast::ItemKind::Const { name, .. } => self.declare_const(it.id, *name),
                ast::ItemKind::Impl {
                    target,
                    params,
                    methods,
                } => impls.push((*target, params, methods)),
                _ => {}
            }
        }
        // 2. 整数の定数と設定を評価する。
        for i in 0..self.consts.len() {
            let _ = self.eval_const(ConstId(i as u32));
        }
        for it in &ast.items {
            if let ast::ItemKind::Setting(s) = &it.kind {
                self.setting(s);
            }
        }
        // 構造体のフィールドの型と impl のメソッドの宣言。
        let mut si = 0;
        for it in &ast.items {
            if let ast::ItemKind::Struct { fields, params, .. } = &it.kind {
                self.ty_params = params.iter().map(|p| p.sym).collect();
                let mut seen: Vec<(Sym, Span)> = Vec::new();
                let mut hf = Vec::new();
                for f in fields {
                    let sp = self.span(f.name.id);
                    if let Some(&(_, prev)) = seen.iter().find(|(n, _)| *n == f.name.sym) {
                        self.duplicate(f.name.sym, sp, prev);
                        continue;
                    }
                    seen.push((f.name.sym, sp));
                    if let Some(ty) = self.ty(&f.ty) {
                        hf.push(HirField {
                            id: f.id,
                            name: f.name.sym,
                            ty,
                        });
                    }
                }
                if let Some(st) = self.structs.get_mut(si)
                    && st.id == it.id
                {
                    st.fields = hf;
                    si += 1;
                } else {
                    // 重複で登録しなかった構造体。
                }
            }
        }
        self.ty_params.clear();
        self.growing_type_args();
        let mut methods = Vec::new();
        for (target, ps, ms) in impls {
            methods.extend(self.declare_impl(target, ps, ms));
        }
        // 3. 本体の最上位を書かれた順に読む。
        self.enter_unit(Owner::Top, None);
        let mut top: Vec<TopEntry> = Vec::new();
        for it in &ast.items {
            match &it.kind {
                ast::ItemKind::Stmt(s) => {
                    self.unit_mut().logs.push(Vec::new());
                    let st = self.stmt(s);
                    let log = self.unit_mut().logs.pop().unwrap();
                    top_logs_push(&mut top, st, log);
                }
                ast::ItemKind::Const { name, ty, value } => {
                    if let Some(Item::Const(cid)) = self.items.get(&name.sym).copied()
                        && self.consts[cid.index()].is_none()
                        && self.symbols[self.const_sym(cid).index()].decl == self.span(name.id)
                    {
                        self.unit_mut().logs.push(Vec::new());
                        let value = self.expr(value, true);
                        let ty = ty.as_ref().and_then(|t| self.ty(t));
                        let log = self.unit_mut().logs.pop().unwrap();
                        let int_value = match self.const_vals[cid.index()] {
                            ConstEval::Done(v) => v,
                            _ => None,
                        };
                        let sym = self.const_sym(cid);
                        self.consts[cid.index()] = Some(HirConst {
                            id: it.id,
                            sym,
                            name: name.sym,
                            ty,
                            value,
                            int_value,
                        });
                        top_logs_push(
                            &mut top,
                            Some(HirStmt {
                                id: it.id,
                                kind: HirStmtKind::Const(cid),
                            }),
                            log,
                        );
                    }
                }
                ast::ItemKind::Testcases { count, body } => {
                    self.unit_mut().logs.push(Vec::new());
                    let count = count.as_ref().map(|c| self.expr(c, true));
                    let tid = TcId(self.testcases.len() as u32);
                    self.testcases.push(None);
                    self.note_call(Owner::Testcases(tid), self.span(it.id));
                    self.enter_unit(Owner::Testcases(tid), None);
                    let body = self.block_in_scope(body, false, true);
                    self.leave_unit();
                    self.testcases[tid.index()] = Some(HirTestcases {
                        id: it.id,
                        count,
                        body,
                    });
                    let log = self.unit_mut().logs.pop().unwrap();
                    top_logs_push(
                        &mut top,
                        Some(HirStmt {
                            id: it.id,
                            kind: HirStmtKind::Testcases(tid),
                        }),
                        log,
                    );
                }
                ast::ItemKind::Fn(f) if matches!(f.memo, Some(ast::Memo::Array(_))) => {
                    // 最上位の memo[N, M] の大きさは、この位置で評価する（7.1 A.3）。
                    let Some(fid) = self.item_fn_id(f) else {
                        continue;
                    };
                    let before: Vec<(Owner, Span)> = top
                        .iter()
                        .flat_map(|(_, l): &(_, Vec<_>)| l.clone())
                        .collect();
                    self.pending_memo.push(PendingMemo {
                        f: fid,
                        calls: before,
                    });
                    let Some(ast::Memo::Array(sizes)) = &f.memo else {
                        unreachable!()
                    };
                    let sizes: Vec<HirExpr> = sizes.iter().map(|e| self.expr(e, true)).collect();
                    self.set_memo_sizes(fid, sizes);
                    top.push((
                        Some(HirStmt {
                            id: f.id,
                            kind: HirStmtKind::Fn(fid),
                        }),
                        Vec::new(),
                    ));
                }
                _ => {}
            }
        }
        self.leave_unit();
        let top: Vec<HirStmt> = top.into_iter().filter_map(|(s, _)| s).collect();
        // 4. gen / brute。
        for it in &ast.items {
            let (owner, body) = match &it.kind {
                ast::ItemKind::Gen(b) => (Owner::Gen, b),
                ast::ItemKind::Brute(b) => (Owner::Brute, b),
                _ => continue,
            };
            let exists = match owner {
                Owner::Gen => self.gen_body.is_some(),
                _ => self.brute_body.is_some(),
            };
            if exists {
                let kw = if owner == Owner::Gen { "gen" } else { "brute" };
                let d = self
                    .err(
                        codes::DUPLICATE_ROOT,
                        self.span(it.id),
                        format!("`{kw}` は 1 つしか書けない"),
                    )
                    .help("1 つのブロックにまとめる");
                self.push(d);
                continue;
            }
            self.enter_unit(owner, None);
            let b = self.block_in_scope(body, false, true);
            self.leave_unit();
            match owner {
                Owner::Gen => self.gen_body = Some(b),
                _ => self.brute_body = Some(b),
            }
        }
        // 5. 最上位の関数とメソッドの本体。
        for (i, f) in self.fn_decls.clone().into_iter().enumerate() {
            if let Some(f) = f
                && self.fns[i].is_none()
                && self.is_item_fn(FnId(i as u32))
            {
                self.fn_body(FnId(i as u32), f);
            }
        }
        // 上のループで読んだメソッドは読み直さない（シンボルが二重にできるため）。
        for (fid, f) in methods {
            if self.fns[fid.index()].is_none() {
                self.fn_body(fid, f);
            }
        }
        top
    }

    fn is_item_fn(&self, f: FnId) -> bool {
        self.item_parent.get(&f).is_none_or(|p| p.is_none())
    }

    fn item_fn_id(&self, f: &ast::FnDecl) -> Option<FnId> {
        let ast::FnName::Ident(n) = f.name else {
            return None;
        };
        match self.items.get(&n.sym) {
            Some(Item::Fn(fid)) if self.fn_decls[fid.index()].is_some_and(|d| d.id == f.id) => {
                Some(*fid)
            }
            _ => None,
        }
    }

    fn const_sym(&self, c: ConstId) -> SymbolId {
        self.const_syms[c.index()]
    }

    fn setting(&mut self, s: &ast::Setting) {
        match s {
            ast::Setting::Mod(e) => {
                let sp = self.span(e.id);
                match self.eval_expr(e, &mut Vec::new()) {
                    Ok(Some(v)) => {
                        if self.check_modulus(v, sp, "mod の値") {
                            self.settings.modulus = Some(v);
                        }
                    }
                    Ok(None) => self.not_int_const(sp, "mod の値"),
                    Err(()) => {}
                }
            }
            ast::Setting::Attr { name, value } => {
                let text = self.name(name.sym).to_string();
                let sp = self.span(name.id);
                match (text.as_str(), value) {
                    ("precision", Some(ast::Lit::Int(v))) => {
                        self.settings.precision = Some((*v).min(u32::MAX as u128) as u32)
                    }
                    ("yes", Some(ast::Lit::Str(s))) => {
                        self.settings.yes = Some(self.strs.get(*s).to_vec())
                    }
                    ("no", Some(ast::Lit::Str(s))) => {
                        self.settings.no = Some(self.strs.get(*s).to_vec())
                    }
                    ("interactive", None) => self.settings.interactive = true,
                    ("stack", Some(ast::Lit::Int(v))) => {
                        self.settings.stack = Some((*v).min(u32::MAX as u128) as u32)
                    }
                    ("seed", Some(ast::Lit::Int(v))) => {
                        self.settings.seed = Some((*v).min(u64::MAX as u128) as u64)
                    }
                    // @eps はサンプルの照合だけで使う（ドライバ）。
                    ("eps", _) => {}
                    // 名前と値の形は構文解析が確かめている（字句・構文 6 章）。
                    _ => {
                        let known = [
                            ("precision", "整数"),
                            ("yes", "文字列"),
                            ("no", "文字列"),
                            ("interactive", "値なし"),
                            ("stack", "整数"),
                            ("seed", "整数"),
                        ];
                        let msg = match known.iter().find(|(n, _)| *n == text) {
                            Some((_, k)) => format!("設定 @{text} の値は{k}で書く"),
                            None => format!("知らない設定 @{text}"),
                        };
                        let d = Diagnostic::new(codes::BAD_SETTING, sp, msg).help(
                            "使える設定は @precision 整数、@yes \"…\"、@no \"…\"、@interactive、@stack 整数、@seed 整数、@eps 数",
                        );
                        self.push(d);
                    }
                }
            }
        }
    }

    // ---------------- 定義の登録 ----------------

    fn item_prev_span(&self, item: Item) -> Span {
        match item {
            Item::Fn(f) => self.symbols[self.fn_sym(f).index()].decl,
            Item::Struct(s) => self.symbols[self.structs[s.index()].sym.index()].decl,
            Item::Enum(e) => self.symbols[self.enums[e.index()].sym.index()].decl,
            Item::Const(c) => self.symbols[self.const_sym(c).index()].decl,
        }
    }

    /// 最上位の名前空間に登録する。重複なら R0006 を出して false。
    fn claim_item(&mut self, name: ast::Ident) -> bool {
        if let Some(prev) = self.items.get(&name.sym).copied() {
            let ps = self.item_prev_span(prev);
            self.duplicate(name.sym, self.span(name.id), ps);
            return false;
        }
        true
    }

    fn fn_sym(&self, f: FnId) -> SymbolId {
        self.fn_syms[f.index()]
    }

    /// 関数の番号を確保する（本体は後で読む）。
    fn alloc_fn(&mut self, name: Sym, span: Span, parent: Option<Owner>) -> FnId {
        let fid = FnId(self.fns.len() as u32);
        let sym = self.new_symbol(name, SymbolKind::Fn(fid), span);
        self.fns.push(None);
        self.fn_decls.push(None);
        self.fn_syms.push(sym);
        self.item_parent.insert(fid, parent);
        fid
    }

    fn declare_item_fn(&mut self, f: &'a ast::FnDecl) -> Option<FnId> {
        let ast::FnName::Ident(name) = f.name else {
            unreachable!("impl の外に演算子の関数は無い（構文解析が止める）")
        };
        if !self.claim_item(name) {
            return None;
        }
        let fid = self.alloc_fn(name.sym, self.span(name.id), None);
        self.items.insert(name.sym, Item::Fn(fid));
        Some(fid)
    }

    /// 構造体の定義をたどるたびに型引数が大きくなるもの（`struct P<T> { x: [P<[T]>] }`）。版が
    /// 限りなく増えるので止める。循環の中の型引数は、名前そのものか、名前を含まない型だけにする。
    fn growing_type_args(&mut self) {
        let structs = &self.structs;
        fn has_param(t: &HirType) -> bool {
            match &t.kind {
                HirTypeKind::Param(..) => true,
                HirTypeKind::Vec(e) => has_param(e),
                HirTypeKind::Tuple(ts)
                | HirTypeKind::Coll { args: ts, .. }
                | HirTypeKind::Struct(_, ts) => ts.iter().any(has_param),
                _ => false,
            }
        }
        fn apps<'a>(t: &'a HirType, out: &mut Vec<(StructId, &'a HirType)>) {
            match &t.kind {
                HirTypeKind::Struct(s, ts) => {
                    out.push((*s, t));
                    ts.iter().for_each(|x| apps(x, out));
                }
                HirTypeKind::Vec(e) => apps(e, out),
                HirTypeKind::Tuple(ts) | HirTypeKind::Coll { args: ts, .. } => {
                    ts.iter().for_each(|x| apps(x, out))
                }
                _ => {}
            }
        }
        let uses: Vec<Vec<(StructId, &HirType)>> = structs
            .iter()
            .map(|s| {
                let mut out = Vec::new();
                s.fields.iter().for_each(|f| apps(&f.ty, &mut out));
                out
            })
            .collect();
        for (i, us) in uses.iter().enumerate() {
            for (s, t) in us {
                let HirTypeKind::Struct(_, args) = &t.kind else {
                    continue;
                };
                let grows = args
                    .iter()
                    .any(|x| has_param(x) && !matches!(x.kind, HirTypeKind::Param(..)));
                if !grows {
                    continue;
                }
                // `s` から元の構造体へ戻れるか
                let mut seen = vec![false; structs.len()];
                let mut stack = vec![s.index()];
                while let Some(x) = stack.pop() {
                    if !std::mem::replace(&mut seen[x], true) {
                        stack.extend(uses[x].iter().map(|(s, _)| s.index()));
                    }
                }
                if seen[i] {
                    let name = self.name(structs[i].name).to_string();
                    let span = self.span(t.id);
                    let d = self
                        .err(
                            codes::TYPE_GROWS,
                            span,
                            format!("構造体 `{name}` の型引数が、たどるたびに大きくなる"),
                        )
                        .help("自分自身へ戻る型の型引数は、`T` のようにそのまま渡す");
                    self.push(d);
                    return;
                }
            }
        }
    }

    /// 型引数の名前の重複（`struct P<T, T>`）。
    fn check_params(&mut self, ps: &[ast::Ident]) {
        for (i, p) in ps.iter().enumerate() {
            if let Some(q) = ps[..i].iter().find(|q| q.sym == p.sym) {
                self.duplicate(p.sym, self.span(p.id), self.span(q.id));
            }
        }
    }

    fn declare_struct(&mut self, id: NodeId, name: ast::Ident, params: &[ast::Ident]) {
        if !self.claim_item(name) {
            return;
        }
        self.check_params(params);
        let sid = StructId(self.structs.len() as u32);
        let sym = self.new_symbol(name.sym, SymbolKind::Struct(sid), self.span(name.id));
        self.structs.push(HirStruct {
            id,
            sym,
            name: name.sym,
            params: params.iter().map(|p| p.sym).collect(),
            fields: Vec::new(),
            methods: Vec::new(),
        });
        self.items.insert(name.sym, Item::Struct(sid));
    }

    fn declare_enum(&mut self, id: NodeId, name: ast::Ident, variants: &[ast::Ident]) {
        if !self.claim_item(name) {
            return;
        }
        let eid = EnumId(self.enums.len() as u32);
        let sym = self.new_symbol(name.sym, SymbolKind::Enum(eid), self.span(name.id));
        let mut vs: Vec<(Sym, Span)> = Vec::new();
        for v in variants {
            let sp = self.span(v.id);
            if let Some(&(_, prev)) = vs.iter().find(|(n, _)| *n == v.sym) {
                self.duplicate(v.sym, sp, prev);
                continue;
            }
            vs.push((v.sym, sp));
        }
        self.enums.push(HirEnum {
            id,
            sym,
            name: name.sym,
            variants: vs,
            methods: Vec::new(),
        });
        self.items.insert(name.sym, Item::Enum(eid));
    }

    fn declare_const(&mut self, _id: NodeId, name: ast::Ident) {
        if !self.claim_item(name) {
            return;
        }
        let cid = ConstId(self.consts.len() as u32);
        let sym = self.new_symbol(name.sym, SymbolKind::Const(cid), self.span(name.id));
        self.consts.push(None);
        self.const_vals.push(ConstEval::NotYet);
        self.const_syms.push(sym);
        self.items.insert(name.sym, Item::Const(cid));
    }

    /// impl のメソッドと演算子を登録する。本体は最上位の関数と一緒に読む。
    fn declare_impl(
        &mut self,
        target: ast::Ident,
        params: &[ast::Ident],
        ms: &'a [ast::FnDecl],
    ) -> Vec<(FnId, &'a ast::FnDecl)> {
        let of = match self.items.get(&target.sym) {
            Some(Item::Struct(s)) => MethodOf::Struct(*s),
            Some(Item::Enum(e)) => MethodOf::Enum(*e),
            _ => {
                self.undefined(target.sym, self.span(target.id), Want::Type);
                return Vec::new();
            }
        };
        let want = match of {
            MethodOf::Struct(s) => self.structs[s.index()].params.len(),
            MethodOf::Enum(_) => 0,
        };
        if !params.is_empty() {
            self.check_params(params);
            if params.len() != want {
                self.type_arg_count(target, want, params.len());
                return Vec::new();
            }
        }
        let neg = self.interner.get("neg");
        let mut out = Vec::new();
        let mut seen: Vec<(String, Span)> = Vec::new();
        for f in ms {
            let (key, sym, sp, op) = match f.name {
                ast::FnName::Ident(n) => {
                    let op = (Some(n.sym) == neg).then_some(OverloadOp::Neg);
                    (self.name(n.sym).to_string(), n.sym, self.span(n.id), op)
                }
                ast::FnName::Op(o) => {
                    let op = match o {
                        ast::OverloadOp::Add => OverloadOp::Add,
                        ast::OverloadOp::Sub => OverloadOp::Sub,
                        ast::OverloadOp::Mul => OverloadOp::Mul,
                        ast::OverloadOp::Div => OverloadOp::Div,
                        ast::OverloadOp::Rem => OverloadOp::Rem,
                        ast::OverloadOp::Eq => OverloadOp::Eq,
                        ast::OverloadOp::Lt => OverloadOp::Lt,
                    };
                    // 演算子の関数の名前は型の名前を借りる（シンボルの名前が要るため）。
                    (
                        o.as_str().to_string(),
                        target.sym,
                        self.span(f.id),
                        Some(op),
                    )
                }
            };
            // 同じ型の impl をまたいだ重複も見る。
            let existing: Vec<FnId> = match of {
                MethodOf::Struct(s) => self.structs[s.index()].methods.clone(),
                MethodOf::Enum(e) => self.enums[e.index()].methods.clone(),
            };
            let dup_prev = seen
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, s)| *s)
                .or_else(|| {
                    existing.iter().find_map(|m| {
                        let d = self.fn_decls[m.index()]?;
                        let k = match d.name {
                            ast::FnName::Ident(n) => self.name(n.sym).to_string(),
                            ast::FnName::Op(o) => o.as_str().to_string(),
                        };
                        (k == key).then(|| self.symbols[self.fn_sym(*m).index()].decl)
                    })
                });
            if let Some(prev) = dup_prev {
                let d = self
                    .err(
                        codes::DUPLICATE,
                        sp,
                        format!("メソッド `{key}` が同じ型に 2 回定義されている"),
                    )
                    .label(prev, "最初の定義")
                    .help("どちらかの名前を変える");
                self.push(d);
                continue;
            }
            seen.push((key, sp));
            let fid = self.alloc_fn(sym, sp, None);
            self.fn_decls[fid.index()] = Some(f);
            self.method_of.insert(fid, (of, op));
            self.impl_params
                .insert(fid, params.iter().map(|p| p.sym).collect());
            match of {
                MethodOf::Struct(s) => self.structs[s.index()].methods.push(fid),
                MethodOf::Enum(e) => self.enums[e.index()].methods.push(fid),
            }
            out.push((fid, f));
        }
        out
    }

    // ---------------- 関数の本体 ----------------

    fn set_memo_sizes(&mut self, fid: FnId, sizes: Vec<HirExpr>) {
        self.memo_sizes.insert(fid, sizes);
    }

    fn fn_body(&mut self, fid: FnId, f: &'a ast::FnDecl) {
        let parent = self.item_parent.get(&fid).copied().flatten();
        let method = self.method_of.get(&fid).copied();
        // ネストした関数は、囲むメソッドの型引数をそのまま使う。
        if parent.is_none() {
            self.ty_params = self.impl_params.get(&fid).cloned().unwrap_or_default();
        }
        let sym = self.fn_sym(fid);
        let name = self.symbols[sym.index()].name;
        let name_span = self.symbols[sym.index()].decl;
        self.enter_unit(Owner::Fn(fid), None);
        let mut params = Vec::new();
        let mut seen_default: Option<Span> = None;
        let mut names: Vec<(Sym, Span)> = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            match &p.kind {
                ast::ParamKind::SelfParam { by_ref } => {
                    let mode = if *by_ref {
                        PassMode::Ref
                    } else {
                        PassMode::Plain
                    };
                    let nm = self.self_sym.expect("self は予約語");
                    let s = self.new_symbol(
                        nm,
                        SymbolKind::Param {
                            mode,
                            index: i as u32,
                        },
                        self.span(p.id),
                    );
                    self.unit_mut().self_sym = Some(s);
                    params.push(HirParam {
                        id: p.id,
                        sym: s,
                        mode,
                        ty: None,
                        default: None,
                        is_self: true,
                    });
                }
                ast::ParamKind::Named {
                    mode,
                    name,
                    ty,
                    default,
                } => {
                    let sp = self.span(name.id);
                    if let Some(&(_, prev)) = names.iter().find(|(n, _)| *n == name.sym) {
                        self.duplicate(name.sym, sp, prev);
                    }
                    names.push((name.sym, sp));
                    let ty = ty.as_ref().and_then(|t| self.ty(t));
                    let default = match default {
                        Some(d) => {
                            seen_default.get_or_insert(self.span(p.id));
                            self.default_value(d)
                        }
                        None => {
                            if let Some(prev) = seen_default {
                                let d = self
                                    .err(
                                        codes::DEFAULT_ORDER,
                                        self.span(p.id),
                                        "既定値の無い引数は、既定値のある引数より前に書く",
                                    )
                                    .label(prev, "既定値のある引数")
                                    .help("既定値のある引数を後ろへまとめる");
                                self.push(d);
                            }
                            None
                        }
                    };
                    let s = self.new_symbol(
                        name.sym,
                        SymbolKind::Param {
                            mode: *mode,
                            index: i as u32,
                        },
                        sp,
                    );
                    self.bind(name.sym, Binding::Var(s));
                    params.push(HirParam {
                        id: p.id,
                        sym: s,
                        mode: *mode,
                        ty,
                        default,
                        is_self: false,
                    });
                }
            }
        }
        let ret = f.ret.as_ref().and_then(|t| self.ty(t));
        let body = self.block_in_scope(&f.body, true, true);
        self.leave_unit();
        let memo = match &f.memo {
            None => None,
            Some(ast::Memo::Hash) => Some(HirMemo::Hash),
            Some(ast::Memo::Array(_)) => Some(HirMemo::Array(
                self.memo_sizes.remove(&fid).unwrap_or_default(),
            )),
        };
        self.fns[fid.index()] = Some(HirFn {
            id: f.id,
            sym,
            name,
            name_span,
            params,
            ret,
            body,
            parent,
            memo,
            method,
            captures: Vec::new(),
        });
    }

    /// 仮引数の既定値。変数を参照できない（未決事項 11）。
    fn default_value(&mut self, e: &'a ast::Expr) -> Option<HirExpr> {
        if let Some(bad) = self.non_const_part(e) {
            let d = self
                .err(
                    codes::DEFAULT_NOT_CONST,
                    self.span(bad),
                    "引数の既定値には、リテラル・const・組み込みの定数と、その演算・タプル・コレクションのリテラルしか書けない",
                )
                .help("変数や関数の呼び出しを使うなら、既定値をやめて呼び出し側で渡す");
            self.push(d);
            return None;
        }
        // 変数を含まないので、どのスコープで読んでも同じ。外側の参照を記録しないよう空にする。
        let saved = std::mem::take(&mut self.scopes);
        let saved_units = std::mem::take(&mut self.units);
        self.enter_unit(Owner::Top, None);
        let v = self.expr(e, true);
        self.leave_unit();
        self.scopes = saved;
        self.units = saved_units;
        Some(v)
    }

    /// 既定値に書けない部分の NodeId（無ければ None）。
    fn non_const_part(&self, e: &ast::Expr) -> Option<NodeId> {
        use ast::ExprKind as K;
        let all = |es: Vec<&ast::Expr>| es.into_iter().find_map(|x| self.non_const_part(x));
        match &e.kind {
            K::Int(_) | K::Float(_) | K::Char(_) | K::Str(_) | K::Bool(_) => None,
            K::Name(n) => {
                if self.find_scoped(n.sym).is_some()
                    || (self.top_visible() && self.top_vars.contains_key(&n.sym))
                {
                    return Some(e.id);
                }
                match self.items.get(&n.sym) {
                    Some(Item::Const(_)) => None,
                    Some(_) => Some(e.id),
                    None if BuiltinConst::from_name(self.name(n.sym)).is_some() => None,
                    None => Some(e.id),
                }
            }
            K::Path { .. } => None,
            K::Unary { expr, .. } | K::Paren(expr) => self.non_const_part(expr),
            K::Binary { lhs, rhs, .. } => self
                .non_const_part(lhs)
                .or_else(|| self.non_const_part(rhs)),
            K::ChainCompare { terms, .. } => all(terms.iter().collect()),
            K::Tuple(es) | K::Array(es) => all(es.iter().collect()),
            K::Repeat { elem, count } => self
                .non_const_part(elem)
                .or_else(|| self.non_const_part(count)),
            K::Collection { elems, .. } => all(elems.iter().collect()),
            K::MapLit { entries, .. } => all(entries.iter().flat_map(|(k, v)| [k, v]).collect()),
            _ => Some(e.id),
        }
    }

    // ---------------- 型 ----------------

    fn ty(&mut self, t: &ast::TypeExpr) -> Option<HirType> {
        let kind = match &t.kind {
            ast::TypeExprKind::Prim(p) => match p {
                ast::PrimTy::Int => HirTypeKind::Int,
                ast::PrimTy::I128 => HirTypeKind::I128,
                ast::PrimTy::Float => HirTypeKind::Float,
                ast::PrimTy::F80 => HirTypeKind::F80,
                ast::PrimTy::Bool => HirTypeKind::Bool,
                ast::PrimTy::Char => HirTypeKind::Char,
                ast::PrimTy::Str => HirTypeKind::Str,
                ast::PrimTy::Range => HirTypeKind::Range,
            },
            ast::TypeExprKind::Mint(a) => HirTypeKind::Mint(self.modint_arg(a, true)?),
            ast::TypeExprKind::Dmint(a) => HirTypeKind::Dmint(self.modint_arg(a, false)?),
            ast::TypeExprKind::Vec(e) => HirTypeKind::Vec(Box::new(self.ty(e)?)),
            ast::TypeExprKind::Tuple(ts) => {
                let mut v = Vec::new();
                for t in ts {
                    v.push(self.ty(t)?);
                }
                HirTypeKind::Tuple(v)
            }
            ast::TypeExprKind::Coll { kind, args } => {
                let mut v = Vec::new();
                for t in args {
                    v.push(self.ty(t)?);
                }
                HirTypeKind::Coll {
                    kind: *kind,
                    args: v,
                }
            }
            ast::TypeExprKind::Named(n) => self.named_ty(n, &[])?,
            ast::TypeExprKind::App { name, args } => self.named_ty(name, args)?,
            ast::TypeExprKind::Error => unreachable!("構文エラーがあれば名前解決に来ない"),
        };
        Some(HirType { id: t.id, kind })
    }

    /// 名前の型（型引数の名前・構造体・列挙型・`option<T>`）。
    fn named_ty(&mut self, n: &ast::Ident, args: &[ast::TypeExpr]) -> Option<HirTypeKind> {
        let param = self.ty_params.iter().position(|p| *p == n.sym);
        let item = self.items.get(&n.sym);
        let want = match (param, item) {
            (Some(_), _) => 0,
            (_, Some(Item::Struct(s))) => self.structs[s.index()].params.len(),
            (_, Some(Item::Enum(_))) => 0,
            (_, None) if self.name(n.sym) == "option" => 1,
            _ => {
                self.undefined(n.sym, self.span(n.id), Want::Type);
                return None;
            }
        };
        let kind = match (param, item) {
            (Some(i), _) => HirTypeKind::Param(i as u32, n.sym),
            (_, Some(Item::Struct(s))) => HirTypeKind::Struct(*s, Vec::new()),
            (_, Some(Item::Enum(e))) => HirTypeKind::Enum(*e),
            _ => HirTypeKind::Coll {
                kind: ast::CollKw::Option,
                args: Vec::new(),
            },
        };
        if args.len() != want {
            self.type_arg_count(*n, want, args.len());
            return None;
        }
        let mut v = Vec::new();
        for t in args {
            v.push(self.ty(t)?);
        }
        Some(match kind {
            HirTypeKind::Struct(s, _) => HirTypeKind::Struct(s, v),
            HirTypeKind::Coll { kind, .. } => HirTypeKind::Coll { kind, args: v },
            k => k,
        })
    }

    /// 型引数の数の誤り（R0023）。
    fn type_arg_count(&mut self, n: ast::Ident, want: usize, got: usize) {
        let name = self.name(n.sym).to_string();
        let msg = if want == 0 {
            format!("`{name}` は型引数を取らない")
        } else {
            format!("`{name}` の型引数は {want} 個（{got} 個書いている）")
        };
        let mut d = self.err(codes::TYPE_ARGS, self.span(n.id), msg);
        if want > 0 {
            let ts = vec!["int"; want].join(", ");
            d = d.help(format!("`{name}<{ts}>` のように書く"));
        }
        self.push(d);
    }

    /// `mint<P>` の P・`dmint<K>` の K を値にする。外側の Option は失敗（報告済み）、
    /// 内側の None は省略。
    fn modint_arg(&mut self, a: &Option<ast::ConstArg>, is_mint: bool) -> Option<Option<i128>> {
        let Some(a) = a else {
            return Some(None);
        };
        let (v, sp) = match a {
            ast::ConstArg::Int(v) => (Some(*v as i128), None),
            ast::ConstArg::Name(n) => {
                let sp = self.span(n.id);
                match self.items.get(&n.sym) {
                    Some(Item::Const(c)) => match self.const_vals[c.index()] {
                        ConstEval::Done(v) => (v, Some(sp)),
                        ConstEval::Failed => return None,
                        _ => (None, Some(sp)),
                    },
                    _ => {
                        self.undefined(n.sym, sp, Want::Const);
                        return None;
                    }
                }
            }
        };
        let what = if is_mint {
            "mint の法 P"
        } else {
            "dmint の K"
        };
        let Some(v) = v else {
            self.not_int_const(sp.unwrap_or_default(), what);
            return None;
        };
        let sp = sp.unwrap_or_default();
        if is_mint {
            if !self.check_modulus(v, sp, what) {
                return None;
            }
        } else if i32::try_from(v).is_err() {
            let d = self
                .err(
                    codes::MODULUS_RANGE,
                    sp,
                    format!("{what} は 32bit の int に収まる値にする（{v} が書かれている）"),
                )
                .help("小さな番号（0, 1, 2 …）を使う");
            self.push(d);
            return None;
        }
        Some(Some(v))
    }

    fn check_modulus(&mut self, v: i128, sp: Span, what: &str) -> bool {
        if (1..=(1i128 << 31) - 1).contains(&v) {
            return true;
        }
        let d = self
            .err(
                codes::MODULUS_RANGE,
                sp,
                format!("{what} は 1 以上 2^31−1 以下にする（{v} になっている）"),
            )
            .help("ACL の modint の法は 32bit の int なので、この範囲に収める");
        self.push(d);
        false
    }

    fn not_int_const(&mut self, sp: Span, what: &str) {
        let d = self
            .err(
                codes::NOT_INT_CONST,
                sp,
                format!("{what} には整数の定数を書く"),
            )
            .help("整数リテラルか、整数の式で定義した `const` の名前を書く");
        self.push(d);
    }

    // ---------------- 定数の評価（全体 6.1 の 10） ----------------

    fn eval_const(&mut self, c: ConstId) -> EvalResult {
        match self.const_vals[c.index()] {
            ConstEval::Done(v) => return Ok(v),
            ConstEval::Failed => return Err(()),
            ConstEval::InProgress => return Err(()),
            ConstEval::NotYet => {}
        }
        let Some((name, ty, value)) = self.const_ast(c) else {
            return Ok(None);
        };
        // 型注釈が int / i128 以外の定数は評価しない。
        if let Some(t) = ty
            && !matches!(
                t.kind,
                ast::TypeExprKind::Prim(ast::PrimTy::Int | ast::PrimTy::I128)
            )
        {
            self.const_vals[c.index()] = ConstEval::Done(None);
            return Ok(None);
        }
        self.const_vals[c.index()] = ConstEval::InProgress;
        let mut stack = vec![(c, self.span(name.id))];
        let r = self.eval_expr(value, &mut stack);
        self.const_vals[c.index()] = match r {
            Ok(v) => ConstEval::Done(v),
            Err(()) => ConstEval::Failed,
        };
        r
    }

    fn const_ast(
        &self,
        c: ConstId,
    ) -> Option<(ast::Ident, Option<&'a ast::TypeExpr>, &'a ast::Expr)> {
        let decl = self.symbols[self.const_sym(c).index()].decl;
        self.ast.items.iter().find_map(|it| match &it.kind {
            ast::ItemKind::Const { name, ty, value } if self.span(name.id) == decl => {
                Some((*name, ty.as_ref(), value))
            }
            _ => None,
        })
    }

    /// 整数の定数式を符号付き 128bit で評価する。`stack` は評価中の定数（循環の検出）。
    fn eval_expr(&mut self, e: &ast::Expr, stack: &mut Vec<(ConstId, Span)>) -> EvalResult {
        use ast::BinOp as B;
        use ast::ExprKind as K;
        let sp = self.span(e.id);
        match &e.kind {
            K::Int(v) => match i128::try_from(*v) {
                Ok(x) => Ok(Some(x)),
                Err(_) => {
                    self.const_overflow(sp, "整数リテラルが符号付き 128bit に収まらない");
                    Err(())
                }
            },
            K::Paren(x) => self.eval_expr(x, stack),
            K::Name(n) => {
                if let Some(c) = BuiltinConst::from_name(self.name(n.sym))
                    && !self.items.contains_key(&n.sym)
                {
                    return Ok(match c {
                        BuiltinConst::Inf => Some(2_000_000_000_000_000_000),
                        BuiltinConst::IntMin => Some(i64::MIN as i128),
                        BuiltinConst::IntMax => Some(i64::MAX as i128),
                        BuiltinConst::I128Min => Some(i128::MIN),
                        BuiltinConst::I128Max => Some(i128::MAX),
                        // 整数でない（浮動小数点と配列の const は実行時に作る）
                        BuiltinConst::Pi
                        | BuiltinConst::E
                        | BuiltinConst::Dir4
                        | BuiltinConst::Dir8
                        | BuiltinConst::Nothing => None,
                    });
                }
                let Some(Item::Const(c)) = self.items.get(&n.sym).copied() else {
                    return Ok(None);
                };
                if self.const_vals[c.index()] == ConstEval::InProgress {
                    let text = self.name(n.sym).to_string();
                    let mut d = self.err(
                        codes::CONST_CYCLE,
                        sp,
                        format!("定数 `{text}` の定義が自分自身を参照している"),
                    );
                    for &(_, s) in stack.iter() {
                        d = d.label(s, "この定数の定義から");
                    }
                    d = d.help("定数の定義の循環を断つ");
                    self.push(d);
                    for &(sc, _) in stack.iter() {
                        self.const_vals[sc.index()] = ConstEval::Failed;
                    }
                    return Err(());
                }
                self.eval_const(c)
            }
            K::Unary { op, expr } => {
                if *op == ast::UnOp::Neg
                    && let K::Int(v) = expr.kind
                {
                    // 単項 `-` の直下のリテラルは先に符号を付ける（-2^127 も書ける）。
                    return if v <= 1u128 << 127 {
                        Ok(Some((v as i128).wrapping_neg()))
                    } else {
                        self.const_overflow(sp, "整数リテラルが符号付き 128bit に収まらない");
                        Err(())
                    };
                }
                let Some(x) = self.eval_expr(expr, stack)? else {
                    return Ok(None);
                };
                match op {
                    ast::UnOp::Neg => x.checked_neg().map(Some).ok_or_else(|| {
                        self.const_overflow(sp, "単項 `-` の結果が符号付き 128bit に収まらない")
                    }),
                    ast::UnOp::BitNot => Ok(Some(!x)),
                    ast::UnOp::Not => Ok(None),
                }
            }
            K::Binary { op, lhs, rhs } => {
                let l = self.eval_expr(lhs, stack)?;
                let r = self.eval_expr(rhs, stack)?;
                let (Some(a), Some(b)) = (l, r) else {
                    return Ok(None);
                };
                let ovf = |s: &mut Self| {
                    s.const_overflow(
                        sp,
                        &format!("`{}` の結果が符号付き 128bit に収まらない", op.as_str()),
                    )
                };
                let r = match op {
                    B::Add => a.checked_add(b),
                    B::Sub => a.checked_sub(b),
                    B::Mul => a.checked_mul(b),
                    B::Div | B::CeilDiv | B::Rem => {
                        if b == 0 {
                            self.const_overflow(sp, "0 で割っている");
                            return Err(());
                        }
                        if a == i128::MIN && b == -1 {
                            if *op == B::Rem { Some(0) } else { None }
                        } else {
                            let q = a / b;
                            let r = a % b;
                            Some(match op {
                                B::Div => {
                                    if r != 0 && ((r < 0) != (b < 0)) {
                                        q - 1
                                    } else {
                                        q
                                    }
                                }
                                B::CeilDiv => {
                                    if r != 0 && ((r < 0) == (b < 0)) {
                                        q + 1
                                    } else {
                                        q
                                    }
                                }
                                _ => {
                                    if r != 0 && ((r < 0) != (b < 0)) {
                                        r + b
                                    } else {
                                        r
                                    }
                                }
                            })
                        }
                    }
                    B::Pow => {
                        if b < 0 {
                            self.const_overflow(sp, "`**` の指数が負");
                            return Err(());
                        }
                        let mut acc: Option<i128> = Some(1);
                        let mut i = 0;
                        while i < b {
                            acc = acc.and_then(|x| x.checked_mul(a));
                            if acc.is_none() || a == 0 || a == 1 {
                                break;
                            }
                            if a == -1 {
                                acc = Some(if (b - i - 1) % 2 == 0 {
                                    acc.unwrap()
                                } else {
                                    -acc.unwrap()
                                });
                                break;
                            }
                            i += 1;
                        }
                        if a == 0 && b > 0 { Some(0) } else { acc }
                    }
                    B::Shl | B::Shr => {
                        if !(0..128).contains(&b) {
                            self.const_overflow(
                                sp,
                                &format!("シフト量 {b} が 0 以上 127 以下でない"),
                            );
                            return Err(());
                        }
                        if *op == B::Shr {
                            Some(a >> b)
                        } else {
                            a.checked_shl(b as u32).filter(|r| r >> b == a)
                        }
                    }
                    B::BitAnd => Some(a & b),
                    B::BitOr => Some(a | b),
                    B::BitXor => Some(a ^ b),
                    _ => return Ok(None),
                };
                match r {
                    Some(v) => Ok(Some(v)),
                    None => {
                        ovf(self);
                        Err(())
                    }
                }
            }
            _ => Ok(None),
        }
    }

    fn const_overflow(&mut self, sp: Span, what: &str) {
        let d = self
            .err(codes::CONST_OVERFLOW, sp, format!("定数の評価: {what}"))
            .help("定数の式を直す（途中の値も符号付き 128bit に収める）");
        self.push(d);
    }

    // ================================================================
    // 文
    // ================================================================

    /// ブロックを新しいスコープで読む。`value` はブロックが値の位置にあるか。
    fn block(&mut self, b: &'a ast::Block, value: bool) -> HirBlock {
        self.block_in_scope(b, value, false)
    }

    /// `reuse_scope` なら今のスコープ（本体の一番外側）をそのまま使う。
    fn block_in_scope(&mut self, b: &'a ast::Block, value: bool, reuse_scope: bool) -> HirBlock {
        if !reuse_scope {
            self.push_scope(ScopeKind::Block);
        }
        // ブロックの中の関数を先に登録する（全体 6.1 の 1）。
        let mut local_fns: Vec<(FnId, &'a ast::FnDecl)> = Vec::new();
        for s in &b.stmts {
            if let ast::StmtKind::Fn(f) = &s.kind {
                let ast::FnName::Ident(name) = f.name else {
                    continue;
                };
                let sp = self.span(name.id);
                let dup = self
                    .scopes
                    .last()
                    .unwrap()
                    .names
                    .iter()
                    .find_map(|(n, bnd)| (*n == name.sym).then_some(*bnd));
                if let Some(Binding::Fn(prev)) = dup {
                    let ps = self.symbols[self.fn_sym(prev).index()].decl;
                    self.duplicate(name.sym, sp, ps);
                    continue;
                }
                let parent = Some(self.owner());
                let fid = self.alloc_fn(name.sym, sp, parent);
                self.fn_decls[fid.index()] = Some(f);
                self.bind(name.sym, Binding::Fn(fid));
                local_fns.push((fid, f));
            }
        }
        let mut stmts = Vec::new();
        let mut logs: Vec<(u32, Vec<(Owner, Span)>)> = Vec::new();
        for s in &b.stmts {
            if let ast::StmtKind::Fn(f) = &s.kind {
                let Some(&(fid, _)) = local_fns.iter().find(|(_, d)| d.id == f.id) else {
                    continue;
                };
                if let Some(ast::Memo::Array(sizes)) = &f.memo {
                    let lo = self.span(s.id).lo;
                    let before: Vec<(Owner, Span)> = logs
                        .iter()
                        .filter(|(l, _)| *l < lo)
                        .flat_map(|(_, c)| c.clone())
                        .collect();
                    self.pending_memo.push(PendingMemo {
                        f: fid,
                        calls: before,
                    });
                    let sizes: Vec<HirExpr> = sizes.iter().map(|e| self.expr(e, true)).collect();
                    self.set_memo_sizes(fid, sizes);
                }
                self.scopes.last_mut().unwrap().deferred.push((fid, f));
                stmts.push(HirStmt {
                    id: s.id,
                    kind: HirStmtKind::Fn(fid),
                });
                continue;
            }
            self.unit_mut().logs.push(Vec::new());
            let st = self.stmt(s);
            let log = self.unit_mut().logs.pop().unwrap();
            logs.push((self.span(s.id).lo, log));
            if let Some(st) = st {
                stmts.push(st);
            }
        }
        let tail = b.tail.as_ref().map(|e| Box::new(self.expr(e, value)));
        if !reuse_scope {
            self.pop_scope();
        } else {
            // 本体の一番外側：ネストした関数の本体はここで読む（leave_unit が閉じる前に）。
            let deferred = std::mem::take(&mut self.scopes.last_mut().unwrap().deferred);
            for (fid, f) in deferred {
                self.fn_body(fid, f);
            }
        }
        HirBlock {
            id: b.id,
            stmts,
            tail,
        }
    }

    fn stmt(&mut self, s: &'a ast::Stmt) -> Option<HirStmt> {
        let kind = match &s.kind {
            ast::StmtKind::Let { name, ty, value } => {
                let rhs = self.expr(value, true);
                let ty = ty.as_ref().and_then(|t| self.ty(t));
                let sym = self.declare_var(name.sym, self.span(name.id));
                HirStmtKind::Assign {
                    lhs: vec![HirPlace {
                        id: name.id,
                        kind: HirPlaceKind::Name { sym, decl: true },
                    }],
                    ty,
                    rhs: vec![rhs],
                }
            }
            ast::StmtKind::LetMany { lhs, ty, rhs } => {
                let rhs: Vec<HirExpr> = rhs.iter().map(|e| self.expr(e, true)).collect();
                let ty = ty.as_ref().and_then(|t| self.ty(t));
                let lhs: Vec<HirPlace> = lhs.iter().map(|p| self.let_place(p)).collect();
                HirStmtKind::Assign { lhs, ty, rhs }
            }
            ast::StmtKind::Assign { lhs, rhs } => {
                // 右辺が先（未決事項 29。名前の判定も右辺を読んでから）。
                let rhs: Vec<HirExpr> = rhs.iter().map(|e| self.expr(e, true)).collect();
                let lhs: Vec<HirPlace> = lhs.iter().map(|p| self.assign_place(p)).collect();
                HirStmtKind::Assign { lhs, ty: None, rhs }
            }
            ast::StmtKind::AnnotAssign { name, ty, value } => {
                let rhs = self.expr(value, true);
                let ty = self.ty(ty);
                let place = self.assign_name(*name);
                HirStmtKind::Assign {
                    lhs: vec![place],
                    ty,
                    rhs: vec![rhs],
                }
            }
            ast::StmtKind::Compound { op, lhs, rhs } => {
                let rhs = self.expr(rhs, true);
                let lhs = self.use_place(lhs)?;
                HirStmtKind::Compound { op: *op, lhs, rhs }
            }
            ast::StmtKind::Read(items) => {
                let mut v = Vec::new();
                for it in items {
                    let ty = self.read_ty(&it.ty)?;
                    let place = self.assign_name(it.name);
                    v.push(HirReadItem {
                        id: it.id,
                        place,
                        ty,
                    });
                }
                HirStmtKind::Read(v)
            }
            ast::StmtKind::Watch(items) => HirStmtKind::Watch(
                items
                    .iter()
                    .map(|it| HirWatch {
                        var: self.expr(&it.var, true),
                        view: it.view.map(|n| (n.sym, n.id)),
                    })
                    .collect(),
            ),
            ast::StmtKind::Global(names) => {
                for n in names {
                    self.declare_global(*n);
                }
                return None;
            }
            ast::StmtKind::Nonlocal(names) => {
                for n in names {
                    self.declare_nonlocal(*n);
                }
                return None;
            }
            ast::StmtKind::Fn(_) => unreachable!("ブロックの関数は block_in_scope が扱う"),
            ast::StmtKind::Expr { expr, .. } => HirStmtKind::Expr(self.expr(expr, false)),
        };
        Some(HirStmt { id: s.id, kind })
    }

    fn declare_global(&mut self, n: ast::Ident) {
        if self.unit().owner == Owner::Top {
            // 本体の最上位の global は意味が無いが、害も無い。
            return;
        }
        if self.top_visible() && self.top_vars.contains_key(&n.sym) {
            self.unit_mut().globals.push(n.sym);
            return;
        }
        let text = self.name(n.sym).to_string();
        let d = self
            .err(
                codes::GLOBAL_NOT_FOUND,
                self.span(n.id),
                format!("`global {text}` の `{text}` が最上位の変数に無い"),
            )
            .help("最上位で代入している変数の名前を書く");
        self.push(d);
    }

    fn declare_nonlocal(&mut self, n: ast::Ident) {
        if let Some((Binding::Var(s), crossed)) = self.find_scoped(n.sym)
            && !crossed.is_empty()
            && !matches!(self.symbols[s.index()].kind, SymbolKind::TopVar { .. })
            && !self.symbols[s.index()].owner.is_root()
        {
            self.unit_mut().nonlocals.push(n.sym);
            return;
        }
        let text = self.name(n.sym).to_string();
        let d = self
            .err(
                codes::NONLOCAL_NOT_FOUND,
                self.span(n.id),
                format!("`nonlocal {text}` の `{text}` が外側の関数の変数に無い"),
            )
            .help("外側の関数で代入している変数の名前を書く。最上位の変数なら `global` を使う");
        self.push(d);
    }

    fn read_ty(&mut self, t: &'a ast::ReadType) -> Option<HirReadType> {
        let kind = match &t.kind {
            ast::ReadTypeKind::Prim(p) => match p {
                ast::ReadPrim::Int => HirReadTypeKind::Int,
                ast::ReadPrim::Int1 => HirReadTypeKind::Int1,
                ast::ReadPrim::I128 => HirReadTypeKind::I128,
                ast::ReadPrim::Float => HirReadTypeKind::Float,
                ast::ReadPrim::F80 => HirReadTypeKind::F80,
                ast::ReadPrim::Str => HirReadTypeKind::Str,
                ast::ReadPrim::Char => HirReadTypeKind::Char,
                ast::ReadPrim::Line => HirReadTypeKind::Line,
            },
            ast::ReadTypeKind::Mint(a) => HirReadTypeKind::Mint(self.modint_arg(a, true)?),
            ast::ReadTypeKind::Dmint(a) => HirReadTypeKind::Dmint(self.modint_arg(a, false)?),
            ast::ReadTypeKind::Tuple(ts) => {
                let mut v = Vec::new();
                for t in ts {
                    v.push(self.read_ty(t)?);
                }
                HirReadTypeKind::Tuple(v)
            }
            ast::ReadTypeKind::Array { elem, len } => {
                let len = match len {
                    ast::ReadLen::Expr(e) => HirReadLen::Expr(Box::new(self.expr(e, true))),
                    ast::ReadLen::ToEof => HirReadLen::ToEof,
                    ast::ReadLen::Prefixed => HirReadLen::Prefixed,
                };
                HirReadTypeKind::Array {
                    elem: Box::new(self.read_ty(elem)?),
                    len,
                }
            }
            ast::ReadTypeKind::Error => unreachable!("構文エラーがあれば名前解決に来ない"),
        };
        Some(HirReadType { id: t.id, kind })
    }

    /// 新しい変数を今のブロックで宣言する。
    fn declare_var(&mut self, name: Sym, span: Span) -> SymbolId {
        let at_top_root = matches!(
            self.scopes.last().map(|s| s.kind),
            Some(ScopeKind::UnitRoot(Owner::Top))
        );
        let kind = if at_top_root {
            SymbolKind::TopVar { global: false }
        } else {
            SymbolKind::Local
        };
        let s = self.new_symbol(name, kind, span);
        self.bind(name, Binding::Var(s));
        if at_top_root {
            self.top_vars.insert(name, s);
        }
        s
    }

    fn name_place(id: NodeId, sym: SymbolId, decl: bool) -> HirPlace {
        HirPlace {
            id,
            kind: HirPlaceKind::Name { sym, decl },
        }
    }

    /// 代入の左辺の名前（全体 6.1 の 3、仕様書「宣言と代入」）。
    fn assign_name(&mut self, name: ast::Ident) -> HirPlace {
        let sp = self.span(name.id);
        // 1. 今の本体の中を内から外へ。
        for sc in self.scopes.iter().rev() {
            if let Some(&(_, Binding::Var(s))) = sc
                .names
                .iter()
                .rev()
                .find(|(n, b)| *n == name.sym && matches!(b, Binding::Var(_)))
            {
                return Self::name_place(name.id, s, false);
            }
            if matches!(sc.kind, ScopeKind::UnitRoot(_)) {
                break;
            }
        }
        // 2. nonlocal / global の宣言があるもの。
        if self.unit().nonlocals.contains(&name.sym)
            && let Some((Binding::Var(s), crossed)) = self.find_scoped(name.sym)
        {
            self.note_outer(s, &crossed);
            return Self::name_place(name.id, s, false);
        }
        if self.unit().globals.contains(&name.sym)
            && let Some(&s) = self.top_vars.get(&name.sym)
        {
            self.mark_global(s);
            return Self::name_place(name.id, s, false);
        }
        // 3. 外側の関数か最上位にあれば、宣言の無い代入はエラー。
        let outer = match self.find_scoped(name.sym) {
            Some((Binding::Var(s), _)) => Some(s),
            _ if self.top_visible() => self.top_vars.get(&name.sym).copied(),
            _ => None,
        };
        if let Some(s) = outer {
            let text = self.name(name.sym).to_string();
            let decl = self.symbols[s.index()].decl;
            let is_top = matches!(self.symbols[s.index()].kind, SymbolKind::TopVar { .. });
            let (msg, kw) = if is_top {
                (
                    format!(
                        "関数の中から最上位の変数 `{text}` を代入し直すには `global {text}` が要る"
                    ),
                    "global",
                )
            } else {
                (
                    format!("外側の関数の変数 `{text}` を代入し直すには `nonlocal {text}` が要る"),
                    "nonlocal",
                )
            };
            let d = self
                .err(codes::OUTER_ASSIGN, sp, msg)
                .label(decl, "外側の変数")
                .help(format!(
                    "書き換えるなら関数の先頭に `{kw} {text}` と書く。新しい変数にするなら `let {text} = …` と書く"
                ));
            self.push(d);
            return Self::name_place(name.id, s, false);
        }
        // 4. 新しく宣言する。
        let s = self.declare_var(name.sym, sp);
        Self::name_place(name.id, s, true)
    }

    /// `let` の左辺：名前はどれも新しく宣言する。
    fn let_place(&mut self, p: &'a ast::Place) -> HirPlace {
        match &p.kind {
            ast::PlaceKind::Name(n) => {
                let sym = self.declare_var(n.sym, self.span(n.id));
                Self::name_place(n.id, sym, true)
            }
            ast::PlaceKind::Tuple(ps) => HirPlace {
                id: p.id,
                kind: HirPlaceKind::Tuple(ps.iter().map(|q| self.let_place(q)).collect()),
            },
            ast::PlaceKind::Wild => HirPlace {
                id: p.id,
                kind: HirPlaceKind::Wild,
            },
            _ => unreachable!("構文解析が P0034 で弾く"),
        }
    }

    fn assign_place(&mut self, p: &'a ast::Place) -> HirPlace {
        match &p.kind {
            ast::PlaceKind::Name(n) => self.assign_name(*n),
            ast::PlaceKind::Tuple(ps) => HirPlace {
                id: p.id,
                kind: HirPlaceKind::Tuple(ps.iter().map(|q| self.assign_place(q)).collect()),
            },
            ast::PlaceKind::Wild => HirPlace {
                id: p.id,
                kind: HirPlaceKind::Wild,
            },
            _ => self.use_place(p).unwrap_or(HirPlace {
                id: p.id,
                kind: HirPlaceKind::Wild,
            }),
        }
    }

    /// 既にある場所を指す左辺（複合代入、要素・フィールドへの代入）。宣言しない。
    fn use_place(&mut self, p: &'a ast::Place) -> Option<HirPlace> {
        let kind = match &p.kind {
            ast::PlaceKind::Name(n) => match self.lookup_ident(n) {
                Lookup::Var(s) => HirPlaceKind::Name {
                    sym: s,
                    decl: false,
                },
                Lookup::Const(c) => HirPlaceKind::Name {
                    sym: self.const_sym(c),
                    decl: false,
                },
                Lookup::Fn(_) => {
                    self.fn_as_value(self.span(n.id));
                    return None;
                }
                _ => {
                    self.undefined(n.sym, self.span(n.id), Want::Value);
                    return None;
                }
            },
            ast::PlaceKind::Index { base, index } => HirPlaceKind::Index {
                base: Box::new(self.expr(base, true)),
                index: Box::new(self.expr(index, true)),
            },
            ast::PlaceKind::Field { base, name } => HirPlaceKind::Field {
                base: Box::new(self.expr(base, true)),
                name: name.sym,
                name_span: self.span(name.id),
            },
            ast::PlaceKind::TupleIndex { base, index } => HirPlaceKind::TupleIndex {
                base: Box::new(self.expr(base, true)),
                index: *index,
            },
            ast::PlaceKind::Tuple(ps) => {
                let mut v = Vec::new();
                for q in ps {
                    v.push(self.use_place(q)?);
                }
                HirPlaceKind::Tuple(v)
            }
            ast::PlaceKind::Wild => HirPlaceKind::Wild,
            ast::PlaceKind::Error => unreachable!("構文エラーがあれば名前解決に来ない"),
        };
        Some(HirPlace { id: p.id, kind })
    }

    fn fn_as_value(&mut self, span: Span) {
        let d = self
            .err(codes::FN_AS_VALUE, span, "関数は値として使えない")
            .help("関数を渡すときはクロージャで包む（`|x| f(x)`）");
        self.push(d);
    }

    // ================================================================
    // 式
    // ================================================================

    fn dummy(&self, id: NodeId, value: bool) -> HirExpr {
        HirExpr {
            id,
            kind: HirExprKind::Int { mag: 0, neg: false },
            value,
        }
    }

    fn exprs(&mut self, es: &'a [ast::Expr]) -> Vec<HirExpr> {
        es.iter().map(|e| self.expr(e, true)).collect()
    }

    fn types(&mut self, ts: &[ast::TypeExpr]) -> Option<Vec<HirType>> {
        let mut v = Vec::new();
        for t in ts {
            v.push(self.ty(t)?);
        }
        Some(v)
    }

    fn expr(&mut self, e: &'a ast::Expr, value: bool) -> HirExpr {
        let sp = self.span(e.id);
        let kind = match &e.kind {
            ast::ExprKind::Int(v) => HirExprKind::Int {
                mag: *v,
                neg: false,
            },
            ast::ExprKind::Float(s) => HirExprKind::Float {
                spelling: *s,
                neg: false,
            },
            ast::ExprKind::Char(c) => HirExprKind::Char(*c),
            ast::ExprKind::Bool(b) => HirExprKind::Bool(*b),
            ast::ExprKind::Str(s) => HirExprKind::Str(*s),
            ast::ExprKind::FStr(parts) => HirExprKind::FStr(
                parts
                    .iter()
                    .map(|p| match p {
                        ast::FStrPart::Text(s) => HirFStrPart::Text(*s),
                        ast::FStrPart::Expr(x, f) => HirFStrPart::Expr(self.expr(x, true), *f),
                    })
                    .collect(),
            ),
            ast::ExprKind::Name(n) => match self.lookup_ident(n) {
                Lookup::Var(s) => HirExprKind::Var(s),
                Lookup::Const(c) => HirExprKind::Var(self.const_sym(c)),
                Lookup::BuiltinConst(c) => HirExprKind::Const {
                    which: c,
                    neg: false,
                },
                Lookup::Fn(_) | Lookup::Builtin(_) => {
                    self.fn_as_value(sp);
                    return self.dummy(e.id, value);
                }
                Lookup::Struct(_) | Lookup::Enum => {
                    let text = self.name(n.sym).to_string();
                    let d = self
                        .err(codes::NOT_CALLABLE, sp, format!("型 `{text}` は値として使えない"))
                        .help("構造体は `P(1, 2)` か `P { x: 1, y: 2 }` で作り、列挙子は `Dir::U` と書く");
                    self.push(d);
                    return self.dummy(e.id, value);
                }
                Lookup::None => {
                    self.undefined(n.sym, sp, Want::Value);
                    return self.dummy(e.id, value);
                }
            },
            ast::ExprKind::SelfValue => match self.units.iter().rev().find_map(|u| u.self_sym) {
                Some(s) => {
                    let crossed: Vec<Owner> = self
                        .units
                        .iter()
                        .rev()
                        .take_while(|u| u.self_sym.is_none())
                        .map(|u| u.owner)
                        .collect();
                    self.note_outer(s, &crossed);
                    HirExprKind::Var(s)
                }
                None => {
                    let d = self
                        .err(codes::SELF_OUTSIDE, sp, "`self` はメソッドの中でだけ使える")
                        .help("impl の中で、最初の引数に `self` か `ref self` を書いたメソッドから使う");
                    self.push(d);
                    return self.dummy(e.id, value);
                }
            },
            ast::ExprKind::Underscore => unreachable!("式の `_` は構文解析が止める"),
            ast::ExprKind::Path { head, segs } => match self.path(e.id, head, segs) {
                Some(k) => k,
                None => return self.dummy(e.id, value),
            },
            ast::ExprKind::TypeName { .. } => {
                let d = self
                    .err(codes::NOT_CALLABLE, sp, "型名は値として使えない")
                    .help("型の変換は `int(x)` のように呼び出しの形で書く");
                self.push(d);
                return self.dummy(e.id, value);
            }
            ast::ExprKind::Unary { op, expr } => {
                // 単項 `-` の直下の整数リテラルと INF は 1 つのリテラルに畳む（型推論 5.1）。
                if *op == ast::UnOp::Neg {
                    if let ast::ExprKind::Int(v) = expr.kind {
                        return HirExpr {
                            id: e.id,
                            kind: HirExprKind::Int { mag: v, neg: true },
                            value,
                        };
                    }
                    if let ast::ExprKind::Float(s) = expr.kind {
                        return HirExpr {
                            id: e.id,
                            kind: HirExprKind::Float {
                                spelling: s,
                                neg: true,
                            },
                            value,
                        };
                    }
                    if let ast::ExprKind::Name(n) = &expr.kind
                        && let Lookup::BuiltinConst(BuiltinConst::Inf) = self.lookup(n.sym)
                    {
                        return HirExpr {
                            id: e.id,
                            kind: HirExprKind::Const {
                                which: BuiltinConst::Inf,
                                neg: true,
                            },
                            value,
                        };
                    }
                }
                HirExprKind::Unary {
                    op: *op,
                    expr: Box::new(self.expr(expr, true)),
                }
            }
            ast::ExprKind::Binary { op, lhs, rhs } => HirExprKind::Binary {
                op: *op,
                lhs: Box::new(self.expr(lhs, true)),
                rhs: Box::new(self.expr(rhs, true)),
            },
            ast::ExprKind::ChainCompare { terms, ops } => HirExprKind::ChainCompare {
                terms: self.exprs(terms),
                ops: ops.clone(),
            },
            ast::ExprKind::Range { lo, hi, inclusive } => HirExprKind::Range {
                lo: Box::new(self.expr(lo, true)),
                hi: Box::new(self.expr(hi, true)),
                inclusive: *inclusive,
            },
            ast::ExprKind::FromEnd(x) => HirExprKind::FromEnd(Box::new(self.expr(x, true))),
            ast::ExprKind::Index { base, index } => HirExprKind::Index {
                base: Box::new(self.expr(base, true)),
                index: Box::new(self.expr(index, true)),
            },
            ast::ExprKind::Slice {
                base,
                lo,
                hi,
                inclusive,
            } => HirExprKind::Slice {
                base: Box::new(self.expr(base, true)),
                lo: lo.as_ref().map(|x| Box::new(self.expr(x, true))),
                hi: hi.as_ref().map(|x| Box::new(self.expr(x, true))),
                inclusive: *inclusive,
            },
            ast::ExprKind::Field { base, name } => HirExprKind::Field {
                base: Box::new(self.expr(base, true)),
                name: name.sym,
                name_span: self.span(name.id),
            },
            ast::ExprKind::TupleIndex { base, index } => HirExprKind::TupleIndex {
                base: Box::new(self.expr(base, true)),
                index: *index,
            },
            ast::ExprKind::MethodCall { recv, name, args } => {
                // memo fn の `f.clear()`。
                if let ast::ExprKind::Name(n) = &recv.kind
                    && let Some(f) = self.peek_fn(n.sym)
                {
                    let is_clear = self.name(name.sym) == "clear" && args.is_empty();
                    let is_memo = self.fn_decls[f.index()].is_some_and(|d| d.memo.is_some());
                    if is_clear && is_memo {
                        if self.item_parent.get(&f).copied().flatten().is_some() {
                            let o = self.owner();
                            self.uses.entry(o).or_default().insert(Capture::Memo(f));
                        }
                        HirExprKind::MemoClear(f)
                    } else {
                        self.fn_as_value(self.span(recv.id));
                        return self.dummy(e.id, value);
                    }
                } else {
                    HirExprKind::MethodCall {
                        recv: Box::new(self.expr(recv, true)),
                        name: name.sym,
                        name_span: self.span(name.id),
                        args: {
                            let fns = FN_ARG_METHODS.contains(&self.name(name.sym));
                            self.args(args, false, fns)
                        },
                    }
                }
            }
            ast::ExprKind::Call { callee, args } => return self.call(e, callee, args, value),
            ast::ExprKind::Paren(x) => HirExprKind::Paren(Box::new(self.expr(x, value))),
            ast::ExprKind::Tuple(es) => HirExprKind::Tuple(self.exprs(es)),
            ast::ExprKind::Array(es) => HirExprKind::Array(self.exprs(es)),
            ast::ExprKind::Repeat { elem, count } => HirExprKind::Repeat {
                elem: Box::new(self.expr(elem, true)),
                count: Box::new(self.expr(count, true)),
            },
            ast::ExprKind::Comprehension {
                elem,
                clauses,
                bare,
            } => {
                if *bare && self.bare_ok != Some(e.id) {
                    let d = self
                        .err(
                            codes::BARE_COMP,
                            sp,
                            "`[ ]` の無い内包表記は、`sum`・`max`・`min`・`any`・`all` の唯一の引数にだけ書ける",
                        )
                        .help("配列を渡すなら `[x for x in a]` のように `[ ]` で囲む");
                    self.push(d);
                }
                self.push_scope(ScopeKind::Block);
                let mut hc = Vec::new();
                for c in clauses {
                    let iter = self.expr(&c.iter, true);
                    let pat = self.for_pat(&c.pat, false);
                    let conds = self.exprs(&c.conds);
                    hc.push(HirCompClause {
                        id: c.id,
                        pat,
                        iter,
                        conds,
                    });
                }
                let elem = Box::new(self.expr(elem, true));
                self.pop_scope();
                HirExprKind::Comprehension {
                    elem,
                    clauses: hc,
                    bare: *bare,
                }
            }
            ast::ExprKind::Collection { kind, args, elems } => {
                let Some(args) = self.types(args) else {
                    return self.dummy(e.id, value);
                };
                HirExprKind::Collection {
                    kind: *kind,
                    args,
                    elems: self.exprs(elems),
                }
            }
            ast::ExprKind::MapLit {
                kind,
                args,
                entries,
            } => {
                let Some(args) = self.types(args) else {
                    return self.dummy(e.id, value);
                };
                HirExprKind::MapLit {
                    kind: *kind,
                    args,
                    entries: entries
                        .iter()
                        .map(|(k, v)| (self.expr(k, true), self.expr(v, true)))
                        .collect(),
                }
            }
            ast::ExprKind::StructLit { name, fields } => {
                let Some(Item::Struct(sid)) = self.items.get(&name.sym).copied() else {
                    self.undefined(name.sym, self.span(name.id), Want::Struct);
                    return self.dummy(e.id, value);
                };
                HirExprKind::StructLit {
                    struct_id: sid,
                    fields: fields
                        .iter()
                        .map(|(n, v)| (n.sym, self.span(n.id), self.expr(v, true)))
                        .collect(),
                }
            }
            ast::ExprKind::Closure { params, body } => {
                HirExprKind::Closure(self.closure(e, params, body))
            }
            ast::ExprKind::If { cond, then, els } => {
                let cond = Box::new(self.expr(cond, true));
                let then = self.block(then, value);
                let els = els.as_ref().map(|x| Box::new(self.expr(x, value)));
                HirExprKind::If { cond, then, els }
            }
            ast::ExprKind::Match { scrut, arms } => {
                let scrut = Box::new(self.expr(scrut, true));
                let arms = arms.iter().map(|a| self.arm(a, value)).collect();
                HirExprKind::Match { scrut, arms }
            }
            ast::ExprKind::Block(b) => HirExprKind::Block(self.block(b, value)),
            ast::ExprKind::Loop { label, body } => {
                self.unit_mut().loops.push(LoopEntry {
                    id: e.id,
                    label: label.map(|l| l.sym),
                    is_loop: true,
                });
                let body = self.block(body, false);
                self.unit_mut().loops.pop();
                HirExprKind::Loop { body }
            }
            ast::ExprKind::While { label, cond, body } => {
                let cond = Box::new(self.expr(cond, true));
                self.unit_mut().loops.push(LoopEntry {
                    id: e.id,
                    label: label.map(|l| l.sym),
                    is_loop: false,
                });
                let body = self.block(body, false);
                self.unit_mut().loops.pop();
                HirExprKind::While { cond, body }
            }
            ast::ExprKind::For {
                label,
                pat,
                iter,
                body,
            } => {
                let iter = Box::new(self.expr(iter, true));
                self.push_scope(ScopeKind::Block);
                let pat = self.for_pat(pat, true);
                self.unit_mut().loops.push(LoopEntry {
                    id: e.id,
                    label: label.map(|l| l.sym),
                    is_loop: false,
                });
                let body = self.block(body, false);
                self.unit_mut().loops.pop();
                self.pop_scope();
                HirExprKind::For { pat, iter, body }
            }
            ast::ExprKind::Break { label, value: v } => {
                let Some((target, is_loop)) = self.loop_target(e.id, *label, "break") else {
                    return self.dummy(e.id, value);
                };
                let v = match v {
                    Some(x) if !is_loop => {
                        let d = self
                            .err(
                                codes::BREAK_VALUE,
                                self.span(x.id),
                                "値を持つ `break` は `loop` の中でだけ書ける",
                            )
                            .help(
                                "`for` / `while` から値を返すなら、変数に入れてから `break` する",
                            );
                        self.push(d);
                        None
                    }
                    Some(x) => Some(Box::new(self.expr(x, true))),
                    None => None,
                };
                HirExprKind::Break { target, value: v }
            }
            ast::ExprKind::Continue { label } => match self.loop_target(e.id, *label, "continue") {
                Some((target, _)) => HirExprKind::Continue { target },
                None => return self.dummy(e.id, value),
            },
            ast::ExprKind::Return(v) => {
                if self.owner().is_root() {
                    let d = self
                        .err(
                            codes::RETURN_OUTSIDE_FN,
                            sp,
                            "関数の外に `return` は書けない",
                        )
                        .help("プログラムを途中で終えるときは、処理を関数に分けて `return` する");
                    self.push(d);
                    return self.dummy(e.id, value);
                }
                HirExprKind::Return(v.as_ref().map(|x| Box::new(self.expr(x, true))))
            }
            ast::ExprKind::Error => unreachable!("構文エラーがあれば名前解決に来ない"),
        };
        HirExpr {
            id: e.id,
            kind,
            value,
        }
    }

    /// 名前がブロックの関数か最上位の関数なら、その番号（参照を記録しない）。
    fn peek_fn(&self, name: Sym) -> Option<FnId> {
        match self.find_scoped(name) {
            Some((Binding::Fn(f), _)) => Some(f),
            Some((Binding::Var(_), _)) => None,
            None => {
                if self.top_visible() && self.top_vars.contains_key(&name) {
                    return None;
                }
                match self.items.get(&name) {
                    Some(Item::Fn(f)) => Some(*f),
                    _ => None,
                }
            }
        }
    }

    fn path(
        &mut self,
        id: NodeId,
        head: &ast::PathHead,
        segs: &[ast::Ident],
    ) -> Option<HirExprKind> {
        let sp = self.span(id);
        match head {
            ast::PathHead::Name(n) => {
                let Some(Item::Enum(eid)) = self.items.get(&n.sym).copied() else {
                    self.undefined(n.sym, self.span(n.id), Want::Enum);
                    return None;
                };
                let [v] = segs else {
                    self.undefined(segs.last()?.sym, sp, Want::Enum);
                    return None;
                };
                match self.enums[eid.index()]
                    .variants
                    .iter()
                    .position(|(s, _)| *s == v.sym)
                {
                    Some(i) => Some(HirExprKind::Variant {
                        enum_id: eid,
                        index: i as u32,
                    }),
                    None => {
                        let en = self.name(n.sym).to_string();
                        let vn = self.name(v.sym).to_string();
                        let names = self.enums[eid.index()].variants.iter();
                        let names = names.map(|(s, _)| self.interner.resolve(*s));
                        let help = match kpc_base::similar(&vn, names) {
                            Some(c) => format!("もしかして `{en}::{c}`"),
                            None => "列挙子の綴りを確かめる".into(),
                        };
                        let d = self
                            .err(
                                codes::UNDEFINED,
                                self.span(v.id),
                                format!("列挙型 `{en}` に列挙子 `{vn}` が無い"),
                            )
                            .help(help);
                        self.push(d);
                        None
                    }
                }
            }
            ast::PathHead::Modint { .. } => {
                let d = self
                    .err(
                        codes::NOT_CALLABLE,
                        sp,
                        "`dmint<K>::set_mod` は呼び出しの形で使う",
                    )
                    .help("`dmint<K>::set_mod(m)` と書く");
                self.push(d);
                None
            }
        }
    }

    /// `fns` は、関数の名前をクロージャとして受ける呼び出しか。
    fn args(&mut self, args: &'a [ast::Arg], adj: bool, fns: bool) -> Vec<HirArg> {
        args.iter()
            .map(|a| {
                // adj の引数の directed / undirected（変数に解決できないときだけ。全体 6.1 の 2）。
                let value = match &a.value.kind {
                    ast::ExprKind::Name(n)
                        if adj
                            && matches!(self.name(n.sym), "directed" | "undirected")
                            && self.find_scoped(n.sym).is_none()
                            && !(self.top_visible() && self.top_vars.contains_key(&n.sym))
                            && !self.items.contains_key(&n.sym) =>
                    {
                        HirExpr {
                            id: a.value.id,
                            kind: HirExprKind::AdjMode {
                                directed: self.name(n.sym) == "directed",
                            },
                            value: true,
                        }
                    }
                    ast::ExprKind::Name(n) if fns => {
                        let c = match self.lookup_ident(n) {
                            Lookup::Fn(f) => self.fn_closure(&a.value, f),
                            _ => None,
                        };
                        c.unwrap_or_else(|| self.expr(&a.value, true))
                    }
                    _ => self.expr(&a.value, true),
                };
                HirArg {
                    name: a.name.map(|n| (n.sym, self.span(n.id))),
                    value,
                }
            })
            .collect()
    }

    fn call(
        &mut self,
        e: &'a ast::Expr,
        callee: &'a ast::Expr,
        args: &'a [ast::Arg],
        value: bool,
    ) -> HirExpr {
        let sp = self.span(e.id);
        let mut adj = false;
        let callee = match &callee.kind {
            ast::ExprKind::Name(n) => match self.lookup_ident(n) {
                Lookup::Fn(f) => {
                    self.note_call(Owner::Fn(f), sp);
                    Callee::User(f)
                }
                Lookup::Builtin(b) => {
                    adj = b == Builtin::Adj;
                    if let [a] = args
                        && a.name.is_none()
                        && b.folds()
                    {
                        self.bare_ok = Some(a.value.id);
                    }
                    Callee::Builtin(b)
                }
                Lookup::Struct(s) => Callee::Struct(s),
                Lookup::Var(s) => Callee::Var(s),
                Lookup::Const(_) | Lookup::Enum | Lookup::BuiltinConst(_) => {
                    let text = self.name(n.sym).to_string();
                    let d = self
                        .err(
                            codes::NOT_CALLABLE,
                            self.span(n.id),
                            format!("`{text}` は呼び出せない"),
                        )
                        .help("関数・構造体・クロージャの入った変数だけを呼び出せる");
                    self.push(d);
                    return self.dummy(e.id, value);
                }
                Lookup::None => {
                    self.undefined(n.sym, self.span(n.id), Want::Call);
                    return self.dummy(e.id, value);
                }
            },
            ast::ExprKind::TypeName { name, arg } => {
                let kind = match name {
                    ast::TypeKw::Int => HirTypeKind::Int,
                    ast::TypeKw::I128 => HirTypeKind::I128,
                    ast::TypeKw::Float => HirTypeKind::Float,
                    ast::TypeKw::F80 => HirTypeKind::F80,
                    ast::TypeKw::Bool => HirTypeKind::Bool,
                    ast::TypeKw::Char => HirTypeKind::Char,
                    ast::TypeKw::Str => HirTypeKind::Str,
                    ast::TypeKw::Range => HirTypeKind::Range,
                    ast::TypeKw::Mint => match self.modint_arg(arg, true) {
                        Some(v) => HirTypeKind::Mint(v),
                        None => return self.dummy(e.id, value),
                    },
                    ast::TypeKw::Dmint => match self.modint_arg(arg, false) {
                        Some(v) => HirTypeKind::Dmint(v),
                        None => return self.dummy(e.id, value),
                    },
                };
                Callee::TypeConv(HirType {
                    id: callee.id,
                    kind,
                })
            }
            ast::ExprKind::Path {
                head:
                    ast::PathHead::Modint {
                        name: ast::TypeKw::Dmint,
                        arg,
                    },
                segs,
            } if segs.len() == 1 && self.name(segs[0].sym) == "set_mod" => {
                match self.modint_arg(arg, false) {
                    Some(k) => Callee::SetMod(k),
                    None => return self.dummy(e.id, value),
                }
            }
            ast::ExprKind::Path { head, .. } => {
                // 頭の名前の種類で案内を分ける（open-questions Q12）
                let help = match head {
                    ast::PathHead::Name(n) => match self.items.get(&n.sym) {
                        Some(Item::Struct(_)) => {
                            "構造体は `P(…)` か `P { x: … }` で作る。関数が要るなら最上位に `fn` を書く"
                        }
                        Some(Item::Enum(_)) => "列挙子は `Dir::U` のように値として書く",
                        _ => {
                            "列挙子は `Dir::U` のように値として書く。法の設定は `dmint<K>::set_mod(m)`"
                        }
                    },
                    ast::PathHead::Modint { .. } => "法の設定は `dmint<K>::set_mod(m)`",
                };
                let d = self
                    .err(
                        codes::NOT_CALLABLE,
                        self.span(callee.id),
                        "これは呼び出せない",
                    )
                    .help(help);
                self.push(d);
                return self.dummy(e.id, value);
            }
            _ => {
                // 式の値（クロージャの配列の要素など）の呼び出し。
                let c = self.expr(callee, true);
                Callee::Expr(Box::new(c))
            }
        };
        let fns = matches!(
            callee,
            Callee::User(_)
                | Callee::Var(_)
                | Callee::Expr(_)
                | Callee::Builtin(
                    Builtin::MaxByKey
                        | Builtin::MinByKey
                        | Builtin::Find
                        | Builtin::Fold
                        | Builtin::Segtree
                        | Builtin::LazySegtree
                )
        );
        let hargs = self.args(args, adj, fns);
        HirExpr {
            id: e.id,
            kind: HirExprKind::Call {
                callee,
                args: hargs,
            },
            value,
        }
    }

    fn closure(
        &mut self,
        e: &'a ast::Expr,
        params: &'a [ast::ClosureParam],
        body: &'a ast::Expr,
    ) -> ClosureId {
        let cid = ClosureId(self.closures.len() as u32);
        self.closures.push(None);
        let parent = self.owner();
        self.note_call(Owner::Closure(cid), self.span(e.id));
        let self_sym = None;
        self.enter_unit(Owner::Closure(cid), self_sym);
        let mut hp = Vec::new();
        let mut names: Vec<(Sym, Span)> = Vec::new();
        // タプルの分解：隠した仮引数で受け、本体を `match 仮引数 { (i, x) => 本体 }` にする
        let mut pats: Vec<(SymbolId, Span, HirPat)> = Vec::new();
        for (i, p) in params.iter().enumerate() {
            self.pattern_names(&p.pat, &mut names);
            let ty = p.ty.as_ref().and_then(|t| self.ty(t));
            let (name, sp) = match &p.pat {
                ast::ForPat::Name { name, .. } => (name.sym, self.span(name.id)),
                q => (self.hidden, self.span(q.id())),
            };
            let s = self.new_symbol(
                name,
                SymbolKind::Param {
                    mode: PassMode::Plain,
                    index: i as u32,
                },
                sp,
            );
            if !matches!(p.pat, ast::ForPat::Name { .. }) {
                self.hidden_syms.insert(s);
            }
            match &p.pat {
                ast::ForPat::Name { .. } => self.bind(name, Binding::Var(s)),
                ast::ForPat::Tuple(..) => {
                    let q = self.pat(&for_pat_as_pat(&p.pat), &mut Vec::new(), None);
                    pats.push((s, sp, q));
                }
                _ => {}
            }
            hp.push(HirParam {
                id: p.id,
                sym: s,
                mode: PassMode::Plain,
                ty,
                default: None,
                is_self: false,
            });
        }
        let mut body = self.expr(body, true);
        for (s, sp, pat) in pats.into_iter().rev() {
            let bsp = self.span(body.id);
            body = HirExpr {
                id: self.fresh_id(bsp),
                kind: HirExprKind::Match {
                    scrut: Box::new(HirExpr {
                        id: self.fresh_id(sp),
                        kind: HirExprKind::Var(s),
                        value: true,
                    }),
                    arms: vec![HirArm {
                        id: self.fresh_id(bsp),
                        pat,
                        guard: None,
                        body,
                    }],
                },
                value: true,
            };
        }
        let body = Box::new(body);
        // 本体の一番外側のブロックで定義した関数は block_in_scope が読んでいる。
        self.leave_unit();
        self.closures[cid.index()] = Some(HirClosure {
            id: e.id,
            params: hp,
            body,
            parent,
            captures: Vec::new(),
        });
        cid
    }

    /// クロージャの仮引数の名前を集め、重なりを報告する。
    fn pattern_names(&mut self, p: &ast::ForPat, names: &mut Vec<(Sym, Span)>) {
        match p {
            ast::ForPat::Name { name, .. } => {
                let sp = self.span(name.id);
                if let Some(&(_, prev)) = names.iter().find(|(n, _)| *n == name.sym) {
                    self.duplicate(name.sym, sp, prev);
                }
                names.push((name.sym, sp));
            }
            ast::ForPat::Tuple(_, ps) => {
                for q in ps {
                    self.pattern_names(q, names);
                }
            }
            _ => {}
        }
    }

    /// クロージャを受け取る場所に書いた利用者の関数の名前 `a.map(f)` を、`|x| f(x)` と同じ
    /// クロージャにする。`ref` の引数を持つ関数は写せないので None。
    fn fn_closure(&mut self, e: &ast::Expr, f: FnId) -> Option<HirExpr> {
        let decl = self.fn_decls[f.index()]?;
        let mut n = 0;
        for p in &decl.params {
            match &p.kind {
                ast::ParamKind::Named {
                    mode: ast::PassMode::Ref,
                    ..
                } => return None,
                ast::ParamKind::Named { default: None, .. } => n += 1,
                _ => {}
            }
        }
        let sp = self.span(e.id);
        let cid = ClosureId(self.closures.len() as u32);
        self.closures.push(None);
        let parent = self.owner();
        self.note_call(Owner::Closure(cid), sp);
        self.enter_unit(Owner::Closure(cid), None);
        let mut params = Vec::new();
        let mut args = Vec::new();
        for i in 0..n {
            let s = self.new_symbol(
                self.hidden,
                SymbolKind::Param {
                    mode: PassMode::Plain,
                    index: i,
                },
                sp,
            );
            self.hidden_syms.insert(s);
            params.push(HirParam {
                id: self.fresh_id(sp),
                sym: s,
                mode: PassMode::Plain,
                ty: None,
                default: None,
                is_self: false,
            });
            args.push(HirArg {
                name: None,
                value: HirExpr {
                    id: self.fresh_id(sp),
                    kind: HirExprKind::Var(s),
                    value: true,
                },
            });
        }
        self.note_call(Owner::Fn(f), sp);
        let body = HirExpr {
            id: self.fresh_id(sp),
            kind: HirExprKind::Call {
                callee: Callee::User(f),
                args,
            },
            value: true,
        };
        self.leave_unit();
        self.closures[cid.index()] = Some(HirClosure {
            id: e.id,
            params,
            body: Box::new(body),
            parent,
            captures: Vec::new(),
        });
        Some(HirExpr {
            id: e.id,
            kind: HirExprKind::Closure(cid),
            value: true,
        })
    }

    fn for_pat(&mut self, p: &ast::ForPat, in_for: bool) -> HirForPat {
        let _ = in_for;
        match p {
            ast::ForPat::Name { name, mutable } => {
                let s = self.new_symbol(
                    name.sym,
                    SymbolKind::LoopVar { mutable: *mutable },
                    self.span(name.id),
                );
                self.bind(name.sym, Binding::Var(s));
                HirForPat {
                    id: name.id,
                    kind: HirForPatKind::Bind(s),
                }
            }
            ast::ForPat::Wild(id) => HirForPat {
                id: *id,
                kind: HirForPatKind::Wild,
            },
            ast::ForPat::Tuple(id, ps) => HirForPat {
                id: *id,
                kind: HirForPatKind::Tuple(ps.iter().map(|q| self.for_pat(q, in_for)).collect()),
            },
            ast::ForPat::Error(_) => unreachable!("構文エラーがあれば名前解決に来ない"),
        }
    }

    fn arm(&mut self, a: &'a ast::Arm, value: bool) -> HirArm {
        self.push_scope(ScopeKind::Block);
        let mut env: Vec<(Sym, SymbolId)> = Vec::new();
        let pat = self.pat(&a.pat, &mut env, None);
        let guard = a.guard.as_ref().map(|g| self.expr(g, true));
        let body = match &a.body {
            ast::ArmBody::Expr(x) => self.expr(x, value),
            ast::ArmBody::Assign { lhs, rhs } => {
                // 分岐の代入はブロックに畳む（全体 6.1）。
                let sp = self.span(lhs.id).to(self.span(rhs.id));
                self.push_scope(ScopeKind::Block);
                let r = self.expr(rhs, true);
                let l = self.assign_place(lhs);
                self.pop_scope();
                self.fold_arm(
                    sp,
                    HirStmtKind::Assign {
                        lhs: vec![l],
                        ty: None,
                        rhs: vec![r],
                    },
                    value,
                )
            }
            ast::ArmBody::Compound { op, lhs, rhs } => {
                let sp = self.span(lhs.id).to(self.span(rhs.id));
                let r = self.expr(rhs, true);
                match self.use_place(lhs) {
                    Some(l) => self.fold_arm(
                        sp,
                        HirStmtKind::Compound {
                            op: *op,
                            lhs: l,
                            rhs: r,
                        },
                        value,
                    ),
                    None => self.dummy(a.id, value),
                }
            }
        };
        self.pop_scope();
        HirArm {
            id: a.id,
            pat,
            guard,
            body,
        }
    }

    fn fold_arm(&mut self, sp: Span, kind: HirStmtKind, value: bool) -> HirExpr {
        let sid = self.fresh_id(sp);
        let bid = self.fresh_id(sp);
        let eid = self.fresh_id(sp);
        HirExpr {
            id: eid,
            kind: HirExprKind::Block(HirBlock {
                id: bid,
                stmts: vec![HirStmt { id: sid, kind }],
                tail: None,
            }),
            value,
        }
    }

    /// パターン。`alt` は `|` の 2 つ目以降の候補を読んでいるときの、1 つ目の候補の束縛と
    /// この候補で束縛した名前。
    fn pat(&mut self, p: &ast::Pat, env: &mut Vec<(Sym, SymbolId)>, mut alt: OrAlt<'_>) -> HirPat {
        let kind = match &p.kind {
            ast::PatKind::Int(v) => HirPatKind::Int(*v),
            ast::PatKind::Char(c) => HirPatKind::Char(*c),
            ast::PatKind::Str(s) => HirPatKind::Str(*s),
            ast::PatKind::Bool(b) => HirPatKind::Bool(*b),
            ast::PatKind::Range { lo, hi, inclusive } => HirPatKind::Range {
                lo: *lo,
                hi: *hi,
                inclusive: *inclusive,
            },
            ast::PatKind::Tuple(ps) => {
                let mut v = Vec::new();
                for q in ps {
                    let a = alt.as_mut().map(|(f, u)| (*f, &mut **u));
                    v.push(self.pat(q, env, a));
                }
                HirPatKind::Tuple(v)
            }
            ast::PatKind::Variant { enum_name, variant } => {
                match self.path(
                    p.id,
                    &ast::PathHead::Name(*enum_name),
                    std::slice::from_ref(variant),
                ) {
                    Some(HirExprKind::Variant { enum_id, index }) => {
                        HirPatKind::Variant { enum_id, index }
                    }
                    _ => HirPatKind::Wild,
                }
            }
            ast::PatKind::Name(n) => {
                let sp = self.span(n.id);
                if let Some((first, used)) = alt.as_mut() {
                    match first.iter().find(|(s, _)| *s == n.sym) {
                        Some(&(_, sym)) if !used.contains(&n.sym) => {
                            used.push(n.sym);
                            HirPatKind::Bind(sym)
                        }
                        _ => {
                            self.or_bindings(sp, n.sym);
                            HirPatKind::Wild
                        }
                    }
                } else if env.iter().any(|(s, _)| *s == n.sym) {
                    self.or_bindings(sp, n.sym);
                    HirPatKind::Wild
                } else {
                    let s = self.new_symbol(n.sym, SymbolKind::Local, sp);
                    self.bind(n.sym, Binding::Var(s));
                    env.push((n.sym, s));
                    HirPatKind::Bind(s)
                }
            }
            ast::PatKind::Wild => HirPatKind::Wild,
            ast::PatKind::Or(alts) => {
                let before = env.len();
                let mut v = Vec::new();
                let Some((first_alt, rest)) = alts.split_first() else {
                    return HirPat {
                        id: p.id,
                        kind: HirPatKind::Wild,
                    };
                };
                let a = alt.as_mut().map(|(f, u)| (*f, &mut **u));
                v.push(self.pat(first_alt, env, a));
                let first: Vec<(Sym, SymbolId)> = env[before..].to_vec();
                for q in rest {
                    let mut used = Vec::new();
                    let before_diags = self.sink.len();
                    v.push(self.pat(q, env, Some((&first, &mut used))));
                    // 1 つの誤りから診断を 1 つだけ出す（余分な名前を報告した候補では足りない名前を言わない）。
                    if used.len() != first.len() && self.sink.len() == before_diags {
                        let missing = first
                            .iter()
                            .find(|(s, _)| !used.contains(s))
                            .map(|(s, _)| *s)
                            .unwrap();
                        self.or_bindings(self.span(q.id), missing);
                    }
                }
                HirPatKind::Or(v)
            }
            ast::PatKind::Error => unreachable!("構文エラーがあれば名前解決に来ない"),
        };
        HirPat { id: p.id, kind }
    }

    fn or_bindings(&mut self, sp: Span, name: Sym) {
        let text = self.name(name).to_string();
        let d = self
            .err(
                codes::OR_BINDINGS,
                sp,
                format!("パターンの `|` の候補ごとに束縛する名前がそろっていない（`{text}`）"),
            )
            .help("`|` のどの候補でも同じ名前を 1 回ずつ束縛する");
        self.push(d);
    }

    fn loop_target(
        &mut self,
        id: NodeId,
        label: Option<ast::Ident>,
        kw: &str,
    ) -> Option<(NodeId, bool)> {
        let loops = &self.unit().loops;
        let found = match label {
            None => loops.last(),
            Some(l) => loops.iter().rev().find(|x| x.label == Some(l.sym)),
        }
        .map(|l| (l.id, l.is_loop));
        if found.is_some() {
            return found;
        }
        let d = match label {
            None => self
                .err(
                    codes::BREAK_OUTSIDE_LOOP,
                    self.span(id),
                    format!("ループの外に `{kw}` は書けない"),
                )
                .help("`for`・`while`・`loop` の中に書く"),
            Some(l) => {
                let text = self.name(l.sym).to_string();
                self.err(
                    codes::UNKNOWN_LABEL,
                    self.span(l.id),
                    format!("ラベル `'{text}` のループが外側に無い"),
                )
                .help("ループの前に `'名前:` を付けて、その中から使う")
            }
        };
        self.push(d);
        None
    }

    // ================================================================
    // 終わりの処理
    // ================================================================

    fn unit_parent(&self, o: Owner) -> Option<Owner> {
        match o {
            Owner::Fn(f) => self.item_parent.get(&f).copied().flatten(),
            Owner::Closure(c) => self.closures[c.index()].as_ref().map(|c| c.parent),
            Owner::Testcases(_) => Some(Owner::Top),
            _ => None,
        }
    }

    fn capture_owner(&self, c: Capture) -> Option<Owner> {
        match c {
            Capture::Var(s) => Some(self.symbols[s.index()].owner),
            Capture::Memo(f) => self.item_parent.get(&f).copied().flatten(),
        }
    }

    /// `c` が本体 `u` かその内側の持ち物か。
    fn owned_within(&self, c: Capture, u: Owner) -> bool {
        let mut o = self.capture_owner(c);
        while let Some(x) = o {
            if x == u {
                return true;
            }
            o = self.unit_parent(x);
        }
        false
    }

    /// キャプチャを呼び出し先まで合わせて不動点まで求める（全体 6.1 の 6）。
    fn close_captures(&self) -> BTreeMap<Owner, Vec<Capture>> {
        let mut units: Vec<Owner> = Vec::new();
        for (i, f) in self.item_parent.iter() {
            if f.is_some() {
                units.push(Owner::Fn(*i));
            }
        }
        for i in 0..self.closures.len() {
            units.push(Owner::Closure(ClosureId(i as u32)));
        }
        units.sort();
        let mut caps: BTreeMap<Owner, BTreeSet<Capture>> = BTreeMap::new();
        for &u in &units {
            let mut set: BTreeSet<Capture> = self
                .uses
                .get(&u)
                .into_iter()
                .flatten()
                .copied()
                .filter(|c| !self.owned_within(*c, u))
                .collect();
            if let Owner::Fn(f) = u
                && self.fn_decls[f.index()].is_some_and(|d| d.memo.is_some())
            {
                set.insert(Capture::Memo(f));
            }
            caps.insert(u, set);
        }
        loop {
            let mut changed = false;
            for &u in &units {
                let callees: Vec<Owner> =
                    self.calls.get(&u).into_iter().flatten().copied().collect();
                let mut add = Vec::new();
                for v in callees {
                    if let Some(cs) = caps.get(&v) {
                        for &c in cs {
                            if !self.owned_within(c, u) && !caps[&u].contains(&c) {
                                add.push(c);
                            }
                        }
                    }
                }
                if !add.is_empty() {
                    changed = true;
                    caps.get_mut(&u).unwrap().extend(add);
                }
            }
            if !changed {
                break;
            }
        }
        caps.into_iter()
            .map(|(u, s)| (u, s.into_iter().collect()))
            .collect()
    }

    /// memo[N, M] の関数を定義より前に呼ぶ（呼び出し先を通しても）のはエラー（全体 6.1 の 7）。
    /// 定義より前に作ったクロージャの本体の呼び出しも、呼ぶかもしれないものとして数える。
    fn check_memo_before_def(&mut self) {
        let pending = std::mem::take(&mut self.pending_memo);
        for p in pending {
            let target = Owner::Fn(p.f);
            let mut calls = p.calls.clone();
            calls.sort_by_key(|(_, s)| s.lo);
            for (callee, sp) in calls {
                let mut seen = BTreeSet::new();
                let mut stack = vec![callee];
                let mut hit = false;
                while let Some(u) = stack.pop() {
                    if u == target {
                        hit = true;
                        break;
                    }
                    if !seen.insert(u) {
                        continue;
                    }
                    stack.extend(self.calls.get(&u).into_iter().flatten().copied());
                }
                if hit {
                    let name = self.symbols[self.fn_sym(p.f).index()].name;
                    let text = self.name(name).to_string();
                    let def = self.symbols[self.fn_sym(p.f).index()].decl;
                    let d = self
                        .err(
                            codes::MEMO_BEFORE_DEF,
                            sp,
                            format!("memo[…] の関数 `{text}` を定義より前に呼んでいる（配列の大きさがまだ決まらない）"),
                        )
                        .label(def, "ここで定義")
                        .help("呼び出しを定義より後ろへ移すか、ハッシュ版の `memo fn` にする");
                    self.push(d);
                    break;
                }
            }
        }
    }
}

fn top_logs_push(top: &mut Vec<TopEntry>, st: Option<HirStmt>, log: Vec<(Owner, Span)>) {
    top.push((st, log));
}
