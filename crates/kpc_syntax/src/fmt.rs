//! 整形（`docs/design/fmt.md`）。
//!
//! トークンとコメントを位置の順に 1 本に並べ（[`Atom`]）、その間の空白と改行だけを決め直して書く。
//! 例外は 1 つで、1 行に並べた文を分けるとき、間の `;` を改行に置き換える（[`split_lines`]）。
//! トークンとコメントは元の本文の範囲を写すので、リテラルの綴りもコメントも失わない。AST は
//! 「文はどこから始まるか」「この `-` は単項か」「この `{` はどの構文のものか」を引くのに使う
//! （[`Roles`]）。
//!
//! 書き戻した本文は必ずもう一度読んで確かめる（6 章）。

use crate::ast::*;
use crate::sexpr::ast_to_sexpr_loose;
use crate::token::{Keyword, Punct, TokenKind, new_interner};
use crate::visit::{self, Visitor};
use kpc_base::{DiagnosticSink, Span, StrTable};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub enum FmtError {
    /// 構文エラーがある（診断）。位置は渡した本文のもの。
    Syntax(DiagnosticSink),
    /// 確かめ（6 章）に失敗した。整形器のバグ。
    Bug(String),
}

/// `.kp` の本文を整形する。
pub fn format(src: &[u8]) -> Result<Vec<u8>, FmtError> {
    let text = normalize(src);
    let before = match read(&text) {
        Ok(r) => r,
        // 位置が元の本文のものになるように、直す前の本文で読み直す
        Err(_) => {
            return Err(FmtError::Syntax(read(src).err().unwrap_or_default()));
        }
    };
    let out = write(&text, &before);
    let after = read(&out).map_err(|_| FmtError::Bug("整形した本文に構文エラーがある".into()))?;
    if after.sexpr != before.sexpr {
        return Err(FmtError::Bug("整形で AST が変わった".into()));
    }
    if comment_texts(&out, &after.comments) != comment_texts(&text, &before.comments) {
        return Err(FmtError::Bug("整形でコメントが変わった".into()));
    }
    if write(&out, &after) != out {
        return Err(FmtError::Bug("2 回目の整形で結果が変わった".into()));
    }
    let crlf = src
        .iter()
        .position(|&b| b == b'\n')
        .is_some_and(|i| i > 0 && src[i - 1] == b'\r');
    Ok(if crlf {
        let mut v = Vec::with_capacity(out.len());
        for b in out {
            if b == b'\n' {
                v.push(b'\r');
            }
            v.push(b);
        }
        v
    } else {
        out
    })
}

/// BOM を外し、改行を LF にそろえる。
fn normalize(src: &[u8]) -> Vec<u8> {
    let src = src.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(src);
    let mut out = Vec::with_capacity(src.len());
    for (i, &b) in src.iter().enumerate() {
        if b == b'\r' && src.get(i + 1) == Some(&b'\n') {
            continue;
        }
        out.push(b);
    }
    out
}

/// 読んだ結果のうち、整形に使うもの。
struct Read {
    atoms: Vec<Atom>,
    comments: Vec<Span>,
    roles: Roles,
    sexpr: String,
}

fn read(src: &[u8]) -> Result<Read, DiagnosticSink> {
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let (tokens, comments) = crate::lex_with_comments(src, &mut interner, &mut strs, &mut sink);
    let r = crate::parse(src, tokens.clone(), &mut interner, &mut sink);
    if sink.has_errors() {
        return Err(sink);
    }
    let roles = Roles::new(&r.ast);
    let mut atoms = Vec::with_capacity(tokens.len() + comments.len());
    let mut fstr: Option<(u32, u32)> = None; // （始まり, 入れ子の深さ）
    for t in &tokens {
        match (t.kind, &mut fstr) {
            (TokenKind::FStrStart, None) => fstr = Some((t.span.lo, 1)),
            (TokenKind::FStrStart, Some((_, d))) => *d += 1,
            (TokenKind::FStrEnd, Some((lo, d))) => {
                *d -= 1;
                if *d == 0 {
                    atoms.push(Atom::new(*lo, t.span.hi, Kind::Raw));
                    fstr = None;
                }
            }
            (_, Some(_)) | (TokenKind::Newline | TokenKind::Eof, _) => {}
            (k, None) => atoms.push(Atom::new(t.span.lo, t.span.hi, Kind::Tok(k))),
        }
    }
    split_angles(&mut atoms, &roles.angles);
    // f 文字列の中のコメントは、f 文字列と一緒に写す
    let free: Vec<Atom> = comments
        .iter()
        .filter(|c| {
            let i = atoms.partition_point(|a| a.lo <= c.lo);
            i == 0 || atoms[i - 1].hi <= c.lo
        })
        .map(|c| Atom::new(c.lo, c.hi, Kind::Comment))
        .collect();
    atoms.extend(free);
    atoms.sort_by_key(|a| a.lo);
    Ok(Read {
        atoms,
        comments,
        roles,
        sexpr: ast_to_sexpr_loose(&r.ast, &interner, &strs),
    })
}

