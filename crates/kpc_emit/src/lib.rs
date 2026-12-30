//! 文字列化（C++出力 9 章）。C++ IR を 12 段の順に書き出す。名前も型も決め直さない。
//!
//! どちらのモードも 1 行に詰めず、文は 1 行に 1 つ、字下げは空白 4 つ、`{` は行末（9.4）。
//! 先頭に変換器の情報・免責事項・元のコードをコメントで書く（0 段目）。デバッグ用だけ
//! `#line` を入れ、元の行の数え上げとずれたときだけ入れ直す（9.3）。

mod runtime;

use kpc_base::SourceFile;
use kpc_lower::ir::*;

/// 変換器の版（先頭コメントに書く）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// 公開先。先頭コメントに版のタグと並べて書く（9.4）。
pub const REPOSITORY: &str = "https://github.com/ishigaki892/kpc";

pub struct EmitOptions {
    /// `#line` と実行時エラーに書く元のファイル名。
    pub src_name: String,
    /// 出力のファイル名（ランタイムの行を指す `#line` に書く）。
    pub out_name: String,
    /// デバッグ用で `#line` を入れるか（`--no-line` で外す）。
    pub line_directives: bool,
    /// 行ごとの実行回数を数えるコードを入れるか（`kpc build --profile`。提出用の C++ が元）。
    pub profile: bool,
    /// `watch` の値を記録するコードを入れるか（`kpc build --trace`。デバッグ用の C++ が元）。
    pub trace: bool,
}

pub struct Emitted {
    pub cpp: String,
    /// デバッグ用だけ：lldb と gdb の設定（9.5）。
    pub lldbinit: Option<String>,
    pub gdbinit: Option<String>,
}

