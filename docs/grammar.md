# kp 文法まとめ

`.kp` の書き方を早引きするためのまとめです。細かい規則は [`spec.md`](spec.md)、エラー番号の意味と直し方は [`errors.md`](errors.md) にあります。

コード例の `// →` は、その行の出力です。

## 1. 最初の例

```kp
read N: int, K: int, A: [int; N]
A.sort()
ans = 0
for x in A {
    if x % K == 0 { ans += x }
}
print(ans)

sample """
4 3
9 1 6 5
""" -> """
15
"""
```

- 最上位の文が上から順に実行される。`fn main` は書かなくてよい
- 変数の宣言も型も要らない。型は使われ方から決まる
- `sample` は `kpc test` で照合され、提出用の C++ からは消える

## 2. 行とコメント

- 文は改行で区切る。1 行に並べるときは `;` を使う。字下げに意味はない
- コメントは `//` と `/* */`（入れ子にできる）
- 次のときは、次の行に続く
  - `(` か `[` が閉じていない
  - 行末が二項演算子か `,`
  - 次の行が `.`・`..`・`else` で始まる
- 次の行が `-`・`(`・`[` で始まると、新しい文になる

```kp
a = [3, 1, 2]
b = a.map(|x| x * 2)
     .map(|x| x + 1)    // 前の行の続き
print(b)                // → 7 3 5
```

## 3. リテラルと定数

| 種類 | 書き方 |
| --- | --- |
| 整数 | `123`、`1_000_000`、`0b1010`、`0xff`、`1e18` |
| 浮動小数点 | `1.5`、`1.0e18`、`1e-9` |
| 真偽値 | `true`、`false` |
| 文字（1 バイト） | `'a'`、`'\n'` |
| 文字列 | `"abc"`、`"""複数行"""`（エスケープを解かない） |
| f 文字列 | `f"{x} + {y + 1}"`（波括弧そのものは `{{` と `}}`）。`{x:02}` は 0 を補って 2 文字、`{y:.3}` は小数点以下 3 桁 |
| 組み込み定数 | `INF`、`INT_MIN`、`INT_MAX`、`I128_MIN`、`I128_MAX`、`PI`、`E`、`DIR4`、`DIR8` |

- `INF` は `int` なら 2×10^18、`i128` なら 2×10^36、`float` と `f80` なら無限大。届かないかどうかは `is_inf(x)` で調べる
- `DIR4` と `DIR8` は `(行の差, 列の差)` の配列。上から時計回り

## 4. 型

| 型 | 中身 |
| --- | --- |
| `int` / `i128` | 64bit / 128bit の符号付き整数 |
| `float` / `f80` | 倍精度 / 拡張精度の浮動小数点 |
| `bool`、`char`、`str` | 真偽値、1 バイトの文字（0〜255）、バイト列の文字列 |
| `mint` | 法を先頭の `mod 998244353` で決める modint |
| `mint<P>` / `dmint`、`dmint<K>` | 法を型に書く modint / 実行時に `dmint::set_mod(M)` で決める modint |
| `(T, U)`、`[T]`、`range` | タプル、配列、範囲 |
| `set<T>`、`map<K, V>` など | コレクション（11 章） |
| `option<T>` | 値が有る `some(x)` か、無い `none`（10 章） |

- 型を書くときは `x: i128 = 0`、`a: [int] = []`。必要なのは、空の配列に一度も要素を入れないときなど、型が決まらない場合だけ
- 広い型へは自動で変わる（`int` → `i128` → `float` → `f80`、`int` → `mint`）
- 狭い型へは `int(x)`、`floor(x)`、`ceil(x)`、`round(x)`、`char(x)` で変える。収まらなければエラー
- 数字の文字列は `int(s)`、`i128(s)` で整数にする
- `char` と整数の計算は `int` になる（`c - '0'`）

## 5. 変数と代入

```kp
x = 5                  // 無ければ宣言、あれば代入
x += 1
a, b = 1, 2
a, b = b, a            // 入れ替え。配列でも O(1)
let y = 10             // 必ず新しく宣言する
let (p, q) = (3, 4)
const M = 100          // 再代入できない（最上位だけ）
x <?= 4                // 小さければ更新（chmin）
x >?= 9                // 大きければ更新（chmax）
print(x, a, b, y, p + q, M)      // → 9 2 1 10 7 100
if chmin(x, 3) { print(x) }      // → 3
```

