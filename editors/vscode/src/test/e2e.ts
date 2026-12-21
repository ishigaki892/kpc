// 拡張機能ホストの中で動かす通しの確認（`npm run e2e` が run-e2e.ts から起動する）。本物の VS Code で
// 拡張を読み込み、`kpc lsp` との往復を VS Code の API 越しに確かめる。作業フォルダーの main.kp
// （test-fixture/main.kp の写し）を使う。色分けは意味トークンをここで、TextMate 文法を grammar.ts で見る。

import * as assert from "assert";
import * as fs from "fs";
import * as path from "path";
import * as vscode from "vscode";

const log: string[] = [];

function note(s: string): void {
  log.push(s);
  console.log(s);
}

async function sleep(ms: number): Promise<void> {
  await new Promise((r) => setTimeout(r, ms));
}

/** 条件が成り立つまで待つ。成り立たなければ最後の値を添えて落とす。 */
async function until<T>(what: string, f: () => Thenable<T> | T, ok: (v: T) => boolean, ms = 30000): Promise<T> {
  const end = Date.now() + ms;
  let v = await f();
  while (!ok(v)) {
    if (Date.now() > end) {
      throw new Error(`${what} を待ちきれない: ${JSON.stringify(v)?.slice(0, 2000)}`);
    }
    await sleep(200);
    v = await f();
  }
  return v;
}

function at(doc: vscode.TextDocument, needle: string, offset = 0): vscode.Position {
  const i = doc.getText().indexOf(needle);
  assert.ok(i >= 0, `${needle} が無い`);
  return doc.positionAt(i + offset);
}

function hoverText(hs: vscode.Hover[]): string {
  return hs
    .flatMap((h) => h.contents)
    .map((c) => (typeof c === "string" ? c : "value" in c ? c.value : ""))
    .join("\n");
}

function label(h: vscode.InlayHint): string {
  return typeof h.label === "string" ? h.label : h.label.map((p) => p.value).join("");
}

async function lenses(uri: vscode.Uri): Promise<vscode.CodeLens[]> {
  return (await vscode.commands.executeCommand<vscode.CodeLens[]>("vscode.executeCodeLensProvider", uri, 10)) ?? [];
}

export async function run(): Promise<void> {
  const out = process.env.KPC_E2E_OUT;
  try {
    await body();
    note("e2e: ok");
  } catch (e) {
    note(`e2e: 失敗: ${e instanceof Error ? e.stack : e}`);
    throw e;
  } finally {
    if (out) {
      fs.writeFileSync(out, log.join("\n") + "\n");
    }
  }
}