pub fn emit(prog: &CppProgram, src: &SourceFile, opts: &EmitOptions) -> Emitted {
    let mut w = Writer {
        out: Vec::new(),
        indent: 0,
        user_line: None,
        lines_on: prog.mode == Mode::Debug && opts.line_directives,
        src,
        opts,
        mode: prog.mode,
        prof: Vec::new(),
        prof_at: 0,
        prof_loops: 0,
        scans: Vec::new(),
    };
    w.header();
    // 1 段目
    w.line("#include <bits/stdc++.h>".into());
    if prog.acl {
        w.line("#include <atcoder/all>".into());
    }
    if prog.pbds {
        // pb_ds のデバッグ用の検査は、キーを `<<` で書けないとコンパイルできず、操作のたびに
        // 木とリストの全体を何重にもなめて終わらなくなるので、include の間だけ外す。
        const OFF: [&str; 3] = [
            "_GLIBCXX_DEBUG_ASSERT",
            "_GLIBCXX_DEBUG_PEDASSERT",
            "_GLIBCXX_DEBUG_ONLY",
        ];
        let debug = prog.mode == Mode::Debug;
        if debug {
            w.line("#pragma push_macro(\"_GLIBCXX_DEBUG\")".into());
            w.line("#undef _GLIBCXX_DEBUG".into());
            for m in OFF {
                w.line(format!("#pragma push_macro(\"{m}\")"));
                w.line(format!("#undef {m}"));
                w.line(format!("#define {m}(x)"));
            }
        }
        w.line("#include <ext/pb_ds/assoc_container.hpp>".into());
        w.line("#include <ext/pb_ds/tree_policy.hpp>".into());
        if debug {
            for m in OFF {
                w.line(format!("#pragma pop_macro(\"{m}\")"));
            }
            w.line("#pragma pop_macro(\"_GLIBCXX_DEBUG\")".into());
        }
    }
    w.blank();
    // 2 段目
    for l in [
        "using i64 = long long;",
        "using u64 = unsigned long long;",
        "using i128 = __int128;",
        "using u128 = unsigned __int128;",
    ] {
        w.line(l.into());
    }
    w.line(format!(
        "constexpr int kp_prec = {};",
        prog.settings.precision
    ));
    w.line(format!(
        "constexpr const char* kp_src_name = {};",
        c_string_literal(opts.src_name.as_bytes())
    ));
    w.line(format!(
        "constexpr const char* kp_yes_str = {};",
        c_string_literal(&prog.settings.yes)
    ));
    w.line(format!(
        "constexpr const char* kp_no_str = {};",
        c_string_literal(&prog.settings.no)
    ));
    w.line(format!(
        "constexpr long long kp_seed = {};",
        match prog.settings.seed {
            Some(v) => format!("{}LL", v as i64 & i64::MAX),
            None => "-1LL".into(),
        }
    ));
    w.blank();
    // 3 段目：ランタイム断片
    for r in &prog.runtime {
        let (both, dbg) = runtime::fragment(*r);
        for l in both.lines() {
            w.line(l.to_string());
        }
        if prog.mode == Mode::Debug {
            for l in dbg.lines() {
                w.line(l.to_string());
            }
        }
    }
    if opts.trace {
        for l in include_str!("../runtime/trace.cpp").lines() {
            w.line(l.to_string());
        }
    }
    if opts.profile {
        for l in include_str!("../runtime/prof.cpp").lines() {
            w.line(l.to_string());
        }
    }
    w.blank();
    // 4 段目：構造体と列挙型とクロージャの前方宣言
    if !prog.enums.is_empty() || !prog.structs.is_empty() || !prog.closures.is_empty() {
        for e in &prog.enums {
            w.line(format!("enum class {} : int;", e.name));
        }
        for st in &prog.structs {
            w.line(format!("struct {};", st.name));
        }
        for c in &prog.closures {
            w.line(format!("struct {};", c.name));
        }
        w.blank();
    }
    // 5 段目：比較・ハッシュの関数オブジェクト
    let functors: Vec<&GenHelper> = prog.helpers.iter().filter(|h| h.functor).collect();
    if !functors.is_empty() {
        for h in &functors {
            for l in h.decl.lines() {
                w.line(l.to_string());
            }
        }
        w.blank();
    }
    // 6 段目：列挙型と構造体の定義（フィールドだけ）
    for e in &prog.enums {
        w.line(format!("enum class {} : int {{", e.name));
        for v in &e.variants {
            w.line(format!("    {v},"));
        }
        w.line("};".to_string());
        w.blank();
    }
    for st in &prog.structs {
        w.line(format!("struct {} {{", st.name));
        for (t, n) in &st.fields {
            w.line(format!("    {} {n}{{}};", ctype(t)));
        }
        w.line("};".to_string());
        w.blank();
    }
    // 7 段目：ACL の切り出した関数の前方宣言とセグ木の別名
    for a in &prog.acls {
        for f in &a.funcs {
            w.line(format!("{};", signature(f)));
        }
        w.line(format!("using {} = {};", a.alias.0, a.alias.1));
        w.blank();
    }
    // 8 段目：クロージャの構造体（ポインタのメンバーと operator() の宣言）
    for c in &prog.closures {
        w.line(format!("struct {} {{", c.name));
        for (t, n) in &c.members {
            w.line(format!("    {} {n} = nullptr;", ctype(t)));
        }
        if prog.mode == Mode::Debug {
            w.line("    bool kp_init = false;".into());
        }
        let op = CFunc {
            name: "operator()".into(),
            ..c.op.clone()
        };
        w.line(format!("    {} const;", signature(&op)));
        w.line("};".into());
        w.blank();
    }
    // 9 段目：定数（定義順）とグローバル変数
    if !prog.consts.is_empty() {
        for c in &prog.consts {
            match &c.init {
                Some(v) => {
                    let kw = if c.constexpr { "constexpr" } else { "const" };
                    let v = w.expr(v, 0);
                    w.line(format!("{kw} {} {} = {v};", ctype(&c.ty), c.name));
                }
                None => w.line(format!("{} {}{{}};", ctype(&c.ty), c.name)),
            }
        }
        w.blank();
    }
    if !prog.globals.is_empty() {
        for g in &prog.globals {
            w.line(format!("{} {}{{}};", ctype(&g.ty), g.name));
        }
        w.blank();
    }
    // 10 段目：関数の前方宣言（型ごとの補助関数を含む）
    let fns: Vec<&GenHelper> = prog.helpers.iter().filter(|h| !h.functor).collect();
    if !prog.funcs.is_empty() || !fns.is_empty() {
        for h in &fns {
            w.line(h.decl.clone());
        }
        for f in &prog.funcs {
            w.line(format!("{};", signature(f)));
        }
        w.blank();
    }
    // 11 段目：型ごとの補助関数の本体
    for h in &prog.helpers {
        for l in h.debug_def.as_ref().unwrap_or(&h.def).lines() {
            w.line(l.to_string());
        }
        w.blank();
    }
    // 11 段目：本体
    for f in &prog.funcs {
        w.at_source(f.span);
        w.line(format!("{} {{", signature(f)));
        w.fn_body(f.span, &f.body);
        w.line("}".into());
        w.at_output();
        w.blank();
    }
    for f in prog.acls.iter().flat_map(|a| &a.funcs) {
        w.at_source(f.span);
        w.line(format!("{} {{", signature(f)));
        w.fn_body(f.span, &f.body);
        w.line("}".into());
        w.at_output();
        w.blank();
    }
    for c in &prog.closures {
        w.at_source(c.op.span);
        w.line(format!("{} const {{", signature(&c.op)));
        w.fn_body(c.op.span, &c.op.body);
        w.line("}".into());
        w.at_output();
        w.blank();
    }
    w.prof_loops = 0;
    // 12 段目：main。@stack があれば最上位の文を kp_main_body() に出す（9.1）
    w.at_output();
    if prog.settings.stack.is_some() {
        w.line("static void kp_main_body() {".into());
        w.indent += 1;
        w.stmts(&prog.main);
        w.indent -= 1;
        w.at_output();
        w.line("}".into());
        w.blank();
    }
    if prog.is_gen {
        w.line("int main(int argc, char** argv) {".into());
        w.indent += 1;
        if prog.runtime.contains(&kpc_lower::ir::RuntimeId::Rng) {
            w.line("if (argc > 1) {".into());
            w.line("    kp_seed_arg = std::atoll(argv[1]);".into());
            w.line("}".into());
        } else {
            w.line("(void)argc;".into());
            w.line("(void)argv;".into());
        }
    } else {
        w.line("int main() {".into());
        w.indent += 1;
    }
    if opts.trace {
        w.line("kp_trace_start();".into());
    }
    w.line("std::ios::sync_with_stdio(false);".into());
    w.line("std::cin.tie(nullptr);".into());
    w.line("std::cout << std::fixed << std::setprecision(kp_prec);".into());
    match prog.settings.stack {
        Some(mib) => w.line(format!("kp_run_with_stack({mib}LL, kp_main_body);")),
        None => w.stmts(&prog.main),
    }
    w.at_output();
    if opts.trace {
        w.line("kp_trace_finish();".into());
    }
    w.line("return 0;".into());
    w.indent -= 1;
    w.line("}".into());
    if opts.profile {
        w.profile_tables();
    }

    let (lldb, gdb) = if prog.mode == Mode::Debug {
        debugger_settings(prog)
    } else {
        (None, None)
    };
    Emitted {
        cpp: w.out.join("\n") + "\n",
        lldbinit: lldb,
        gdbinit: gdb,
    }
}