- 代入はいつもコピー。`b = a` の後で `b` を変えても `a` は変わらない
- 複合代入は `+=` `-=` `*=` `/=` `/^=` `%=` `**=` `&=` `|=` `^=` `<<=` `>>=` `<?=` `>?=`
- 代入は文なので値を持たない。更新したかどうかを知りたいときは `chmin(a, b)` か `chmax(a, b)`（`bool` を返す）

**関数の外の変数**は、読む・要素を変える・複合代入・`push` などなら、そのまま書ける。丸ごと代入するときだけ、関数の先頭に宣言を書く。

| 変えたい変数 | 宣言 |
| --- | --- |
| 最上位の変数 | `global x` |
| 外側の関数や `testcases` の変数 | `nonlocal x` |

```kp
cnt = 0
last = -1
fn visit(v) {
    global last
    cnt += 1           // 複合代入は宣言なしでよい
    last = v
}
visit(7)
print(cnt, last)       // → 1 7
```

## 6. 演算子

強い順：

1. `f()`、`a[i]`、`a.x`
2. `**`
3. 単項の `-`、`!`、`~`
4. `*`、`/`、`/^`、`%`
5. `+`、`-`
6. `<<`、`>>`
7. `&`
8. `^`
9. `|`
10. `..`、`..=`
11. `==`、`!=`、`<`、`<=`、`>`、`>=`、`in`、`not in`
12. `&&`
13. `||`

```kp
print(7 / 2, -7 / 2)           // → 3 -4
print(7 /^ 2, -7 % 3)          // → 4 2
print(7 / 2.0 == 3.5)          // → true
print(2 ** 10, -2 ** 2)        // → 1024 -4
i = 3
print(0 <= i < 5, 6 & 1 == 0)  // → true true
print(i in [1, 3], i not in 0..3)  // → true true
```

- 整数の `/` は切り捨て（負の無限大の方向）、`/^` は切り上げ。`%` の符号は割る数と同じ
- `^` は排他的論理和。累乗は `**`
- `!` に使えるのは `bool` とコレクション（空なら `true`）だけ。ビット反転は `~`
- 比較はつなげて書ける。ビット演算は比較より強い（C++ と違う）

## 7. 配列・スライス・範囲

```kp
a = [1, 2, 3, 4, 5]
z = [0; 3]                     // 長さ 3
g = [[0; 2]; 3]                // 3 行 2 列。各行は別々
print(a[0], a[^1], a[^2])      // → 1 5 4
print(a[1..3])                 // → 2 3
print(a[1..=3])                // → 2 3 4
print(a[..^1])                 // → 1 2 3 4
print(a[^2..])                 // → 4 5
print([x * x for x in a if x % 2 == 1])   // → 1 9 25
// sum・max・min・any・all の中では [ ] を省ける。配列を作らず、any と all は決まったら止まる
print(sum(x * x for x in a if x % 2 == 1))   // → 35
print(len([(i, j) for i in 0..3 for j in 0..i]))  // → 3
t = (10, "ab")
print(t.0, t.1)                // → 10 ab
```

- 末尾からの添字は `a[^1]`。`a[-1]` は範囲外のエラー
- スライスはコピーを返す。文字列にも使える
- 範囲は `l..r`（`r` を含まない）と `l..=r`（含む）。`(0..n).rev()`、`(0..n).step(2)`、`x in l..r` が使える

## 8. 制御構文

### if・while・loop

```kp
x = 7
s = if x > 5 { "big" } else { "small" }
print(s)                       // → big
while x > 0 { x -= 3 }
print(x)                       // → -2
v = loop {
    x += 1
    if x * x > 10 { break x }
}
print(v)                       // → 4
```

- 条件の括弧は要らない。`{ }` は省けない
- 条件に書けるのは `bool` とコレクションだけ。`while q { }` は `q` が空でない間。整数は `x != 0`、文字列は `len(s) > 0` と書く

### for

| 書き方 | 回るもの |
| --- | --- |
| `for i in 0..n` / `for i in 1..=n` | 範囲 |
| `for i in (0..n).rev()` / `(0..n).step(2)` | 逆順 / 2 つおき |
| `for x in a` | 要素（読むだけ） |
| `for mut x in a` | 要素（書き換えると `a` が変わる） |
| `for (i, x) in a.enumerate()` | 添字と要素 |
| `for (x, y) in zip(a, b)` | 2 つの配列を並べて |
| `for (k, v) in m` | map のキーと値 |
| `for (x, y) in pairwise(a)` / `for w in windows(a, k)` | 隣り合う 2 つ / 長さ `k` の区間 |
| `for (x, y) in adj4(g, i, j)` / `adj8(g, i, j)` | グリッド `g` のマス (i, j) の隣 4 / 8 マス。盤の外は自動で飛ばす |
| `for (x, y) in product(a, b)` | すべての組 |
| `for c in combinations(a, k)` / `for p in permutations(a)` / `for s in subsets(n)` | 組合せ / 順列 / `0..n` の部分集合 |

