//! 組み込みの関数・メソッド・定数の説明文の表（LSP 11 章の 3）。
//!
//! 型の書き方は型推論 9 章の規則を人が読める形に書き下したもの、説明は仕様書の該当する節から
//! 1 行ずつ抜いたもの。`builtin` は `Builtin` の全種類を `_` なしの `match` で引くので、
//! 種類が増えたらここがコンパイルエラーになる。

use kpc_sema::Ty;
use kpc_sema::hir::{Builtin, BuiltinConst};
use kpc_sema::ty::{CollTy, OpaqueTy};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Doc {
    /// 型の書き方（````kp` で囲んで出す）。
    pub sig: &'static str,
    /// 1 行の説明。
    pub desc: &'static str,
    /// 計算量（`O(log n)` など。空なら書かない）。変数の意味は説明の文に書く。
    pub cost: &'static str,
}

impl Doc {
    /// 説明文の全体：1 行の説明に、計算量があれば `計算量：…` を続ける（補完・ホバー・シグネチャ用）。
    pub fn text(&self) -> String {
        if self.cost.is_empty() {
            self.desc.to_string()
        } else {
            format!("{}\n\n計算量：{}", self.desc, self.cost)
        }
    }
}

const fn d(sig: &'static str, desc: &'static str) -> Doc {
    Doc {
        sig,
        desc,
        cost: "",
    }
}

/// 組み込み関数。計算量を付けた説明。
pub fn builtin(b: Builtin) -> Doc {
    Doc {
        cost: builtin_cost(b),
        ..builtin_text(b)
    }
}

/// 組み込み関数の計算量（n などの意味は `desc` の説明に従う）。
fn builtin_cost(b: Builtin) -> &'static str {
    use Builtin as B;
    match b {
        B::WrappingAdd | B::WrappingSub | B::WrappingMul | B::Some => "O(1)",
        B::Len | B::Popcount | B::Isqrt | B::FloorDiv | B::CeilDiv | B::Rand | B::RandChoice => {
            "O(1)"
        }
        B::Chmin | B::Chmax | B::IsInf | B::Yesno | B::Floor | B::Ceil | B::Round => "O(1)",
        B::Abs | B::AbsDiff | B::Sqrt | B::Pow | B::Sin | B::Cos | B::Atan2 | B::Log | B::Exp => {
            "O(1)"
        }
        B::Tan | B::Asin | B::Acos | B::Atan | B::Hypot | B::Log2 | B::Log10 => "O(1)",
        B::BitLength | B::Ctz | B::Icbrt => "O(1)",
        B::Digits | B::FromDigits => "O(桁数)",
        B::Lis => "O(n log n)",
        B::ArgMax | B::ArgMin => "O(n)",
        B::IsPrime => "O(log n)",
        B::Primes => "O(n log log n)",
        B::Factorize => "およそ O(n^(1/4))",
        B::Divisors => "およそ O(n^(1/4) + d log d)（約数の数 d）",
        B::NextPermutation => "O(n)（続けて呼ぶと 1 回あたり平均 O(1)）",
        B::Mex => "O(n)",
        B::Comb | B::Perm => "O(1)（最大の n について、表を作るのに合計 O(n)）",
        B::Transpose | B::RotateCw | B::RotateCcw | B::Prefix2d => "O(行数 × 列数)",
        B::Max | B::Min => "O(n)（コレクションの要素数 n）。2 つ以上の引数なら O(k)（引数の数 k）",
        B::Reversed
        | B::Fold
        | B::Find
        | B::MaxByKey
        | B::MinByKey
        | B::Sum
        | B::All
        | B::Any
        | B::Prefix
        | B::Rle
        | B::Shuffle
        | B::Utf8Chars => "O(n)",
        B::Sorted | B::Compress => "O(n log n)",
        B::Gcd | B::Lcm => "O(log min(a, b))",
        B::LowerBound | B::UpperBound => "O(log n)",
        B::Print | B::Dbg => "O(出力の長さ)",
        B::Adj | B::Bfs | B::Toposort => "O(n + m)（頂点数 n、辺数 m）",
        B::Dijkstra => "O((n + m) log n)（頂点数 n、辺数 m）",
        B::Enumerate | B::Zip | B::Pairwise => "O(n)",
        B::Adj4 | B::Adj8 => "O(1)",
        B::Combinations => "O(C(n, k))（次の組に進むのは償却 O(1) から O(k)）",
        B::Permutations => "O(n! × n)",
        B::Product => "O(n × m)（それぞれの要素数 n・m）",
        B::Subsets => "O(2^n × n)",
        B::Windows => "O(n × k)",
        B::IntervalSet => "O(1)",
        B::RollingHash => "O(n)",
        B::Segtree | B::LazySegtree | B::Dsu | B::Fenwick | B::SccGraph | B::MaxFlow => "O(n)",
        B::McfGraph | B::TwoSat => "O(n)",
        B::Convolution => "O((n + m) log(n + m))",
        B::SuffixArray | B::LcpArray | B::ZAlgorithm => "O(n)（文字列の長さ n）",
        B::PowMod | B::FloorSum => "O(log m)（m は法または分母）",
        B::InvMod => "O(log m)（m は法）",
        B::Crt => "O(k log M)（k は式の数、M は法の積）",
    }
}