/// 本文の一続き。`Raw` は中を整形せずに写す（f 文字列、途中にコメントのある文）。
#[derive(Clone, Copy, Debug)]
struct Atom {
    lo: u32,
    hi: u32,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Tok(TokenKind),
    /// 型引数を開く `<` と閉じる `>`（`>>` は 1 つで 2 段閉じる）
    AngleOpen,
    AngleClose,
    Comment,
    Raw,
}

impl Atom {
    fn new(lo: u32, hi: u32, kind: Kind) -> Atom {
        Atom { lo, hi, kind }
    }
    fn is(&self, p: Punct) -> bool {
        self.kind == Kind::Tok(TokenKind::Punct(p))
    }
    fn kw(&self) -> Option<Keyword> {
        match self.kind {
            Kind::Tok(TokenKind::Kw(k)) => Some(k),
            _ => None,
        }
    }
    fn is_comment(&self) -> bool {
        self.kind == Kind::Comment
    }
    fn opens(&self) -> bool {
        self.is(Punct::LParen) || self.is(Punct::LBracket) || self.is(Punct::LBrace)
    }
    fn closes(&self) -> bool {
        self.is(Punct::RParen) || self.is(Punct::RBracket) || self.is(Punct::RBrace)
    }
}

/// 型引数の `<`・`>` に印を付ける。型名は値にならないので、型名の直後の `<` は必ず型引数。
/// 利用者の名前は `names`（型引数の続く名前の終わり）にあるものだけ。
/// `>=`・`>>=` で閉じていたら `>` と `=` に分ける（構文解析と同じ）。
fn split_angles(atoms: &mut Vec<Atom>, names: &BTreeSet<u32>) {
    let mut out: Vec<Atom> = Vec::with_capacity(atoms.len());
    let mut depth = 0u32;
    for a in atoms.iter() {
        let after_type = out
            .last()
            .is_some_and(|p| p.kw().is_some_and(Keyword::is_type_name) || names.contains(&p.hi));
        let close = match a.kind {
            Kind::Tok(TokenKind::Punct(Punct::Gt | Punct::Ge)) if depth > 0 => 1,
            Kind::Tok(TokenKind::Punct(Punct::Shr | Punct::ShrEq)) if depth > 0 => 2,
            _ => 0,
        };
        if a.is(Punct::Lt) && after_type {
            depth += 1;
            out.push(Atom::new(a.lo, a.hi, Kind::AngleOpen));
        } else if close > 0 {
            depth = depth.saturating_sub(close);
            out.push(Atom::new(a.lo, a.lo + close, Kind::AngleClose));
            if a.hi > a.lo + close {
                let eq = Kind::Tok(TokenKind::Punct(Punct::Eq));
                out.push(Atom::new(a.lo + close, a.hi, eq));
            }
        } else {
            out.push(*a);
        }
    }
    *atoms = out;
}

/// AST から引く印。どれもトークンの始まりの位置で持つ。
#[derive(Clone, Default)]
struct Roles {
    /// 項目（最上位の項目、文、ブロックの最後の式、フィールド、列挙子、メソッド、分岐）
    items: Vec<Span>,
    item_lo: BTreeSet<u32>,
    /// 内包表記の `for`
    clauses: BTreeSet<u32>,
    /// 前置の記号（`-x`、`!x`、`~x`、`^1`、パターンの `-1`）
    prefix: BTreeSet<u32>,
    /// 符号の付きうるパターンの範囲
    signed_pats: Vec<Span>,
    /// クロージャの最初の `|`（か `||`）
    closures: BTreeSet<u32>,
    /// 式のブロックの `{`
    blocks: BTreeSet<u32>,
    /// `if`・`for`・`fn`・`match` などの本体の `{` → 構文の始まり
    bodies: BTreeMap<u32, u32>,
    /// （この位置より後の最初の `{`, 構文の始まり）。`{` の位置を AST が持たないもの
    brace_after: Vec<(u32, u32)>,
    /// 1 行に書いてあっても改行するブロックの `{`（5.3）
    split: BTreeSet<u32>,
    /// ブロックと最上位の、2 つ目からの文の始まり
    seps: BTreeSet<u32>,
    /// 値の `if` をつないだ二項演算子の、右側の始まり。ここで改行する（5.3）
    joins: BTreeSet<u32>,
    /// 関数の本体の `{`
    fns: BTreeSet<u32>,
    /// 型引数の続く利用者の名前の終わり（`Node<T>`・`option<int>`）
    angles: BTreeSet<u32>,
}

