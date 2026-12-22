//! `kpc profile`（`docs/design/visual.md` 2 章）：行ごとの実行回数の読み取りと表示。

/// 計測した C++ が書いた結果。
#[derive(Debug, PartialEq)]
pub struct Profile {
    /// 最後まで動いたか（偽なら時間切れで、`lines` はそこまでの回数）。
    pub finished: bool,
    /// （元の行, 回数）。行の順。文の無い行は入らない。
    pub lines: Vec<(u32, u64)>,
}

/// `runtime/prof.cpp` の書く JSON を読む。
pub fn parse(json: &str) -> Option<Profile> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let lines = v["lines"].as_array()?.iter().map(|l| {
        let line = u32::try_from(l["line"].as_u64()?).ok()?;
        Some((line, l["count"].as_u64()?))
    });
    Some(Profile {
        finished: v["finished"].as_bool()?,
        lines: lines.collect::<Option<_>>()?,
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