fn builtin_text(b: Builtin) -> Doc {
    use Builtin as B;
    match b {
        B::Len => d(
            "len(a: コレクション | str | range) -> int",
            "要素の数。`int` を返す（符号なしにならない）",
        ),
        B::Max => d(
            "max(a: [T] | deque<T> | set<T> | multiset<T> | ordset<T> | ordmultiset<T>) -> T\nmax(a: J, b: J, ...) -> J",
            "引数が 1 つならコレクションの最大（空ならエラー）、2 つ以上ならその中の最大。型が違えば暗黙の型変換でそろえる",
        ),
        B::Min => d(
            "min(a: [T] | deque<T> | set<T> | multiset<T> | ordset<T> | ordmultiset<T>) -> T\nmin(a: J, b: J, ...) -> J",
            "引数が 1 つならコレクションの最小（空ならエラー）、2 つ以上ならその中の最小。型が違えば暗黙の型変換でそろえる",
        ),
        B::Sum => d(
            "sum(a: [N] | deque<N> | set<N> | multiset<N> | ordset<N> | ordmultiset<N> | hashset<N> | range) -> N",
            "総和。空なら 0",
        ),
        B::Sorted => d(
            "sorted(a: [T] | str) -> 同じ型",
            "ソートした写しを返す（Python と同じ意味）",
        ),
        B::Reversed => d(
            "reversed(a: [T] | str) -> 同じ型",
            "逆順にした写しを返す。その場で逆順にするのは `a.rev()`",
        ),
        B::ArgMax => d(
            "argmax(a: [T]) -> int",
            "最大の要素の添字。同じ値が複数あれば最初のもの。空ならエラー",
        ),
        B::ArgMin => d(
            "argmin(a: [T]) -> int",
            "最小の要素の添字。同じ値が複数あれば最初のもの。空ならエラー",
        ),
        B::MaxByKey => d(
            "max_by_key(a: [T], f: |x: T| -> K) -> T",
            "f(x) が最大の要素。同じ値が複数あれば最初のもの。空ならエラー",
        ),
        B::MinByKey => d(
            "min_by_key(a: [T], f: |x: T| -> K) -> T",
            "f(x) が最小の要素。同じ値が複数あれば最初のもの。空ならエラー",
        ),
        B::Find => d(
            "find(a: [T], f: |x: T| -> bool) -> T\nfind(a: [T], f: |x: T| -> bool, d: T) -> T",
            "f が真になる最初の要素。無ければ d、d を書いていなければエラー",
        ),
        B::Fold => d(
            "fold(a: [T], init: J, f: |acc: J, x: T| -> J) -> J",
            "init から始めて、a の要素を左から f で畳み込んだ値",
        ),
        B::All => d("all(a: [bool]) -> bool", "すべて真か（Python と同じ意味）"),
        B::Any => d(
            "any(a: [bool]) -> bool",
            "どれかが真か（Python と同じ意味）",
        ),
        B::Prefix => d(
            "prefix(a: [N]) -> [N]",
            "累積和。長さ `len(a) + 1` で先頭が 0",
        ),
        B::Compress => d(
            "compress(a: [T]) -> ([int], [T])",
            "座標圧縮。`(圧縮後の配列, 元の値のソート済み配列)` を返す",
        ),
        B::Rle => d(
            "rle(a: [T]) -> [(T, int)]\nrle(s: str) -> [(char, int)]",
            "ランレングス圧縮。`[(値, 個数)]` を返す",
        ),
        B::Popcount => d("popcount(x: int | i128) -> int", "立っているビットの数"),
        B::BitLength => d(
            "bit_length(x: int | i128) -> int",
            "2 進数で書いたときの桁数（最も上の立っているビットの番号 + 1）。0 なら 0、負ならエラー",
        ),
        B::Ctz => d(
            "ctz(x: int | i128) -> int",
            "下から続く 0 のビットの数（最も下の立っているビットの番号）。`ctz(0)` は 64（`i128` は 128）",
        ),
        B::Digits => d(
            "digits(n: int, base: int = 10) -> [int]",
            "n を base 進数で書いた各桁を上の桁から並べた配列。`digits(0)` は `[0]`。負ならエラー",
        ),
        B::FromDigits => d(
            "from_digits(a: [int], base: int = 10) -> int",
            "上の桁から並べた各桁を base 進数として読んだ値（`digits` の逆）。空なら 0。0 以上 base 未満でない桁があればエラー",
        ),
        B::Lis => d(
            "lis(a: [T], strict: bool = true) -> [int]",
            "最長増加部分列の添字の配列。長さは `len(lis(a))`、値は `[a[i] for i in lis(a)]`。`strict = false` なら同じ値が続いてもよい（広義）",
        ),
        B::Icbrt => d(
            "icbrt(x: int | i128) -> 同じ型",
            "3 乗根の切り捨てを誤差なく返す。負ならエラー",
        ),
        B::IsPrime => d("is_prime(n: int) -> bool", "n が素数か。1 以下は false"),
        B::Primes => d(
            "primes(n: int) -> [int]",
            "n 以下の素数を小さい順に並べた配列",
        ),
        B::Factorize => d(
            "factorize(n: int) -> [(int, int)]",
            "素因数分解。(素因数, 指数) を素因数の小さい順に返す。1 なら空、0 以下はエラー",
        ),
        B::Divisors => d(
            "divisors(n: int) -> [int]",
            "n の正の約数を小さい順に並べた配列。0 以下はエラー",
        ),
        B::NextPermutation => d(
            "next_permutation(a: [T]) -> bool",
            "a を辞書順で次の並びに書き換えて true を返す。最後の並びなら最初の並び（昇順）に戻して false を返す",
        ),
        B::Comb => d(
            "comb(n: int, r: int) -> mint | mint<P> | dmint",
            "n 個から r 個を選ぶ組合せの数。r < 0 や r > n なら 0。法は値の行き先の型から決め、決まらなければ `mod` の値。法は n より大きい素数",
        ),
        B::Perm => d(
            "perm(n: int, r: int) -> mint | mint<P> | dmint",
            "n 個から r 個を選んで並べる順列の数。r < 0 や r > n なら 0。法は値の行き先の型から決め、決まらなければ `mod` の値。法は n より大きい素数",
        ),
        B::Mex => d("mex(a: [int]) -> int", "a に含まれない最小の 0 以上の整数"),
        B::Transpose => d(
            "transpose(g: [[T]] | [str]) -> 同じ型",
            "行と列を入れ替えたグリッド（r[j][i] == g[i][j]）。行の長さがそろっていなければエラー",
        ),
        B::RotateCw => d(
            "rotate_cw(g: [[T]] | [str]) -> 同じ型",
            "時計回りに 90 度回したグリッド。行の長さがそろっていなければエラー",
        ),
        B::RotateCcw => d(
            "rotate_ccw(g: [[T]] | [str]) -> 同じ型",
            "反時計回りに 90 度回したグリッド。行の長さがそろっていなければエラー",
        ),
        B::Prefix2d => d(
            "prefix2d(g: [[N]]) -> [[N]]",
            "2 次元の累積和 s。行も列も 1 つ長く、行 a..b・列 c..d の和は s[b][d] - s[a][d] - s[b][c] + s[a][c]",
        ),
        B::Isqrt => d(
            "isqrt(x: int | i128) -> 同じ型",
            "⌊√x⌋ を誤差なく返す。負ならエラー",
        ),
        B::Abs => d(
            "abs(x: int | i128 | float | f80) -> 同じ型",
            "絶対値。`abs(INT_MIN)` のように結果が収まらなければエラー",
        ),
        B::AbsDiff => d(
            "abs_diff(x: J, y: J) -> J",
            "x と y の差の絶対値（`int`・`i128`・`float`・`f80`）。型が違えば暗黙の型変換でそろえる。結果が収まらなければエラー",
        ),
        B::Sqrt => d(
            "sqrt(x: float | f80) -> 同じ型",
            "平方根。整数は `float` に変換して受ける。負ならエラー。整数の平方根の切り捨ては `isqrt`",
        ),
        B::Pow => d(
            "pow(x: float | f80, y: float | f80) -> float | f80",
            "x の y 乗（浮動小数点）。片方が整数なら `float` に変換する。両方が整数なら `x ** y` を使う（コンパイルエラー）。負の数の整数でない乗と 0 の負の乗はエラー",
        ),
        B::Sin => d("sin(x: float | f80) -> 同じ型", "正弦（ラジアン）"),
        B::Cos => d("cos(x: float | f80) -> 同じ型", "余弦（ラジアン）"),
        B::Atan2 => d(
            "atan2(y: float | f80, x: float | f80) -> float | f80",
            "点 (x, y) の偏角（ラジアン、-π〜π）",
        ),
        B::Tan => d("tan(x: float | f80) -> 同じ型", "正接（ラジアン）"),
        B::Asin => d(
            "asin(x: float | f80) -> 同じ型",
            "正弦の逆関数（-π/2〜π/2）。-1〜1 の外ならエラー",
        ),
        B::Acos => d(
            "acos(x: float | f80) -> 同じ型",
            "余弦の逆関数（0〜π）。-1〜1 の外ならエラー",
        ),
        B::Atan => d(
            "atan(x: float | f80) -> 同じ型",
            "正接の逆関数（-π/2〜π/2）。点の偏角は `atan2`",
        ),
        B::Hypot => d(
            "hypot(x: float | f80, y: float | f80) -> float | f80",
            "`sqrt(x * x + y * y)`（原点からの距離）",
        ),
        B::Log => d(
            "log(x: float | f80) -> 同じ型",
            "自然対数。0 以下ならエラー",
        ),
        B::Log2 => d(
            "log2(x: float | f80) -> 同じ型",
            "2 を底とする対数。0 以下ならエラー",
        ),
        B::Log10 => d(
            "log10(x: float | f80) -> 同じ型",
            "10 を底とする対数。0 以下ならエラー",
        ),
        B::Exp => d("exp(x: float | f80) -> 同じ型", "e の x 乗"),
        B::Gcd => d("gcd(a: Z, b: Z) -> Z", "最大公約数"),
        B::Lcm => d("lcm(a: Z, b: Z) -> Z", "最小公倍数"),
        B::Some => d(
            "some(x: T) -> option<T>",
            "値の有る `option<T>`。値が無いことは `none`、取り出すのは `o.get()` か `o.get(d)`",
        ),
        B::WrappingAdd => d(
            "wrapping_add(a: int, b: int) -> int",
            "あふれた分を捨てる足し算（2^64 で割った余り）。デバッグ用でもエラーにならない",
        ),
        B::WrappingSub => d(
            "wrapping_sub(a: int, b: int) -> int",
            "あふれた分を捨てる引き算（2^64 で割った余り）。デバッグ用でもエラーにならない",
        ),
        B::WrappingMul => d(
            "wrapping_mul(a: int, b: int) -> int",
            "あふれた分を捨てる掛け算（2^64 で割った余り）。ハッシュの計算などに使う。デバッグ用でもエラーにならない",
        ),
        B::FloorDiv => d(
            "floor_div(a: Z, b: Z) -> Z",
            "負の無限大の方向に丸めた割り算（`/` と同じ）",
        ),
        B::CeilDiv => d(
            "ceil_div(a: Z, b: Z) -> Z",
            "正の無限大の方向に丸めた割り算",
        ),
        B::Rand => d(
            "rand(lo: int, hi: int) -> int",
            "`lo` 以上 `hi` 以下の乱数。シードは実行時刻から作り、`@seed 42` で固定できる",
        ),
        B::Shuffle => d("shuffle(ref a: [T])", "配列をその場で並べ替える（乱数）"),
        B::RandChoice => d("rand_choice(a: [T]) -> T", "配列から 1 つを乱数で選ぶ"),
        B::LowerBound => d(
            "lower_bound(a: [T], x: T) -> int",
            "ソート済みの配列で `x` 以上の最初の添字（0 以上 `len(a)` 以下）",
        ),
        B::UpperBound => d(
            "upper_bound(a: [T], x: T) -> int",
            "ソート済みの配列で `x` より大きい最初の添字（0 以上 `len(a)` 以下）",
        ),
        B::Chmin => d(
            "chmin(ref a: T, b: T) -> bool",
            "`b` の方が小さければ `a` を `b` にして `true` を返す",
        ),
        B::Chmax => d(
            "chmax(ref a: T, b: T) -> bool",
            "`b` の方が大きければ `a` を `b` にして `true` を返す",
        ),
        B::IsInf => d(
            "is_inf(x: N) -> bool",
            "`INF` か（modint は除く。INF の扱いの節）",
        ),
        B::Yesno => d(
            "yesno(c: bool) -> str",
            "真なら `Yes`、偽なら `No`（`@yes` / `@no` で変えられる）",
        ),
        B::Print => d(
            "print(...: any, sep: str = \" \", end: str = \"\\n\")",
            "値を空白区切りで出力する",
        ),
        B::Dbg => d(
            "dbg(x: any)",
            "デバッグ用に式と値を標準エラー出力に書く（提出用の出力では消える）",
        ),
        B::Utf8Chars => d(
            "utf8_chars(s: str) -> [str]",
            "UTF-8 の文字ごとに分けた文字列の配列",
        ),
        B::Floor => d(
            "floor(x: float | f80 | Z) -> int",
            "負の無限大の方向に丸める",
        ),
        B::Ceil => d(
            "ceil(x: float | f80 | Z) -> int",
            "正の無限大の方向に丸める",
        ),
        B::Round => d("round(x: float | f80 | Z) -> int", "四捨五入する"),
        B::Adj => d(
            "adj(n: int, edges: [(int, int)], undirected | directed) -> [[int]]\nadj(n: int, edges: [(int, int, int)], undirected | directed) -> [[(int, int)]]",
            "辺の列から隣接リストを作る。重み付きなら `(行き先, 重み)` の列",
        ),
        B::Bfs => d(
            "bfs(g: [[int]], s: int) -> [int]",
            "重みなしグラフの始点からの距離。到達不能は -1",
        ),
        B::Toposort => d(
            "toposort(g: [[int]]) -> [int]",
            "有向グラフの頂点の順序。閉路があれば空配列",
        ),
        B::Dijkstra => d(
            "dijkstra(g: [[(int, int)]], s: int) -> [int]",
            "重み付きグラフの始点からの距離。到達不能は `INF`。負の重みはエラー",
        ),
        B::Enumerate => d(
            "enumerate(a) -> (int, T) の列",
            "添字と要素の組（`for` と内包表記の中だけで使える）",
        ),
        B::Combinations => d(
            "combinations(a: [T], k: int) -> [T] の列",
            "a から k 個を選ぶ組を、添字の辞書順に `[T]` で回す。k が要素数より大きければ 1 回も回らない。`for` と内包表記の中だけで使える",
        ),
        B::Permutations => d(
            "permutations(a: [T]) -> [T] の列",
            "a の並べ替えを、添字の辞書順に `[T]` で回す（n! 通り。同じ値も区別する）。`for` と内包表記の中だけで使える",
        ),
        B::Product => d(
            "product(a: [T], b: [U]) -> (T, U) の列",
            "a の要素と b の要素の組をすべて回す（b が内側）。`for` と内包表記の中だけで使える",
        ),
        B::Subsets => d(
            "subsets(n: int) -> [int] の列",
            "0..n の部分集合を、入っている番号の配列で回す（ビット列を 0 から数える順。空集合が最初）。n は 62 以下。`for` と内包表記の中だけで使える",
        ),
        B::Windows => d(
            "windows(a: [T] | str, k: int) -> [T] | str の列",
            "長さ k の連続する区間を左から回す。k が長さより大きければ 1 回も回らず、1 未満はエラー。`for` と内包表記の中だけで使える",
        ),
        B::Pairwise => d(
            "pairwise(a: [T]) -> (T, T) の列",
            "隣り合う 2 つの要素の組を左から回す。`for` と内包表記の中だけで使える",
        ),
        B::Adj4 => d(
            "adj4(g: [[T]] | [str], i: int, j: int) -> (int, int) の列",
            "グリッド g のマス (i, j) の上・右・下・左の隣を `(行, 列)` で回す。盤の外は飛ばす。`for` と内包表記の中だけで使える",
        ),
        B::Adj8 => d(
            "adj8(g: [[T]] | [str], i: int, j: int) -> (int, int) の列",
            "グリッド g のマス (i, j) のまわり 8 マスを、上から時計回りに `(行, 列)` で回す。盤の外は飛ばす。`for` と内包表記の中だけで使える",
        ),
        B::Zip => d(
            "zip(a, b, ...) -> (T, U, ...) の列",
            "要素を組にする（`for` と内包表記の中だけで使える）",
        ),
        B::Segtree => d(
            "segtree(a: [S], op = |x: S, y: S| -> S, e = S) -> segtree",
            "セグ木。要素の型は初期配列から決まる。`op`・`e` のクロージャは外側の変数を参照できない",
        ),
        B::LazySegtree => d(
            "lazy_segtree(a: [S], op, e, mapping = |f: F, x: S| -> S, composition = |f: F, g: F| -> F, id = F) -> lazy_segtree",
            "遅延セグ木。作用素の型は `id` から決まる。`composition(f, g)` は先に g、後で f を適用した作用素",
        ),
        B::IntervalSet => d(
            "interval_set() -> interval_set",
            "整数の半開区間の集合。重なる区間と隣り合う区間は 1 つにまとめる。`x in s`・`len(s)`（区間の数）・`for (l, r) in s` が使える",
        ),
        B::RollingHash => d(
            "rolling_hash(s: str | [int]) -> rolling_hash",
            "部分列のハッシュ値を O(1) で求める（mod 2^61 - 1）。基数は実行ごとの乱数で、1 回の実行の中では共通なので、別の文字列から作ったものどうしも比べられる。`@seed` があれば基数を固定する",
        ),
        B::Dsu => d("dsu(n: int) -> dsu", "Union-Find（ACL の `dsu`）"),
        B::Fenwick => d(
            "fenwick(n: int) -> fenwick",
            "フェニック木（ACL の `fenwick_tree<i64>`）",
        ),
        B::SccGraph => d(
            "scc_graph(n: int) -> scc_graph",
            "強連結成分分解（ACL の `scc_graph`）",
        ),
        B::MaxFlow => d(
            "max_flow(n: int) -> max_flow",
            "最大流（ACL の `mf_graph<i64>`）",
        ),
        B::McfGraph => d(
            "mcf_graph(n: int) -> mcf_graph",
            "最小費用流（ACL の `mcf_graph<i64, i64>`）",
        ),
        B::TwoSat => d("two_sat(n: int) -> two_sat", "2-SAT（ACL の `two_sat`）"),
        B::Convolution => d(
            "convolution(a: [mint<P>], b: [mint<P>]) -> [mint<P>]\nconvolution(a: [int], b: [int]) -> [int]",
            "畳み込み（`mint` の配列なら mod が自動で一致する）",
        ),
        B::SuffixArray => d("suffix_array(s: str | [int]) -> [int]", "接尾辞配列（ACL）"),
        B::LcpArray => d(
            "lcp_array(s: str | [int], sa: [int]) -> [int]",
            "LCP 配列（ACL）",
        ),
        B::ZAlgorithm => d("z_algorithm(s: str | [int]) -> [int]", "Z 配列（ACL）"),
        B::PowMod => d("pow_mod(x: int, n: int, m: int) -> int", "x^n mod m（ACL）"),
        B::InvMod => d(
            "inv_mod(x: int, m: int) -> int",
            "x の mod m での逆元（ACL）",
        ),
        B::FloorSum => d(
            "floor_sum(n: int, m: int, a: int, b: int) -> int",
            "Σ_{i<n} ⌊(a·i + b) / m⌋（ACL）",
        ),
        B::Crt => d(
            "crt(r: [int], m: [int]) -> (int, int)",
            "中国剰余定理。`(値, 法)` を返す（ACL）",
        ),
    }
}

