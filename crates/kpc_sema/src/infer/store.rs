//! 型変数の倉庫（型推論 3.2・4.2・4.3・7.3）。
//!
//! 型変数は union-find でまとめ、同値類の代表が状態（確定・未確定・誤り）と属性（受け取れるか、
//! 封印、作ったインスタンス、見張り）を持つ。流入と同一化はここでその場で解く。

use super::{Infer, Node, Reassign, Work, codes};
use crate::hir::{EnumId, StructId};
use crate::ty::{CollTy, NumTy, OpaqueTy};
use crate::typed::InstanceId;
pub(super) use Seal as SealVerdict;
use kpc_base::{Code, Diagnostic, Span};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub(super) struct TyVar(pub u32);

/// 確定した型の形。子は型変数（3.2）。
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Shape {
    Num(NumTy),
    Bool,
    Char,
    Str,
    Unit,
    Never,
    Range,
    Tuple(Vec<TyVar>),
    Coll(CollTy, Vec<TyVar>),
    /// 構造体と型引数。
    Struct(StructId, Vec<TyVar>),
    Enum(EnumId),
    /// 型付きのクロージャの番号。
    Closure(u32),
    /// ACL の型の表の番号。
    Acl(u32),
    Opaque(OpaqueTy),
}

impl Shape {
    pub(super) fn children(&self) -> &[TyVar] {
        match self {
            Shape::Tuple(ts) | Shape::Coll(_, ts) | Shape::Struct(_, ts) => ts,
            _ => &[],
        }
    }

    /// 構成子が同じか（子は見ない）。
    pub(super) fn same_ctor(&self, o: &Shape) -> bool {
        match (self, o) {
            (Shape::Tuple(a), Shape::Tuple(b)) => a.len() == b.len(),
            (Shape::Coll(a, _), Shape::Coll(b, _)) => a == b,
            (Shape::Num(a), Shape::Num(b)) => a == b,
            (Shape::Struct(a, _), Shape::Struct(b, _)) => a == b,
            (Shape::Enum(a), Shape::Enum(b)) => a == b,
            (Shape::Closure(a), Shape::Closure(b)) => a == b,
            (Shape::Acl(a), Shape::Acl(b)) => a == b,
            (Shape::Opaque(a), Shape::Opaque(b)) => a == b,
            (a, b) => {
                std::mem::discriminant(a) == std::mem::discriminant(b)
                    && a.children().is_empty()
                    && !matches!(
                        a,
                        Shape::Num(_)
                            | Shape::Struct(..)
                            | Shape::Enum(_)
                            | Shape::Closure(_)
                            | Shape::Acl(_)
                            | Shape::Opaque(_)
                    )
            }
        }
    }

    pub(super) fn with_children(&self, ch: Vec<TyVar>) -> Shape {
        match self {
            Shape::Tuple(_) => Shape::Tuple(ch),
            Shape::Coll(k, _) => Shape::Coll(*k, ch),
            Shape::Struct(s, _) => Shape::Struct(*s, ch),
            s => s.clone(),
        }
    }
}

/// 未確定の同値類の下限（3.2）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Lower {
    None,
    IntLit,
    I128Lit,
    FloatLit,
    Num(NumTy),
}

impl Lower {
    pub(super) fn num(self) -> Option<NumTy> {
        match self {
            Lower::None => None,
            Lower::IntLit => Some(NumTy::Int),
            Lower::I128Lit => Some(NumTy::I128),
            Lower::FloatLit => Some(NumTy::Float),
            Lower::Num(t) => Some(t),
        }
    }

    pub(super) fn is_lit(self) -> bool {
        matches!(self, Lower::IntLit | Lower::I128Lit | Lower::FloatLit)
    }

    /// 受け取れない同値類ではリテラルの下限を `Num` に落とす（4.2）。
    pub(super) fn demote(self) -> Lower {
        match self.num() {
            Some(t) if self.is_lit() => Lower::Num(t),
            _ => self,
        }
    }

    /// 下限の上限（3.2 の表）。数値の上限が無ければ None（T0003）。
    pub(super) fn join(self, other: Lower) -> Option<Lower> {
        match (self, other) {
            (Lower::None, x) | (x, Lower::None) => Some(x),
            (a, b) if a.is_lit() && b.is_lit() => {
                let rank = |l: Lower| match l {
                    Lower::IntLit => 0,
                    Lower::I128Lit => 1,
                    _ => 2,
                };
                Some(if rank(a) >= rank(b) { a } else { b })
            }
            (a, b) => a.num()?.join(b.num()?).map(Lower::Num),
        }
    }

    /// リテラルの既定の型。
    pub(super) fn default_ty(self) -> Option<NumTy> {
        self.num()
    }

