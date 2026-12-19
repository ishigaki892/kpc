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
npx @vscode/vsce package          # kpc-0.1.0.vsix ができる
code --install-extension kpc-0.1.0.vsix
```

`kpc` が PATH に無ければ、設定 `kpc.serverPath` に実行ファイルのパスを書く。g++ と ACL は `kpc.gxx`・`kpc.aclDir`（空なら環境変数 `KPC_GXX`・`KPC_ACL_DIR`）。