/// 組み込みの定数。
pub fn constant(c: BuiltinConst) -> Doc {
    Doc {
        cost: "O(1)",
        ..constant_text(c)
    }
}

fn constant_text(c: BuiltinConst) -> Doc {
    match c {
        BuiltinConst::Inf => d(
            "INF: int | float",
            "行き先の型で値が変わる。`int` なら 2×10^18、`float` なら無限大",
        ),
        BuiltinConst::IntMin => d("INT_MIN: int", "`int`（64bit）の最小値"),
        BuiltinConst::IntMax => d("INT_MAX: int", "`int`（64bit）の最大値"),
        BuiltinConst::I128Min => d("I128_MIN: i128", "`i128` の最小値"),
        BuiltinConst::I128Max => d("I128_MAX: i128", "`i128` の最大値"),
        BuiltinConst::Pi => d(
            "PI: float | f80",
            "円周率。行き先の型で `float` か `f80` になる。同じ名前の変数を作れば隠せる",
        ),
        BuiltinConst::Nothing => d(
            "none: option<T>",
            "値が無いことを表す。有るほうは `some(x)`",
        ),
        BuiltinConst::Dir4 => d(
            "DIR4: [(int, int)]",
            "4 方向の差 `[(-1, 0), (0, 1), (1, 0), (0, -1)]`（行, 列。上から時計回り）。同じ名前の変数を作れば隠せる",
        ),
        BuiltinConst::Dir8 => d(
            "DIR8: [(int, int)]",
            "8 方向の差 `[(-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1), (-1, -1)]`（行, 列。上から時計回り）。同じ名前の変数を作れば隠せる",
        ),
        BuiltinConst::E => d(
            "E: float | f80",
            "ネイピア数（自然対数の底）。行き先の型で `float` か `f80` になる。同じ名前の変数（辺の数の `E` など）を作れば隠せる",
        ),
    }
}