    /// リテラルの下限が受け取る型（3.3 の表）。
    pub(super) fn accepts(self, t: NumTy) -> bool {
        match self {
            Lower::IntLit => matches!(t, NumTy::Float | NumTy::F80 | NumTy::I128),
            Lower::I128Lit => matches!(t, NumTy::Float | NumTy::F80),
            Lower::FloatLit => t == NumTy::F80,
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(super) enum State {
    Known(Shape),
    Open(Lower),
    Error,
}

/// 型変数を作ったインスタンス。グローバル変数・定数・構造体のフィールドは Global（3.2）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum VOwner {
    Global,
    Inst(InstanceId),
}

/// 型が決まらないときに報告する位置（7.2 の 3：変数の宣言 → 空のリテラル → 最も早い式）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Site {
    pub span: Span,
    pub rank: u8,
}

impl Site {
    pub(super) fn better(a: Option<Site>, b: Option<Site>) -> Option<Site> {
        match (a, b) {
            (None, x) | (x, None) => x,
            (Some(x), Some(y)) => {
                let kx = (x.rank, std::cmp::Reverse(x.span.lo));
                let ky = (y.rank, std::cmp::Reverse(y.span.lo));
                Some(if kx >= ky { x } else { y })
            }
        }
    }
}

pub(super) const SITE_DECL: u8 = 2;
pub(super) const SITE_EMPTY: u8 = 1;
pub(super) const SITE_EXPR: u8 = 0;

pub(super) struct VarData {
    pub parent: u32,
    pub rank: u8,
    pub state: State,
    /// 下流の型を受け取れるか（3.2）。
    pub adoptable: bool,
    /// 値なしを受け取ってよいか（合流用の型変数・ret・呼び出しの結果。5.3）。
    pub unit_ok: bool,
    /// インスタンスかクロージャの戻り値か（`Never` だけなら値なし。7.2 の 3）。
    pub is_ret: bool,
    pub got_never: bool,
    /// 誤り型の値が流れ込んだか（決まらなくても T0002 を出さない。8.1）。
    pub got_error: bool,
    pub owner: VOwner,
    /// 封印したインスタンスの集合（3.2）。
    pub sealed: Vec<InstanceId>,
    /// 見込みの呼び出しで決めたキーの型（後で広がれば T0021。6.3）。呼び出しの番号。
    pub spec: Option<u32>,
    pub out_flows: Vec<u32>,
    pub in_flows: Vec<u32>,
    pub watchers: Vec<u32>,
    /// この同値類が `a` か `b` の照会（7.2 の 2 の行き先に使う）。
    pub lookups: Vec<u32>,
    pub site: Option<Site>,
    /// 下限・形を決めた位置（エラーの補助の位置。8.2）。
    pub origin: Option<Span>,
}

impl VarData {
    fn blank(parent: u32) -> VarData {
        VarData {
            parent,
            rank: 0,
            state: State::Error,
            adoptable: false,
            unit_ok: false,
            is_ret: false,
            got_never: false,
            got_error: false,
            owner: VOwner::Global,
            sealed: Vec::new(),
            spec: None,
            out_flows: Vec::new(),
            in_flows: Vec::new(),
            watchers: Vec::new(),
            lookups: Vec::new(),
            site: None,
            origin: None,
        }
    }
}

/// 流入の辺 `src ⊑ dst`（4.2）。
pub(super) struct Flow {
    pub src: TyVar,
    pub dst: TyVar,
    /// 値を出した式（型変換を付ける場所）。
    pub node: Option<Node>,
    pub span: Span,
    /// 制約が生まれたインスタンス（封印の判定。7.3）。
    pub from: InstanceId,
    /// 型が合わないときのコード（memo fn の配列版の T0023 など）。
    pub code: Option<Code>,
}

/// 照会 `a ≤ b`・同型の照会 `a ~ b`（4.4）。
pub(super) struct Lookup {
    pub a: TyVar,
    pub b: TyVar,
    pub node: Option<Node>,
    pub span: Span,
    pub same: bool,
    pub order: (u32, u32),
    pub from: InstanceId,
    /// 置き換え（流入・同一化）・書き込みの文脈への差し替えをしたら false。
    pub active: bool,
    /// 封印のために残した同型の照会（置き換えない。7.2 の 1）。
    pub sealed: bool,
}

/// 封印の判定の結果（7.3）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Seal {
    Ok,
    /// 封印したインスタンスの一部の中だけ（T0001）。
    Partial,
    /// どの封印したインスタンスの中でもない（T0026）。
    Outside,
}

