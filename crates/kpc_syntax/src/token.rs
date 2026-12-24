//! トークン（字句・構文 2.3、3 章）。

use kpc_base::{Interner, Span, StrId, StrTable, Sym};

/// f 文字列の桁数の指定。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FmtSpec {
    /// `:0N`：0 を補って N 文字にする（整数）。
    Zero(u8),
    /// `:.N`：小数点以下 N 桁（浮動小数点）。
    Prec(u8),
}

impl std::fmt::Display for FmtSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FmtSpec::Zero(n) => write!(f, ":0{n}"),
            FmtSpec::Prec(n) => write!(f, ":.{n}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TokenKind {
    /// 整数リテラル。値は 2^127 まで（3.4）。
    Int(u128),
    /// 浮動小数点リテラル。`_` を除いた綴りを識別子の表に入れる。
    Float(Sym),
    /// 文字リテラル。エスケープを解いた 1 バイト。
    Char(u8),
    /// 文字列リテラル。エスケープを解いたバイト列の表の番号。
    Str(StrId),
    FStrStart,
    FStrText(StrId),
    FStrExprOpen,
    /// 埋め込み式の後の桁数の指定（`:02`、`:.3`）。`FStrExprClose` の直前だけ。
    FStrSpec(FmtSpec),
    FStrExprClose,
    FStrEnd,
    /// 識別子（文脈キーワードを含む）。
    Ident(Sym),
    /// `'outer` の `outer`。
    Label(Sym),
    /// 単独の `_`。
    Underscore,
    Kw(Keyword),
    Punct(Punct),
    /// 文の区切りになりうる改行（4 章）。
    Newline,
    /// 不正な字句。診断は記録済み（5 章）。
    Error,
    Eof,
}