/// `#line` を外した版（g++ が通らなかったときに残す。9.3）。
pub fn strip_line_directives(cpp: &str) -> String {
    let mut s: String = cpp
        .lines()
        .filter(|l| !l.starts_with("#line "))
        .collect::<Vec<_>>()
        .join("\n");
    s.push('\n');
    s
}

/// 回数を数える場所の種類。元の位置と合わせて 1 つの場所を表す。
#[derive(Clone, Copy, PartialEq)]
enum Counted {
    Call,
    Stmt,
    /// 関数の中で何番目のループか（1 つの文が 2 重のループになることがある）
    Loop(u32),
}

struct Writer<'a> {
    out: Vec<String>,
    indent: usize,
    /// 今書いている行が指す元の行（None なら出力の行を指している）。
    user_line: Option<usize>,
    lines_on: bool,
    src: &'a SourceFile,
    opts: &'a EmitOptions,
    mode: Mode,
    /// 回数を数える場所（`opts.profile` のときだけ）。同じ関数の別インスタンスの同じ場所は
    /// 1 つの番号にまとめて合計する。
    prof: Vec<(u32, Counted)>,
    /// 今の文の元の位置。
    prof_at: u32,
    /// 今の関数で出したループの数。
    prof_loops: u32,
    /// 要素をなめる組み込み（`a.insert(…)`・`x in a` など）を呼ぶ場所：元の位置と、操作の名前。
    scans: Vec<(u32, &'static str)>,
}