struct RoleVisitor<'a> {
    ast: &'a Ast,
    r: Roles,
}

impl Roles {
    fn new(ast: &Ast) -> Roles {
        let mut v = RoleVisitor {
            ast,
            r: Roles::default(),
        };
        visit::walk_ast(&mut v, ast);
        let mut r = v.r;
        r.item_lo = r.items.iter().map(|s| s.lo).collect();
        r.seps
            .extend(ast.items.iter().skip(1).map(|it| ast.span(it.id).lo));
        r
    }

    /// AST だけでは決まらない印を、トークンの並びで補う。
    fn complete(&mut self, atoms: &[Atom]) {
        for s in &self.signed_pats {
            let i = atoms.partition_point(|a| a.lo < s.lo);
            for a in atoms[i..].iter().take_while(|a| a.lo < s.hi) {
                if a.is(Punct::Minus) {
                    self.prefix.insert(a.lo);
                }
            }
        }
        for &(after, owner) in &self.brace_after {
            let i = atoms.partition_point(|a| a.lo < after);
            if let Some(b) = atoms[i..].iter().find(|a| a.is(Punct::LBrace)) {
                self.bodies.insert(b.lo, owner);
            }
        }
    }
}

impl RoleVisitor<'_> {
    fn angle(&mut self, name: &Ident, none: bool) {
        if !none {
            self.r.angles.insert(self.ast.span(name.id).hi);
        }
    }

    fn lo(&self, id: NodeId) -> u32 {
        self.ast.span(id).lo
    }
    fn item(&mut self, id: NodeId) {
        self.r.items.push(self.ast.span(id));
    }
    fn body(&mut self, b: &Block, owner: u32) {
        self.r.bodies.insert(self.lo(b.id), owner);
    }

    /// 値を使わない位置の式。`if`・ループ・ブロックの本体を改行する。
    fn split(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::If { then, els, .. } => {
                self.split_block(then);
                if let Some(x) = els {
                    self.split(x);
                }
            }
            ExprKind::Loop { body, .. }
            | ExprKind::While { body, .. }
            | ExprKind::For { body, .. } => self.split_block(body),
            ExprKind::Block(b) => self.split_block(b),
            _ => {}
        }
    }
    fn split_block(&mut self, b: &Block) {
        self.r.split.insert(self.lo(b.id));
        if let Some(t) = &b.tail {
            self.split(t);
        }
    }
}

/// ブロックの最後にあっても、値のためでなく文として書かれたもの。`else` のある `if` は、関数の値の
/// ことがあるので含めない。
fn is_flow(e: &Expr) -> bool {
    matches!(
        e.kind,
        ExprKind::If { els: None, .. }
            | ExprKind::Loop { .. }
            | ExprKind::While { .. }
            | ExprKind::For { .. }
    )
}

/// 演算子でつないだ項のどれかが `if` か。括弧と単項の中も見る。
fn joins_if(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::If { .. } => true,
        ExprKind::Paren(x) | ExprKind::Unary { expr: x, .. } => joins_if(x),
        ExprKind::Binary { lhs, rhs, .. } => joins_if(rhs) || joins_if(lhs),
        _ => false,
    }
}