/// `adj` の第 3 引数の印。
pub fn adj_mode(directed: bool) -> Doc {
    if directed {
        d("directed", "`adj` の第 3 引数：有向グラフにする")
    } else {
        d(
            "undirected",
            "`adj` の第 3 引数：無向グラフにする（辺を両向きに足す）",
        )
    }
}

/// 組み込みの名前付き引数。
pub fn named_arg(b: Builtin, name: &str) -> Option<Doc> {
    Some(match (b, name) {
        (Builtin::Print, "sep") => d("sep: str = \" \"", "値と値の間に出す文字列"),
        (Builtin::Print, "end") => d("end: str = \"\\n\"", "最後に出す文字列"),
        (Builtin::Digits | Builtin::FromDigits, "base") => d("base: int = 10", "基数（2 以上）"),
        (Builtin::Lis, "strict") => d(
            "strict: bool = true",
            "真なら狭義（同じ値を続けない）、偽なら広義",
        ),
        (Builtin::Segtree | Builtin::LazySegtree, "op") => {
            d("op = |x: S, y: S| -> S", "モノイドの演算")
        }
        (Builtin::Segtree | Builtin::LazySegtree, "e") => d("e = S", "モノイドの単位元"),
        (Builtin::LazySegtree, "mapping") => d(
            "mapping = |f: F, x: S| -> S",
            "作用素 f を要素 x に作用させる",
        ),
        (Builtin::LazySegtree, "composition") => d(
            "composition = |f: F, g: F| -> F",
            "先に g、後で f を適用した作用素",
        ),
        (Builtin::LazySegtree, "id") => d("id = F", "恒等の作用素。作用素の型はここから決まる"),
        _ => return None,
    })
}

/// 受け手の型の種類（メソッドの表を引くため）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Recv {
    Vec,
    Deque,
    /// `set`・`ordset`・`hashset`
    Set(CollTy),
    MultiSet,
    OrdMultiSet,
    Map(CollTy),
    Heap,
    Range,
    Option,
    Mint,
    Seg,
    Opaque(OpaqueTy),
    Str,
    Char,
    /// `int`・`i128`・`float`・`f80`
    Num,
    Other,
}

fn recv_of(t: &Ty) -> Recv {
    match t {
        Ty::Vec(_) => Recv::Vec,
        Ty::Coll(c, _) => match c {
            CollTy::Vec => Recv::Vec,
            CollTy::Deque => Recv::Deque,
            CollTy::Set | CollTy::OrdSet | CollTy::HashSet => Recv::Set(*c),
            CollTy::MultiSet => Recv::MultiSet,
            CollTy::OrdMultiSet => Recv::OrdMultiSet,
            CollTy::Map | CollTy::HashMap => Recv::Map(*c),
            CollTy::MinHeap | CollTy::MaxHeap => Recv::Heap,
            CollTy::Option => Recv::Option,
        },
        Ty::Range => Recv::Range,
        Ty::Str => Recv::Str,
        Ty::Char => Recv::Char,
        Ty::Int | Ty::I128 | Ty::Float | Ty::F80 => Recv::Num,
        Ty::Mint(_) | Ty::Dmint(_) => Recv::Mint,
        Ty::Acl(_) => Recv::Seg,
        Ty::Opaque(o) => Recv::Opaque(*o),
        _ => Recv::Other,
    }
}

/// 組み込みのメソッド。受け手の型ごとに書き方を変える。受け手が分からなければ名前だけで引く。
pub fn method(recv: Option<&Ty>, name: &str) -> Option<Doc> {
    let doc = method_text(recv, name)?;
    let r = recv.map(recv_of).unwrap_or(Recv::Other);
    Some(Doc {
        cost: method_cost(r, name),
        ..doc
    })
}