async function body(): Promise<void> {
  const folder = vscode.workspace.workspaceFolders?.[0];
  assert.ok(folder, "作業フォルダーが無い");
  const uri = vscode.Uri.file(path.join(folder.uri.fsPath, "main.kp"));
  const doc = await vscode.workspace.openTextDocument(uri);
  assert.strictEqual(doc.languageId, "kp");
  await vscode.window.showTextDocument(doc);
  const ext = vscode.extensions.getExtension("undefined_publisher.kpc");
  note(`拡張: ${ext ? "読み込み済み" : "見つからない"}, active=${ext?.isActive}`);

  // codeLens（解析が済み、診断のエラーが無いときだけ出る）
  const ls = await until("codeLens", () => lenses(uri), (v) => v.length >= 5);
  const titles = ls.map((l) => `${l.range.start.line}:${l.command?.title}`);
  note(`codeLens: ${titles.join(" | ")}`);
  assert.deepStrictEqual(
    ls.map((l) => l.command?.title),
    ["▶ すべての sample", "▶ 入力無しで実行", "C++ を表示", "▶ 実行", "▶ 実行", "▶ 実行"],
  );

  // 診断（エラーが無い文書）
  assert.deepStrictEqual(vscode.languages.getDiagnostics(uri), []);
  note("診断: main.kp は 0 件");

  // 意味トークン
  const legend = await vscode.commands.executeCommand<vscode.SemanticTokensLegend>(
    "vscode.provideDocumentSemanticTokensLegend",
    uri,
  );
  const toks = await vscode.commands.executeCommand<vscode.SemanticTokens>("vscode.provideDocumentSemanticTokens", uri);
  assert.ok(legend && toks && toks.data.length > 0, "意味トークンが無い");
  const decoded: string[] = [];
  let line = 0;
  let col = 0;
  for (let i = 0; i < toks.data.length; i += 5) {
    const [dl, dc, len, ty, mods] = toks.data.slice(i, i + 5);
    line += dl;
    col = dl === 0 ? col + dc : dc;
    const text = doc.lineAt(line).text.slice(col, col + len);
    const m = legend.tokenModifiers.filter((_, b) => mods & (1 << b));
    decoded.push(`${text}:${legend.tokenTypes[ty]}${m.length ? "." + m.join(".") : ""}`);
  }
  note(`意味トークン: ${decoded.join(" ")}`);
  for (const want of [
    "M:variable.declaration.readonly.global",
    "P:struct.declaration",
    "dist:function.declaration",
    "max:function.defaultLibrary",
  ]) {
    assert.ok(decoded.includes(want), `意味トークンに ${want} が無い`);
  }

  // ホバー
  const hv = await vscode.commands.executeCommand<vscode.Hover[]>(
    "vscode.executeHoverProvider",
    uri,
    at(doc, "dist(P", 1),
  );
  note(`ホバー(dist): ${hoverText(hv).replace(/\n/g, "⏎")}`);
  assert.ok(hoverText(hv).includes("fn dist"), "dist のホバーに fn dist が無い");
  const hs = await vscode.commands.executeCommand<vscode.Hover[]>("vscode.executeHoverProvider", uri, at(doc, "s += ", 0));
  note(`ホバー(s): ${hoverText(hs).replace(/\n/g, "⏎")}`);
  assert.ok(hoverText(hs).includes("int"));

  // 補完（書きかけの文書）
  const half = await vscode.workspace.openTextDocument({ language: "kp", content: "values = [1, 2]\nprint(val" });
  await vscode.window.showTextDocument(half);
  const cl = await until(
    "補完",
    () =>
      vscode.commands.executeCommand<vscode.CompletionList>(
        "vscode.executeCompletionItemProvider",
        half.uri,
        new vscode.Position(1, 9),
      ),
    (v) => (v?.items.length ?? 0) > 0,
  );
  const names = cl.items.map((i) => (typeof i.label === "string" ? i.label : i.label.label));
  note(`補完: ${names.slice(0, 20).join(", ")}（${names.length} 件）`);
  assert.ok(names.includes("values"), "補完に values が無い");
  const dot = await vscode.workspace.openTextDocument({ language: "kp", content: "values = [1, 2]\nvalues." });
  const cd = await until(
    "メソッドの補完",
    () =>
      vscode.commands.executeCommand<vscode.CompletionList>(
        "vscode.executeCompletionItemProvider",
        dot.uri,
        new vscode.Position(1, 7),
        ".",
      ),
    (v) => (v?.items.length ?? 0) > 0,
  );
  const methods = cd.items.map((i) => (typeof i.label === "string" ? i.label : i.label.label));
  note(`補完(.): ${methods.slice(0, 20).join(", ")}（${methods.length} 件）`);

  // 診断（エラーのある文書）
  const bad = await vscode.workspace.openTextDocument({ language: "kp", content: "print(zz)\n" });
  const dg = await until("診断", () => vscode.languages.getDiagnostics(bad.uri), (v) => v.length > 0);
  note(`診断(bad): ${dg.map((d) => `${d.range.start.line}:${d.range.start.character} ${d.code} ${d.message}`).join(" | ")}`);
  assert.ok(String(typeof dg[0].code === "object" ? dg[0].code.value : dg[0].code).startsWith("R"));
  assert.deepStrictEqual(await lenses(bad.uri), [], "エラーのある文書に codeLens が出た");

  // インレイヒント
  await vscode.window.showTextDocument(doc);
  const hints = await vscode.commands.executeCommand<vscode.InlayHint[]>(
    "vscode.executeInlayHintProvider",
    uri,
    new vscode.Range(0, 0, doc.lineCount, 0),
  );
  const hl = hints.map((h) => `${h.position.line}:${h.position.character}${label(h)}`);
  note(`インレイヒント: ${hl.join(" | ")}`);
  assert.ok(hl.some((h) => h.startsWith("13:") && h.includes("[int]")), "a の型のヒントが無い");
  assert.ok(hl.some((h) => h.includes("int -> float")), "型変換のヒントが無い（kpc.inlayHints.coercions）");
  assert.ok(hl.some((h) => h.startsWith("8:") && h.includes("int")), "dist の戻り値の型のヒントが無い");

  // 名前の変更
  const pr = await vscode.commands.executeCommand<{ range: vscode.Range; placeholder: string } | vscode.Range>(
    "vscode.prepareRename",
    uri,
    at(doc, "s = 0"),
  );
  note(`prepareRename: ${JSON.stringify(pr)}`);
  const we = await vscode.commands.executeCommand<vscode.WorkspaceEdit>(
    "vscode.executeDocumentRenameProvider",
    uri,
    at(doc, "s = 0"),
    "total",
  );
  const edits = we.get(uri);
  note(`名前の変更 s→total: ${edits.map((e) => `${e.range.start.line}:${e.range.start.character}`).join(" ")}`);
  assert.strictEqual(edits.length, 3);
  let refused = "";
  try {
    await vscode.commands.executeCommand("vscode.executeDocumentRenameProvider", uri, at(doc, "s = 0"), "for");
  } catch (e) {
    refused = String(e instanceof Error ? e.message : e);
  }
  note(`名前の変更 s→for: ${refused || "断られなかった"}`);
  assert.ok(refused, "予約語への名前の変更が断られなかった");

  // codeLens の C++ を表示
  const cppLens = ls.find((l) => l.command?.title === "C++ を表示")!;
  const r1 = await vscode.commands.executeCommand<{ ok: boolean; cpp?: string }>(
    cppLens.command!.command,
    ...(cppLens.command!.arguments ?? []),
  );
  assert.ok(r1?.ok && r1.cpp?.includes("int main()") && r1.cpp.includes("#line"));
  const shown = await until(
    "C++ の文書",
    () => vscode.window.visibleTextEditors.find((e) => e.document.uri.scheme === "kpc-cpp"),
    (e) => e !== undefined,
  );
  note(`C++ を表示: ${shown!.document.uri.toString()} language=${shown!.document.languageId} ${shown!.document.lineCount} 行 column=${shown!.viewColumn}`);
  assert.strictEqual(shown!.document.languageId, "cpp");

  // パレットの C++ を表示（submit）。C++ の表示が手前でも元の文書に効く
  await vscode.window.showTextDocument(shown!.document, shown!.viewColumn);
  const r2 = await vscode.commands.executeCommand<{ ok: boolean; cpp?: string }>("kpc.showCppSubmit");
  assert.ok(r2?.ok && !r2.cpp?.includes("#line"));
  const sub = await until(
    "submit の C++ の文書",
    () => vscode.window.visibleTextEditors.find((e) => e.document.uri.path.endsWith(".submit.cpp")),
    (e) => e !== undefined,
  );
  note(`C++ を表示（submit）: ${sub!.document.uri.path} ${sub!.document.lineCount} 行`);

  // 提出用をコピー（利用者のクリップボードは元に戻す）
  const saved = await vscode.env.clipboard.readText();
  try {
    await vscode.window.showTextDocument(doc, vscode.ViewColumn.One);
    const r3 = await vscode.commands.executeCommand<{ ok: boolean }>("kpc.copySubmit");
    const copied = await vscode.env.clipboard.readText();
    note(`提出用をコピー: ok=${r3?.ok} ${copied.length} 文字 #line=${copied.includes("#line")}`);
    assert.ok(r3?.ok && copied.includes("int main()") && !copied.includes("#line"));
  } finally {
    await vscode.env.clipboard.writeText(saved);
  }

  // codeLens の sample の実行
  const one = ls.filter((l) => l.command?.title === "▶ 実行")[0];
  const s1 = await vscode.commands.executeCommand<{ ok: boolean; passed: number; total: number }>(
    one.command!.command,
    ...(one.command!.arguments ?? []),
  );
  note(`sample 1 を実行: ${JSON.stringify({ ok: s1?.ok, passed: s1?.passed, total: s1?.total })}`);
  assert.ok(s1?.ok && s1.passed === 1 && s1.total === 1);
  const all = ls[0];
  const sa = await vscode.commands.executeCommand<{
    ok: boolean;
    passed: number;
    total: number;
    samples: { number: number; verdict: string; message: string }[];
  }>(all.command!.command, ...(all.command!.arguments ?? []));
  note(`すべての sample: passed=${sa?.passed}/${sa?.total} ${sa?.samples.map((s) => `${s.number}:${s.verdict}:${s.message}`).join(" | ")}`);
  assert.ok(sa && !sa.ok && sa.passed === 1 && sa.total === 3);
  const rd = await until("実行時エラーの診断", () => vscode.languages.getDiagnostics(uri), (v) => v.length > 0);
  note(`実行時エラーの診断: ${rd.map((d) => `${d.range.start.line}:${d.range.start.character}-${d.range.end.character} [${d.source}] ${d.message}`).join(" | ")}`);
  assert.strictEqual(rd[0].source, "kpc test");
  assert.strictEqual(rd[0].range.start.line, 20);

  // 書き換えると実行時エラーの診断は消える
  const ed = new vscode.WorkspaceEdit();
  ed.insert(uri, new vscode.Position(0, 0), "// x\n");
  await vscode.workspace.applyEdit(ed);
  await until("実行時エラーの診断が消える", () => vscode.languages.getDiagnostics(uri), (v) => v.length === 0);
  note("編集で実行時エラーの診断が消えた");
  await vscode.commands.executeCommand("undo");

  // 言語サーバーの再起動
  await vscode.commands.executeCommand("kpc.restartServer");
  const again = await until(
    "再起動後のホバー",
    async () =>
      hoverText(
        await vscode.commands.executeCommand<vscode.Hover[]>("vscode.executeHoverProvider", uri, at(doc, "dist(P", 1)),
      ),
    (v) => v.includes("fn dist"),
  );
  note(`再起動後のホバー: ${again.split("\n")[0]}`);
}