impl Writer<'_> {
    /// C++ の 1 行を書く。元の行を指しているときは、1 行ごとに `#line` を入れる
    /// （g++ は `#line` の後を 1 行ずつ数えるので、入れないと次の元の行を指してしまう。9.3）。
    fn line(&mut self, text: String) {
        if let Some(l) = self.user_line {
            self.out.push(format!(
                "#line {l} {}",
                c_string_literal(self.opts.src_name.as_bytes())
            ));
        }
        let s = if text.is_empty() {
            String::new()
        } else {
            "    ".repeat(self.indent) + &text
        };
        self.out.push(s);
    }

    fn blank(&mut self) {
        self.line(String::new());
    }

    /// 元の位置の行を書く前に呼ぶ。この後の行は、次に呼ぶまで同じ元の行を指す。
    fn at_source(&mut self, span: kpc_base::Span) {
        if self.lines_on {
            self.user_line = Some(self.src.line_col(span.lo).line as usize);
        }
    }

    /// 字下げした中身。書き終えたら、元の行を囲む文の行に戻す（閉じ括弧が中の文の行を指さないように）。
    fn nested(&mut self, body: &[CStmt]) {
        let at = self.user_line;
        self.indent += 1;
        self.stmts(body);
        self.indent -= 1;
        if at.is_some() {
            self.user_line = at;
        }
    }

    /// 利用者のコードに対応しない行の前に呼ぶ。出力の実際の行に戻す。
    fn at_output(&mut self) {
        if !self.lines_on || self.user_line.is_none() {
            return;
        }
        let next = self.out.len() + 2;
        self.out.push(format!(
            "#line {next} {}",
            c_string_literal(self.opts.out_name.as_bytes())
        ));
        self.user_line = None;
    }

    /// 関数の本体。呼ばれた回数を、定義の書いてある行で数える。
    fn fn_body(&mut self, span: kpc_base::Span, body: &[CStmt]) {
        self.indent += 1;
        self.prof_at = span.lo;
        self.prof_loops = 0;
        self.count(Counted::Call);
        if self.opts.trace {
            self.line("kp_trace_frame kp_tf;".into());
        }
        self.stmts(body);
        self.indent -= 1;
    }

    /// 今の位置に来た回数を数える（`opts.profile` のときだけ）。
    fn count(&mut self, kind: Counted) {
        if !self.opts.profile {
            return;
        }
        let key = (self.prof_at, kind);
        let i = self.prof.iter().position(|k| *k == key);
        let i = i.unwrap_or_else(|| {
            self.prof.push(key);
            self.prof.len() - 1
        });
        self.line(format!("kp_prof_hit({i});"));
    }

    /// ループの本体。1 周ごとにループの書いてある行も数える（内包表記などの 1 行のループも重さが見える）。
    fn loop_body(&mut self, body: &[CStmt]) {
        let at = self.prof_at;
        self.prof_loops += 1;
        self.indent += 1;
        self.count(Counted::Loop(self.prof_loops));
        self.indent -= 1;
        self.nested(body);
        self.prof_at = at;
    }

    /// 要素をなめる操作の番号。
    fn scan_site(&mut self, op: &'static str) -> usize {
        let key = (self.prof_at, op);
        let i = self.scans.iter().position(|k| *k == key);
        i.unwrap_or_else(|| {
            self.scans.push(key);
            self.scans.len() - 1
        })
    }

    /// 計測用で、1 回の呼び出しが触る要素の数を足す形にした呼び出し（可視化 2.5）。対象でなければ None。
    fn scan_call(&mut self, f: &str, targs: &str, args: &[CExpr]) -> Option<String> {
        let op = match f {
            "std::ranges::contains" | "kp_contains_eq" => "in",
            "kp_vec_index" | "kp_vec_index_or" | "kp_str_index" | "kp_str_index_or" => "index",
            "kp_vec_insert" => "insert",
            "kp_vec_remove_at" => "remove_at",
            "kp_vec_count" | "kp_str_count" => "count",
            "kp_sum_coll" => "sum",
            "kp_max_vec" | "kp_max_by" => "max",
            "kp_min_vec" | "kp_min_by" => "min",
            "kp_argmax" => "argmax",
            "kp_argmin" => "argmin",
            "std::sort" | "std::stable_sort" => "sort",
            "std::reverse" => "rev",
            "kp_sorted" | "kp_stable_sorted" => "sorted",
            "kp_reversed" => "reversed",
            "kp_slice_vec" | "kp_slice_vec_incl" | "kp_slice_str" | "kp_slice_str_incl" => "slice",
            "kp_vec_concat" => "+",
            _ => return None,
        };
        let k = self.scan_site(op);
        let mut a: Vec<String> = args.iter().map(|x| self.expr(x, 1)).collect();
        let join = |a: &[String]| a.join(", ");
        Some(match op {
            "in" if f == "kp_contains_eq" => format!("kp_prof_in_eq{targs}({k}, {})", join(&a)),
            "in" => format!("kp_prof_in({k}, {})", join(&a)),
            "index" if args[0].is_pure() => {
                format!("kp_prof_found({k}, {}, {f}{targs}({}))", a[0], join(&a))
            }
            "sort" | "rev" => {
                let CExpr::MethodCall { recv, name, .. } = &args[0] else {
                    return None;
                };
                a[0] = format!("kp_prof_all({k}, {}).{name}()", self.expr(recv, 1));
                format!("{f}{targs}({})", join(&a))
            }
            "slice" | "+" | "sorted" | "reversed" => {
                format!("kp_prof_made({k}, {f}{targs}({}))", join(&a))
            }
            "insert" | "remove_at" if args[1].is_pure() => {
                a[0] = format!("kp_prof_tail({k}, {}, {})", a[0], a[1]);
                format!("{f}{targs}({})", join(&a))
            }
            _ => {
                a[0] = format!("kp_prof_all({k}, {})", a[0]);
                format!("{f}{targs}({})", join(&a))
            }
        })
    }

    /// 数える場所の表。空の配列は作れないので、1 つ余分に取る。
    fn profile_tables(&mut self) {
        let n = self.prof.len();
        let lines: Vec<String> = self
            .prof
            .iter()
            .map(|(lo, _)| self.src.line_col(*lo).line.to_string())
            .collect();
        self.blank();
        self.line(format!("u64 kp_prof_n[{}]{{}};", n + 1));
        self.line(format!(
            "const int kp_prof_line[{}] = {{{}}};",
            n + 1,
            lines.join(", ")
        ));
        self.line(format!("const int kp_prof_size = {n};"));
        let n = self.scans.len();
        let lines: Vec<String> = self
            .scans
            .iter()
            .map(|(lo, op)| format!("{{{}, \"{op}\"}}", self.src.line_col(*lo).line))
            .collect();
        self.line(format!("kp_prof_scan kp_prof_s[{}]{{}};", n + 1));
        self.line(format!(
            "const kp_prof_where kp_prof_at[{}] = {{{}}};",
            n + 1,
            lines.join(", ")
        ));
        self.line(format!("const int kp_prof_scans = {n};"));
        self.line("static kp_prof_guard kp_prof;".into());
    }

    /// 0 段目：先頭コメント（9.4）。
    fn header(&mut self) {
        let name = &self.opts.src_name;
        for l in [
            format!("// Generated by kpc v{VERSION} from {name}"),
            format!("// Source: {REPOSITORY} (tag v{VERSION})"),
            "//".into(),
            "// 免責事項: このファイルは、自作の競技プログラミング言語の変換器 kpc が".into(),
            "// 下の元コードからルールベースで機械的に生成した C++ です。変換時に".into(),
            "// 生成 AI は使っていません（変換器の開発には使用）。".into(),
            "// 読みにくくする意図はなく、元コードの文は同じ順番で".into(),
            "// C++ の文になっています。変換器とランタイムは無保証で提供されます。".into(),
            "// 元コードの行末にある \" (EOL)\" は、変換器が足した印です。".into(),
            "//".into(),
            format!("// ===== 元のコード ({name}) ====="),
        ] {
            self.line(l);
        }
        for l in source_comment_lines(self.src.text()) {
            self.line(l);
        }
        self.line("// ===== 元のコードここまで =====".into());
        self.blank();
    }

    fn stmts(&mut self, ss: &[CStmt]) {
        for s in ss {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &CStmt) {
        match s {
            CStmt::Line(span) => {
                self.at_source(*span);
                self.prof_at = span.lo;
                self.count(Counted::Stmt);
                if self.opts.trace {
                    let l = self.src.line_col(span.lo).line;
                    self.line(format!("kp_trace_step({l});"));
                }
            }
            CStmt::ElseIfAt(span) => self.at_source(*span),
            CStmt::Decl { .. } => {
                let t = self.decl_text(s);
                self.line(format!("{t};"));
            }
            CStmt::Expr(e) => {
                let t = self.expr(e, 0);
                self.line(format!("{t};"));
            }
            CStmt::If { cond, then, els } => {
                let c = self.expr(cond, 0);
                self.line(format!("if ({c}) {{"));
                self.nested(then);
                let mut els = els;
                loop {
                    match els.as_slice() {
                        [] => {
                            self.line("}".into());
                            break;
                        }
                        [
                            pos @ ..,
                            CStmt::If {
                                cond,
                                then,
                                els: e2,
                            },
                        ] if matches!(pos, [] | [CStmt::ElseIfAt(_)]) => {
                            if let [CStmt::ElseIfAt(span)] = pos {
                                self.at_source(*span);
                            }
                            let c = self.expr(cond, 0);
                            self.line(format!("}} else if ({c}) {{"));
                            self.nested(then);
                            els = e2;
                        }
                        _ => {
                            self.line("} else {".into());
                            self.nested(els);
                            self.line("}".into());
                            break;
                        }
                    }
                }
            }
            CStmt::While { cond, body } => {
                let c = self.expr(cond, 0);
                self.line(format!("while ({c}) {{"));
                self.loop_body(body);
                self.line("}".into());
            }
            CStmt::For {
                init,
                cond,
                step,
                body,
            } => {
                let i = self.decl_text(init);
                let c = self.expr(cond, 0);
                let st = self.expr(step, 0);
                self.line(format!("for ({i}; {c}; {st}) {{"));
                self.loop_body(body);
                self.line("}".into());
            }
            CStmt::RangeFor {
                ty,
                kind,
                var,
                iter,
                body,
            } => {
                let it = self.expr(iter, 0);
                let t = match kind {
                    RefKind::Value => ctype(ty),
                    RefKind::ConstRef => format!("const {}&", ctype(ty)),
                    RefKind::Ref => format!("{}&", ctype(ty)),
                };
                self.line(format!("for ({t} {var} : {it}) {{"));
                self.loop_body(body);
                self.line("}".into());
            }
            CStmt::Block(b) => {
                self.line("{".into());
                self.nested(b);
                self.line("}".into());
            }
            CStmt::DebugOnly(b) => {
                if self.mode == Mode::Debug && !b.is_empty() {
                    self.line("{".into());
                    self.nested(b);
                    self.line("}".into());
                }
            }
            CStmt::LockGuard(ps, p) => {
                if self.mode == Mode::Debug {
                    let (list, sp) = (self.addr_list(ps), Self::span_arg(p));
                    self.line(format!("kp_lock_guard kp_lg({list}, {sp});"));
                }
            }
            CStmt::LockBegin(ps, p) => {
                if self.mode == Mode::Debug {
                    let (list, sp) = (self.addr_list(ps), Self::span_arg(p));
                    self.line(format!("kp_lock_begin_c({list}, {sp});"));
                }
            }
            CStmt::DepthGuard(p) => {
                if self.mode == Mode::Debug {
                    let sp = Self::span_arg(p);
                    self.line(format!("kp_depth_guard kp_dg({sp});"));
                }
            }
            CStmt::Break => self.line("break;".into()),
            CStmt::Continue => self.line("continue;".into()),
            CStmt::Goto(l) => self.line(format!("goto {l};")),
            CStmt::Label(l) => self.line(format!("{l}:;")),
            CStmt::Return(None) => self.line("return;".into()),
            // 変数をそのまま返すと C++ が中身を移し、`watch` を外すときに空に見えるので写しを返す
            CStmt::Return(Some(CExpr::Var(n))) if self.opts.trace => {
                self.line(format!("return std::as_const({n});"));
            }
            CStmt::Return(Some(e)) => {
                let t = self.expr(e, 0);
                self.line(format!("return {t};"));
            }
            CStmt::Unreachable(p) => match self.mode {
                Mode::Debug => {
                    self.line(format!("kp_unreachable(kp_span{{{}, {}}});", p.line, p.col))
                }
                Mode::Submit => self.line("__builtin_unreachable();".into()),
            },
        }
    }

    fn decl_text(&mut self, s: &CStmt) -> String {
        match s {
            CStmt::Decl {
                ty,
                name,
                init,
                konst,
            } => {
                let k = if *konst { "const " } else { "" };
                match init {
                    Some(e) => {
                        let v = self.expr(e, 1);
                        format!("{k}{} {name} = {v}", ctype(ty))
                    }
                    None => format!("{k}{} {name}{{}}", ctype(ty)),
                }
            }
            CStmt::Expr(e) => self.expr(e, 0),
            _ => panic!("変換器のバグ: for の初期化が宣言でない"),
        }
    }

    fn span_arg(p: &Pos) -> String {
        format!("kp_span{{{}, {}}}", p.line, p.col)
    }

    /// 式を書く。`min` は周りが求める優先順位（これより低ければ括弧で囲む）。
    fn expr(&mut self, e: &CExpr, min: u8) -> String {
        let (s, p) = self.expr_p(e);
        if p < min { format!("({s})") } else { s }
    }

    /// 式と、その一番外側の演算子の優先順位（C++ の規則。大きいほど強い）。
    fn expr_p(&mut self, e: &CExpr) -> (String, u8) {
        const PRIMARY: u8 = 16;
        const UNARY: u8 = 15;
        match e {
            CExpr::Lit(l) => lit(l),
            CExpr::Var(n) => (n.clone(), PRIMARY),
            CExpr::Arg(_) => unreachable!("変換器のバグ: 検査ノードの外に Arg がある"),
            CExpr::Raw(s) => (s.clone(), PRIMARY),
            CExpr::Get(a, i) => {
                let s = self.expr(a, PRIMARY);
                (format!("std::get<{i}>({s})"), PRIMARY)
            }
            CExpr::Index(a, b) => {
                let a = self.expr(a, PRIMARY);
                let b = self.expr(b, 0);
                (format!("{a}[{b}]"), PRIMARY)
            }
            CExpr::Unary(op, a) => {
                // `- -x` が `--x` にならないよう、同じ記号が続くときは括弧で囲む。
                let mut s = self.expr(a, UNARY);
                if s.starts_with(op.chars().next().unwrap()) && !op.starts_with('!') {
                    s = format!("({s})");
                }
                (format!("{op}{s}"), UNARY)
            }
            CExpr::Cast(t, a) => {
                let s = self.expr(a, PRIMARY);
                (format!("({}){s}", ctype(t)), UNARY)
            }
            // `s = s + x`：文字列なら毎回全部を写す（数なら何もしない）
            CExpr::Binary("=", v, sum)
                if self.opts.profile
                    && matches!(&**v, CExpr::Var(_))
                    && matches!(&**sum, CExpr::Binary("+", l, _) if l == v) =>
            {
                let CExpr::Binary(_, l, r) = &**sum else {
                    unreachable!()
                };
                let k = self.scan_site("s = s +");
                let v = self.expr(l, PRIMARY);
                let r = self.child("+", r, binop_prec("+") + 1);
                (
                    format!("{v} = kp_prof_text({k}, {v}) + {r}"),
                    binop_prec("="),
                )
            }
            CExpr::Binary(op, a, b) => {
                let p = binop_prec(op);
                let (lmin, rmin) = if p == 1 { (p + 1, p) } else { (p, p + 1) };
                let la = self.child(op, a, lmin);
                let rb = self.child(op, b, rmin);
                (format!("{la} {op} {rb}"), p)
            }
            CExpr::Cond(c, a, b) => {
                let c = self.expr(c, 3);
                let a = self.expr(a, 3);
                let b = self.expr(b, 2);
                (format!("{c} ? {a} : {b}"), 2)
            }
            CExpr::Call {
                f,
                targs,
                args,
                pos,
            } => {
                let t = if targs.is_empty() {
                    String::new()
                } else {
                    let ts: Vec<String> = targs.iter().map(ctype).collect();
                    format!("<{}>", ts.join(", "))
                };
                if self.opts.profile
                    && let Some(s) = self.scan_call(f, &t, args)
                {
                    return (s, PRIMARY);
                }
                let mut a: Vec<String> = args.iter().map(|x| self.expr(x, 1)).collect();
                let name = match (pos, self.mode) {
                    (Some(p), Mode::Debug) => {
                        a.push(Self::span_arg(p));
                        format!("{f}_c")
                    }
                    _ => f.clone(),
                };
                (format!("{name}{t}({})", a.join(", ")), PRIMARY)
            }
            CExpr::MethodCall { recv, name, args } => {
                let r = self.expr(recv, PRIMARY);
                let a: Vec<String> = args.iter().map(|x| self.expr(x, 1)).collect();
                if self.opts.profile && name == "contains" && args.len() == 1 {
                    let k = self.scan_site("in");
                    return (format!("kp_prof_has({k}, {r}, {})", a[0]), PRIMARY);
                }
                (format!("{r}.{name}({})", a.join(", ")), PRIMARY)
            }
            CExpr::Init { ty, elems } => {
                let a: Vec<String> = elems.iter().map(|x| self.expr(x, 1)).collect();
                (format!("{}{{{}}}", ctype(ty), a.join(", ")), PRIMARY)
            }
            CExpr::Construct { ty, args } => {
                let a: Vec<String> = args.iter().map(|x| self.expr(x, 1)).collect();
                (format!("{}({})", ctype(ty), a.join(", ")), PRIMARY)
            }
            CExpr::Member(a, m) => {
                let s = self.expr(a, PRIMARY);
                (format!("{s}.{m}"), PRIMARY)
            }
            CExpr::ClosureNew { ty, ptrs } => {
                let mut a: Vec<String> = ptrs.iter().map(|x| self.expr(x, 1)).collect();
                if self.mode == Mode::Debug {
                    a.push("true".into());
                }
                (format!("{}{{{}}}", ctype(ty), a.join(", ")), PRIMARY)
            }
            CExpr::Invoke { callee, args } => {
                let c = self.expr(callee, PRIMARY);
                let a: Vec<String> = args.iter().map(|x| self.expr(x, 1)).collect();
                (format!("{c}({})", a.join(", ")), PRIMARY)
            }
            CExpr::Check {
                f,
                inner: _,
                args,
                pos,
            } => match self.mode {
                Mode::Debug => {
                    let mut a: Vec<String> = args.iter().map(|x| self.expr(x, 1)).collect();
                    a.push(Self::span_arg(pos));
                    (format!("{f}({})", a.join(", ")), PRIMARY)
                }
                Mode::Submit => unreachable!("変換器のバグ: 提出用に検査ノードが残っている"),
            },
        }
    }

    /// `{&a, &b}`
    fn addr_list(&mut self, ps: &[CExpr]) -> String {
        let v: Vec<String> = ps
            .iter()
            .map(|p| format!("&{}", self.expr(p, 16)))
            .collect();
        format!("{{{}}}", v.join(", "))
    }

    /// 二項演算子の子。ビット演算・シフト・論理演算の中の別の二項演算は、g++ の
    /// -Wparentheses の警告を避けるため常に括弧で囲む。
    fn child(&mut self, op: &str, c: &CExpr, min: u8) -> String {
        let strict = matches!(op, "&" | "|" | "^" | "<<" | ">>" | "&&" | "||");
        if strict
            && let CExpr::Binary(cop, ..) = c
            && *cop != op
        {
            let s = self.expr(c, 0);
            return format!("({s})");
        }
        if let CExpr::Binary(cop, ..) = c
            && is_cmp(op)
            && is_cmp(cop)
        {
            let s = self.expr(c, 0);
            return format!("({s})");
        }
        self.expr(c, min)
    }
}