macro_rules! keywords {
    ($($variant:ident = $text:literal,)*) => {
        /// 予約語（3.2）。文と式のキーワードと型名。
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
        pub enum Keyword {
            $($variant,)*
        }

        impl Keyword {
            pub const ALL: &'static [Keyword] = &[$(Keyword::$variant,)*];

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Keyword::$variant => $text,)*
                }
            }

            pub fn from_spelling(s: &str) -> Option<Keyword> {
                match s {
                    $($text => Some(Keyword::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

keywords! {
    // 文と式のキーワード
    Fn = "fn",
    Let = "let",
    Const = "const",
    Mut = "mut",
    Ref = "ref",
    SelfKw = "self",
    If = "if",
    Else = "else",
    Match = "match",
    For = "for",
    In = "in",
    Not = "not",
    While = "while",
    Loop = "loop",
    Break = "break",
    Continue = "continue",
    Return = "return",
    Struct = "struct",
    Impl = "impl",
    Enum = "enum",
    Nonlocal = "nonlocal",
    Global = "global",
    Read = "read",
    Testcases = "testcases",
    Memo = "memo",
    True = "true",
    False = "false",
    // 型名
    Int = "int",
    I128 = "i128",
    Float = "float",
    F80 = "f80",
    Bool = "bool",
    Char = "char",
    Str = "str",
    Mint = "mint",
    Dmint = "dmint",
    Range = "range",
    Deque = "deque",
    Set = "set",
    Multiset = "multiset",
    Ordset = "ordset",
    Ordmultiset = "ordmultiset",
    Map = "map",
    Hashmap = "hashmap",
    Hashset = "hashset",
    Minheap = "minheap",
    Maxheap = "maxheap",
}

impl Keyword {
    /// 識別子の表での番号。[`new_interner`] が予約語を先頭から順に登録するので、
    /// 予約語の番号は `Keyword` の並びと一致する（3.2 の「`Kw` から `Sym` をすぐ引ける」）。
    pub fn sym(self) -> Sym {
        Sym(self as u32)
    }

    /// 型名か（3.2 の表の 2 行目）。
    pub fn is_type_name(self) -> bool {
        self >= Keyword::Int
    }
}

/// 予約語の綴りを先頭から登録した識別子の表を作る。
pub fn new_interner() -> Interner {
    let mut interner = Interner::new();
    for (i, kw) in Keyword::ALL.iter().enumerate() {
        let sym = interner.intern(kw.as_str());
        debug_assert_eq!(sym.0 as usize, i);
    }
    interner.intern(HIDDEN_PARAM);
    interner
}

/// ソースに名前の無い仮引数（分解した `|(i, x)|` など）の名前。いつも引けるように初めから入れておく。
pub const HIDDEN_PARAM: &str = "arg";

macro_rules! puncts {
    ($($variant:ident = $text:literal,)*) => {
        /// 記号（3.3）。
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum Punct {
            $($variant,)*
        }

        impl Punct {
            pub const ALL: &'static [Punct] = &[$(Punct::$variant,)*];

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Punct::$variant => $text,)*
                }
            }
        }
    };
}

puncts! {
    // 算術
    Plus = "+",
    Minus = "-",
    Star = "*",
    Slash = "/",
    SlashCaret = "/^",
    Percent = "%",
    StarStar = "**",
    // ビット
    Amp = "&",
    Pipe = "|",
    Caret = "^",
    Tilde = "~",
    Shl = "<<",
    Shr = ">>",
    // 論理
    Bang = "!",
    AmpAmp = "&&",
    PipePipe = "||",
    // 比較
    EqEq = "==",
    Ne = "!=",
    Lt = "<",
    Le = "<=",
    Gt = ">",
    Ge = ">=",
    // 代入
    Eq = "=",
    PlusEq = "+=",
    MinusEq = "-=",
    StarEq = "*=",
    SlashEq = "/=",
    SlashCaretEq = "/^=",
    PercentEq = "%=",
    StarStarEq = "**=",
    AmpEq = "&=",
    PipeEq = "|=",
    CaretEq = "^=",
    ShlEq = "<<=",
    ShrEq = ">>=",
    MinEq = "<?=",
    MaxEq = ">?=",
    // 範囲
    DotDot = "..",
    DotDotEq = "..=",
    // 区切り
    LParen = "(",
    RParen = ")",
    LBracket = "[",
    RBracket = "]",
    LBrace = "{",
    RBrace = "}",
    Comma = ",",
    Semi = ";",
    Colon = ":",
    ColonColon = "::",
    Dot = ".",
    Arrow = "->",
    FatArrow = "=>",
    At = "@",
}

impl Punct {
    /// 先頭から最長一致で記号を読む。読めなければ `None`。
    pub fn longest_match(bytes: &[u8]) -> Option<(Punct, usize)> {
        let at = |i: usize| bytes.get(i).copied().unwrap_or(0);
        use Punct::*;
        let three = match (at(0), at(1), at(2)) {
            (b'/', b'^', b'=') => Some(SlashCaretEq),
            (b'*', b'*', b'=') => Some(StarStarEq),
            (b'<', b'<', b'=') => Some(ShlEq),
            (b'>', b'>', b'=') => Some(ShrEq),
            (b'<', b'?', b'=') => Some(MinEq),
            (b'>', b'?', b'=') => Some(MaxEq),
            (b'.', b'.', b'=') => Some(DotDotEq),
            _ => None,
        };
        if let Some(p) = three {
            return Some((p, 3));
        }
        let two = match (at(0), at(1)) {
            (b'/', b'^') => Some(SlashCaret),
            (b'*', b'*') => Some(StarStar),
            (b'<', b'<') => Some(Shl),
            (b'>', b'>') => Some(Shr),
            (b'&', b'&') => Some(AmpAmp),
            (b'|', b'|') => Some(PipePipe),
            (b'=', b'=') => Some(EqEq),
            (b'!', b'=') => Some(Ne),
            (b'<', b'=') => Some(Le),
            (b'>', b'=') => Some(Ge),
            (b'+', b'=') => Some(PlusEq),
            (b'-', b'=') => Some(MinusEq),
            (b'*', b'=') => Some(StarEq),
            (b'/', b'=') => Some(SlashEq),
            (b'%', b'=') => Some(PercentEq),
            (b'&', b'=') => Some(AmpEq),
            (b'|', b'=') => Some(PipeEq),
            (b'^', b'=') => Some(CaretEq),
            (b'.', b'.') => Some(DotDot),
            (b':', b':') => Some(ColonColon),
            (b'-', b'>') => Some(Arrow),
            (b'=', b'>') => Some(FatArrow),
            _ => None,
        };
        if let Some(p) = two {
            return Some((p, 2));
        }
        let one = match at(0) {
            b'+' => Plus,
            b'-' => Minus,
            b'*' => Star,
            b'/' => Slash,
            b'%' => Percent,
            b'&' => Amp,
            b'|' => Pipe,
            b'^' => Caret,
            b'~' => Tilde,
            b'!' => Bang,
            b'<' => Lt,
            b'>' => Gt,
            b'=' => Eq,
            b'(' => LParen,
            b')' => RParen,
            b'[' => LBracket,
            b']' => RBracket,
            b'{' => LBrace,
            b'}' => RBrace,
            b',' => Comma,
            b';' => Semi,
            b':' => Colon,
            b'.' => Dot,
            b'@' => At,
            _ => return None,
        };
        Some((one, 1))
    }
}

/// トークンを 1 つ文字列にする（スナップショット用）。
pub fn describe(kind: TokenKind, interner: &Interner, strs: &StrTable) -> String {
    match kind {
        TokenKind::Int(v) => format!("Int({v})"),
        TokenKind::Float(s) => format!("Float({:?})", interner.resolve(s)),
        TokenKind::Char(c) => format!("Char({c})"),
        TokenKind::Str(id) => format!("Str({})", quote_bytes(strs.get(id))),
        TokenKind::FStrStart => "FStrStart".into(),
        TokenKind::FStrText(id) => format!("FStrText({})", quote_bytes(strs.get(id))),
        TokenKind::FStrExprOpen => "FStrExprOpen".into(),
        TokenKind::FStrSpec(s) => format!("FStrSpec({s})"),
        TokenKind::FStrExprClose => "FStrExprClose".into(),
        TokenKind::FStrEnd => "FStrEnd".into(),
        TokenKind::Ident(s) => format!("Ident({})", interner.resolve(s)),
        TokenKind::Label(s) => format!("Label({})", interner.resolve(s)),
        TokenKind::Underscore => "_".into(),
        TokenKind::Kw(k) => format!("Kw({})", k.as_str()),
        TokenKind::Punct(p) => p.as_str().into(),
        TokenKind::Newline => "Newline".into(),
        TokenKind::Error => "Error".into(),
        TokenKind::Eof => "Eof".into(),
    }
}

/// バイト列を `"..."` の形にする。UTF-8 として読める所はそのまま、読めないバイトは `\xHH`。
pub fn quote_bytes(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\0' => out.push_str("\\0"),
                c if (c as u32) < 0x20 || c as u32 == 0x7F => {
                    out.push_str(&format!("\\x{:02X}", c as u32))
                }
                c => out.push(c),
            }
        }
        for b in chunk.invalid() {
            out.push_str(&format!("\\x{b:02X}"));
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_syms_match_order() {
        let i = new_interner();
        for &kw in Keyword::ALL {
            assert_eq!(i.resolve(kw.sym()), kw.as_str());
            assert_eq!(Keyword::from_spelling(kw.as_str()), Some(kw));
        }
        assert!(Keyword::Int.is_type_name());
        assert!(!Keyword::False.is_type_name());
        assert_eq!(Keyword::from_spelling("mod"), None);
    }

    #[test]
    fn punct_round_trip() {
        for &p in Punct::ALL {
            assert_eq!(
                Punct::longest_match(p.as_str().as_bytes()),
                Some((p, p.as_str().len()))
            );
        }
    }
}