impl Visitor for RoleVisitor<'_> {
    fn visit_item(&mut self, it: &Item) {
        self.item(it.id);
        let lo = self.lo(it.id);
        match &it.kind {
            ItemKind::Struct {
                name,
                params,
                fields,
            } => {
                self.angle(name, params.is_empty());
                self.r.brace_after.push((self.ast.span(name.id).hi, lo));
                for f in fields {
                    self.item(f.id);
                }
            }
            ItemKind::Enum { name, variants } => {
                self.r.brace_after.push((self.ast.span(name.id).hi, lo));
                for x in variants {
                    self.item(x.id);
                }
            }
            ItemKind::Impl {
                target,
                params,
                methods,
            } => {
                self.angle(target, params.is_empty());
                self.r.brace_after.push((self.ast.span(target.id).hi, lo));
                for m in methods {
                    self.item(m.id);
                }
            }
            ItemKind::Testcases { body, .. } | ItemKind::Gen(body) | ItemKind::Brute(body) => {
                self.body(body, lo);
                self.split_block(body);
            }
            _ => {}
        }
        visit::walk_item(self, it);
    }

    fn visit_type(&mut self, t: &TypeExpr) {
        if let TypeExprKind::App { name, .. } = &t.kind {
            self.angle(name, false);
        }
        visit::walk_type(self, t);
    }

    fn visit_fn(&mut self, f: &FnDecl) {
        let lo = self.lo(f.id);
        self.body(&f.body, lo);
        self.r.fns.insert(self.lo(f.body.id));
        // 短い関数（中身が 1 つで、`if` やループの文でない）は 1 行のまま
        let long = match (f.body.stmts.as_slice(), &f.body.tail) {
            ([], None) => false,
            ([], Some(t)) => is_flow(t),
            ([s], None) => match &s.kind {
                StmtKind::Expr { expr, .. } => {
                    is_flow(expr) || matches!(expr.kind, ExprKind::If { .. })
                }
                _ => false,
            },
            _ => true,
        };
        if long {
            self.r.split.insert(self.lo(f.body.id));
        }
        visit::walk_fn(self, f);
    }

    fn visit_block(&mut self, b: &Block) {
        self.r.blocks.insert(self.lo(b.id));
        if let Some(t) = &b.tail {
            self.item(t.id);
            if is_flow(t) {
                self.split(t);
            }
        }
        let los = b
            .stmts
            .iter()
            .map(|s| s.id)
            .chain(b.tail.iter().map(|t| t.id));
        let los: Vec<u32> = los.skip(1).map(|id| self.lo(id)).collect();
        self.r.seps.extend(los);
        visit::walk_block(self, b);
    }

    fn visit_stmt(&mut self, s: &Stmt) {
        self.item(s.id);
        if let StmtKind::Expr { expr, .. } = &s.kind {
            self.split(expr);
        }
        visit::walk_stmt(self, s);
    }

    fn visit_pat(&mut self, p: &Pat) {
        if matches!(p.kind, PatKind::Int(_) | PatKind::Range { .. }) {
            self.r.signed_pats.push(self.ast.span(p.id));
        }
        visit::walk_pat(self, p);
    }

    fn visit_expr(&mut self, e: &Expr) {
        let lo = self.lo(e.id);
        match &e.kind {
            ExprKind::Unary { .. } | ExprKind::FromEnd(_) => {
                self.r.prefix.insert(lo);
            }
            ExprKind::Binary { lhs, rhs, .. } if joins_if(rhs) && joins_if(lhs) => {
                self.r.joins.insert(self.lo(rhs.id));
            }
            ExprKind::Closure { .. } => {
                self.r.closures.insert(lo);
            }
            ExprKind::Comprehension { clauses, .. } => {
                for c in clauses {
                    self.r.clauses.insert(self.lo(c.id));
                }
            }
            ExprKind::If { then, els, .. } => {
                // `else if` は鎖の先頭の `if` に合わせる（外側から来るので先に入っている）
                let owner = self.r.bodies.get(&self.lo(then.id)).copied().unwrap_or(lo);
                self.body(then, owner);
                match els.as_deref().map(|x| &x.kind) {
                    Some(ExprKind::Block(b)) => self.body(b, owner),
                    Some(ExprKind::If { then, .. }) => self.body(then, owner),
                    _ => {}
                }
            }
            ExprKind::Loop { body, .. }
            | ExprKind::While { body, .. }
            | ExprKind::For { body, .. } => self.body(body, lo),
            ExprKind::Match { scrut, arms } => {
                self.r.brace_after.push((self.ast.span(scrut.id).hi, lo));
                for a in arms {
                    self.item(a.id);
                }
            }
            _ => {}
        }
        visit::walk_expr(self, e);
    }
}

/// 開いている括弧。
struct Frame {
    /// 文の並び（ブロック・`match`・`struct` など）か。偽なら `( )`・`[ ]`・構造体リテラル
    block: bool,
    /// 閉じ括弧が行頭に来たときの字下げの段
    base: usize,
    /// 中の項目・要素の字下げの段
    content: usize,
    /// 今の項目・要素が始まった行の字下げの段。続きの行はこれより 1 段深い
    elem_line: usize,
}

/// 書き戻す（5 章）。
fn write(src: &[u8], r: &Read) -> Vec<u8> {
    let mut roles = r.roles.clone();
    roles.complete(&r.atoms);
    let atoms = keep_commented_items(src, &r.atoms, &roles);
    let (atoms, brk) = breaks(src, atoms, &roles);
    let w = Writer {
        src,
        atoms,
        brk,
        roles,
    };
    w.run()
}

/// `a` と `b` の間の改行の数。
fn newlines(src: &[u8], a: &Atom, b: &Atom) -> usize {
    src[a.hi as usize..b.lo as usize]
        .iter()
        .filter(|&&c| c == b'\n')
        .count()
}

/// 開き括弧 → 閉じ括弧（番号）。
fn matching(atoms: &[Atom]) -> BTreeMap<usize, usize> {
    let mut m = BTreeMap::new();
    let mut st = Vec::new();
    for (i, a) in atoms.iter().enumerate() {
        if a.opens() {
            st.push(i);
        } else if a.closes()
            && let Some(o) = st.pop()
        {
            m.insert(o, i);
        }
    }
    m
}

fn is_block_brace(a: &Atom, roles: &Roles) -> bool {
    a.is(Punct::LBrace) && (roles.blocks.contains(&a.lo) || roles.bodies.contains_key(&a.lo))
}

