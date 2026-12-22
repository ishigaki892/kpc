//! テストの共通部品。
#![allow(dead_code)]

use kpc_base::{DiagnosticSink, SourceFile, StrTable};
use kpc_syntax::ast::{Ast, NodeId};
use kpc_syntax::sexpr::SexprPrinter;
use kpc_syntax::visit::{self, Visitor};
use kpc_syntax::{new_interner, parse_source};

pub struct Parsed {
    pub sexpr: String,
    /// `コード@行:列` の一覧（位置の順）。
    pub diags: Vec<String>,
    /// 表示した診断の全文。
    pub rendered: String,
    pub truncated: bool,
}

impl Parsed {
    pub fn lines(&self) -> Vec<&str> {
        self.sexpr.lines().collect()
    }
}

/// NodeId が一意で `0..node_count` に収まり、位置の表の大きさが `node_count` と等しいこと（11.1）。
pub fn check_node_ids(ast: &Ast) {
    struct Collect {
        seen: Vec<bool>,
        dup: Option<NodeId>,
        out_of_range: Option<NodeId>,
    }
    impl Visitor for Collect {
        fn visit_id(&mut self, id: NodeId) {
            match self.seen.get_mut(id.index()) {
                Some(s) if *s => self.dup = self.dup.or(Some(id)),
                Some(s) => *s = true,
                None => self.out_of_range = self.out_of_range.or(Some(id)),
            }
        }
    }
    assert_eq!(ast.spans.len(), ast.node_count as usize);
    let mut c = Collect {
        seen: vec![false; ast.node_count as usize],
        dup: None,
        out_of_range: None,
    };
    visit::walk_ast(&mut c, ast);
    assert_eq!(c.dup, None, "NodeId が重複している");
    assert_eq!(c.out_of_range, None, "NodeId が 0..node_count の外");
}

pub fn parse_str(src: &str) -> Parsed {
    parse_bytes(src.as_bytes(), false)
}

pub fn parse_bytes(src: &[u8], strip_paren: bool) -> Parsed {
    let mut interner = new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let r = parse_source(src, &mut interner, &mut strs, &mut sink);
    check_node_ids(&r.ast);
    let p = SexprPrinter {
        interner: &interner,
        strs: &strs,
        strip_paren,
        loose_semi: false,
    };
    let sexpr = p.items(&r.ast.items);
    let file = SourceFile::new("main.kp", src.to_vec());
    let diags = sink
        .sorted()
        .iter()
        .map(|d| {
            let lc = file.line_col(d.span.lo);
            format!("{}@{}:{}", d.code, lc.line, lc.col)
        })
        .collect();
    Parsed {
        sexpr,
        diags,
        rendered: sink.render_all(&file),
        truncated: r.truncated,
    }
}

pub fn sx(src: &str, strip_paren: bool) -> String {
    parse_bytes(src.as_bytes(), strip_paren).sexpr
}