```kp
'outer: for i in 0..5 {
    for j in 0..5 {
        if i * j == 6 {
            print(i, j)        // → 2 3
            break 'outer
        }
    }
}
```

`continue 'outer` も書ける。使わない変数は `_` でよい（`for _ in 0..n`）。

### match

```kp
fn f(n) {
    match n {
        0 => "zero",
        1 | 2 => "small",
        3..=9 => "digit",
        k if k < 0 => "negative",
        _ => "large",
    }
}
print(f(0), f(2), f(5), f(-1), f(99))  // → zero small digit negative large
```

- パターンはリテラル、範囲、タプル `(0, y)`、列挙子 `Dir::U`、変数、`_`、`|` の並び
- 分岐に 2 つ以上の文を書くときは `=> { ... }`
- 列挙型はすべての列挙子を書く。それ以外の型で値として使うときは `_` が要る

## 9. 関数とクロージャ

```kp
fn add(a, b = 10) { a + b }            // 最後の式が戻り値
fn sign(x: int) -> int {               // 型は書いても書かなくてもよい
    if x < 0 { return -1 }
    1
}
fn push2(ref a, x) { a.push(x); a.push(x) }

print(add(1), add(1, 2), add(1, b = 5))  // → 11 3 6
print(sign(-5))                          // → -1
v = []
push2(v, 7)
print(v)                                 // → 7 7
sq = |x| x * x
print(sq(9))                             // → 81
```

| 仮引数 | 意味 |
| --- | --- |
| `a` | 読むだけ。関数の中で元の変数を書き換えても、値は変わらない |
| `mut a` | 書き換えてよいコピー |
| `ref a` | 呼び出し元の変数を書き換える |

- 最後の行が式ならそれが戻り値になる。返したくないときは末尾に `;` を付ける
- 関数の中に関数を書くと、外側の変数を使ったまま再帰できる
- クロージャは再帰できない。再帰には `fn` を使う
- クロージャの引数ではタプルを分けて受けられる：`ps.map(|(i, x)| i * x)`
- クロージャを渡す所には関数の名前も書ける：`a.map(f)` は `a.map(|x| f(x))` と同じ（`ref` の引数がある関数は渡せない）

**メモ化**は `memo` を付けるだけ。

```kp
memo fn fib(n) { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }
print(fib(80))                 // → 23416728348467685
memo[50, 50] fn path(i, j) {   // 引数の範囲が小さいときは配列版が速い
    if i == 0 || j == 0 { return 1 }
    path(i - 1, j) + path(i, j - 1)
}
print(path(10, 10))            // → 184756
```

`testcases` の中で定義したメモはテストケースごとに空になる。自分で消すときは `fib.clear()`。

## 10. 構造体と列挙型

```kp
struct P { x: int, y: int }

impl P {
    fn norm2(self) { self.x ** 2 + self.y ** 2 }
    fn shift(ref self, d) { self.x += d }          // 自分を書き換える
    fn +(self, o) { P(self.x + o.x, self.y + o.y) }
}

enum Dir { U, D, L, R }

p = P(1, 2)
q = P { x: 3, y: 4 }
p.shift(10)
r = p + q
print(r.x, r.y, q.norm2())     // → 14 6 25
print(P(1, 2) < P(1, 3))       // → true
d = Dir::L
print(int(d), d == Dir::L)     // → 2 true
```

- フィールドの型は省けない
- 比較はフィールドの順の辞書順で自動で付く。`sort`、`set`、`map`、`hashmap` にもそのまま使える
- 定義できる演算子は `+` `-` `*` `/` `%` `==` `<` と、単項の `-`（`fn neg(self)`）
- `==` か `<` を自分で定義した型を `hashmap` のキーにするには `fn hash(self) -> int` も要る
- 条件の中では `P { x: 1, y: 2 }` をそのまま書けない。`P(1, 2)` を使う
- `struct`・`enum`・`impl` は最上位にだけ書ける