/// 式の途中にコメントのある項目を 1 つの `Raw` にまとめる（4 章）。
fn keep_commented_items(src: &[u8], atoms: &[Atom], roles: &Roles) -> Vec<Atom> {
    let close = matching(atoms);
    let mut stack: Vec<usize> = Vec::new();
    let mut raw: Vec<Span> = Vec::new();
    for (i, a) in atoms.iter().enumerate() {
        if a.opens() {
            stack.push(i);
        } else if a.closes() {
            stack.pop();
        }
        if !a.is_comment() {
            continue;
        }
        let prev = atoms[..i].iter().rposition(|x| !x.is_comment());
        let next = (i + 1..atoms.len()).find(|&j| !atoms[j].is_comment());
        let (Some(p), Some(n)) = (prev, next) else {
            continue; // ファイルの先頭と末尾
        };
        let (pa, na) = (&atoms[p], &atoms[n]);
        let between = pa.opens() || na.closes();
        let ok = match stack.last() {
            Some(&o) if !is_block_brace(&atoms[o], roles) => {
                let c = close.get(&o).copied().unwrap_or(o);
                let multi = (o..c).any(|k| newlines(src, &atoms[k], &atoms[k + 1]) > 0);
                multi && (between || pa.is(Punct::Comma) || pa.is(Punct::Semi))
            }
            _ => {
                between
                    || roles.item_lo.contains(&na.lo)
                    || na.is(Punct::Semi)
                    || na.is(Punct::Comma)
                    || na.kw() == Some(Keyword::Else)
                    || (roles.bodies.contains_key(&na.lo) && newlines(src, &atoms[n - 1], na) > 0)
            }
        };
        if !ok {
            let inside = |s: &&Span| s.lo < a.lo && a.hi <= s.hi;
            if let Some(s) = roles
                .items
                .iter()
                .filter(inside)
                .min_by_key(|s| s.hi - s.lo)
            {
                raw.push(*s);
            }
        }
    }
    raw.sort_by_key(|s| (s.lo, std::cmp::Reverse(s.hi)));
    let mut out: Vec<Atom> = Vec::with_capacity(atoms.len());
    let mut it = raw.into_iter().peekable();
    for a in atoms {
        while it.peek().is_some_and(|s| s.hi <= a.lo) {
            it.next();
        }
        match it.peek() {
            Some(s) if s.lo <= a.lo => {
                if out.last().is_none_or(|l| l.hi <= s.lo) {
                    out.push(Atom::new(s.lo, s.hi, Kind::Raw));
                }
            }
            _ => out.push(*a),
        }
        // 外側の項目に含まれる項目は捨てる
        if let Some(l) = out.last().copied() {
            while it.peek().is_some_and(|s| s.hi <= l.hi && s.lo > l.lo) {
                it.next();
            }
        }
    }
    out
}

/// 1 行に書いたブロックと、1 行に並べた文を分ける（5.3）。消す `;` の番号を返す。
///
/// 1 行に書いてあって [`Roles::split`] に無いブロック（値を使う `if`、短い関数、クロージャ、`match`、
/// 定義）は、中ごとそのまま残す。ただし、値の `if` をつないだ式（[`Roles::joins`]）が直にある関数は
/// 改行する。
fn split_lines(atoms: &[Atom], roles: &Roles, brk: &mut [usize]) -> BTreeSet<usize> {
    // `joins` を直に含むブロックの `{`
    let mut joined: BTreeSet<usize> = BTreeSet::new();
    let mut st: Vec<usize> = Vec::new();
    for (i, a) in atoms.iter().enumerate() {
        if a.opens() {
            st.push(i);
        } else if a.closes() {
            st.pop();
        }
        if roles.joins.contains(&a.lo) {
            joined.extend(st.iter().rfind(|&&o| is_block_brace(&atoms[o], roles)));
        }
    }
    let mut kept: Vec<(usize, usize)> = Vec::new(); // 残すブロック。重ならず、位置の順
    for (o, c) in matching(atoms) {
        if !is_block_brace(&atoms[o], roles)
            || c == o + 1
            || kept.last().is_some_and(|&(_, k)| o < k)
            || brk[o + 1..=c].iter().any(|&b| b > 0)
        {
            continue;
        }
        let lo = atoms[o].lo;
        if roles.split.contains(&lo) || (roles.fns.contains(&lo) && joined.contains(&o)) {
            brk[o + 1] = 1;
            brk[c] = 1;
        } else {
            kept.push((o, c));
        }
    }
    let mut drop = BTreeSet::new();
    for n in 1..atoms.len() {
        let k = kept.partition_point(|&(_, c)| c < n);
        if kept.get(k).is_some_and(|&(o, _)| o < n) {
            continue;
        }
        if roles.joins.contains(&atoms[n].lo) {
            brk[n] = brk[n].max(1);
        }
        if !roles.seps.contains(&atoms[n].lo) {
            continue;
        }
        // 前の文との間の `;` とコメントのうち、同じ行にあるもの
        let mut j = n;
        while brk[j] == 0 && (atoms[j - 1].is(Punct::Semi) || atoms[j - 1].is_comment()) {
            j -= 1;
        }
        let semis: Vec<usize> = (j..n).filter(|&i| atoms[i].is(Punct::Semi)).collect();
        let Some(&last) = semis.last() else {
            continue;
        };
        let gap = semis.iter().map(|&i| brk[i]).max().unwrap_or(0).max(1);
        brk[last + 1] = brk[last + 1].max(gap);
        // 行頭に来ると前の行の続きに読まれるものと、警告（P1001）の出る `-` の前は `;` を残す
        let a = &atoms[n];
        let joins = [Punct::Dot, Punct::DotDot, Punct::DotDotEq, Punct::Minus];
        if !joins.iter().any(|&p| a.is(p)) {
            drop.extend(semis);
        }
    }
    drop
}

