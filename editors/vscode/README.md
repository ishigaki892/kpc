# kpc の VS Code 拡張

競プロ専用言語（`.kp`）の言語サポート（LSP 詳細設計書 7.14）。言語の知識は持たず、`kpc lsp` を起動して使う。

## 中身

- `.kp` の言語の登録と言語設定（`language-configuration.json`）、セマンティックトークンの修飾 `mutable`・`global`
- TextMate の文法定義（`syntaxes/kp.tmLanguage.json`。キーワード・文字列・コメント・数・ラベル・設定だけ）
- `kpc lsp` の起動と設定（`kpc.*`）の受け渡し
- コマンドの結果を開く：`kpc.showCpp` は読み取り専用の文書で横に開き、`kpc.copySubmit` はクリップボードに入れる。`kpc.runSamples` は進み具合を出し、通らなかったら出力の `kpc` を開く

## ビルドと入れ方

```sh
cargo build --release            # kpc の実行ファイル（target/release/kpc）
cd editors/vscode
npm install
npm run compile
npm test                          # 文法定義のテスト
KPC_SERVER=$PWD/../../target/release/kpc npm run e2e   # 本物の VS Code で通しの確認（下）
npx @vscode/vsce package          # kpc-0.1.0.vsix ができる
code --install-extension kpc-0.1.0.vsix
```

`kpc` が PATH に無ければ、設定 `kpc.serverPath` に実行ファイルのパスを書く。g++ と ACL は `kpc.gxx`・`kpc.aclDir`（空なら環境変数 `KPC_GXX`・`KPC_ACL_DIR`）。

## テンプレートとスニペット

`snippets/` にある。拡張には組み込んでいないので、使う人が自分で入れる。

- `kp.json`：VS Code の「スニペット: スニペットの構成」で `kp` を選び、開いたファイルに中身を貼る
- `templates.kp`：新しい `.kp` の書き始めに写す

## 通しの確認（`npm run e2e`）

`src/test/e2e.ts` を、別のユーザーデータで起動した VS Code の拡張機能ホストで動かす。`test-fixture/main.kp` を開き、codeLens・診断・意味トークン・ホバー・補完・インレイヒント・名前の変更・C++ の表示（debug・submit）・提出用のコピー・sample の実行と実行時エラーの診断・サーバーの再起動を VS Code の API 越しに確かめる。環境変数 `KPC_SERVER`（kpc の実行ファイル）、`KPC_GXX`、`KPC_ACL_DIR`、`VSCODE_BIN`（VS Code の実行ファイル）で場所を渡す。クリップボードは確認の後で元に戻す。

手で確かめるときは、このフォルダーを VS Code で開いて F5（`.vscode/launch.json` の「拡張機能を起動」）。