### 型引数のある構造体

```kp
struct Node<T> { v: T, kids: [Node<T>] }

impl Node<T> {
    fn add(ref self, x: T) { self.kids.push(Node(x, [])) }
}

n = Node(1, [])                 // Node<int>
n.add(5)
s = Node("a", [])               // Node<str>
print(n.kids[0].v, s.v)         // → 5 a
m: Node<float> = Node(1, [])
print(m.v / 2)                  // → 0.500000000000000
```

- 型引数は入れた値と使われ方から決まる。型注釈では `Node<int>` と書き、省けない。式の中の `Node<int>(1, [])` は書けない
- `impl Node<T>` と書くとメソッドの中で `T` を型として使える。使わなければ `impl Node` でよい
- 関数と列挙型には型引数を書けない（関数は型注釈を省けば型ごとに作られる）

### 値が無いことを表す `option`

```kp
fn first_even(a) {
    for x in a {
        if x % 2 == 0 { return some(x) }
    }
    return none
}
o = first_even([1, 4, 6])
print(o.is_some(), o.get())                     // → true 4
print(first_even([1, 3]).get(-1))               // → -1
print(o == some(4), none < some(-100))          // → true true
```

- `o.get()` は値が無ければエラー。`o.get(d)` なら `d` になる
- `if o` とは書けない。`o.is_some()`・`o.is_none()` を使う
- 最初に `o = none` と書いてから `o = some(3)` と入れてもよい。一度も入れないなら `o: option<int> = none`
- `print` では出せないので、`get` で取り出す。`dbg` では出せる

## 11. コレクション

| 型 | 作り方 | 主な操作 |
| --- | --- | --- |
| `[T]` | `[1, 2]`、`[0; n]` | `push` `pop` `insert(i, x)` `remove_at(i)` `extend` `sort` `sort_by_key` `sorted_by_key` `sort_by_arg` `sorted_by_arg` `rev` `dedup` `map` `count` `index` |
| `deque<T>` | `deque[1, 2]` | `push_front` `push_back` `pop_front` `pop_back` |
| `set<T>` | `set[3, 1]` | `insert` `remove` `min` `max` `ge` `gt` `le` `lt` |
| `multiset<T>` | `multiset[1, 1]` | `insert` `remove_one` `remove_all` `count`、探索は `set` と同じ |
| `ordset<T>` / `ordmultiset<T>` | `ordset[]` | `set` / `multiset` の操作と、`kth(i)`（小さい方から `i` 番目）、`rank(x)`（`x` 未満の個数） |
| `map<K, V>` / `hashmap<K, V>` | `map[1: "a"]` | `m[k]` `get(k, d)` `remove` |
| `hashset<T>` | `hashset[]` | `insert` `remove` |
| `minheap<T>` / `maxheap<T>` | `minheap[]` | `push` `pop` `top` |

`len(c)` と、空でないかの判定（`if c { }`）はどれにも使える。`x in c` は heap 以外で使える。

```kp
s = set[10, 20, 30]
print(s.ge(15), s.lt(10, -1))   // → 20 -1
cnt = map[]
for c in "abca" { cnt[c] += 1 }
print(cnt['a'], cnt['z'], len(cnt))  // → 2 0 3
g = map[]
g[5].push(1)
print(g[5])                     // → 1
a = [(1, 'b'), (3, 'a'), (2, 'a')]
a.sort_by_key(|p| (p.1, -p.0))
print(a[0].0, a[1].0, a[2].0)   // → 3 2 1
```

- `ge` / `gt` / `le` / `lt` は、以上の最小 / より大きい最小 / 以下の最大 / 未満の最大の**値**を返す。無ければエラーで、第 2 引数を書けばその値になる
- `m[k]` は、書くときだけキーを足す。読むだけなら足さず、無ければ `0` や空を返す
- `m[k] <?= d` は、キーが無ければ `d` をそのまま入れる

## 12. 入力

```kp
read N: int, M: int
read edges: [(int1, int1); M]       // int1 は 1 を引いて読む
read S: str, grid: [[int; 2]; N]
read rows: [[int]; 2]               // 各行の先頭に長さがある
print(edges[0], S, grid[1][0], len(rows[0]))   // → 0 1 abc 3 2

sample """
2 1
1 2
abc
1 2
3 4
2 10 20
1 5
""" -> """
0 1 abc 3 2
"""
```