/// それぞれの前の改行の数（0・1・2。2 は空行 1 つ）。5.3 の表。改行に置き換えた `;` は除いて返す。
fn breaks(src: &[u8], atoms: Vec<Atom>, roles: &Roles) -> (Vec<Atom>, Vec<usize>) {
    let mut brk: Vec<usize> = (0..atoms.len())
        .map(|i| match i {
            0 => 0,
            _ => newlines(src, &atoms[i - 1], &atoms[i]).min(2),
        })
        .collect();
    // `{` と `else` を前の行へ上げる
    for i in 1..atoms.len() {
        let (p, a) = (&atoms[i - 1], &atoms[i]);
        if !p.is_comment()
            && (roles.bodies.contains_key(&a.lo) || a.kw() == Some(Keyword::Else))
            && matches!(a.kind, Kind::Tok(_))
        {
            brk[i] = 0;
        }
    }
    let drop = split_lines(&atoms, roles, &mut brk);
    let keep = |i: &usize| !drop.contains(i);
    let mut brk: Vec<usize> = (0..atoms.len()).filter(keep).map(|i| brk[i]).collect();
    let atoms: Vec<Atom> = (0..atoms.len()).filter(keep).map(|i| atoms[i]).collect();
    for (o, c) in matching(&atoms) {
        if c == o + 1 {
            brk[c] = 0; // 空の括弧
            continue;
        }
        let comment_first = atoms[o + 1].is_comment() && brk[o + 1] == 0;
        let split = if is_block_brace(&atoms[o], roles) {
            brk[o + 1..=c].iter().any(|&b| b > 0)
        } else {
            brk[o + 1] > 0 || (comment_first && brk[o + 2] > 0)
        };
        if split {
            brk[o + 1] = if comment_first { 0 } else { 1 };
            brk[c] = 1;
        } else {
            brk[c] = brk[c].min(1);
        }
    }
    (atoms, brk)
}

struct Writer<'a> {
    src: &'a [u8],
    atoms: Vec<Atom>,
    brk: Vec<usize>,
    roles: Roles,
}

