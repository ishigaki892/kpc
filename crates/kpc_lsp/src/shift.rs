//! 古い版への代用（LSP 4.1・4.3）：編集の列と、古い版のスナップショットを今の本文から見る窓。
//!
//! 古い版の位置は、その版より後の編集を順に当ててずらす。編集の範囲に重なる範囲は「消えた」
//! とみなし、ずらした結果は今の本文のその位置に同じ綴りがあるときだけ使う。

use crate::analysis::Snapshot;
use crate::line_index::LineIndex;
use kpc_base::Span;

/// 1 つの編集。`lo..lo + old_len` を長さ `new_len` の本文に置き換え、版 `version` になった。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Edit {
    pub lo: u32,
    pub old_len: u32,
    pub new_len: u32,
    pub version: i32,
}

/// 編集の列の上限（4.1。11 章の 5 の仮置き）。
pub const MAX_EDITS: usize = 1000;

/// 編集の列。版番号の順に並ぶ。
#[derive(Clone, Debug, Default)]
pub struct EditLog {
    edits: Vec<Edit>,
    /// 捨てた編集のうちいちばん新しい版。これより古い版から先の編集は欠けている。
    dropped: Option<i32>,
}

impl EditLog {
    pub fn push(&mut self, e: Edit) {
        self.edits.push(e);
    }

    /// 版 `v` より後の編集。捨てた編集が要るなら（列が欠けていれば）None。
    pub fn after(&self, v: i32) -> Option<&[Edit]> {
        if self.dropped.is_some_and(|d| v < d) {
            return None;
        }
        let i = self.edits.partition_point(|e| e.version <= v);
        Some(&self.edits[i..])
    }

    /// 版 `m` 以下の編集を捨てる。
    pub fn drop_upto(&mut self, m: i32) {
        let i = self.edits.partition_point(|e| e.version <= m);
        if i > 0 {
            let last = self.edits[i - 1].version;
            self.dropped = Some(self.dropped.map_or(last, |d| d.max(last)));
        }
        self.edits.drain(..i);
    }

    /// すべて捨てる（今ある版より古い版はどれも使えなくなる）。
    pub fn drop_all(&mut self) {
        if let Some(e) = self.edits.last() {
            let v = e.version;
            self.drop_upto(v);
        }
    }

    pub fn len(&self) -> usize {
        self.edits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }
}

/// 古い版（または今の版）のスナップショットを、今の本文から見る窓。
pub struct View<'a> {
    pub snap: &'a Snapshot,
    edits: &'a [Edit],
    cur: &'a LineIndex,
}