fn is_cmp(op: &str) -> bool {
    matches!(op, "<" | "<=" | ">" | ">=" | "==" | "!=")
}

fn binop_prec(op: &str) -> u8 {
    match op {
        "*" | "/" | "%" => 13,
        "+" | "-" => 12,
        "<<" | ">>" => 11,
        "<" | "<=" | ">" | ">=" => 9,
        "==" | "!=" => 8,
        "&" => 7,
        "^" => 6,
        "|" => 5,
        "&&" => 4,
        "||" => 3,
        "=" | "+=" | "-=" | "*=" | "|=" | "&=" | "^=" => 1,
        _ => panic!("変換器のバグ: 知らない演算子 {op}"),
    }
}

fn lit(l: &CLit) -> (String, u8) {
    match l {
        CLit::Int(v) if *v < 0 => (format!("{v}LL"), 15),
        CLit::Int(v) => (format!("{v}LL"), if *v < 0 { 15 } else { 16 }),
        CLit::I128 { hi, lo } => (format!("kp_i128({hi:#x}ULL, {lo:#x}ULL)"), 16),
        CLit::F64(s) => (s.clone(), if s.starts_with('-') { 15 } else { 16 }),
        CLit::F80(s) => (format!("{s}L"), if s.starts_with('-') { 15 } else { 16 }),
        CLit::Bool(b) => ((if *b { "true" } else { "false" }).into(), 16),
        CLit::Char(c) => (format!("(char){c}"), 15),
        CLit::Str(bytes) => (
            format!("std::string({}, {})", c_string_literal(bytes), bytes.len()),
            16,
        ),
        CLit::Named(n) => (n.clone(), 16),
    }
}

