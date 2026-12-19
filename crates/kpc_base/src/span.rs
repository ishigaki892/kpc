/// ファイル内のバイト位置。`lo` 以上 `hi` 未満（字句・構文 2.2）。
///
/// 入力は 1 ファイルなので、ファイルの識別子は持たない。
/// ソースの順番を比べるときは `lo` で比べる（NodeId では比べない。字句・構文 9.1）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Span {
    pub lo: u32,
    pub hi: u32,
}

impl Span {
    pub const DUMMY: Span = Span { lo: 0, hi: 0 };

    pub fn new(lo: u32, hi: u32) -> Span {
        debug_assert!(lo <= hi, "Span::new({lo}, {hi})");
        Span { lo, hi }
    }

    /// `self` の始まりから `other` の終わりまで。
    pub fn to(self, other: Span) -> Span {
        Span {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
        }
    }

    pub fn len(self) -> u32 {
        self.hi - self.lo
    }

    pub fn is_empty(self) -> bool {
        self.lo == self.hi
    }

    /// 始まりの位置だけの空の範囲。
    pub fn shrink_to_lo(self) -> Span {
        Span {
            lo: self.lo,
            hi: self.lo,
        }
    }

    /// 終わりの位置だけの空の範囲。
    pub fn shrink_to_hi(self) -> Span {
        Span {
            lo: self.hi,
            hi: self.hi,
        }
    }
}

impl std::fmt::Debug for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}..{}", self.lo, self.hi)
    }
}