/// 受け手の種類ごとのメソッドの計算量（n は受け手の要素数）。分からないものは空。
fn method_cost(r: Recv, name: &str) -> &'static str {
    use Recv as R;
    match (r, name) {
        (R::Vec, "push" | "pop")
        | (R::Deque, "push_front" | "push_back" | "pop_front" | "pop_back") => "O(1)（償却）",
        (R::Vec, "sort" | "sort_by_key" | "sorted_by_key" | "sort_by_arg" | "sorted_by_arg") => {
            "O(n log n)"
        }
        (R::Num, "max" | "min" | "abs_diff") => "O(1)",
        (R::Num, "bit") => "O(1)",
        (R::Vec, "insert" | "remove_at" | "count" | "index") => "O(n)",
        (R::Vec, "extend") => "O(足す要素の数)（償却）",
        (R::Vec, "rev" | "dedup" | "map") | (R::Str, "rev" | "upper" | "lower") => "O(n)",
        (R::Str, "count" | "index" | "split" | "replace") => {
            "O(n)（文字列の長さ n。最悪は O(n × 探す文字列の長さ)）"
        }
        (R::Str, "starts_with" | "ends_with") => "O(len(t))",
        (R::Str, "join") => "O(結果の長さ)",
        (R::Char, _) => "O(1)",
        (R::Set(CollTy::HashSet), "insert" | "remove")
        | (R::Map(CollTy::HashMap), "remove" | "get") => "O(1)（平均）",
        (R::Set(CollTy::Set | CollTy::OrdSet), "insert" | "remove" | "ge" | "gt" | "le" | "lt") => {
            "O(log n)"
        }
        (R::Set(CollTy::OrdSet), "kth" | "rank") => "O(log n)",
        (R::Set(CollTy::Set | CollTy::OrdSet), "min") => "O(1)",
        (R::Set(CollTy::Set | CollTy::OrdSet), "max") => "O(log n)",
        (R::MultiSet, "insert" | "ge" | "gt" | "le" | "lt") => "O(log n)",
        (R::MultiSet, "remove_one") => "O(log n)",
        (R::MultiSet, "remove_all" | "count") => "O(log n + k)（k は消す個数・数える個数）",
        (
            R::OrdMultiSet,
            "insert" | "remove_one" | "count" | "kth" | "rank" | "ge" | "gt" | "le" | "lt" | "max",
        ) => "O(log n)",
        (R::OrdMultiSet, "remove_all") => "O((k + 1) log n)（k は消す個数）",
        (R::OrdMultiSet, "min") => "O(1)",
        (R::MultiSet, "min") => "O(1)",
        (R::MultiSet, "max") => "O(log n)",
        (R::Map(CollTy::Map), "remove" | "get" | "ge" | "gt" | "le" | "lt") => "O(log n)",
        (R::Option, "is_some" | "is_none" | "get") => "O(1)",
        (R::Heap, "push" | "pop") => "O(log n)",
        (R::Heap, "top") => "O(1)",
        (R::Range, "rev" | "step") => "O(1)",
        (R::Mint, "val") => "O(1)",
        (R::Mint, "inv") => "O(log P)（P は法）",
        (R::Seg, "set" | "prod" | "apply" | "max_right" | "min_left") => "O(log n)",
        (R::Seg, "get" | "all_prod") => "O(1)",
        (R::Opaque(OpaqueTy::Dsu), "merge" | "same" | "leader" | "size") => "O(α(n))（償却）",
        (R::Opaque(OpaqueTy::Dsu), "groups") => "O(n α(n))",
        (R::Opaque(OpaqueTy::IntervalSet), "insert" | "remove") => "O(log n)（償却）",
        (R::Opaque(OpaqueTy::IntervalSet), "get" | "mex" | "covered") => "O(log n)",
        (R::Opaque(OpaqueTy::IntervalSet), "covered_len") => "O(1)",
        (R::Opaque(OpaqueTy::RollingHash), "get") => "O(1)",
        (R::Opaque(OpaqueTy::RollingHash), "lcp") => "O(log n)",
        (R::Opaque(OpaqueTy::Fenwick), "add" | "sum") => "O(log n)",
        (R::Opaque(OpaqueTy::SccGraph), "add_edge") => "O(1)（償却）",
        (R::Opaque(OpaqueTy::SccGraph), "scc") => "O(n + m)",
        (R::Opaque(OpaqueTy::MfGraph), "add_edge") => "O(1)（償却）",
        (R::Opaque(OpaqueTy::MfGraph), "flow") => "O(V² E)（最悪。V は頂点数、E は辺数）",
        (R::Opaque(OpaqueTy::McfGraph), "add_edge") => "O(1)（償却）",
        (R::Opaque(OpaqueTy::McfGraph), "flow") => "O(F E log V)（最悪。F は流量）",
        (R::Opaque(OpaqueTy::TwoSat), "add_clause") => "O(1)（償却）",
        (R::Opaque(OpaqueTy::TwoSat), "satisfiable" | "answer") => "O(n + m)",
        _ => "",
    }
}

