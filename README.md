# kpc

競技プログラミング専用の言語（拡張子 `.kp`）を、AtCoder に提出できる C++ 1 ファイルに変換する変換器です。文法のまとめは [`docs/grammar.md`](docs/grammar.md)、言語仕様は `docs/spec.md`、設計は `docs/design/` にあります。

## 入れ方

```sh
cargo install --path crates/kpc
```

コンパイルと実行（`kpc test`・`kpc stress`、エディタの sample の実行）には GCC（`<bits/stdc++.h>` があるもの。macOS では Homebrew の `g++-15` など）が要ります。ACL（AtCoder Library）を使うプログラムには [ac-library](https://github.com/atcoder/ac-library) も要ります。

## 使い方

```sh
kpc build main.kp            # 提出用の C++ を main.cpp に書く（kpc が作ったものでない main.cpp があれば上書きせずに止まる）
kpc build --debug main.kp    # デバッグ用（実行時の検査・#line 付き）を main.debug.cpp に書く
kpc test main.kp             # sample をすべて動かして照合する
kpc stress main.kp           # gen の入力で本体と brute を比べる
kpc build --trace main.kp    # watch した変数の値の移り変わりを記録する C++ を main.trace.cpp に書く
kpc profile main.kp < in.txt # 1 回動かして、行ごとの実行回数と、遅い書き方の行を表示する（--gen なら gen の入力）
kpc fmt main.kp              # 空白・字下げ・空行をそろえ、1 行に書いた if などを改行する（--check で変わるかだけ調べる）
kpc lsp                      # 言語サーバー（エディタから使う）
kpc --help
```

## 環境変数

| 名前 | 中身 |
| --- | --- |
| `KPC_TRACE_OUT` | `kpc build --trace` で作ったプログラムが記録を書くファイル（1 行 1 つの JSON）。無ければ標準エラー出力 |
| `KPC_GXX` | g++ のコマンド名。無ければ `g++-15`・`g++-16`・`g++-14`・`g++` の順に GCC を探す |
| `KPC_ACL_DIR` | ACL の場所（`atcoder/all` がある親のディレクトリ）。g++ に `-I` で渡す。`CPLUS_INCLUDE_PATH` や g++ の既定の場所に ACL があれば要らない |
| `KPC_SANITIZE` | `0` にするとデバッグ用のコンパイルでサニタイザ（`-fsanitize=address,undefined`）を外す |

エディタ（`kpc lsp`）では、設定 `kpc.gxx`・`kpc.aclDir`・`kpc.sanitize` が環境変数より先に効きます。macOS で Dock から開いた VS Code にはシェルの設定（`~/.zshrc`）の環境変数が届かないので、VS Code の設定に `kpc.aclDir` を書いてください。

## VS Code

拡張は `editors/vscode/` にあります。

## ライセンス

MIT（`LICENSE`）。変換器とランタイムは無保証です。
