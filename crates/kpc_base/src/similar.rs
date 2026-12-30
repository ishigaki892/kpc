//! 打ち間違いの候補（「もしかして `print`」）。

/// 1 文字の抜け・余り・違い・隣り合う 2 文字の入れ替えを 1 と数える距離。
fn distance(a: &[char], b: &[char]) -> usize {
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, x) in d[0].iter_mut().enumerate() {
        *x = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let sub = d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let mut v = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
        }
    }
    d[a.len()][b.len()]
}

/// 近さ（小さいほど近い）。打ち間違いと言えないほど違えば None。短い名前は別の名前のことが多いので、
/// 3 文字以下は入れ替え（`asn` と `ans`）と大文字・小文字の違い（`n` と `N`）だけを認める。
fn closeness(word: &str, cand: &str) -> Option<usize> {
    if word == cand {
        return None;
    }
    if word.eq_ignore_ascii_case(cand) {
        return Some(0);
    }
    let (a, b): (Vec<char>, Vec<char>) = (word.chars().collect(), cand.chars().collect());
    if a.len().min(b.len()) <= 3 {
        let (mut x, mut y) = (a.clone(), b.clone());
        x.sort_unstable();
        y.sort_unstable();
        return (a.len() == 3 && x == y && distance(&a, &b) == 1).then_some(1);
    }
    let limit = if a.len() <= 5 { 1 } else { 2 };
    if a.len().abs_diff(b.len()) > limit || a.len().max(b.len()) > 64 {
        return None;
    }
    Some(distance(&a, &b)).filter(|d| *d <= limit)
}

/// `word` の打ち間違いらしい候補。同じ近さなら先に渡したもの。
pub fn similar<'a>(word: &str, cands: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut best: Option<(usize, &str)> = None;
    for c in cands {
        if let Some(d) = closeness(word, c)
            && best.is_none_or(|(b, _)| d < b)
        {
            best = Some((d, c));
        }
    }
    best.map(|(_, c)| c)
}

#[cfg(test)]
mod tests {
    use super::similar;

    #[test]
    fn picks_only_plausible_typos() {
        let f = |w: &str| {
            similar(
                w,
                ["abs", "print", "ans", "N", "dijkstra", "sorted", "sort"],
            )
        };
        assert_eq!(f("pritn"), Some("print"));
        assert_eq!(f("prnt"), Some("print"));
        assert_eq!(f("asn"), Some("ans"));
        assert_eq!(f("n"), Some("N"));
        assert_eq!(f("djikstar"), Some("dijkstra"));
        assert_eq!(f("sorte"), Some("sorted"));
        // 短い名前の 1 文字違いは別の名前とみなす
        assert_eq!(f("any"), None);
        assert_eq!(f("m"), None);
        assert_eq!(f("bfs"), None);
        assert_eq!(f("print"), None);
    }
}