fn method_text(recv: Option<&Ty>, name: &str) -> Option<Doc> {
    use Recv as R;
    let r = recv.map(recv_of).unwrap_or(R::Other);
    let ordered = matches!(
        r,
        R::Set(CollTy::Set | CollTy::OrdSet) | R::MultiSet | R::OrdMultiSet
    );
    Some(match (r, name) {
        (R::Vec | R::Other, "push") => d("a.push(x: T)", "末尾に足す"),
        (R::Vec | R::Other, "pop") => d("a.pop() -> T", "末尾を取り出す。空ならエラー"),
        (R::Num, "max") => d(
            "x.max(y: J) -> J",
            "x と y の大きい方（`max(x, y)` と同じ）。型が違えば暗黙の型変換でそろえる",
        ),
        (R::Num, "min") => d(
            "x.min(y: J) -> J",
            "x と y の小さい方（`min(x, y)` と同じ）。型が違えば暗黙の型変換でそろえる",
        ),
        (R::Num, "abs_diff") => d(
            "x.abs_diff(y: J) -> J",
            "x と y の差の絶対値（`abs_diff(x, y)` と同じ）。型が違えば暗黙の型変換でそろえる。結果が収まらなければエラー",
        ),
        (R::Num | R::Other, "bit") => d(
            "x.bit(i: int) -> bool",
            "x の下から i 番目（0 始まり）のビットが立っているか。負の x は 2 の補数で見る",
        ),
        (R::Vec, "insert") => d(
            "a.insert(i: int, x: T)",
            "x が a[i] になるように入れ、後ろを 1 つずらす（0 <= i <= len(a)）",
        ),
        (R::Vec | R::Other, "remove_at") => d(
            "a.remove_at(i: int) -> T",
            "a[i] を消し、後ろを前に詰める。消した値を返す",
        ),
        (R::Vec | R::Other, "index") => d(
            "a.index(x: T) -> int\na.index(x: T, d: int) -> int",
            "x と等しい最初の要素の添字。無ければ d、d を書いていなければエラー",
        ),
        (R::Vec | R::Other, "extend") => d(
            "a.extend(b: [T])",
            "b の要素をすべて末尾に足す（`a += b` と同じ）",
        ),
        (R::Vec, "count") => d("a.count(x: T) -> int", "x と等しい要素の数"),
        (R::Vec | R::Other, "sort") => d("a.sort()", "その場で昇順に並べる"),
        (R::Str, "count") => d(
            "s.count(t: str | char) -> int",
            "s の中に t が重ならずに現れる回数。t が空ならエラー",
        ),
        (R::Str, "index") => d(
            "s.index(t: str | char) -> int\ns.index(t: str | char, d: int) -> int",
            "s の中に t が最初に現れる位置。無ければ d、d を書いていなければエラー。t が空ならエラー",
        ),
        (R::Str | R::Other, "starts_with") => {
            d("s.starts_with(t: str | char) -> bool", "s が t で始まるか")
        }
        (R::Str | R::Other, "ends_with") => {
            d("s.ends_with(t: str | char) -> bool", "s が t で終わるか")
        }
        (R::Str | R::Other, "split") => d(
            "s.split(t: str | char) -> [str]",
            "s を t で区切った配列。続いた区切りの間は空文字列になる。t が空ならエラー",
        ),
        (R::Str | R::Other, "replace") => d(
            "s.replace(a: str | char, b: str | char) -> str",
            "s の中の a をすべて b に置き換えた新しい文字列。a が空ならエラー",
        ),
        (R::Str | R::Other, "upper") => d(
            "s.upper() -> str",
            "ASCII の英小文字を大文字にした新しい文字列",
        ),
        (R::Str | R::Other, "lower") => d(
            "s.lower() -> str",
            "ASCII の英大文字を小文字にした新しい文字列",
        ),
        (R::Str | R::Other, "join") => d(
            "sep.join(a: [str]) -> str",
            "a の要素を sep でつないだ文字列",
        ),
        (R::Char | R::Other, "is_digit") => d("c.is_digit() -> bool", "`0`〜`9` か"),
        (R::Char | R::Other, "is_alpha") => d("c.is_alpha() -> bool", "ASCII の英字か"),
        (R::Char | R::Other, "is_upper") => d("c.is_upper() -> bool", "ASCII の英大文字か"),
        (R::Char | R::Other, "is_lower") => d("c.is_lower() -> bool", "ASCII の英小文字か"),
        (R::Str, "rev") => d("s.rev()", "文字列をその場で逆順にする（値を返さない）"),
        (R::Vec | R::Other, "rev") => d("a.rev()", "配列をその場で逆順にする（値を返さない）"),
        (R::Vec | R::Other, "dedup") => d("a.dedup()", "隣り合う同じ要素を 1 つにする"),
        (R::Vec | R::Other, "sorted_by_key") => d(
            "a.sorted_by_key(f: |x: T| -> K) -> [T]",
            "f の値の昇順に並べた新しい配列（安定）。a は変わらない",
        ),
        (R::Vec | R::Other, "sort_by_arg") => d(
            "a.sort_by_arg()",
            "偏角の昇順にその場で並べる（安定）。要素は `(x, y)` で始まる int のタプル。x 軸の正の向きから反時計回りで、原点は先頭。誤差は出ない",
        ),
        (R::Vec | R::Other, "sorted_by_arg") => d(
            "a.sorted_by_arg() -> [T]",
            "偏角の昇順に並べた新しい配列（安定）。並び方は `sort_by_arg` と同じ。a は変わらない",
        ),
        (R::Vec | R::Other, "sort_by_key") => d(
            "a.sort_by_key(f: |x: T| -> K)",
            "キー `f(x)` の昇順にその場で並べる",
        ),
        (R::Vec | R::Other, "map") => {
            d("a.map(f: |x: T| -> U) -> [U]", "各要素に `f` を当てた配列")
        }
        (R::Deque | R::Other, "push_front") => d("q.push_front(x: T)", "先頭に足す"),
        (R::Deque | R::Other, "push_back") => d("q.push_back(x: T)", "末尾に足す"),
        (R::Deque | R::Other, "pop_front") => {
            d("q.pop_front() -> T", "先頭を取り出す。空ならエラー")
        }
        (R::Deque | R::Other, "pop_back") => d("q.pop_back() -> T", "末尾を取り出す。空ならエラー"),
        (R::Set(_) | R::MultiSet | R::OrdMultiSet | R::Other, "insert") => {
            d("s.insert(x: T)", "要素を足す")
        }
        (R::Set(_), "remove") => d("s.remove(x: T)", "要素を消す（無くてもよい）"),
        (R::Map(_), "remove") => d("m.remove(k: K)", "キーを消す（無くてもよい）"),
        (R::Other, "remove") => d("s.remove(x)", "要素（map ならキー）を消す"),
        (R::MultiSet | R::OrdMultiSet | R::Other, "remove_one") => {
            d("s.remove_one(x: T)", "同じ値を 1 つだけ消す")
        }
        (R::MultiSet | R::OrdMultiSet | R::Other, "remove_all") => {
            d("s.remove_all(x: T)", "同じ値をすべて消す")
        }
        (R::MultiSet | R::OrdMultiSet | R::Other, "count") => {
            d("s.count(x: T) -> int", "同じ値の個数")
        }
        (_, "ge") if ordered => d(
            "s.ge(x: T[, d: T]) -> T",
            "x 以上の最小の要素。無ければ `d`、`d` も無ければエラー",
        ),
        (_, "gt") if ordered => d(
            "s.gt(x: T[, d: T]) -> T",
            "x より大きい最小の要素。無ければ `d`、`d` も無ければエラー",
        ),
        (_, "le") if ordered => d(
            "s.le(x: T[, d: T]) -> T",
            "x 以下の最大の要素。無ければ `d`、`d` も無ければエラー",
        ),
        (_, "lt") if ordered => d(
            "s.lt(x: T[, d: T]) -> T",
            "x 未満の最大の要素。無ければ `d`、`d` も無ければエラー",
        ),
        (R::Map(CollTy::Map), "ge" | "gt" | "le" | "lt") => d(
            "m.ge(k: K[, d: (K, V)]) -> (K, V)",
            "キーで探し、`(キー, 値)` を返す（ge・gt・le・lt）",
        ),
        (R::Other, "ge" | "gt" | "le" | "lt") => d(
            "s.ge(x[, d])",
            "順序付きコレクションの探索（ge：以上、gt：より大きい、le：以下、lt：未満）",
        ),
        (_, "min") if ordered || r == R::Other => d("s.min() -> T", "最小の要素。空ならエラー"),
        (_, "max") if ordered || r == R::Other => d("s.max() -> T", "最大の要素。空ならエラー"),
        (R::Set(CollTy::OrdSet) | R::OrdMultiSet | R::Other, "kth") => d(
            "s.kth(i: int) -> T",
            "小さい方から i 番目（0 始まり）の要素。範囲外ならエラー",
        ),
        (R::Set(CollTy::OrdSet) | R::OrdMultiSet | R::Other, "rank") => d(
            "s.rank(x: T) -> int",
            "x 未満の要素の数（x が無くてもよい）",
        ),
        (R::Option | R::Other, "is_some") => d("o.is_some() -> bool", "値が有れば true"),
        (R::Option | R::Other, "is_none") => d("o.is_none() -> bool", "値が無ければ true"),
        (R::Option, "get") => d(
            "o.get() -> T\no.get(d: T) -> T",
            "中の値。無ければ d、d を書いていなければエラー",
        ),
        (R::Map(_) | R::Other, "get") => d(
            "m.get(k: K, d: V) -> V",
            "キーがあればその値、無ければ `d`（要素を足さない）",
        ),
        (R::Heap, "push") => d("h.push(x: T)", "要素を足す"),
        (R::Heap, "pop") => d(
            "h.pop() -> T",
            "先頭（minheap なら最小、maxheap なら最大）を取り出す。空ならエラー",
        ),
        (R::Heap | R::Other, "top") => d("h.top() -> T", "先頭の要素。空ならエラー"),
        (R::Range, "rev") => d("r.rev() -> range", "逆向きの新しい範囲"),
        (R::Range | R::Other, "step") => d("r.step(k: int) -> range", "k 個おきの新しい範囲"),
        (R::Mint | R::Other, "val") => d("x.val() -> int", "modint の値（0 以上 mod 未満）"),
        (R::Mint | R::Other, "inv") => d("x.inv() -> 同じ型", "逆元"),
        (R::Seg | R::Other, "set") => d("seg.set(p: int, x: S)", "p 番目を x にする"),
        (R::Seg, "get") => d("seg.get(p: int) -> S", "p 番目の要素"),
        (R::Seg | R::Other, "prod") => d(
            "seg.prod(l: int, r: int) -> S\nseg.prod(r: range) -> S",
            "[l, r) の積。`seg.prod(l..r)`・`seg.prod(l..=r)` とも書ける（歩幅が 1 でない範囲はエラー）",
        ),
        (R::Seg | R::Other, "all_prod") => d("seg.all_prod() -> S", "全体の積"),
        (R::Seg | R::Other, "apply") => d(
            "seg.apply(p: int, f: F)\nseg.apply(l: int, r: int, f: F)\nseg.apply(r: range, f: F)",
            "作用素 f を p 番目か [l, r) に作用させる（遅延セグ木）。`seg.apply(l..r, f)`・`seg.apply(l..=r, f)` とも書ける（歩幅が 1 でない範囲はエラー）",
        ),
        (R::Seg | R::Other, "max_right") => d(
            "seg.max_right(l: int, g: |x: S| -> bool) -> int",
            "g が真であり続ける最大の r",
        ),
        (R::Seg | R::Other, "min_left") => d(
            "seg.min_left(r: int, g: |x: S| -> bool) -> int",
            "g が真であり続ける最小の l",
        ),
        (R::Opaque(OpaqueTy::IntervalSet), "insert") => d(
            "s.insert(r: range)",
            "区間 `l..r` を足す。重なる区間・隣り合う区間とは 1 つにまとめる。空の範囲なら何もしない",
        ),
        (R::Opaque(OpaqueTy::IntervalSet), "remove") => d(
            "s.remove(r: range)",
            "`l..r` に入る整数を取り除く（区間を切る）。空の範囲なら何もしない",
        ),
        (R::Opaque(OpaqueTy::IntervalSet), "get") => d(
            "s.get(x: int) -> (int, int)\ns.get(x: int, d: (int, int)) -> (int, int)",
            "x を含む区間 `(l, r)`（r は含まない）。無ければ d、d を書いていなければエラー",
        ),
        (R::Opaque(OpaqueTy::IntervalSet) | R::Other, "covered") => d(
            "s.covered(r: range) -> bool",
            "`l..r` のすべての整数がどれかの区間に入っているか。空の範囲なら true",
        ),
        (R::Opaque(OpaqueTy::IntervalSet) | R::Other, "covered_len") => d(
            "s.covered_len() -> int",
            "区間の長さの合計（入っている整数の個数）",
        ),
        (R::Opaque(OpaqueTy::IntervalSet) | R::Other, "mex") => d(
            "s.mex(x: int = 0) -> int",
            "x 以上で、どの区間にも入っていない最小の整数",
        ),
        (R::Opaque(OpaqueTy::RollingHash), "get") => d(
            "h.get(r: range) -> int",
            "`l..r` の部分列のハッシュ値。中身が同じなら同じ値になる。空の範囲は 0",
        ),
        (R::Opaque(OpaqueTy::RollingHash) | R::Other, "lcp") => d(
            "h.lcp(i: int, j: int) -> int",
            "i から始まる部分と j から始まる部分の、最長共通接頭辞の長さ",
        ),
        (R::Opaque(OpaqueTy::Dsu) | R::Other, "merge") => d(
            "uf.merge(a: int, b: int) -> int",
            "a と b を同じ組にし、代表を返す",
        ),
        (R::Opaque(OpaqueTy::Dsu) | R::Other, "same") => {
            d("uf.same(a: int, b: int) -> bool", "a と b が同じ組か")
        }
        (R::Opaque(OpaqueTy::Dsu) | R::Other, "leader") => {
            d("uf.leader(a: int) -> int", "a の組の代表")
        }
        (R::Opaque(OpaqueTy::Dsu) | R::Other, "size") => {
            d("uf.size(a: int) -> int", "a の組の大きさ")
        }
        (R::Opaque(OpaqueTy::Dsu) | R::Other, "groups") => {
            d("uf.groups() -> [[int]]", "組ごとの頂点の列")
        }
        (R::Opaque(OpaqueTy::Fenwick) | R::Other, "add") => {
            d("fw.add(p: int, x: int)", "p 番目に x を足す")
        }
        (R::Opaque(OpaqueTy::Fenwick) | R::Other, "sum") => d(
            "fw.sum(l: int, r: int) -> int\nfw.sum(r: range) -> int",
            "[l, r) の和。`fw.sum(l..r)`・`fw.sum(l..=r)` とも書ける（歩幅が 1 でない範囲はエラー）",
        ),
        (R::Opaque(OpaqueTy::SccGraph), "add_edge") => {
            d("g.add_edge(a: int, b: int)", "辺 a → b を足す")
        }
        (R::Opaque(OpaqueTy::MfGraph), "add_edge") => d(
            "g.add_edge(a: int, b: int, cap: int) -> int",
            "容量 cap の辺を足し、辺の番号を返す",
        ),
        (R::Opaque(OpaqueTy::McfGraph), "add_edge") => d(
            "g.add_edge(a: int, b: int, cap: int, cost: int) -> int",
            "容量 cap・費用 cost の辺を足し、辺の番号を返す",
        ),
        (R::Other, "add_edge") => d("g.add_edge(a, b, ...)", "辺を足す"),
        (R::Opaque(OpaqueTy::SccGraph) | R::Other, "scc") => d(
            "g.scc() -> [[int]]",
            "強連結成分をトポロジカル順に並べたもの",
        ),
        (R::Opaque(OpaqueTy::MfGraph), "flow") => {
            d("g.flow(s: int, t: int) -> int", "s から t への最大流")
        }
        (R::Opaque(OpaqueTy::McfGraph), "flow") => d(
            "g.flow(s: int, t: int) -> (int, int)",
            "s から t への最小費用流。`(流量, 費用)`",
        ),
        (R::Other, "flow") => d("g.flow(s, t)", "s から t へ流す"),
        (R::Opaque(OpaqueTy::TwoSat) | R::Other, "add_clause") => d(
            "ts.add_clause(i: int, f: bool, j: int, g: bool)",
            "節 (x_i = f) ∨ (x_j = g) を足す",
        ),
        (R::Opaque(OpaqueTy::TwoSat) | R::Other, "satisfiable") => {
            d("ts.satisfiable() -> bool", "充足可能か")
        }
        (R::Opaque(OpaqueTy::TwoSat) | R::Other, "answer") => {
            d("ts.answer() -> [bool]", "充足する割り当て")
        }
        _ => return None,
    })
}