| 書き方 | 読むもの |
| --- | --- |
| `int` `i128` `float` `f80` `mint` `char` | 値 1 つ |
| `int1` | 1 を引いた `int`（1 始まりの番号用） |
| `str` / `line` | 空白までの 1 語 / 1 行丸ごと（読んだ後の型は `str`） |
| `(T, U)` | タプル |
| `[T; n]` / `[T]` / `[T; *]` | `n` 個 / 先に長さを読む / 入力の終わりまで |

**複数のテストケース**は `testcases { ... }`。先頭の T を自動で読む。T を読まずに `n` 回回すなら `testcases(n) { ... }`。

```kp
testcases {
    read A: int, B: int
    print(A + B)
}

sample """
2
1 2
3 4
""" -> """
3
7
"""
```

## 13. 出力

```kp
print(1, "a", true)            // → 1 a true
print([1, 2, 3])               // → 1 2 3
print([1, 2, 3], sep = ",")    // → 1,2,3
print("x", end = "!\n")        // → x!
print(f"{1 + 1} items")        // → 2 items
print(yesno(3 > 2))            // → Yes
```

- 2 次元配列は 1 行ずつ出力する
- `dbg(x)` は式と値を標準エラー出力に書く。`set`・`map`・構造体なども出せる（クロージャと ACL の型を除く）。提出用の C++ では消える
- `watch dist, q` は、その行から変数のスコープが終わるまで、値の移り変わりを記録する印（変数だけ。式は書けない）。`watch g as tree` のように見せ方（`list`・`grid`・`graph`・`tree`・`heap`）を選べる。記録するのは `kpc build --trace` の C++ だけで、ほかでは何もしない

## 14. ファイル先頭の設定

| 設定 | 効果 |
| --- | --- |
| `mod 998244353` | `mint` の法 |
| `@precision 15` | 小数の出力桁数 |
| `@yes "YES"` / `@no "NO"` | `yesno` の文字列 |
| `@interactive` | 出力のたびに flush する |
| `@stack 512` | 再帰用のスタック（MiB） |
| `@seed 42` | 乱数の種を固定する |
| `@eps 1e-6` | `sample` の照合の許容誤差 |

ほかの文より前に書く。

```kp
mod 998244353
@precision 3
x: mint = 1
x /= 2
print(x, x * 2)                // → 499122177 1
print(comb(5, 2))              // → 10
print(sqrt(2))                 // → 1.414
```

## 15. 組み込み関数

| 分野 | 関数 |
| --- | --- |
| 集計 | `len` `sum` `max` `min` `all` `any` `argmax` `argmin` `max_by_key` `min_by_key` `fold(a, init, f)` `mex` |
| 並べ替え・検索 | `sorted` `reversed` `lower_bound(a, x)` `upper_bound(a, x)` `find(a, f)` `next_permutation(a)` `lis(a)` |
| 変換 | `prefix`（累積和） `prefix2d` `compress`（座標圧縮） `rle` `digits` `from_digits` `transpose` `rotate_cw` `rotate_ccw` `utf8_chars` |
| 整数 | `abs` `abs_diff` `gcd` `lcm` `wrapping_add` `wrapping_sub` `wrapping_mul`（2^64 で割った余り。ハッシュ用） `isqrt` `icbrt` `floor_div` `ceil_div` `popcount` `bit_length` `ctz` `x.bit(i)` |
| 数論 | `is_prime` `primes` `factorize` `divisors` `comb` `perm` `pow_mod` `inv_mod` `crt` `floor_sum` |
| 小数 | `sqrt` `pow` `exp` `log` `log2` `log10` `sin` `cos` `tan` `asin` `acos` `atan` `atan2` `hypot` |
| 乱数 | `rand(lo, hi)`（両端を含む） `shuffle` `rand_choice` |
| 文字列 | `s.split(c)` `sep.join(a)` `s.replace(a, b)` `s.count(t)` `s.index(t)` `s.starts_with(t)` `s.ends_with(t)` `s.upper()` `s.lower()` `s.rev()` |
| 文字 | `c.is_digit()` `c.is_alpha()` `c.is_upper()` `c.is_lower()` |
| グラフ | `adj(N, edges, undirected)`（`directed` も） `bfs(g, s)` `dijkstra(g, s)` `toposort(g)` |
| 文字列の処理 | `suffix_array` `lcp_array` `z_algorithm` `rolling_hash(s)` |
| データ構造 | `dsu(n)` `fenwick(n)` `segtree` `lazy_segtree` `interval_set()` |
| そのほかの ACL | `convolution` `scc_graph(n)` `max_flow(n)` `mcf_graph(n)` `two_sat(n)` |