/// C++ の文字列リテラル（6.2）：印字できる ASCII と空白はそのまま、`"`・`\`・`?` は
/// エスケープ、それ以外のバイトは 3 桁の 8 進エスケープ。
fn c_string_literal(bytes: &[u8]) -> String {
    let mut s = String::from("\"");
    for &b in bytes {
        match b {
            b'"' => s.push_str("\\\""),
            b'\\' => s.push_str("\\\\"),
            b'?' => s.push_str("\\?"),
            0x20..=0x7e => s.push(b as char),
            _ => s.push_str(&format!("\\{b:03o}")),
        }
    }
    s.push('"');
    s
}

pub fn ctype(t: &CType) -> String {
    t.cpp()
}

fn signature(f: &CFunc) -> String {
    let ps: Vec<String> = f
        .params
        .iter()
        .map(|p| match p.kind {
            RefKind::Value => format!("{} {}", ctype(&p.ty), p.name),
            RefKind::ConstRef => format!("const {}& {}", ctype(&p.ty), p.name),
            RefKind::Ref => format!("{}& {}", ctype(&p.ty), p.name),
        })
        .collect();
    format!("{} {}({})", ctype(&f.ret), f.name, ps.join(", "))
}

/// 元のコードを 1 行ずつ `// ` 付きにする（9.4）。行末の `\r` は外し、空行は `//`、
/// 後ろの空白を除いた行末が `\` の行には ` (EOL)` を足す。
pub fn source_comment_lines(text: &[u8]) -> Vec<String> {
    let s = String::from_utf8_lossy(text);
    let mut lines: Vec<&str> = s.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
        .into_iter()
        .map(|l| {
            let l = l.strip_suffix('\r').unwrap_or(l);
            if l.is_empty() {
                "//".to_string()
            } else if l.trim_end().ends_with('\\') {
                format!("// {l} (EOL)")
            } else {
                format!("// {l}")
            }
        })
        .collect()
}

