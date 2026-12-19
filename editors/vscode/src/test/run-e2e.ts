// e2e.ts を本物の VS Code で動かす（`npm run e2e`）。test-fixture を一時フォルダーに写し、
// 設定を書いてから、別のユーザーデータで VS Code を起動する（開いている VS Code とは別のもの）。
//
// 環境変数：
//   KPC_SERVER   kpc の実行ファイル（既定は PATH の kpc）
//   KPC_GXX      g++ のコマンド名（空なら kpc が探す）
//   KPC_ACL_DIR  ACL のインクルードパス
//   VSCODE_BIN   VS Code の実行ファイル（既定は macOS の /Applications のもの）

import { spawnSync } from "child_process";
import * as fs from "fs";
import * as os from "os";
import * as path from "path";

const root = path.resolve(__dirname, "..", "..");
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "kpc-vscode-e2e-"));
const ws = path.join(tmp, "ws");
fs.mkdirSync(path.join(ws, ".vscode"), { recursive: true });
fs.copyFileSync(path.join(root, "test-fixture", "main.kp"), path.join(ws, "main.kp"));
const settings: Record<string, unknown> = {
  "kpc.serverPath": process.env.KPC_SERVER ?? "kpc",
  "kpc.inlayHints.coercions": true,
  "kpc.sanitize": false,
};
if (process.env.KPC_GXX) {
  settings["kpc.gxx"] = process.env.KPC_GXX;
}
if (process.env.KPC_ACL_DIR) {
  settings["kpc.aclDir"] = process.env.KPC_ACL_DIR;
}
fs.writeFileSync(path.join(ws, ".vscode", "settings.json"), JSON.stringify(settings, null, 2));

const bin = process.env.VSCODE_BIN ?? "/Applications/Visual Studio Code.app/Contents/MacOS/Code";
const r = spawnSync(
  bin,
  [
    `--user-data-dir=${path.join(tmp, "user-data")}`,
    `--extensions-dir=${path.join(tmp, "extensions")}`,
    "--disable-extensions",
    "--disable-workspace-trust",
    "--skip-welcome",
    "--skip-release-notes",
    `--extensionDevelopmentPath=${root}`,
    `--extensionTestsPath=${path.join(root, "out", "test", "e2e.js")}`,
    ws,
  ],
  { env: { ...process.env, KPC_E2E_OUT: path.join(tmp, "e2e.log") }, stdio: ["ignore", "ignore", "ignore"] },
);
const logFile = path.join(tmp, "e2e.log");
if (fs.existsSync(logFile)) {
  process.stdout.write(fs.readFileSync(logFile, "utf8"));
}
fs.rmSync(tmp, { recursive: true, force: true });
if (r.error) {
  console.error(`VS Code を起動できない（VSCODE_BIN で指定できる）: ${r.error.message}`);
  process.exit(1);
}
process.exit(r.status ?? 1);