impl Infer<'_> {
    // ================================================================
    // 型変数
    // ================================================================

    pub(super) fn new_var(&mut self, state: State, adoptable: bool) -> TyVar {
        let id = self.vars.len() as u32;
        let mut d = VarData::blank(id);
        d.state = state;
        d.adoptable = adoptable;
        d.owner = self.cur_owner();
        self.vars.push(d);
        TyVar(id)
    }

    fn cur_owner(&self) -> VOwner {
        if self.global_ctx {
            VOwner::Global
        } else {
            VOwner::Inst(self.cur)
        }
    }

    pub(super) fn open(&mut self) -> TyVar {
        self.new_var(State::Open(Lower::None), false)
    }

    pub(super) fn known(&mut self, s: Shape) -> TyVar {
        let unit = s == Shape::Unit;
        let v = self.new_var(State::Known(s), false);
        self.vars[v.0 as usize].unit_ok = unit;
        v
    }

    pub(super) fn int(&mut self) -> TyVar {
        self.known(Shape::Num(NumTy::Int))
    }

    pub(super) fn err_var(&mut self) -> TyVar {
        self.new_var(State::Error, false)
    }

    /// 合流用の型変数（受け取れる。値なしも受け取る）。
    pub(super) fn join_var(&mut self) -> TyVar {
        let v = self.new_var(State::Open(Lower::None), true);
        self.vars[v.0 as usize].unit_ok = true;
        v
    }

    /// 呼び出しの結果（受け取れない。値なしも受け取る）。
    pub(super) fn result_var(&mut self) -> TyVar {
        let v = self.open();
        self.vars[v.0 as usize].unit_ok = true;
        v
    }

    pub(super) fn find(&mut self, v: TyVar) -> TyVar {
        let mut x = v.0;
        while self.vars[x as usize].parent != x {
            let p = self.vars[x as usize].parent;
            self.vars[x as usize].parent = self.vars[p as usize].parent;
            x = p;
        }
        TyVar(x)
    }

    pub(super) fn data(&mut self, v: TyVar) -> &mut VarData {
        let r = self.find(v);
        &mut self.vars[r.0 as usize]
    }

    pub(super) fn state(&mut self, v: TyVar) -> State {
        self.data(v).state.clone()
    }

    pub(super) fn is_error(&mut self, v: TyVar) -> bool {
        matches!(self.state(v), State::Error)
    }

    pub(super) fn set_site(&mut self, v: TyVar, span: Span, rank: u8) {
        let d = self.data(v);
        d.site = Site::better(d.site, Some(Site { span, rank }));
    }

    /// 同値類の状態が変わったので、関わる制約を待ち行列に戻す。
    pub(super) fn notify(&mut self, v: TyVar) {
        let r = self.find(v);
        let d = &self.vars[r.0 as usize];
        let mut work: Vec<Work> = Vec::new();
        work.extend(d.out_flows.iter().map(|&f| Work::Flow(f)));
        work.extend(d.in_flows.iter().map(|&f| Work::Flow(f)));
        work.extend(d.watchers.iter().map(|&w| Work::Deferred(w)));
        self.ready.extend(work);
    }

    pub(super) fn set_state(&mut self, v: TyVar, s: State) {
        let changed = {
            let d = self.data(v);
            if d.state != s {
                d.state = s;
                true
            } else {
                false
            }
        };
        if changed {
            self.notify(v);
        }
    }

    pub(super) fn set_error(&mut self, v: TyVar) {
        self.orphan_parts(v);
        self.set_state(v, State::Error);
    }

    /// 誤りになるタプルの、まだ決まっていない要素も誤りにする。`for (x, y) in 誤り` の `x` と `y` に
    /// 「型が決まらない」を重ねない。
    fn orphan_parts(&mut self, v: TyVar) {
        if let State::Known(Shape::Tuple(ch)) = self.state(v) {
            for c in ch {
                if matches!(
                    self.state(c),
                    State::Open(Lower::None) | State::Known(Shape::Tuple(_))
                ) {
                    self.set_error(c);
                }
            }
        }
    }

    /// 形が決まったか（4.1：確定か、下限を持つ）。
    pub(super) fn has_shape(&mut self, v: TyVar) -> bool {
        !matches!(self.state(v), State::Open(Lower::None))
    }

    /// 数値（確定した数値か下限つき）なら数値型。
    pub(super) fn num_of(&mut self, v: TyVar) -> Option<NumTy> {
        match self.state(v) {
            State::Known(Shape::Num(t)) => Some(t),
            State::Open(l) => l.num(),
            _ => None,
        }
    }

    pub(super) fn shape(&mut self, v: TyVar) -> Option<Shape> {
        match self.state(v) {
            State::Known(s) => Some(s),
            _ => None,
        }
    }

    /// 同じ構成子で子を新しい型変数にした形（4.4 の同型の照会、6.3 の作り直し）。
    pub(super) fn fresh_like(&mut self, s: &Shape, adoptable: bool) -> TyVar {
        let ch: Vec<TyVar> = s
            .children()
            .iter()
            .map(|_| self.new_var(State::Open(Lower::None), adoptable))
            .collect();
        let sh = s.with_children(ch);
        self.new_var(State::Known(sh), adoptable)
    }

    // ================================================================
    // 診断
    // ================================================================

    pub(super) fn report(&mut self, code: Code, span: Span, msg: String) -> Option<Diagnostic> {
        if self.reported.insert((span.lo, span.hi, code)) {
            Some(Diagnostic::new(code, span, msg))
        } else {
            None
        }
    }

    pub(super) fn emit(&mut self, d: Option<Diagnostic>) {
        if let Some(d) = d {
            self.sink.push(d);
        }
    }

    pub(super) fn error(&mut self, code: Code, span: Span, msg: String, help: &str) {
        let d = self.report(code, span, msg).map(|d| {
            if help.is_empty() {
                d
            } else {
                d.help(help.to_string())
            }
        });
        self.emit(d);
    }

    /// 型変数の今の型を、メッセージ用に文字列にする。
    pub(super) fn describe(&mut self, v: TyVar) -> String {
        self.describe_depth(v, 0)
    }

    fn describe_depth(&mut self, v: TyVar, depth: u32) -> String {
        if depth > 8 {
            return "…".into();
        }
        match self.state(v) {
            State::Error => "<誤り>".into(),
            State::Open(l) => match l.num() {
                Some(t) => t.ty().to_string(),
                None => "?".into(),
            },
            State::Known(s) => match s {
                Shape::Num(t) => t.ty().to_string(),
                Shape::Bool => "bool".into(),
                Shape::Char => "char".into(),
                Shape::Str => "str".into(),
                Shape::Unit => "値なし".into(),
                Shape::Never => "到達しない".into(),
                Shape::Range => "range".into(),
                Shape::Tuple(ts) => {
                    let parts: Vec<String> = ts
                        .iter()
                        .map(|t| self.describe_depth(*t, depth + 1))
                        .collect();
                    format!("({})", parts.join(", "))
                }
                Shape::Coll(CollTy::Vec, ts) => {
                    format!("[{}]", self.describe_depth(ts[0], depth + 1))
                }
                Shape::Coll(k, ts) => {
                    let parts: Vec<String> = ts
                        .iter()
                        .map(|t| self.describe_depth(*t, depth + 1))
                        .collect();
                    format!("{}<{}>", k.name(), parts.join(", "))
                }
                Shape::Struct(id, ts) => {
                    let n = self.interner.resolve(self.hir.structs[id.index()].name);
                    if ts.is_empty() {
                        return n.to_string();
                    }
                    let n = n.to_string();
                    let parts: Vec<String> = ts
                        .iter()
                        .map(|t| self.describe_depth(*t, depth + 1))
                        .collect();
                    format!("{n}<{}>", parts.join(", "))
                }
                Shape::Enum(id) => self
                    .interner
                    .resolve(self.hir.enums[id.index()].name)
                    .to_string(),
                Shape::Closure(_) => "クロージャ".into(),
                Shape::Acl(_) => "セグ木".into(),
                Shape::Opaque(o) => o.name().into(),
            },
        }
    }

    /// 型が合わないエラー。見込みのキーが絡めば T0021、`int` を `char` へなら T0004、
    /// 数値の上限が無ければ T0003（8.3）。
    pub(super) fn mismatch(&mut self, src: TyVar, dst: TyVar, span: Span, code: Option<Code>) {
        let got = self.describe(src);
        let want = self.describe(dst);
        let spec = self.data(src).spec.or(self.data(dst).spec);
        if let Some(cid) = spec {
            let call_span = self.calls[cid as usize].span;
            // 広い型の入った位置で報告する（8.3 の T0021）。
            let span = self.data(src).origin.unwrap_or(span);
            let d = self
                .report(
                    codes::SPECULATIVE,
                    span,
                    format!("呼び出しで引数の型を `{want}` と決めた後に、`{got}` の値が入った"),
                )
                .map(|d| {
                    d.label(call_span, "ここで引数の型を決めた")
                        .help("変数に型注釈を付ける（`x: float = 0` など）")
                });
            self.emit(d);
            self.set_error(dst);
            return;
        }
        let sn = self.num_of(src);
        let dn = self.num_of(dst);
        let dst_char = matches!(self.state(dst), State::Known(Shape::Char));
        let (code, msg, help) = if let Some(c) = code {
            (
                c,
                format!("`{want}` の場所に `{got}` の値を渡している"),
                "memo fn の配列版の引数は int だけ。ほかの型ならハッシュ版（memo fn）にする"
                    .to_string(),
            )
        } else if dst_char && sn.is_some_and(|t| t.is_int()) {
            (
                codes::INT_TO_CHAR,
                "`int` の値を `char` の場所へ入れようとしている".into(),
                "`char(x)` で変換するか、`c += k` と書く".into(),
            )
        } else if let (Some(a), Some(b)) = (sn, dn)
            && a.join(b).is_none()
        {
            (
                codes::NUM_CONFLICT,
                format!("`{got}` と `{want}` を一緒に使えない"),
                "どちらかの型にそろえる".into(),
            )
        } else {
            (
                codes::MISMATCH,
                format!("型が合わない：`{want}` の場所に `{got}` の値を入れようとしている"),
                format!("`{want}` の値にする"),
            )
        };
        if code == codes::MISMATCH && self.reassign_error(span) {
            self.set_error(dst);
            return;
        }
        let origin = self.data(dst).origin;
        let d = self.report(code, span, msg).map(|d| {
            let d = match origin {
                Some(o) if o != span => d.label(o, format!("ここで `{want}` になった")),
                _ => d,
            };
            d.help(help)
        });
        self.emit(d);
        self.set_error(dst);
    }

    // ================================================================
    // 封印（3.2・7.3）
    // ================================================================

    /// `x` が `i` そのものか子孫か。子孫はネストの親と、未確定のインスタンスを作った呼び出し元を
    /// たどる。
    pub(super) fn within(&self, x: InstanceId, i: InstanceId) -> bool {
        let mut stack = vec![x];
        let mut seen = vec![false; self.insts.len()];
        while let Some(y) = stack.pop() {
            if y == i {
                return true;
            }
            if std::mem::replace(&mut seen[y.index()], true) {
                continue;
            }
            let inst = &self.insts[y.index()];
            stack.extend(inst.parent);
            stack.extend(inst.creator);
        }
        false
    }

    fn owner_within(&self, o: VOwner, i: InstanceId) -> bool {
        match o {
            VOwner::Global => false,
            VOwner::Inst(x) => self.within(x, i),
        }
    }

    /// 2 つの owner の共通の最も近い祖先（ネストの親だけをたどる）。無ければ Global。
    fn nca(&self, a: VOwner, b: VOwner) -> VOwner {
        let (VOwner::Inst(x), VOwner::Inst(y)) = (a, b) else {
            return VOwner::Global;
        };
        let mut anc = Vec::new();
        let mut p = Some(x);
        while let Some(i) = p {
            anc.push(i);
            p = self.insts[i.index()].parent;
        }
        let mut q = Some(y);
        while let Some(i) = q {
            if anc.contains(&i) {
                return VOwner::Inst(i);
            }
            q = self.insts[i.index()].parent;
        }
        VOwner::Global
    }

    /// 今の制約（`self.cur` で生まれたもの）が封印された同値類を変えてよいか。
    pub(super) fn seal_verdict(&mut self, v: TyVar) -> Seal {
        let sealed = self.data(v).sealed.clone();
        if sealed.is_empty() {
            return Seal::Ok;
        }
        let from = self.cur;
        let inside = sealed.iter().filter(|&&i| self.within(from, i)).count();
        if inside == sealed.len() {
            Seal::Ok
        } else if inside == 0 {
            Seal::Outside
        } else {
            Seal::Partial
        }
    }

    /// 封印された戻り値を外から変えようとしたエラー（T0026 / T0001。8.2）。
    pub(super) fn seal_error(&mut self, v: TyVar, verdict: Seal, span: Span) {
        let t = self.describe(v);
        let origin = self.data(v).origin;
        let (code, msg) = if verdict == Seal::Outside {
            (
                codes::SEALED,
                format!("関数の戻り値の型 `{t}` を、呼び出し側から変えることはできない"),
            )
        } else {
            (
                codes::MISMATCH,
                format!("型が合わない：関数の戻り値の型 `{t}` が呼び出し側の型とそろわない"),
            )
        };
        let d = self.report(code, span, msg).map(|d| {
            let d = match origin {
                Some(o) => d.label(o, format!("戻り値の型はここで `{t}` に決まった")),
                None => d,
            };
            d.help("関数の中で型を決める（`fn make() { [0.0] }` など）")
        });
        self.emit(d);
    }

    /// 封印を子の同値類へ伝える（3.2：外で作られた型変数を含むものは除く）。
    fn seal_children(&mut self, shape: &Shape, sealed: &[InstanceId]) {
        for &c in shape.children() {
            let owner = self.data(c).owner;
            let add: Vec<InstanceId> = sealed
                .iter()
                .copied()
                .filter(|&i| self.owner_within(owner, i))
                .collect();
            if add.is_empty() {
                continue;
            }
            let d = self.data(c);
            let mut changed = false;
            for i in add {
                if !d.sealed.contains(&i) {
                    d.sealed.push(i);
                    changed = true;
                }
            }
            if changed && let Some(State::Known(s)) = Some(self.state(c)) {
                let sl = self.data(c).sealed.clone();
                self.seal_children(&s, &sl);
            }
        }
    }

    /// インスタンスの ret を封印する。
    pub(super) fn seal_ret(&mut self, ret: TyVar, inst: InstanceId) {
        let owner = self.data(ret).owner;
        if !self.owner_within(owner, inst) {
            return;
        }
        let d = self.data(ret);
        if !d.sealed.contains(&inst) {
            d.sealed.push(inst);
        }
        if let State::Known(s) = self.state(ret) {
            self.seal_children(&s, &[inst]);
        }
    }

    // ================================================================
    // 流入（4.2）
    // ================================================================

    /// 流入 `src ⊑ dst`。`node` は型変換を付ける式。
    pub(super) fn flow(&mut self, src: TyVar, dst: TyVar, node: Option<Node>, span: Span) {
        self.flow_code(src, dst, node, span, None);
    }

    pub(super) fn flow_code(
        &mut self,
        src: TyVar,
        dst: TyVar,
        node: Option<Node>,
        span: Span,
        code: Option<Code>,
    ) {
        let id = self.flows.len() as u32;
        self.flows.push(Flow {
            src,
            dst,
            node,
            span,
            from: self.cur,
            code,
        });
        self.data(src).out_flows.push(id);
        self.data(dst).in_flows.push(id);
        self.ready.push_back(Work::Flow(id));
    }

    pub(super) fn solve_flow(&mut self, f: u32) {
        let (src, dst, span, from, code) = {
            let fl = &self.flows[f as usize];
            (fl.src, fl.dst, fl.span, fl.from, fl.code)
        };
        let saved = self.cur;
        self.cur = from;
        self.set_reassigning(src, dst, span);
        self.solve_flow_in(src, dst, span, code);
        self.reassigning = None;
        self.cur = saved;
    }

    /// `src` を `dst` へ入れるのが前からある変数への代入なら、いまの型の表記を控える。
    fn set_reassigning(&mut self, src: TyVar, dst: TyVar, span: Span) {
        if let Some((sym, new_var)) = self.reassigns.get(&(dst, span.lo, span.hi)).cloned() {
            self.reassigning = Some(Reassign {
                sym,
                var_ty: self.describe(dst),
                value_ty: self.describe(src),
                new_var,
            });
        }
    }

    /// 前からある変数への代入で型が合わないときの T0001。その場合だけ true を返す。
    fn reassign_error(&mut self, span: Span) -> bool {
        let Some(r) = self.reassigning.clone() else {
            return false;
        };
        let sym = self.hir.sym(r.sym);
        let name = self.interner.resolve(sym.name);
        let (var_ty, value_ty) = (&r.var_ty, &r.value_ty);
        let msg = format!(
            "型が合わない：`{name}` は前に `{var_ty}` の変数として作られていて、`{value_ty}` を代入できない"
        );
        let help = match &r.new_var {
            Some(l) => format!("別の名前にするか、`{l}` で新しい変数を作る"),
            None => "別の名前の変数で受ける".into(),
        };
        let d = self.report(codes::MISMATCH, span, msg).map(|d| {
            d.label(sym.decl, format!("`{name}` はここで作られている"))
                .help(help)
        });
        self.emit(d);
        true
    }

    fn solve_flow_in(&mut self, src: TyVar, dst: TyVar, span: Span, code: Option<Code>) {
        let a = self.find(src);
        let b = self.find(dst);
        if a == b {
            return;
        }
        let sa = self.state(a);
        let sb = self.state(b);
        // 封印された同値類で形がまだ無く、封印の外の制約なら、中で形が決まるまで待つ（4.2）。
        if sa == State::Open(Lower::None) && self.seal_verdict(a) != Seal::Ok {
            return;
        }
        match (&sa, &sb) {
            (State::Error, _) => {
                if !self.data(b).got_error {
                    self.data(b).got_error = true;
                    self.notify(b);
                }
            }
            (_, State::Error) => {}
            (State::Open(Lower::None), _) if self.data(a).got_error => {
                if !self.data(b).got_error {
                    self.data(b).got_error = true;
                    self.notify(b);
                }
            }
            // `Never` だけを受けたことも流入の辺に沿って伝える（7.2 の 3）。
            (State::Open(Lower::None), _) if self.data(a).got_never => {
                if !self.data(b).got_never {
                    self.data(b).got_never = true;
                    self.notify(b);
                }
            }
            (State::Known(Shape::Never), _) => {
                if !self.data(b).got_never {
                    self.data(b).got_never = true;
                    self.notify(b);
                }
            }
            (State::Known(Shape::Unit), _) => {
                if self.data(b).unit_ok {
                    self.unify(a, b, span);
                } else {
                    self.error(
                        codes::UNIT_VALUE,
                        span,
                        "値を返さない式を値として使っている".into(),
                        "値を作る式にする（関数なら値を返すようにする）",
                    );
                    self.set_error(b);
                }
            }
            (_, State::Known(Shape::Char))
                if matches!(sa, State::Known(Shape::Num(_)) | State::Open(_))
                    && self.num_of(a).is_some() =>
            {
                self.mismatch(a, b, span, code);
            }
            (State::Known(Shape::Num(t)), State::Known(Shape::Num(u))) => {
                if !t.widens_to(*u) {
                    self.mismatch(a, b, span, code);
                }
            }
            (State::Known(Shape::Num(t)), State::Open(l)) => match l.join(Lower::Num(*t)) {
                Some(nl) if nl != *l => self.raise(b, nl, span),
                Some(_) => {}
                None => self.mismatch(a, b, span, code),
            },
            (State::Open(l), State::Known(Shape::Num(u))) => {
                if let Some(t) = l.num()
                    && !t.widens_to(*u)
                {
                    self.mismatch(a, b, span, code);
                }
            }
            (State::Open(Lower::None), _) => {}
            (State::Open(l), State::Open(m)) => {
                let both = self.data(a).adoptable && self.data(b).adoptable;
                let l = if both { *l } else { l.demote() };
                match m.join(l) {
                    Some(nl) if nl != *m => self.raise(b, nl, span),
                    Some(_) => {}
                    None => self.mismatch(a, b, span, code),
                }
            }
            (State::Known(_), _) | (_, State::Known(_)) => {
                // 形のある型は広げないので同一化（4.2）。
                self.unify(a, b, span);
            }
        }
    }

    /// 下限を引き上げる（封印を確かめる）。
    fn raise(&mut self, b: TyVar, nl: Lower, span: Span) {
        let v = self.seal_verdict(b);
        if v != Seal::Ok {
            self.seal_error(b, v, span);
            return;
        }
        let nl = if self.data(b).adoptable {
            nl
        } else {
            nl.demote()
        };
        self.data(b).origin = Some(span);
        self.set_state(b, State::Open(nl));
    }

    // ================================================================
    // 同一化（4.3）
    // ================================================================

    /// 等しい `a ≡ b`。
    pub(super) fn unify(&mut self, a: TyVar, b: TyVar, span: Span) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        let sa = self.state(ra);
        let sb = self.state(rb);
        let mut children: Vec<(TyVar, TyVar)> = Vec::new();
        let merged: Result<State, Code> = match (&sa, &sb) {
            (State::Error, _) | (_, State::Error) => {
                self.orphan_parts(ra);
                self.orphan_parts(rb);
                Ok(State::Error)
            }
            (State::Known(Shape::Never), other) | (other, State::Known(Shape::Never)) => {
                Ok(other.clone())
            }
            (State::Known(x), State::Known(y)) => {
                if x.same_ctor(y) {
                    children.extend(
                        x.children()
                            .iter()
                            .copied()
                            .zip(y.children().iter().copied()),
                    );
                    Ok(sa.clone())
                } else {
                    match (x, y) {
                        (Shape::Closure(_), Shape::Closure(_)) => Err(codes::CLOSURE_MIX),
                        (Shape::Acl(_), Shape::Acl(_)) => Err(codes::ACL_MIX),
                        (Shape::Num(p), Shape::Num(q)) if p.join(*q).is_none() => {
                            Err(codes::NUM_CONFLICT)
                        }
                        _ => Err(codes::MISMATCH),
                    }
                }
            }
            (State::Known(Shape::Num(t)), State::Open(l))
            | (State::Open(l), State::Known(Shape::Num(t))) => match l.num() {
                None => Ok(State::Known(Shape::Num(*t))),
                Some(u) if u.widens_to(*t) => Ok(State::Known(Shape::Num(*t))),
                Some(u) if u.join(*t).is_none() => Err(codes::NUM_CONFLICT),
                Some(_) => Err(codes::MISMATCH),
            },
            (State::Known(s), State::Open(Lower::None))
            | (State::Open(Lower::None), State::Known(s)) => {
                let other = if matches!(sa, State::Known(_)) {
                    rb
                } else {
                    ra
                };
                if self.occurs(other, s) {
                    Err(codes::MISMATCH)
                } else {
                    Ok(State::Known(s.clone()))
                }
            }
            (State::Known(_), State::Open(_)) | (State::Open(_), State::Known(_)) => {
                Err(codes::MISMATCH)
            }
            (State::Open(l), State::Open(m)) => match l.join(*m) {
                Some(nl) => Ok(State::Open(nl)),
                None => Err(codes::NUM_CONFLICT),
            },
        };
        let merged = match merged {
            Ok(s) => s,
            Err(code) => {
                self.unify_error(ra, rb, code, span);
                return;
            }
        };
        // 封印（4.3）：封印された側が変わるなら、外からの制約はエラーか同型の照会。
        for (x, y) in [(ra, rb), (rb, ra)] {
            let v = self.seal_verdict(x);
            if v == Seal::Ok {
                continue;
            }
            let sx = self.state(x);
            // 中に子を持つ形どうし（`a: [int] = make()`）はまとめず、同型の照会として残して
            // 子ごとに同じ規則を当てる（4.3）。まとめると片方の子の型が失われる。
            let sy = self.state(y);
            if let (State::Known(p), State::Known(q)) = (&sx, &sy)
                && p.same_ctor(q)
                && !p.children().is_empty()
            {
                self.lookup_sealed(x, y, span);
                return;
            }
            if strip_lits(&merged) == strip_lits(&sx) {
                continue;
            }
            // 外から確定した数値の型と同一化するとき（4.3）と、封印された側にまだ形が無いとき
            // （中で決まらなければ 7.2 の 3 で T0002。4.2・7.2 の 1）は、同型の照会として残す。
            let x_num = self.num_of(x).is_some();
            let y_num = matches!(self.state(y), State::Known(Shape::Num(_)));
            if (x_num && y_num) || sx == State::Open(Lower::None) {
                self.lookup_sealed(x, y, span);
                return;
            }
            // 相手の下限が値から来たなら、その値の位置で報告する（8.2：変えようとした位置）。
            let at = match self.state(y) {
                State::Open(l) if l != Lower::None => self.data(y).origin.unwrap_or(span),
                _ => span,
            };
            self.seal_error(x, v, at);
            return;
        }
        // 共通の祖先と封印の集合（4.3 の最後の項）。
        let oa = self.vars[ra.0 as usize].owner;
        let ob = self.vars[rb.0 as usize].owner;
        let owner = self.nca(oa, ob);
        let mut sealed = self.vars[ra.0 as usize].sealed.clone();
        for &i in &self.vars[rb.0 as usize].sealed {
            if !sealed.contains(&i) {
                sealed.push(i);
            }
        }
        let from = self.cur;
        sealed.retain(|&i| !self.within(from, i) || self.owner_within(owner, i));
        let was_shaped_a = matches!(sa, State::Known(_));
        let was_shaped_b = matches!(sb, State::Known(_));
        // union by rank
        let (root, child) = if self.vars[ra.0 as usize].rank >= self.vars[rb.0 as usize].rank {
            (ra, rb)
        } else {
            (rb, ra)
        };
        if self.vars[root.0 as usize].rank == self.vars[child.0 as usize].rank {
            self.vars[root.0 as usize].rank += 1;
        }
        let c = std::mem::replace(&mut self.vars[child.0 as usize], VarData::blank(root.0));
        {
            let r = &mut self.vars[root.0 as usize];
            r.adoptable = r.adoptable && c.adoptable;
            r.unit_ok = r.unit_ok && c.unit_ok;
            r.is_ret = r.is_ret || c.is_ret;
            r.got_never = r.got_never || c.got_never;
            r.got_error = r.got_error || c.got_error;
            r.spec = r.spec.or(c.spec);
            r.owner = owner;
            r.sealed = sealed.clone();
            r.out_flows.extend(c.out_flows);
            r.in_flows.extend(c.in_flows);
            r.watchers.extend(c.watchers);
            r.lookups.extend(c.lookups);
            r.site = Site::better(r.site, c.site);
            r.origin = r.origin.or(c.origin).or(Some(span));
            r.state = match &merged {
                State::Open(l) if !r.adoptable => State::Open(l.demote()),
                s => s.clone(),
            };
        }
        self.notify(root);
        if let State::Known(s) = &merged {
            // 受け取れない同値類と形のある型をまとめたら、中もすべて受け取れなくする。
            if !self.vars[root.0 as usize].adoptable {
                self.make_unadoptable_children(s);
            }
            if !sealed.is_empty() && (!was_shaped_a || !was_shaped_b) {
                self.seal_children(s, &sealed);
            }
        }
        for (x, y) in children {
            self.unify(x, y, span);
        }
    }

    /// `v` の同値類が形 `s` の中に現れるか（無限の型を作らない）。
    fn occurs(&mut self, v: TyVar, s: &Shape) -> bool {
        let r = self.find(v);
        let mut stack: Vec<TyVar> = s.children().to_vec();
        let mut seen = std::collections::HashSet::new();
        while let Some(c) = stack.pop() {
            let rc = self.find(c);
            if rc == r {
                return true;
            }
            if !seen.insert(rc) {
                continue;
            }
            if let State::Known(cs) = self.state(rc) {
                stack.extend(cs.children().iter().copied());
            }
        }
        false
    }

    fn make_unadoptable_children(&mut self, s: &Shape) {
        let mut stack: Vec<TyVar> = s.children().to_vec();
        while let Some(c) = stack.pop() {
            let d = self.data(c);
            if !d.adoptable {
                continue;
            }
            d.adoptable = false;
            if let State::Open(l) = d.state {
                d.state = State::Open(l.demote());
            }
            let st = d.state.clone();
            self.notify(c);
            if let State::Known(cs) = st {
                stack.extend(cs.children().iter().copied());
            }
        }
    }

    fn unify_error(&mut self, ra: TyVar, rb: TyVar, code: Code, span: Span) {
        if self.data(ra).spec.is_some() || self.data(rb).spec.is_some() {
            self.mismatch(ra, rb, span, None);
            return;
        }
        if code == codes::MISMATCH && self.reassign_error(span) {
            self.set_error(ra);
            self.set_error(rb);
            return;
        }
        let x = self.describe(ra);
        let y = self.describe(rb);
        let (msg, help) = match code {
            c if c == codes::CLOSURE_MIX => (
                "別の場所で書いたクロージャは同じ型にできない".to_string(),
                "同じ処理を使い回すなら `fn` で関数にする",
            ),
            c if c == codes::ACL_MIX => (
                "別の場所で作った `segtree` / `lazy_segtree` は同じ型にできない".to_string(),
                "セグ木を作る場所を 1 か所にまとめる",
            ),
            c if c == codes::NUM_CONFLICT => (
                format!("`{x}` と `{y}` を一緒に使えない"),
                "どちらかの型にそろえる",
            ),
            _ => (
                format!("型が合わない：`{x}` と `{y}` は同じ型にできない"),
                "どちらかの型にそろえる",
            ),
        };
        let origin = self.data(ra).origin.or(self.data(rb).origin);
        let d = self.report(code, span, msg).map(|d| {
            let d = match origin {
                Some(o) if o != span => d.label(o, "もう一方の型はここで決まった"),
                _ => d,
            };
            d.help(help)
        });
        self.emit(d);
        // 混ざったクロージャの仮引数・戻り値は決まらなくても報告しない（8.1）。
        for v in [ra, rb] {
            if let State::Known(Shape::Closure(c)) = self.state(v) {
                let (ps, r) = {
                    let cl = &self.closures[c as usize];
                    (cl.params.clone(), cl.ret)
                };
                for p in ps.into_iter().chain([r]) {
                    self.data(p).got_error = true;
                }
            }
        }
        // 誤りは片方だけに付け、両方を誤り型にして連鎖を止める。
        self.set_error(ra);
        self.set_error(rb);
    }

    // ================================================================
    // 照会（4.4）
    // ================================================================

    /// 照会 `a ≤ b`（`same` なら同型の照会 `a ~ b`）を作る。
    pub(super) fn lookup(
        &mut self,
        a: TyVar,
        b: TyVar,
        node: Option<Node>,
        span: Span,
        same: bool,
    ) -> u32 {
        self.lookup_inner(a, b, node, span, same, false)
    }

    /// 封印のために残す同型の照会（4.3）。
    fn lookup_sealed(&mut self, a: TyVar, b: TyVar, span: Span) {
        self.lookup_inner(a, b, None, span, true, true);
    }

    fn lookup_inner(
        &mut self,
        a: TyVar,
        b: TyVar,
        node: Option<Node>,
        span: Span,
        same: bool,
        sealed: bool,
    ) -> u32 {
        let id = self.lookups.len() as u32;
        let order = (self.cur.0, span.lo);
        self.lookups.push(Lookup {
            a,
            b,
            node,
            span,
            same,
            order,
            from: self.cur,
            active: true,
            sealed,
        });
        self.data(a).lookups.push(id);
        self.data(b).lookups.push(id);
        let d = super::Deferred::Look { id };
        self.watch(d, &[a, b]);
        id
    }

    /// 照会を流入（書き込みの文脈）に差し替える（5.5）。
    pub(super) fn lookup_to_flow(&mut self, id: u32) {
        let l = &mut self.lookups[id as usize];
        if !l.active || l.same {
            return;
        }
        l.active = false;
        let (a, b, node, span, from) = (l.a, l.b, l.node, l.span, l.from);
        let saved = self.cur;
        self.cur = from;
        self.flow(a, b, node, span);
        self.cur = saved;
    }
}

/// 封印の判定で、リテラルの下限と `Num` を区別しない（下限の値が変わるかだけを見る）。
fn strip_lits(s: &State) -> State {
    match s {
        State::Open(l) => State::Open(l.demote()),
        s => s.clone(),
    }
}
