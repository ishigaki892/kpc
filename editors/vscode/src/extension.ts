// kpc の VS Code 拡張（LSP 7.14）。言語の知識は持たず、`kpc lsp` を起動して設定を渡し、
// 7.12 のコマンドの結果を開くだけ。

import * as vscode from "vscode";
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
} from "vscode-languageclient/node";

/** 読み取り専用で C++ を見せる文書の scheme。 */
const CPP_SCHEME = "kpc-cpp";

let client: LanguageClient | undefined;

/** `kpc.showCpp` の結果を、読み取り専用の仮想文書として持つ。 */
class CppDocuments implements vscode.TextDocumentContentProvider {
  private readonly texts = new Map<string, string>();
  private readonly changed = new vscode.EventEmitter<vscode.Uri>();
  readonly onDidChange = this.changed.event;

  provideTextDocumentContent(uri: vscode.Uri): string {
    return this.texts.get(uri.toString()) ?? "";
  }

  /** 元の文書と mode ごとに 1 つの文書にし、開き直すたびに中身を差し替える。 */
  set(source: string, mode: string, cpp: string): vscode.Uri {
    const name = source.split("/").pop()?.replace(/\.kp$/, "") ?? "main";
    const uri = vscode.Uri.from({
      scheme: CPP_SCHEME,
      path: `/${name}.${mode}.cpp`,
      query: source,
    });
    this.texts.set(uri.toString(), cpp);
    this.changed.fire(uri);
    return uri;
  }
}

/**
 * パレットから呼ばれたときの対象の文書。今の文書が kp ならそれ、C++ の表示ならその元の文書、
 * どちらでもなければ見えている kp の文書が 1 つだけのときにそれ。
 */
function currentSource(): string | undefined {
  const editor = vscode.window.activeTextEditor;
  if (editor?.document.languageId === "kp") {
    return editor.document.uri.toString();
  }
  if (editor?.document.uri.scheme === CPP_SCHEME && editor.document.uri.query) {
    return editor.document.uri.query;
  }
  const kp = vscode.window.visibleTextEditors.filter((e) => e.document.languageId === "kp");
  return kp.length === 1 ? kp[0].document.uri.toString() : undefined;
}

/** コマンドの先頭の引数（文書の URI）。パレットから呼ばれたときは currentSource。 */
function withDocument(args: unknown[]): unknown[] | undefined {
  if (args.length > 0 && typeof args[0] === "string") {
    return args;
  }
  const source = currentSource();
  if (!source) {
    vscode.window.showErrorMessage("kp の文書を開いてから実行してください");
    return undefined;
  }
  return [source, ...args];
}

interface Converted {
  ok: boolean;
  cpp?: string;
  warnings?: string;
  diagnostics?: string;
}

interface SamplesResult {
  ok: boolean;
  passed: number;
  total: number;
}

interface NoInputResult {
  ok: boolean;
  message: string;
  stdout: string;
  stderr: string;
}

function serverOptions(): ServerOptions {
  const path = vscode.workspace.getConfiguration("kpc").get<string>("serverPath") || "kpc";
  return { command: path, args: ["lsp"] };
}

function startClient(context: vscode.ExtensionContext, docs: CppDocuments): LanguageClient {
  const output = vscode.window.createOutputChannel("kpc");
  const clientOptions: LanguageClientOptions = {
    documentSelector: [{ language: "kp" }],
    outputChannel: output,
    initializationOptions: { kpc: vscode.workspace.getConfiguration("kpc") },
    synchronize: { configurationSection: "kpc" },
    middleware: {
      // サーバーが登録したコマンド（codeLens・パレット）の結果をここで開く
      executeCommand: async (command, args, next) => {
        const full = withDocument(args);
        if (!full) {
          return undefined;
        }
        if (command === "kpc.runNoInput") {
          const r = (await vscode.window.withProgress(
            { location: vscode.ProgressLocation.Window, title: "入力無しで実行中" },
            () => next(command, full),
          )) as NoInputResult | undefined;
          if (r) {
            // 出力は出力パネルの kpc に出す（デバッグ用の C++ で動かした結果）
            output.appendLine(`=== 入力無しで実行: ${r.message} ===`);
            output.append(r.stdout.endsWith("\n") || r.stdout === "" ? r.stdout : r.stdout + "\n");
            if (r.stderr) {
              output.appendLine("--- stderr ---");
              output.append(r.stderr.endsWith("\n") ? r.stderr : r.stderr + "\n");
            }
            output.show(true);
          }
          return r;
        }
        if (command === "kpc.runSamples") {
          const n = typeof full[1] === "number" ? `sample ${full[1]}` : "sample";
          const r = await vscode.window.withProgress(
            { location: vscode.ProgressLocation.Window, title: `${n} を実行中` },
            () => next(command, full),
          );
          if (r && !(r as SamplesResult).ok) {
            output.show(true);
          }
          return r;
        }
        const r = (await next(command, full)) as Converted | undefined;
        if (!r) {
          return r;
        }
        if (!r.ok) {
          output.appendLine(r.diagnostics ?? "");
          output.show(true);
          vscode.window.showErrorMessage("エラーがあるので C++ にできない（出力の kpc を見てください）");
          return r;
        }
        if (r.warnings) {
          vscode.window.showWarningMessage(r.warnings.trim());
        }
        const source = String(full[0]);
        if (command === "kpc.copySubmit") {
          await vscode.env.clipboard.writeText(r.cpp ?? "");
          const kib = Math.ceil(Buffer.byteLength(r.cpp ?? "", "utf8") / 1024);
          vscode.window.showInformationMessage(`提出用の C++ をコピーしました（${kib} KiB）`);
        } else {
          const mode = full[1] === "submit" ? "submit" : "debug";
          const uri = docs.set(source, mode, r.cpp ?? "");
          const doc = await vscode.workspace.openTextDocument(uri);
          await vscode.languages.setTextDocumentLanguage(doc, "cpp");
          await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.Beside, preview: true });
        }
        return r;
      },
    },
  };
  const c = new LanguageClient("kpc", "kpc", serverOptions(), clientOptions);
  context.subscriptions.push(output);
  return c;
}

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  const docs = new CppDocuments();
  context.subscriptions.push(vscode.workspace.registerTextDocumentContentProvider(CPP_SCHEME, docs));
  client = startClient(context, docs);
  context.subscriptions.push(
    vscode.commands.registerCommand("kpc.showCppSubmit", () => {
      const full = withDocument([]);
      if (full) {
        return vscode.commands.executeCommand("kpc.showCpp", full[0], "submit");
      }
      return undefined;
    }),
    vscode.commands.registerCommand("kpc.restartServer", async () => {
      await client?.stop();
      client = startClient(context, docs);
      await client.start();
    }),
    vscode.workspace.onDidChangeConfiguration(async (e) => {
      if (e.affectsConfiguration("kpc.serverPath")) {
        const pick = await vscode.window.showInformationMessage(
          "kpc.serverPath を変えました。言語サーバーを再起動しますか？",
          "再起動",
        );
        if (pick) {
          await vscode.commands.executeCommand("kpc.restartServer");
        }
      }
    }),
  );
  try {
    await client.start();
  } catch (e) {
    vscode.window.showErrorMessage(
      `kpc lsp を起動できない: ${e}。設定 kpc.serverPath に kpc の実行ファイルを指定してください`,
    );
  }
}

export async function deactivate(): Promise<void> {
  await client?.stop();
}
