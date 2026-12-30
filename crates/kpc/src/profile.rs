//! `kpc profile`（`docs/design/visual.md` 2 章）：行ごとの実行回数の読み取りと表示。

/// 計測した C++ が書いた結果。
#[derive(Debug, PartialEq)]
pub struct Profile {
    /// 最後まで動いたか（偽なら時間切れで、`lines` はそこまでの回数）。
    pub finished: bool,
    /// （元の行, 回数）。行の順。文の無い行は入らない。
    pub lines: Vec<(u32, u64)>,
    /// 要素をなめる操作（行・操作の名前の順）。
    pub scans: Vec<Scan>,
}

/// `a.insert(i, x)` や `x in a` のように、1 回で多くの要素を触る操作の合計。
#[derive(Debug, PartialEq)]
pub struct Scan {
    pub line: u32,
    /// `insert`・`in`・`sum` など（`docs/design/visual.md` 2.5）。
    pub op: String,
    /// 呼んだ回数。
    pub calls: u64,
    /// 触った要素の数の合計。
    pub items: u64,
}

impl Scan {
    /// 本当に時間がかかっているか。手元で測ると 1 要素は約 0.4 ナノ秒（並べ替えは約 20 ナノ秒）なので、
    /// 0.2 秒を超えるくらいから遅いとみなす。1 回だけの操作は、書き方を変えても速くならないので除く。
    pub fn slow(&self) -> bool {
        let limit = match self.op.as_str() {
            "sort" | "sorted" => 10_000_000,
            _ => 500_000_000,
        };
        self.calls > 1 && self.items >= limit
    }

    /// （操作の書き方, 何に時間がかかるか, 直し方）
    fn advice(&self) -> (&str, &str, &str) {
        match self.op.as_str() {
            "in" => (
                "x in a",
                "見つかるまで前から順に調べる",
                "`set` か `hashset` に入れて調べる。値が小さい整数なら `[bool]` の印でもよい",
            ),
            "index" => (
                "index",
                "見つかるまで前から順に調べる",
                "値から位置を引く `map`（値が小さい整数なら配列）を先に作っておく",
            ),
            "count" => (
                "count",
                "全部の要素を調べる",
                "値ごとの個数を `map` か配列に数えておく",
            ),
            "insert" | "remove_at" => (
                &self.op,
                "後ろの要素を 1 つずつずらす",
                "先頭と末尾だけなら `deque`、小さい順に保つためなら `ordset`・`ordmultiset` を使う",
            ),
            "sum" => (
                "sum",
                "全部の要素を足す",
                "`p = prefix(a)` を 1 回作って `p[r] - p[l]` で引く。途中で値が変わるなら `fenwick`、全体の合計だけなら変数で持つ",
            ),
            "max" | "min" | "argmax" | "argmin" => (
                &self.op,
                "全部の要素を調べる",
                "これまでの最大・最小を変数で持つ。取り出しながらなら `maxheap`・`minheap`、区間なら `segtree` を使う",
            ),
            "sort" | "sorted" => (
                &self.op,
                "毎回並べ替える",
                "ループの外で 1 回だけ並べ替える。要素を足しながらなら `multiset`・`minheap` を使う",
            ),
            "rev" | "reversed" => (
                &self.op,
                "全部の要素を写す",
                "逆から読むだけなら `for i in (0..n).rev()` や `a[^(i + 1)]` を使う",
            ),
            "slice" => (
                "a[l..r]",
                "切り出すたびに新しい配列・文字列に写す",
                "写さずに `for i in l..r` で元の `a[i]` を読む。文字列を比べるだけなら `rolling_hash` を使う",
            ),
            "+" => (
                "a + b",
                "足すたびに全部を写した新しい配列を作る",
                "末尾に足すなら `a += b` か `a.push(x)` を使う",
            ),
            "s = s +" => (
                "s = s + x",
                "足すたびに文字列の全部を写す",
                "`s += x` と書く",
            ),
            op => (op, "多くの要素を触る", "ループの外に出せないか考える"),
        }
    }
}

/// 遅い書き方の警告（重い順）。無ければ空。
pub fn slow_notes(name: &str, p: &Profile) -> String {
    let mut v: Vec<&Scan> = p.scans.iter().filter(|s| s.slow()).collect();
    v.sort_by(|a, b| b.items.cmp(&a.items).then(a.line.cmp(&b.line)));
    let mut out = String::new();
    for s in v {
        let (what, why, fix) = s.advice();
        out.push_str(&format!(
            "{name}:{}: 遅い書き方: `{what}` は{why}。{} 回で合計 {} 個の要素を触った\n  = 直し方: {fix}\n",
            s.line,
            commas(s.calls),
            commas(s.items),
        ));
    }
    out
}

fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `runtime/prof.cpp` の書く JSON を読む。
pub fn parse(json: &str) -> Option<Profile> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let lines = v["lines"].as_array()?.iter().map(|l| {
        let line = u32::try_from(l["line"].as_u64()?).ok()?;
        Some((line, l["count"].as_u64()?))
    });
    let scans = v["scans"].as_array().into_iter().flatten().map(|s| {
        Some(Scan {
            line: u32::try_from(s["line"].as_u64()?).ok()?,
            op: s["op"].as_str()?.to_string(),
            calls: s["calls"].as_u64()?,
            items: s["items"].as_u64()?,
        })
    });
    Some(Profile {
        finished: v["finished"].as_bool()?,
        lines: lines.collect::<Option<_>>()?,
        scans: scans.collect::<Option<_>>()?,
    })
}

/// 色の段（0 = 緑 〜 4 = 赤）。桁で決める：最大の回数との比の対数。1 回以下は常に緑。
pub fn heat(count: u64, max: u64) -> usize {
    if count <= 1 || max <= 1 {
        return 0;
    }
    let r = (count as f64).ln() / (max as f64).ln();
    ((r * 5.0) as usize).min(4)
}

/// 元のコードの左に回数を付ける。`color` なら背景に色を付ける。
pub fn render(text: &[u8], p: &Profile, color: bool) -> String {
    const BG: [u8; 5] = [22, 64, 94, 130, 124]; // 256 色。緑・黄緑・黄・橙・赤
    let max = p.lines.iter().map(|l| l.1).max().unwrap_or(0);
    let w = max.to_string().len().max(4);
    let mut out = String::new();
    let text = String::from_utf8_lossy(text);
    for (i, l) in text.lines().enumerate() {
        let n = p.lines.iter().find(|x| x.0 as usize == i + 1).map(|x| x.1);
        let count = n.map(|n| n.to_string()).unwrap_or_default();
        match n {
            Some(n) if color && n > 0 => {
                let bg = BG[heat(n, max)];
                out.push_str(&format!("\x1b[48;5;{bg}m{count:>w$}\x1b[0m | {l}\n"));
            }
            _ => out.push_str(&format!("{count:>w$} | {l}\n")),
        }
    }
    out
}
