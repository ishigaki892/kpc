//! リクエストの振り分け。どのリクエストもスナップショット 1 つから答える（LSP 7 章）。

use crate::analysis::Snapshot;
use crate::syntax;
use lsp_types as lt;
use serde_json::Value;

/// `initialize` で受け取ったクライアントの能力のうち、応答の形を変えるもの。
#[derive(Clone, Copy, Debug, Default)]
pub struct ClientCaps {
    /// セマンティックトークンの `multilineTokenSupport`。
    pub multiline_tokens: bool,
}

impl ClientCaps {
    pub fn from_init(init: &lt::InitializeParams) -> ClientCaps {
        let multiline_tokens = init
            .capabilities
            .text_document
            .as_ref()
            .and_then(|t| t.semantic_tokens.as_ref())
            .and_then(|s| s.multiline_token_support)
            .unwrap_or(false);
        ClientCaps { multiline_tokens }
    }
}

/// サーバーの能力のうち、リクエストの機能の部分。
pub fn capabilities(caps: &mut lt::ServerCapabilities) {
    caps.document_symbol_provider = Some(lt::OneOf::Left(true));
    caps.folding_range_provider = Some(lt::FoldingRangeProviderCapability::Simple(true));
    caps.selection_range_provider = Some(lt::SelectionRangeProviderCapability::Simple(true));
    caps.semantic_tokens_provider = Some(
        lt::SemanticTokensServerCapabilities::SemanticTokensOptions(lt::SemanticTokensOptions {
            work_done_progress_options: Default::default(),
            legend: syntax::legend(),
            range: None,
            full: Some(lt::SemanticTokensFullOptions::Bool(true)),
        }),
    );
}

/// このサーバーが答えるリクエストか。
pub fn known(method: &str) -> bool {
    matches!(
        method,
        "textDocument/documentSymbol"
            | "textDocument/foldingRange"
            | "textDocument/selectionRange"
            | "textDocument/semanticTokens/full"
    )
}

/// リクエストの対象の文書の URI。
pub fn doc_uri(params: &Value) -> Option<String> {
    params["textDocument"]["uri"].as_str().map(str::to_string)
}

/// リクエストの失敗（LSP のエラーコードとメッセージ）。
pub type Failure = (i32, String);

fn parse<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, Failure> {
    serde_json::from_value(params).map_err(|e| {
        (
            lsp_server::ErrorCode::InvalidParams as i32,
            format!("引数が読めない: {e}"),
        )
    })
}

fn json<T: serde::Serialize>(v: T) -> Result<Value, Failure> {
    Ok(serde_json::to_value(v).expect("応答を JSON にできない"))
}

/// リクエストに答える。`snap` はリクエストを受けた版のスナップショット。
pub fn answer(
    method: &str,
    params: Value,
    snap: &Snapshot,
    caps: ClientCaps,
) -> Result<Value, Failure> {
    match method {
        "textDocument/documentSymbol" => json(syntax::document_symbols(snap)),
        "textDocument/foldingRange" => json(syntax::folding_ranges(snap)),
        "textDocument/selectionRange" => {
            let p: lt::SelectionRangeParams = parse(params)?;
            json(syntax::selection_ranges(snap, &p.positions))
        }
        "textDocument/semanticTokens/full" => json(syntax::semantic_tokens(
            snap,
            caps.multiline_tokens,
            &|_| None,
        )),
        _ => Err((
            lsp_server::ErrorCode::MethodNotFound as i32,
            format!("知らないリクエスト: {method}"),
        )),
    }
}