/// 型推論の呼び出し先の表に入るメソッドの名前。
pub use kpc_sema::hir::METHOD_NAMES;

/// メソッドの形でも呼べる組み込み関数（型推論 9.1）。
const METHOD_FORM: &[Builtin] = &[
    Builtin::Len,
    Builtin::Max,
    Builtin::Min,
    Builtin::AbsDiff,
    Builtin::Sum,
    Builtin::Sorted,
    Builtin::Reversed,
    Builtin::ArgMax,
    Builtin::ArgMin,
    Builtin::MaxByKey,
    Builtin::MinByKey,
    Builtin::Find,
    Builtin::Fold,
    Builtin::All,
    Builtin::Any,
    Builtin::Enumerate,
    Builtin::Prefix,
    Builtin::Compress,
    Builtin::Rle,
];

/// 受け手の型 `t` で呼べる組み込みのメソッド（名前と説明。補完の `式.` の後。LSP 7.9）。
/// 受け手の種類が分からない型（数など）には何も返さない。
pub fn methods_for(t: &Ty) -> Vec<(&'static str, Doc)> {
    let r = recv_of(t);
    if r == Recv::Other {
        return Vec::new();
    }
    let mut out: Vec<(&'static str, Doc)> = Vec::new();
    if r != Recv::Other {
        for n in METHOD_NAMES {
            if let Some(d) = method(Some(t), n)
                && !out.iter().any(|(m, _)| m == n)
            {
                out.push((n, d));
            }
        }
    }
    let coll = matches!(
        r,
        Recv::Vec
            | Recv::Deque
            | Recv::Set(_)
            | Recv::MultiSet
            | Recv::OrdMultiSet
            | Recv::Map(_)
            | Recv::Heap
    );
    for b in METHOD_FORM {
        let ok = match t {
            Ty::Str => matches!(
                b,
                Builtin::Len | Builtin::Sorted | Builtin::Reversed | Builtin::Rle
            ),
            Ty::Vec(_) => *b != Builtin::AbsDiff,
            _ if matches!(
                b,
                Builtin::MaxByKey
                    | Builtin::MinByKey
                    | Builtin::Find
                    | Builtin::Fold
                    | Builtin::ArgMax
                    | Builtin::ArgMin
                    | Builtin::AbsDiff
            ) && r != Recv::Num =>
            {
                false
            }
            Ty::Int | Ty::I128 | Ty::Float | Ty::F80 => {
                matches!(b, Builtin::Max | Builtin::Min | Builtin::AbsDiff)
            }
            Ty::Range => matches!(b, Builtin::Len | Builtin::Sum),
            _ => coll,
        };
        let name = b.name();
        if ok && !out.iter().any(|(m, _)| *m == name) {
            let doc = method(Some(t), name).unwrap_or_else(|| builtin(*b));
            out.push((name, doc));
        }
    }
    out
}

/// 説明の書き方のどれかに引数があるか（`a.pop() -> T` なら無い）。
pub fn sig_has_args(sig: &str) -> bool {
    sig.lines()
        .any(|l| l.split_once('(').is_some_and(|(_, r)| !r.starts_with(')')))
}

/// `受け手.名前(…)` と呼ぶときに引数があるか。組み込み関数のメソッドの形（`a.sum()`）は、受け手が
/// 第 1 引数なので、説明の書き方（`sum(a: …)`）からは決められない。
pub fn method_has_args(name: &str, doc: &Doc) -> bool {
    match METHOD_FORM.iter().find(|b| b.name() == name) {
        Some(b) if doc.sig.starts_with(name) => matches!(
            b,
            Builtin::MaxByKey | Builtin::MinByKey | Builtin::Find | Builtin::Fold
        ),
        _ => sig_has_args(doc.sig),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_has_doc() {
        // `Builtin::ALL` は名前と種類の表。`builtin` は `_` なしの match なので、ここで全種類を通す。
        for (name, b) in Builtin::ALL {
            let doc = builtin(*b);
            assert!(
                doc.sig.starts_with(name),
                "{name} の型の書き方が名前で始まらない: {}",
                doc.sig
            );
            assert!(!doc.desc.is_empty(), "{name} の説明が空");
        }
        let mut names: Vec<&str> = Builtin::ALL.iter().map(|(n, _)| *n).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), Builtin::ALL.len(), "Builtin::ALL に重複がある");
    }

    #[test]
    fn typo_candidates_match_the_docs() {
        // 「もしかして」の候補（`kpc_sema::methods`）は、補完に出るメソッドと同じ
        let int = || Ty::Int;
        let mut types = vec![
            Ty::Vec(Box::new(int())),
            Ty::Str,
            Ty::Char,
            Ty::Range,
            Ty::Mint(998244353),
        ];
        use CollTy as C;
        for c in [
            C::Deque,
            C::Set,
            C::MultiSet,
            C::OrdSet,
            C::OrdMultiSet,
            C::HashSet,
            C::MinHeap,
            C::MaxHeap,
            C::Map,
            C::HashMap,
            C::Option,
        ] {
            types.push(Ty::Coll(c, vec![int(); c.arity()]));
        }
        use OpaqueTy as O;
        for o in [
            O::Dsu,
            O::Fenwick,
            O::SccGraph,
            O::MfGraph,
            O::McfGraph,
            O::TwoSat,
            O::IntervalSet,
            O::RollingHash,
        ] {
            types.push(Ty::Opaque(o));
        }
        for t in types {
            let sorted = |mut v: Vec<&'static str>| {
                v.sort_unstable();
                v.dedup();
                v
            };
            let docs = sorted(methods_for(&t).iter().map(|(n, _)| *n).collect());
            assert_eq!(sorted(kpc_sema::methods::builtin_methods(&t)), docs, "{t}");
        }
    }

    #[test]
    fn every_builtin_shows_a_cost() {
        // 計算量は `builtin_cost` の全件 match で書いてあり、説明の文に「計算量：」として出る
        for (name, b) in Builtin::ALL {
            let text = builtin(*b).text();
            assert!(
                text.contains("\n\n計算量："),
                "{name} に計算量が無い: {text}"
            );
        }
        assert!(constant(BuiltinConst::Inf).text().ends_with("計算量：O(1)"));
    }

    #[test]
    fn method_costs_depend_on_the_receiver() {
        let ord = Ty::Coll(CollTy::OrdSet, vec![Ty::Str]);
        let hash = Ty::Coll(CollTy::HashSet, vec![Ty::Str]);
        assert_eq!(method(Some(&ord), "insert").unwrap().cost, "O(log n)");
        assert_eq!(method(Some(&hash), "insert").unwrap().cost, "O(1)（平均）");
        assert_eq!(method(Some(&ord), "min").unwrap().cost, "O(1)");
        let v = Ty::Vec(Box::new(Ty::Str));
        assert_eq!(method(Some(&v), "sort").unwrap().cost, "O(n log n)");
        // 受け手が分からないときは計算量を付けない
        assert_eq!(method(None, "push").unwrap().cost, "");
    }

    /// 補完に出るメソッドには、受け手のどの型でも計算量がある。
    #[test]
    fn every_method_shows_a_cost() {
        use CollTy as C;
        let int = || Ty::Int;
        let mut tys = vec![
            Ty::Vec(Box::new(Ty::Int)),
            Ty::Str,
            Ty::Char,
            Ty::Range,
            Ty::Mint(998244353),
            Ty::Int,
            Ty::F80,
        ];
        for c in [
            C::Deque,
            C::Set,
            C::OrdSet,
            C::HashSet,
            C::MultiSet,
            C::OrdMultiSet,
            C::MinHeap,
            C::MaxHeap,
            C::Option,
        ] {
            tys.push(Ty::Coll(c, vec![int()]));
        }
        for c in [C::Map, C::HashMap] {
            tys.push(Ty::Coll(c, vec![int(), int()]));
        }
        use OpaqueTy as O;
        for o in [
            O::Dsu,
            O::Fenwick,
            O::SccGraph,
            O::MfGraph,
            O::McfGraph,
            O::TwoSat,
            O::IntervalSet,
            O::RollingHash,
        ] {
            tys.push(Ty::Opaque(o));
        }
        for t in &tys {
            let ms = methods_for(t);
            assert!(!ms.is_empty(), "{t}");
            for (n, doc) in ms {
                assert!(!doc.cost.is_empty(), "{t} の {n} に計算量が無い");
            }
        }
    }

    #[test]
    fn every_builtin_method_has_doc() {
        for n in METHOD_NAMES {
            assert!(method(None, n).is_some(), "{n} の説明が無い");
        }
        let fw = Ty::Opaque(OpaqueTy::Fenwick);
        assert_eq!(
            method(Some(&fw), "sum").unwrap().sig,
            "fw.sum(l: int, r: int) -> int\nfw.sum(r: range) -> int"
        );
        let mcf = Ty::Opaque(OpaqueTy::McfGraph);
        assert!(
            method(Some(&mcf), "flow")
                .unwrap()
                .sig
                .ends_with("(int, int)")
        );
        assert_eq!(method(Some(&Ty::Str), "rev").unwrap().sig, "s.rev()");
        let names: Vec<&str> = methods_for(&Ty::Str).iter().map(|(n, _)| *n).collect();
        for n in ["rev", "split", "join", "len", "sorted", "reversed", "rle"] {
            assert!(names.contains(&n), "{n}: {names:?}");
        }
        assert!(
            method(Some(&Ty::Range), "rev")
                .unwrap()
                .sig
                .contains("range")
        );
    }
}
