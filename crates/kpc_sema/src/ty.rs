//! 確定した型（型推論 3.1）。型表にはこの型だけが残る（型変数と誤り型は残さない）。

use std::fmt;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Ty {
    Int,
    I128,
    Float,
    F80,
    Bool,
    Char,
    Str,
    /// 値なし（C++ の `void`）。
    Unit,
    /// 到達しない（`return`・`break`・`continue`）。
    Never,
    Range,
    Tuple(Vec<Ty>),
    Vec(Box<Ty>),
    /// 誤り型。型推論の誤りの後だけ現れ、下げには届かない。
    Error,
}

/// 数値の束の要素（型推論 3.4）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum NumTy {
    Int,
    I128,
    Float,
    F80,
}

impl NumTy {
    pub fn ty(self) -> Ty {
        match self {
            NumTy::Int => Ty::Int,
            NumTy::I128 => Ty::I128,
            NumTy::Float => Ty::Float,
            NumTy::F80 => Ty::F80,
        }
    }

    /// 上限（join）。無ければ None（今の 4 つの型どうしでは必ずある）。
    pub fn join(self, other: NumTy) -> Option<NumTy> {
        use NumTy::*;
        Some(match (self, other) {
            (a, b) if a == b => a,
            (Int, b) | (b, Int) => b,
            (I128, Float) | (Float, I128) => Float,
            (I128, F80) | (F80, I128) => F80,
            (Float, F80) | (F80, Float) => F80,
            _ => unreachable!(),
        })
    }

    /// `self` から `other` へ広げられるか（`self ⊔ other == other`）。
    pub fn widens_to(self, other: NumTy) -> bool {
        self.join(other) == Some(other)
    }

    /// 下限（meet）。`T ⊔ U = U` なら `T ⊓ U = T`。
    pub fn meet(self, other: NumTy) -> NumTy {
        if self.widens_to(other) { self } else { other }
    }

    pub fn is_int(self) -> bool {
        matches!(self, NumTy::Int | NumTy::I128)
    }
}

impl Ty {
    pub fn num(&self) -> Option<NumTy> {
        match self {
            Ty::Int => Some(NumTy::Int),
            Ty::I128 => Some(NumTy::I128),
            Ty::Float => Some(NumTy::Float),
            Ty::F80 => Some(NumTy::F80),
            _ => None,
        }
    }

    pub fn is_error(&self) -> bool {
        match self {
            Ty::Error => true,
            Ty::Tuple(ts) => ts.iter().any(Ty::is_error),
            Ty::Vec(t) => t.is_error(),
            _ => false,
        }
    }

    /// 型の名前（C++出力 5.3）。キーと補助関数の名前に使う。
    pub fn mangle(&self) -> String {
        match self {
            Ty::Int => "int".into(),
            Ty::I128 => "i128".into(),
            Ty::Float => "float".into(),
            Ty::F80 => "f80".into(),
            Ty::Bool => "bool".into(),
            Ty::Char => "char".into(),
            Ty::Str => "str".into(),
            Ty::Range => "range".into(),
            Ty::Tuple(ts) => {
                let mut s = "tup".to_string();
                for t in ts {
                    s.push('_');
                    s.push_str(&t.mangle());
                }
                s.push_str("_end");
                s
            }
            Ty::Vec(t) => format!("vec_{}", t.mangle()),
            Ty::Unit | Ty::Never | Ty::Error => unreachable!("名前に現れない型"),
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Int => write!(f, "int"),
            Ty::I128 => write!(f, "i128"),
            Ty::Float => write!(f, "float"),
            Ty::F80 => write!(f, "f80"),
            Ty::Bool => write!(f, "bool"),
            Ty::Char => write!(f, "char"),
            Ty::Str => write!(f, "str"),
            Ty::Unit => write!(f, "値なし"),
            Ty::Never => write!(f, "到達しない"),
            Ty::Range => write!(f, "range"),
            Ty::Tuple(ts) => {
                write!(f, "(")?;
                for (i, t) in ts.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{t}")?;
                }
                write!(f, ")")
            }
            Ty::Vec(t) => write!(f, "[{t}]"),
            Ty::Error => write!(f, "<誤り>"),
        }
    }
}