impl<'a> View<'a> {
    /// `edits` は `snap` の版より後の編集（今の版なら空）。
    pub fn new(snap: &'a Snapshot, edits: &'a [Edit], cur: &'a LineIndex) -> View<'a> {
        View { snap, edits, cur }
    }

    /// 今の版のスナップショットをそのまま見る窓。
    pub fn current(snap: &'a Snapshot) -> View<'a> {
        View {
            snap,
            edits: &[],
            cur: &snap.index,
        }
    }

    /// LSP の位置 → (古い版の位置, 今の本文の位置)。編集で入った本文の中なら None。
    pub fn cursor(&self, pos: lsp_types::Position) -> Option<(u32, u32)> {
        let cur = self.cur.offset(pos);
        Some((self.to_old(cur)?, cur))
    }

    /// 古い版の範囲をずらした結果が、今の本文の位置 `cur` を含むか。挿入した本文の左端に
    /// カーソルがあると、古い版の右隣の名前に当たるので、それを外すのに使う。
    pub fn covers(&self, old: Span, cur: u32) -> bool {
        self.to_new(old).is_some_and(|n| n.lo <= cur && cur <= n.hi)
    }

    /// 古い版の範囲 → 今の本文の LSP の範囲（ずらせなければ None）。
    pub fn lsp_range(&self, s: Span) -> Option<lsp_types::Range> {
        self.to_new(s).map(|n| self.cur.range(n))
    }

    pub fn is_current(&self) -> bool {
        self.edits.is_empty()
    }

    /// 今の本文の位置を古い版の位置に戻す。編集で入った本文の中なら None。
    pub fn to_old(&self, off: u32) -> Option<u32> {
        let mut off = off;
        for e in self.edits.iter().rev() {
            if off <= e.lo {
                continue;
            }
            if off >= e.lo + e.new_len {
                off = off - e.new_len + e.old_len;
            } else {
                return None;
            }
        }
        Some(off)
    }

    /// 古い版の範囲を今の本文の範囲にずらす。編集の範囲に重なるか、綴りが変わっていれば None。
    pub fn to_new(&self, s: Span) -> Option<Span> {
        let mut cur = s;
        for e in self.edits {
            let end = e.lo + e.old_len;
            if cur.hi <= e.lo {
                continue;
            }
            if cur.lo >= end {
                cur = Span::new(
                    cur.lo - e.old_len + e.new_len,
                    cur.hi - e.old_len + e.new_len,
                );
            } else {
                return None;
            }
        }
        self.same_spelling(s, cur).then_some(cur)
    }

    /// 今の本文の範囲を古い版の範囲に戻す（綴りが同じときだけ）。
    pub fn cur_span_to_old(&self, s: Span) -> Option<Span> {
        let lo = self.to_old(s.lo)?;
        let hi = self.to_old(s.hi)?;
        let old = Span::new(lo, hi);
        (hi >= lo && self.same_spelling(old, s)).then_some(old)
    }

    fn same_spelling(&self, old: Span, new: Span) -> bool {
        let a = self.snap.index.text();
        let b = self.cur.text();
        let (ol, oh, nl, nh) = (
            old.lo as usize,
            old.hi as usize,
            new.lo as usize,
            new.hi as usize,
        );
        oh <= a.len() && nh <= b.len() && a[ol..oh] == b[nl..nh]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze;
    use crate::line_index::Encoding;

    fn apply(text: &str, edits: &[(u32, u32, &str)]) -> (String, Vec<Edit>) {
        let mut t = text.as_bytes().to_vec();
        let mut out = Vec::new();
        for (i, (lo, hi, new)) in edits.iter().enumerate() {
            t.splice(*lo as usize..*hi as usize, new.bytes());
            out.push(Edit {
                lo: *lo,
                old_len: hi - lo,
                new_len: new.len() as u32,
                version: 2 + i as i32,
            });
        }
        (String::from_utf8(t).unwrap(), out)
    }

    #[test]
    fn shifts_positions_and_spans() {
        let old = "abc = 1\nprint(abc)\n";
        let snap = analyze(old.as_bytes(), 1, Encoding::Utf16);
        // 1 行目の頭に `x = 2\n` を足し、`print(abc)` の後ろに ` + ` を足す
        let (new, edits) = apply(old, &[(0, 0, "x = 2\n"), (24, 24, " +")]);
        assert_eq!(new, "x = 2\nabc = 1\nprint(abc) +\n");
        let cur = LineIndex::new(new.as_bytes(), Encoding::Utf16);
        let v = View::new(&snap, &edits, &cur);
        // 今の `abc`（2 行目）→ 古い 0..3
        assert_eq!(v.to_old(6), Some(0));
        assert_eq!(v.to_old(9), Some(3));
        assert_eq!(v.cur_span_to_old(Span::new(6, 9)), Some(Span::new(0, 3)));
        // 古い `print(abc)` の abc（14..17）→ 今の 20..23
        assert_eq!(v.to_new(Span::new(14, 17)), Some(Span::new(20, 23)));
        // 足した本文の中は戻せない
        assert_eq!(v.to_old(2), None);
        assert_eq!(v.to_old(25), None);
        // 編集の範囲に重なる範囲は消えた扱い
        let (new2, edits2) = apply(old, &[(15, 16, "Z")]);
        let cur2 = LineIndex::new(new2.as_bytes(), Encoding::Utf16);
        let v2 = View::new(&snap, &edits2, &cur2);
        assert_eq!(v2.to_new(Span::new(14, 17)), None);
        assert_eq!(v2.to_new(Span::new(0, 3)), Some(Span::new(0, 3)));
    }

    #[test]
    fn log_trims_by_version() {
        let mut log = EditLog::default();
        for v in 2..6 {
            log.push(Edit {
                lo: 0,
                old_len: 0,
                new_len: 1,
                version: v,
            });
        }
        assert_eq!(log.after(3).unwrap().len(), 2);
        log.drop_upto(3);
        assert_eq!(log.len(), 2);
        // 版 1・2 の後の編集は欠けたので使えない。版 3 からは使える
        assert!(log.after(1).is_none());
        assert!(log.after(2).is_none());
        assert_eq!(log.after(3).unwrap().len(), 2);
        log.drop_all();
        assert!(log.after(4).is_none());
        assert_eq!(log.after(5).unwrap().len(), 0);
    }
}
