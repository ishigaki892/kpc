//! 1 回の解析とスナップショット（LSP 4.2）、診断の写し（LSP 7.1）。

use crate::line_index::{Encoding, LineIndex};
use kpc_base::{Code, Diagnostic, DiagnosticSink, Interner, Severity, Stage, StrTable};
use kpc_sema::{Front, Reached};
use lsp_types as lt;

/// 版ごとの解析の結果。作った後は書き換えない。
pub struct Snapshot {
    pub version: i32,
    pub index: LineIndex,
    pub interner: Interner,
    pub strs: StrTable,
    pub front: Front,
    /// `kpc build` と同じ順番（位置の順）の診断。
    pub diags: Vec<Diagnostic>,
    /// 索引（6.1〜6.3）。HIR の無い版では None。
    pub names: Option<crate::index::Index>,
}

impl Snapshot {
    pub fn reached(&self) -> Reached {
        self.front.reached
    }
}

/// `kpc build` と同じ順で段階を通す（止める地点も同じ）。
pub fn analyze(text: &[u8], version: i32, enc: Encoding) -> Snapshot {
    analyze_probe(text, version, enc, None).0
}

/// 探り付きの解析（補完。LSP 7.9・8 章）。`probe` の位置の識別子で見えていた名前も返す。
pub fn analyze_probe(
    text: &[u8],
    version: i32,
    enc: Encoding,
    probe: Option<u32>,
) -> (Snapshot, Option<Vec<kpc_sema::resolve::Visible>>) {
    let mut interner = kpc_syntax::new_interner();
    let mut strs = StrTable::new();
    let mut sink = DiagnosticSink::new();
    let (front, visible) = kpc_sema::front_probe(text, &mut interner, &mut strs, &mut sink, probe);
    let mut snap = Snapshot {
        version,
        index: LineIndex::new(text, enc),
        interner,
        strs,
        front,
        diags: sink.into_sorted(),
        names: None,
    };
    snap.names = crate::index::build(&snap);
    (snap, visible)
}

/// 呼ばれない関数の警告（エディタで薄く見せる）。
const UNCALLED: Code = Code::new(Stage::T, 1001);
const UNUSED_VAR: Code = Code::new(Stage::S, 1002);

/// 診断を LSP の `Diagnostic` に写す。直し方と注はメッセージの後ろに行を足して書く。
pub fn to_lsp(d: &Diagnostic, index: &LineIndex, uri: &lt::Uri) -> lt::Diagnostic {
    let mut message = d.message.clone();
    for h in &d.help {
        message.push_str("\n直し方: ");
        message.push_str(h);
    }
    for n in &d.notes {
        message.push_str("\n注: ");
        message.push_str(n);
    }
    let related: Vec<lt::DiagnosticRelatedInformation> = d
        .labels
        .iter()
        .filter(|l| !l.context_only)
        .map(|l| lt::DiagnosticRelatedInformation {
            location: lt::Location {
                uri: uri.clone(),
                range: index.range(l.span),
            },
            message: if l.message.is_empty() {
                "ここ".to_string()
            } else {
                l.message.clone()
            },
        })
        .collect();
    lt::Diagnostic {
        range: index.range(d.span),
        severity: Some(match d.severity {
            Severity::Error => lt::DiagnosticSeverity::ERROR,
            Severity::Warning => lt::DiagnosticSeverity::WARNING,
        }),
        code: Some(lt::NumberOrString::String(d.code.to_string())),
        code_description: None,
        source: Some("kpc".to_string()),
        message,
        related_information: if related.is_empty() {
            None
        } else {
            Some(related)
        },
        tags: if d.code == UNCALLED || d.code == UNUSED_VAR {
            Some(vec![lt::DiagnosticTag::UNNECESSARY])
        } else {
            None
        },
        data: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri() -> lt::Uri {
        "file:///w/main.kp".parse().unwrap()
    }

    #[test]
    fn stops_like_build() {
        // 構文エラーがあれば名前解決に進まない
        let s = analyze(b"x = (1\ny = z\n", 1, Encoding::Utf16);
        assert_eq!(s.reached(), Reached::Parsed);
        assert!(
            s.diags
                .iter()
                .all(|d| d.code.stage == Stage::P || d.code.stage == Stage::L)
        );
        // 名前解決のエラーなら型推論に進まない
        let s = analyze(b"print(z)\n", 1, Encoding::Utf16);
        assert_eq!(s.reached(), Reached::Resolved);
        assert_eq!(s.diags[0].code.to_string(), "R0001");
        let s = analyze(b"x = 1\nprint(x)\n", 1, Encoding::Utf16);
        assert_eq!(s.reached(), Reached::Checked);
        assert!(s.diags.is_empty());
    }

    #[test]
    fn diag_shape() {
        let s = analyze(b"fn f(x) { x }\nprint(1)\n", 1, Encoding::Utf16);
        let d = s.diags.iter().find(|d| d.code == UNCALLED).expect("T1001");
        let l = to_lsp(d, &s.index, &uri());
        assert_eq!(l.code, Some(lt::NumberOrString::String("T1001".into())));
        assert_eq!(l.severity, Some(lt::DiagnosticSeverity::WARNING));
        assert_eq!(l.tags, Some(vec![lt::DiagnosticTag::UNNECESSARY]));
        assert_eq!(l.source.as_deref(), Some("kpc"));
        let s = analyze(b"x: int = 0.5\n", 1, Encoding::Utf16);
        let l = to_lsp(&s.diags[0], &s.index, &uri());
        assert_eq!(l.range.start, lt::Position::new(0, 9));
        assert_eq!(l.severity, Some(lt::DiagnosticSeverity::ERROR));
    }
}
