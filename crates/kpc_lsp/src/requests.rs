//! リクエストの振り分け。どのリクエストもスナップショット 1 つから答える（LSP 7 章）。

use crate::analysis::Snapshot;
use crate::shift::View;
use crate::{commands, complete, hints, nav, rename, sighelp, syntax};
use lsp_types as lt;
use serde_json::Value;

/// `initialize` で受け取ったクライアントの能力のうち、応答の形を変えるもの。
#[derive(Clone, Copy, Debug, Default)]
pub struct ClientCaps {
    /// セマンティックトークンの `multilineTokenSupport`。
    pub multiline_tokens: bool,
    /// 補完の `snippetSupport`（関数・メソッドの候補を括弧付きで入れる。7.9）。
    pub snippets: bool,
    /// 型のインレイヒントを出すか（設定 `kpc.inlayHints.types`。既定は出す。7.11）。
    pub type_hints: bool,
    /// 暗黙の型変換のインレイヒントを出すか（設定 `kpc.inlayHints.coercions`。既定は出さない）。
    pub coercion_hints: bool,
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
        let snippets = init
            .capabilities
            .text_document
            .as_ref()
            .and_then(|t| t.completion.as_ref())
            .and_then(|c| c.completion_item.as_ref())
            .and_then(|i| i.snippet_support)
            .unwrap_or(false);
        ClientCaps {
            multiline_tokens,
            snippets,
            type_hints: true,
            coercion_hints: false,
        }
    }
}

/// サーバーの能力のうち、リクエストの機能の部分。
pub fn capabilities(caps: &mut lt::ServerCapabilities) {
    caps.document_symbol_provider = Some(lt::OneOf::Left(true));
    caps.folding_range_provider = Some(lt::FoldingRangeProviderCapability::Simple(true));
    caps.selection_range_provider = Some(lt::SelectionRangeProviderCapability::Simple(true));
    caps.document_formatting_provider = Some(lt::OneOf::Left(true));
    caps.document_range_formatting_provider = Some(lt::OneOf::Left(true));
    caps.hover_provider = Some(lt::HoverProviderCapability::Simple(true));
    caps.signature_help_provider = Some(lt::SignatureHelpOptions {
        trigger_characters: Some(vec!["(".into(), ",".into()]),
        retrigger_characters: Some(vec!["=".into()]),
        work_done_progress_options: Default::default(),
    });
    caps.inlay_hint_provider = Some(lt::OneOf::Left(true));
    caps.code_lens_provider = Some(lt::CodeLensOptions {
        resolve_provider: Some(false),
    });
    caps.execute_command_provider = Some(lt::ExecuteCommandOptions {
        commands: commands::COMMANDS.iter().map(|c| c.to_string()).collect(),
        work_done_progress_options: lt::WorkDoneProgressOptions {
            work_done_progress: Some(true),
        },
    });
    caps.rename_provider = Some(lt::OneOf::Right(lt::RenameOptions {
        prepare_provider: Some(true),
        work_done_progress_options: Default::default(),
    }));
    caps.completion_provider = Some(lt::CompletionOptions {
        trigger_characters: Some(vec![".".into(), ":".into(), "@".into()]),
        ..Default::default()
    });
    caps.definition_provider = Some(lt::OneOf::Left(true));
    caps.type_definition_provider = Some(lt::TypeDefinitionProviderCapability::Simple(true));
    caps.references_provider = Some(lt::OneOf::Left(true));
    caps.document_highlight_provider = Some(lt::OneOf::Left(true));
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
            | "textDocument/formatting"
            | "textDocument/rangeFormatting"
            | "textDocument/semanticTokens/full"
            | "textDocument/hover"
            | "textDocument/completion"
            | "textDocument/signatureHelp"
            | "textDocument/inlayHint"
            | "textDocument/codeLens"
            | "textDocument/prepareRename"
            | "textDocument/rename"
            | "textDocument/definition"
            | "textDocument/typeDefinition"
            | "textDocument/references"
            | "textDocument/documentHighlight"
    )
}

/// リクエストの対象の文書の URI。
pub fn doc_uri(params: &Value) -> Option<String> {
    params["textDocument"]["uri"].as_str().map(str::to_string)
}

/// リクエストに答えるときに見るスナップショット（4.3）。`cur` は今の版。名前解決・型推論が
/// 要る機能は、今の版で届かなければ最後に届いた版を位置をずらして使う。
pub struct Views<'a> {
    pub cur: &'a Snapshot,
    /// 名前解決まで届いた版（今の版か `last_hir`）。
    pub names: Option<View<'a>>,
    /// 型推論まで届いた版（今の版か `last_typed`）。
    pub typed: Option<View<'a>>,
}