- `max(a, b)`・`min(a, b)`・`abs_diff(a, b)` は `a.max(b)` のようにも書ける
- その場で変えるものと新しい値を返すものがある：`a.sort()` と `sorted(a)`、`a.sort_by_key(f)` と `a.sorted_by_key(f)`、`a.sort_by_arg()` と `a.sorted_by_arg()`、`a.rev()` と `reversed(a)`

配列 `a` をまとめて扱うものは、次の形で書ける（× の形は無い）。

| 関数の形 | メソッドの形 | 返すもの |
| --- | --- | --- |
| × | `a.map(f)` | 各要素に `f` を当てた配列 |
| × | `a.sort_by_key(f)` | 無し（その場で並べ替える。同じキーなら元の順） |
| × | `a.sorted_by_key(f)` | 並べ替えた新しい配列（同じキーなら元の順） |
| × | `a.sort_by_arg()` | 無し（その場で偏角の順に並べ替える。`a` は `[(x, y)]` か `[(x, y, …)]`。x 軸の正の向きから反時計回りで、原点は先頭。誤差は無い） |
| × | `a.sorted_by_arg()` | 偏角の順に並べ替えた新しい配列 |
| `sorted(a)` | `a.sorted()` | 並べ替えた新しい配列 |
| `reversed(a)` | `a.reversed()` | 逆順の新しい配列 |
| `fold(a, init, f)` | `a.fold(init, f)` | `f(f(init, a[0]), a[1])` …… の値 |
| `find(a, f)`、`find(a, f, d)` | `a.find(f)`、`a.find(f, d)` | `f` が真になる最初の要素（無ければ `d`。`d` も無ければエラー） |
| `max_by_key(a, f)`、`min_by_key(a, f)` | `a.max_by_key(f)`、`a.min_by_key(f)` | `f` の値が最大・最小の要素 |
| `argmax(a)`、`argmin(a)` | `a.argmax()`、`a.argmin()` | 最大・最小の要素の添字 |
| `sum(a)` `max(a)` `min(a)` `all(a)` `any(a)` | `a.sum()` など | 集計した値 |
| `prefix(a)` `compress(a)` `rle(a)` | `a.prefix()` など | 累積和・座標圧縮・連長圧縮 |
| × | `a.count(x)`、`a.index(x)` | 個数・最初の位置（どちらも関数ではなく値を渡す） |

```kp
uf = dsu(4)
uf.merge(0, 1)
print(uf.same(0, 1), uf.size(0))        // → true 2
seg = segtree([3, 1, 2], op = |a, b| min(a, b), e = INF)
seg.set(1, 5)
print(seg.prod(0..2), seg.all_prod())   // → 3 2
g = adj(3, [(0, 1), (1, 2)], undirected)
print(bfs(g, 0))                        // → 0 1 2
```

`segtree` と `lazy_segtree` に渡すクロージャからは、外側の変数を使えない。

## 16. テスト用のブロック

| 書き方 | 使い道 |
| --- | --- |
| `sample """入力""" -> """出力"""` | `kpc test main.kp` で照合する |
| `gen { ... }` | ランダムな入力を `print` で作る |
| `brute { ... }` | 愚直解。`kpc stress main.kp` が `gen` の入力で本体と比べる |

どれも提出用の C++ からは消える。

## 17. 間違えやすい点

| 書いたもの | どうなるか | 正しい書き方 |
| --- | --- | --- |
| `a[-1]` | 範囲外のエラー | `a[^1]` |
| `2 ^ 10` | 排他的論理和 | `2 ** 10` |
| `if x { }`（`x` が整数） | コンパイルエラー | `if x != 0 { }` |
| 関数の中で外の変数に `x = v` | コンパイルエラー | 先頭に `global x` か `nonlocal x`。別の変数にするなら `let x = v` |
| `INT_MAX` に足す | オーバーフロー（デバッグ用の実行だけで検出） | `INF` を使う |
| `x == INF` で到達不能を判定 | 足した後は偽になる | `is_inf(x)` |
| `ms.remove(x)`（`multiset`） | コンパイルエラー | `remove_one(x)` か `remove_all(x)` |
| `(a,)`、`()` | コンパイルエラー | 1 要素と 0 要素のタプルは無い |