/// デバッガでステップインしない名前（9.6）：`std::`・`atcoder::` などと、この出力に出した
/// ランタイム断片と補助関数の名前。利用者のコードを含む `kp_` の関数（`kp_clos_<n>`・
/// `kp_testcases_<n>`・`kp_op_<n>`・`kp_main_body` など）は入れない。
fn debugger_settings(prog: &CppProgram) -> (Option<String>, Option<String>) {
    let mut names: Vec<String> = Vec::new();
    for r in &prog.runtime {
        let (both, dbg) = runtime::fragment(*r);
        for text in [both, dbg] {
            names.extend(fragment_names(text));
        }
    }
    names.extend(prog.helpers.iter().map(|h| h.name.clone()));
    names.sort();
    names.dedup();
    let mut pats: Vec<String> = ["std::", "__gnu_cxx::", "__gnu_pbds::", "atcoder::"]
        .iter()
        .map(|s| format!("^{s}"))
        .collect();
    // 名前の後ろは引数・型引数・メンバーの始まりか終わり（`kp_e` が `kp_eq_…` に当たらないように）。
    pats.extend(names.iter().map(|n| format!("^{n}([(<:]|$)")));
    let lldb = format!(
        "settings set target.process.thread.step-avoid-regexp ({})\n",
        pats.join("|")
    );
    let gdb: String = pats.iter().map(|p| format!("skip -rfu {p}\n")).collect();
    (Some(lldb), Some(gdb))
}

/// 断片の中で定義する名前（字下げの無い行の最初の `kp_…(` と `struct kp_…`）。
fn fragment_names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for l in text.lines() {
        if l.starts_with([' ', '/', '}', '#']) || l.starts_with("template") || l.is_empty() {
            continue;
        }
        let ident_at = |i: usize| -> String {
            l[i..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect()
        };
        if let Some(rest) = l.strip_prefix("struct ") {
            if rest.starts_with("kp_") {
                out.push(ident_at(7));
            }
            continue;
        }
        let mut from = 0;
        while let Some(k) = l[from..].find("kp_") {
            let i = from + k;
            let name = ident_at(i);
            let after = l[i + name.len()..].chars().next();
            let boundary =
                i == 0 || !l[..i].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
            if boundary && after == Some('(') {
                out.push(name);
                break;
            }
            from = i + name.len().max(1);
        }
    }
    out
}