impl<'a> Views<'a> {
    /// 今の版だけを見る（古い版が無いとき）。
    pub fn current(cur: &'a Snapshot) -> Views<'a> {
        Views {
            cur,
            names: cur.names.is_some().then(|| View::current(cur)),
            typed: cur.front.typed.is_some().then(|| View::current(cur)),
        }
    }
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

/// 名前の変更を断る（メッセージはエディタに出る）。
fn refused(msg: String) -> Failure {
    (lsp_server::ErrorCode::RequestFailed as i32, msg)
}

/// 整形器の確かめの失敗。
fn bug(m: String) -> Failure {
    refused(format!("内部エラー（変換器のバグ）: {m}"))
}

fn json<T: serde::Serialize>(v: T) -> Result<Value, Failure> {
    Ok(serde_json::to_value(v).expect("応答を JSON にできない"))
}

/// リクエストに答える。`snap` はリクエストを受けた版のスナップショット。
pub fn answer(
    method: &str,
    params: Value,
    views: &Views,
    caps: ClientCaps,
) -> Result<Value, Failure> {
    let snap = views.cur;
    match method {
        "textDocument/documentSymbol" => json(syntax::document_symbols(snap)),
        "textDocument/foldingRange" => json(syntax::folding_ranges(snap)),
        "textDocument/selectionRange" => {
            let p: lt::SelectionRangeParams = parse(params)?;
            json(syntax::selection_ranges(snap, &p.positions))
        }
        // `tabSize` などの指定は使わない（形は 1 通り）
        "textDocument/formatting" => json(crate::format::formatting(snap, None).map_err(bug)?),
        "textDocument/rangeFormatting" => {
            let p: lt::DocumentRangeFormattingParams = parse(params)?;
            json(crate::format::formatting(snap, Some(p.range)).map_err(bug)?)
        }
        "textDocument/semanticTokens/full" => {
            json(syntax::semantic_tokens(snap, caps.multiline_tokens, &|s| {
                views.names.as_ref().and_then(|v| nav::name_kind_in(v, s))
            }))
        }
        "textDocument/completion" => {
            let p: lt::CompletionParams = parse(params)?;
            json(complete::complete(
                views,
                p.text_document_position.position,
                caps.snippets,
            ))
        }
        "textDocument/prepareRename" => {
            let p: lt::TextDocumentPositionParams = parse(params)?;
            rename::prepare(snap, p.position)
                .map_err(refused)
                .and_then(json)
        }
        "textDocument/rename" => {
            let p: lt::RenameParams = parse(params)?;
            let tp = p.text_document_position;
            rename::rename(snap, &tp.text_document.uri, tp.position, &p.new_name)
                .map_err(refused)
                .and_then(json)
        }
        "textDocument/inlayHint" => {
            let p: lt::InlayHintParams = parse(params)?;
            json(hints::inlay_hints(
                views,
                p.range,
                caps.type_hints,
                caps.coercion_hints,
            ))
        }
        "textDocument/codeLens" => {
            let p: lt::CodeLensParams = parse(params)?;
            json(commands::code_lenses(snap, &p.text_document.uri))
        }
        "textDocument/signatureHelp" => {
            let p: lt::SignatureHelpParams = parse(params)?;
            json(sighelp::signature_help(
                views,
                p.text_document_position_params.position,
            ))
        }
        "textDocument/hover"
        | "textDocument/definition"
        | "textDocument/typeDefinition"
        | "textDocument/references"
        | "textDocument/documentHighlight" => {
            answer_old(method, params, views.names.as_ref(), views.typed.as_ref())
                .unwrap_or(Ok(Value::Null))
        }
        _ => Err((
            lsp_server::ErrorCode::MethodNotFound as i32,
            format!("知らないリクエスト: {method}"),
        )),
    }
}

/// 今の版のスナップショットが無くても、名前解決・型推論まで届いた版（編集の列で位置をずらす）
/// だけで答えられるリクエスト（4.4：解析の時間切れ・パニックのとき）。それ以外は None。
pub fn answer_old(
    method: &str,
    params: Value,
    names: Option<&View>,
    typed: Option<&View>,
) -> Option<Result<Value, Failure>> {
    let known = matches!(
        method,
        "textDocument/hover"
            | "textDocument/definition"
            | "textDocument/typeDefinition"
            | "textDocument/references"
            | "textDocument/documentHighlight"
    );
    if !known {
        return None;
    }
    let r = (|| match method {
        "textDocument/hover" => {
            let p: lt::HoverParams = parse(params)?;
            let pos = p.text_document_position_params.position;
            json(typed.or(names).and_then(|v| nav::hover(v, pos)))
        }
        "textDocument/definition" => {
            let p: lt::GotoDefinitionParams = parse(params)?;
            let tp = p.text_document_position_params;
            json(names.map_or(Vec::new(), |v| {
                nav::definition(v, &tp.text_document.uri, tp.position)
            }))
        }
        "textDocument/typeDefinition" => {
            let p: lt::request::GotoTypeDefinitionParams = parse(params)?;
            let tp = p.text_document_position_params;
            json(typed.map_or(Vec::new(), |v| {
                nav::type_definition(v, &tp.text_document.uri, tp.position)
            }))
        }
        "textDocument/references" => {
            let p: lt::ReferenceParams = parse(params)?;
            let tp = p.text_document_position;
            let include = p.context.include_declaration;
            json(names.map_or(Vec::new(), |v| {
                nav::references(v, &tp.text_document.uri, tp.position, include)
            }))
        }
        "textDocument/documentHighlight" => {
            let p: lt::DocumentHighlightParams = parse(params)?;
            let pos = p.text_document_position_params.position;
            json(names.map_or(Vec::new(), |v| nav::highlight(v, pos)))
        }
        _ => unreachable!(),
    })();
    Some(r)
}
