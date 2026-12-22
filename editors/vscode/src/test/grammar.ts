// TextMate の文法定義のテスト。vscode-textmate で行を読み、トークンの scope を確かめる。

import * as fs from "fs";
import * as path from "path";
import * as assert from "assert";
import * as oniguruma from "vscode-oniguruma";
import * as vsctm from "vscode-textmate";

const root = path.join(__dirname, "..", "..");

async function main(): Promise<void> {
  const wasm = fs.readFileSync(path.join(root, "node_modules/vscode-oniguruma/release/onig.wasm"));
  await oniguruma.loadWASM(wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength));
  const registry = new vsctm.Registry({
    onigLib: Promise.resolve({
      createOnigScanner: (s: string[]) => new oniguruma.OnigScanner(s),
      createOnigString: (s: string) => new oniguruma.OnigString(s),
    }),
    loadGrammar: async () => {
      const p = path.join(root, "syntaxes/kp.tmLanguage.json");
      return vsctm.parseRawGrammar(fs.readFileSync(p, "utf8"), p);
    },
  });
  const grammar = await registry.loadGrammar("source.kp");
  assert.ok(grammar);

  /** 各行を読み、（綴り, 一番内側の scope）の列にする。空白だけのトークンは除く。 */
  function scopes(text: string): [string, string][] {
    let state = vsctm.INITIAL;
    const out: [string, string][] = [];
    for (const line of text.split("\n")) {
      const r = grammar!.tokenizeLine(line, state);
      for (const t of r.tokens) {
        const s = line.slice(t.startIndex, t.endIndex);
        if (s.trim() !== "") {
          out.push([s, t.scopes[t.scopes.length - 1]]);
        }
      }
      state = r.ruleStack;
    }
    return out;
  }
  const find = (text: string, word: string): string | undefined =>
    scopes(text).find(([s]) => s === word)?.[1];

  assert.strictEqual(find("fn f(a: int) -> float {", "fn"), "storage.type.kp");
  assert.strictEqual(find("fn f(a: int) -> float {", "int"), "support.type.primitive.kp");
  assert.strictEqual(find("if not ok { break 'outer }", "if"), "keyword.control.kp");
  assert.strictEqual(find("if not ok { break 'outer }", "not"), "keyword.operator.logical.kp");
  assert.strictEqual(find("if not ok { break 'outer }", "'outer"), "entity.name.label.kp");
  assert.strictEqual(find("c = 'a'", "'a'"), "string.quoted.single.kp");
  assert.strictEqual(find("c = '\\n'", "'\\n'"), "string.quoted.single.kp");
  assert.strictEqual(find("x = 1e18 + 0xff + 1_000 + 3.5e-9", "1e18"), "constant.numeric.integer.kp");
  assert.strictEqual(find("x = 1e18 + 0xff + 1_000 + 3.5e-9", "0xff"), "constant.numeric.hex.kp");
  assert.strictEqual(find("x = 1e18 + 0xff + 1_000 + 3.5e-9", "3.5e-9"), "constant.numeric.float.kp");
  // 0..n の 0 は整数（小数点にしない）
  assert.strictEqual(find("for i in 0..n {", "0"), "constant.numeric.integer.kp");
  assert.strictEqual(find('s = "a\\tb"', "\\t"), "constant.character.escape.kp");
  assert.strictEqual(find('s = "a\\qb"', "\\q"), "invalid.illegal.escape.kp");
  // f 文字列の埋め込み式は式として色を付ける
  assert.strictEqual(find('print(f"{x + 1} and {{")', "1"), "constant.numeric.integer.kp");
  assert.strictEqual(find('print(f"{x + 1} and {{")', "{{"), "constant.character.escape.brace.kp");
  // 入れ子のブロックコメント
  const nested = scopes("/* a /* b */ still */ x = 1");
  assert.deepStrictEqual(nested.filter(([, s]) => s.startsWith("comment")).map(([w]) => w).join(""), "/* a /* b */ still */");
  // 複数行の文字列はエスケープを解かない
  assert.strictEqual(find('sample """\n3 \\n\n""" -> """\n3\n"""', "sample"), "keyword.other.kp");
  assert.strictEqual(find('sample """\n3 \\n\n"""', "3 \\n"), "string.quoted.triple.kp");
  // 設定と文脈キーワード
  assert.strictEqual(find("@eps 1e-6", "@eps"), "keyword.other.directive.kp");
  assert.strictEqual(find("mod 998244353", "mod"), "keyword.other.kp");
  assert.strictEqual(find("gen {", "gen"), "keyword.other.kp");
  assert.notStrictEqual(find("gen = 3", "gen"), "keyword.other.kp");
  assert.strictEqual(find("watch g as tree", "watch"), "keyword.other.kp");
  assert.notStrictEqual(find("watch = 3", "watch"), "keyword.other.kp");
  assert.notStrictEqual(find("x = mod + 1", "mod"), "keyword.other.kp");
  assert.strictEqual(find("// if 1", "// if 1"), "comment.line.double-slash.kp");
  console.log("grammar: ok");
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