impl Writer<'_> {
    fn run(&self) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::with_capacity(self.src.len());
        let mut line = 0usize; // 今の行の字下げの段
        let mut last_base = 0usize; // 最後に閉じたブロックの字下げの段
        let mut owners: BTreeMap<u32, usize> = BTreeMap::new();
        let owner_los: BTreeSet<u32> = self.roles.bodies.values().copied().collect();
        let mut closure_end = false; // 次の `|` はクロージャの引数を閉じる
        let mut st = vec![Frame {
            block: true,
            base: 0,
            content: 0,
            elem_line: 0,
        }];
        let mut prev_closure_bar = Bar::None;
        for (i, a) in self.atoms.iter().enumerate() {
            let bar = self.bar(a, &mut closure_end);
            let starts = self.starts_elem(i, st.last().unwrap().block);
            if self.brk[i] > 0 {
                out.extend(std::iter::repeat_n(b'\n', self.brk[i]));
                line = self.indent(i, st.last().unwrap(), starts, last_base, &owners);
                out.extend(std::iter::repeat_n(b' ', line * 4));
            } else if i > 0 {
                let p = &self.atoms[i - 1];
                if a.is_comment() {
                    out.extend_from_slice(self.comment_gap(p, a));
                } else if self.space(i, prev_closure_bar, bar) {
                    out.push(b' ');
                }
            }
            if starts {
                st.last_mut().unwrap().elem_line = line;
            }
            if owner_los.contains(&a.lo) {
                owners.entry(a.lo).or_insert(line);
            }
            if a.closes() && st.len() > 1 {
                let f = st.pop().unwrap();
                if f.block {
                    last_base = f.base;
                }
            }
            self.copy(a, line, &mut out);
            if a.opens() {
                let owner = self.roles.bodies.get(&a.lo);
                let base = owner.and_then(|o| owners.get(o)).copied().unwrap_or(line);
                st.push(Frame {
                    block: is_block_brace(a, &self.roles),
                    base,
                    content: base + 1,
                    elem_line: base,
                });
            }
            prev_closure_bar = bar;
        }
        if !out.is_empty() {
            out.push(b'\n');
        }
        out
    }

    fn bar(&self, a: &Atom, closure_end: &mut bool) -> Bar {
        if self.roles.closures.contains(&a.lo) && a.is(Punct::Pipe) {
            *closure_end = true;
            Bar::Open
        } else if a.is(Punct::Pipe) && *closure_end {
            *closure_end = false;
            Bar::Close
        } else {
            Bar::None
        }
    }

    /// `i` より前で最後の、コメントでないもの。
    fn before(&self, i: usize) -> Option<&Atom> {
        self.atoms[..i].iter().rev().find(|a| !a.is_comment())
    }

    /// 項目・要素の始まりか。
    fn starts_elem(&self, i: usize, block: bool) -> bool {
        let a = &self.atoms[i];
        if a.is_comment() || a.closes() {
            return false;
        }
        if block {
            return self.roles.item_lo.contains(&a.lo);
        }
        self.roles.clauses.contains(&a.lo)
            || self
                .before(i)
                .is_some_and(|p| p.opens() || p.is(Punct::Comma) || p.is(Punct::Semi))
    }

    /// 行頭に来た `i` の字下げの段。
    fn indent(
        &self,
        i: usize,
        f: &Frame,
        starts: bool,
        last_base: usize,
        owners: &BTreeMap<u32, usize>,
    ) -> usize {
        let a = &self.atoms[i];
        if a.closes() {
            return f.base;
        }
        if starts {
            return f.content;
        }
        // コメントは、次に来るものにそろえる
        let next = self.atoms[i..].iter().find(|a| !a.is_comment());
        if let Some(n) = next {
            if n.kw() == Some(Keyword::Else) {
                return last_base;
            }
            if let Some(o) = self.roles.bodies.get(&n.lo)
                && let Some(&l) = owners.get(o)
            {
                return l;
            }
        }
        if a.is_comment() {
            f.content
        } else {
            f.elem_line + 1
        }
    }

    /// 行末のコメントの前の空白。元の幅のまま残し、無ければ 1 つにする。
    fn comment_gap(&self, p: &Atom, a: &Atom) -> &[u8] {
        let gap = &self.src[p.hi as usize..a.lo as usize];
        if !gap.is_empty() && gap.iter().all(|b| matches!(b, b' ' | b'\t')) {
            gap
        } else {
            b" "
        }
    }

    /// 同じ行に並ぶ `i - 1` と `i` の間に空白を入れるか（5.2 の表）。
    fn space(&self, i: usize, pbar: Bar, abar: Bar) -> bool {
        use Punct::*;
        let (p, a) = (&self.atoms[i - 1], &self.atoms[i]);
        if p.is_comment() {
            return !(a.is(Comma) || a.is(Semi));
        }
        let int = |x: &Atom| matches!(x.kind, Kind::Tok(TokenKind::Int(_)));
        if a.is(Dot) && int(p) && self.atoms.get(i + 1).is_some_and(int) {
            // `1 .0` を詰めると小数になる。`a.1.0` は詰めてよい
            return !(i >= 2 && self.atoms[i - 2].is(Dot));
        }
        if p.is(LBrace) || a.is(RBrace) {
            return !(p.is(LBrace) && a.is(RBrace));
        }
        let tight_after = [LParen, LBracket, Dot, ColonColon, DotDot, DotDotEq, At];
        let tight_before = [
            RParen, RBracket, Comma, Semi, Colon, Dot, ColonColon, DotDot, DotDotEq,
        ];
        if tight_after.iter().any(|&x| p.is(x))
            || tight_before.iter().any(|&x| a.is(x))
            || p.kind == Kind::AngleOpen
            || matches!(a.kind, Kind::AngleOpen | Kind::AngleClose)
            || pbar == Bar::Open
            || abar == Bar::Close
            || self.roles.prefix.contains(&p.lo)
        {
            return false;
        }
        if a.is(LParen) || a.is(LBracket) {
            // 呼び出しと添字
            return !self.is_operand_end(i - 1);
        }
        true
    }

    /// 後ろの `(`・`[` が呼び出し・添字になるものか。
    fn is_operand_end(&self, i: usize) -> bool {
        let a = &self.atoms[i];
        match a.kind {
            Kind::AngleClose | Kind::Raw => true,
            Kind::Tok(TokenKind::Ident(_)) => true,
            Kind::Tok(TokenKind::Kw(k)) => {
                use Keyword::*;
                k.is_type_name()
                    || matches!(k, SelfKw | Memo | Testcases | True | False)
                    // `s.in(1)` のような、予約語と同じ綴りのメソッド
                    || (i > 0 && self.atoms[i - 1].is(Punct::Dot))
            }
            Kind::Tok(
                TokenKind::Int(_) | TokenKind::Float(_) | TokenKind::Char(_) | TokenKind::Str(_),
            ) => true,
            _ if a.is(Punct::RParen) || a.is(Punct::RBracket) => true,
            // 演算子の名前（`fn +(self, o)`）
            Kind::Tok(TokenKind::Punct(_)) => i > 0 && self.atoms[i - 1].kw() == Some(Keyword::Fn),
            _ => false,
        }
    }

    /// 本文の範囲を写す。`Raw` と複数行のコメントは行末の空白を消し、`Raw` は続きの行を
    /// 1 行目と同じだけずらす。文字列の中の行には触れない。
    fn copy(&self, a: &Atom, line: usize, out: &mut Vec<u8>) {
        let text = &self.src[a.lo as usize..a.hi as usize];
        if matches!(a.kind, Kind::Tok(_)) || (a.kind == Kind::Raw && !text.contains(&b'\n')) {
            out.extend_from_slice(text);
            return;
        }
        let fixed = if a.kind == Kind::Raw {
            fixed_lines(text)
        } else {
            BTreeSet::new()
        };
        let line_lo = self.src[..a.lo as usize]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |p| p + 1);
        // 行の頭が前の複数行のコメントの中なら、その行の字下げは分からないのでずらさない
        let i = self.atoms.partition_point(|x| (x.lo as usize) < line_lo);
        let delta = if i > 0 && self.atoms[i - 1].hi as usize > line_lo {
            0
        } else {
            (line * 4) as isize - width(&self.src[line_lo..]).0 as isize
        };
        let lines: Vec<&[u8]> = text.split(|&b| b == b'\n').collect();
        for (k, l) in lines.iter().enumerate() {
            // `fixed` は「この行の頭が文字列・ブロックコメントの中」
            let mut l: &[u8] = l;
            if k > 0 {
                out.push(b'\n');
                if a.kind == Kind::Raw && !fixed.contains(&(k, true)) {
                    let (w, n) = width(l);
                    l = &l[n..];
                    if !l.is_empty() {
                        let w = (w as isize + delta).max(0) as usize;
                        out.extend(std::iter::repeat_n(b' ', w));
                    }
                }
            }
            if !fixed.contains(&(k + 1, false)) {
                l = l.trim_ascii_end();
            }
            out.extend_from_slice(l);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Bar {
    None,
    Open,
    Close,
}

/// 行頭の空白の幅（タブは 4）とバイト数。
fn width(l: &[u8]) -> (usize, usize) {
    let n = l.iter().take_while(|b| matches!(b, b' ' | b'\t')).count();
    let w = l[..n].iter().map(|&b| if b == b'\t' { 4 } else { 1 });
    (w.sum(), n)
}

/// `Raw` の中で触れてはいけない行。`(k, true)` は行 `k` の頭が文字列かブロックコメントの中、
/// `(k, false)` は行 `k` の直前の改行が文字列の中。
fn fixed_lines(text: &[u8]) -> BTreeSet<(usize, bool)> {
    let (mut interner, mut strs) = (new_interner(), StrTable::new());
    let mut sink = DiagnosticSink::new();
    let (tokens, comments) = crate::lex_with_comments(text, &mut interner, &mut strs, &mut sink);
    let line_of = |p: u32| text[..p as usize].iter().filter(|&&b| b == b'\n').count();
    let mut out = BTreeSet::new();
    let strings = tokens
        .iter()
        .filter(|t| matches!(t.kind, TokenKind::Str(_) | TokenKind::FStrText(_)))
        .map(|t| (t.span, true));
    for (s, is_str) in strings.chain(comments.iter().map(|&c| (c, false))) {
        for k in line_of(s.lo) + 1..=line_of(s.hi) {
            out.insert((k, true));
            if is_str {
                out.insert((k, false));
            }
        }
    }
    out
}

/// 比べるためのコメントの中身（行末の空白を除く）。
fn comment_texts(src: &[u8], comments: &[Span]) -> Vec<Vec<u8>> {
    comments
        .iter()
        .map(|c| {
            let mut v = Vec::new();
            for l in src[c.lo as usize..c.hi as usize].split(|&b| b == b'\n') {
                v.extend_from_slice(l.trim_ascii_end());
                v.push(b'\n');
            }
            v
        })
        .collect()
}
