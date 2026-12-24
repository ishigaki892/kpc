//! 確定した型（型推論 3.1）。型表にはこの型だけが残る（型変数と誤り型は残さない）。

use crate::hir::{EnumId, Hir, StructId};
use kpc_base::Interner;
use std::fmt;

/// 要素を持つコレクションの種類（型推論 3.1）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum CollTy {
    Vec,
    Deque,
    Set,
    MultiSet,
    OrdSet,
    OrdMultiSet,
    HashSet,
    MinHeap,
    MaxHeap,
    Map,
    HashMap,
    /// `option<T>`：値が有るか無いか。要素を 1 つだけ持つので、ここに置く（回せない）。
    Option,
}

impl CollTy {
    /// 型引数の数。
    pub fn arity(self) -> usize {
        match self {
            CollTy::Map | CollTy::HashMap => 2,
            _ => 1,
        }
    }

    pub fn is_map(self) -> bool {
        matches!(self, CollTy::Map | CollTy::HashMap)
    }

    /// 利用者が書く名前（`[T]` は `vec` と書かないので表示は別）。
    pub fn name(self) -> &'static str {
        match self {
            CollTy::Vec => "vec",
            CollTy::Deque => "deque",
            CollTy::Set => "set",
            CollTy::MultiSet => "multiset",
            CollTy::OrdSet => "ordset",
            CollTy::OrdMultiSet => "ordmultiset",
            CollTy::HashSet => "hashset",
            CollTy::MinHeap => "minheap",
            CollTy::MaxHeap => "maxheap",
            CollTy::Map => "map",
            CollTy::HashMap => "hashmap",
            CollTy::Option => "option",
        }
    }

    /// 型の名前の頭（C++出力 5.3）。
    pub fn mangle(self) -> &'static str {
        match self {
            CollTy::Vec => "vec",
            CollTy::Deque => "deq",
            CollTy::Set => "set",
            CollTy::MultiSet => "mset",
            CollTy::OrdSet => "oset",
            CollTy::OrdMultiSet => "omset",
            CollTy::HashSet => "hset",
            CollTy::MinHeap => "minh",
            CollTy::MaxHeap => "maxh",
            CollTy::Map => "map",
            CollTy::HashMap => "hmap",
            CollTy::Option => "opt",
        }
    }

    pub fn from_kw(k: kpc_syntax::ast::CollKw) -> CollTy {
        use kpc_syntax::ast::CollKw as K;
        match k {
            K::Deque => CollTy::Deque,
            K::Set => CollTy::Set,
            K::Multiset => CollTy::MultiSet,
            K::Ordset => CollTy::OrdSet,
            K::Ordmultiset => CollTy::OrdMultiSet,
            K::Map => CollTy::Map,
            K::Hashmap => CollTy::HashMap,
            K::Hashset => CollTy::HashSet,
            K::Minheap => CollTy::MinHeap,
            K::Maxheap => CollTy::MaxHeap,
            K::Option => CollTy::Option,
        }
    }
}

/// 型引数を持たない ACL の型と、ランタイム断片で作る型（型推論 3.1）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum OpaqueTy {
    Dsu,
    Fenwick,
    SccGraph,
    MfGraph,
    McfGraph,
    TwoSat,
    /// 整数の半開区間の集合（断片 `interval`）
    IntervalSet,
    /// mod 2^61 - 1 のローリングハッシュ（断片 `rhash`）
    RollingHash,
}

impl OpaqueTy {
    /// ACL の型か（ランタイム断片で作る型でない）。
    pub fn is_acl(self) -> bool {
        !matches!(self, OpaqueTy::IntervalSet | OpaqueTy::RollingHash)
    }

    pub fn name(self) -> &'static str {
        match self {
            OpaqueTy::Dsu => "dsu",
            OpaqueTy::Fenwick => "fenwick",
            OpaqueTy::SccGraph => "scc_graph",
            OpaqueTy::MfGraph => "max_flow",
            OpaqueTy::McfGraph => "mcf_graph",
            OpaqueTy::TwoSat => "two_sat",
            OpaqueTy::IntervalSet => "interval_set",
            OpaqueTy::RollingHash => "rolling_hash",
        }
    }

    pub fn mangle(self) -> &'static str {
        match self {
            OpaqueTy::Dsu => "dsu",
            OpaqueTy::Fenwick => "fenwick",
            OpaqueTy::SccGraph => "scc",
            OpaqueTy::MfGraph => "mf",
            OpaqueTy::McfGraph => "mcf",
            OpaqueTy::TwoSat => "twosat",
            OpaqueTy::IntervalSet => "ivset",
            OpaqueTy::RollingHash => "rhash",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Ty {
    Int,
    I128,
    Float,
    F80,
    /// `mint<P>`（`mint` は `mod` の値）。
    Mint(u32),
    /// `dmint<K>`（`dmint` は K = 0）。
    Dmint(i32),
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
    /// `[T]` 以外のコレクション（`Map`・`HashMap` は型引数が 2 つ）。
    Coll(CollTy, Vec<Ty>),
    /// 構造体と型引数（無ければ空）。
    Struct(StructId, Vec<Ty>),
    Enum(EnumId),
    /// クロージャ（型付き HIR のクロージャの表の番号）。
    Closure(u32),
    /// `segtree` / `lazy_segtree`（型付き HIR の ACL の型の表の番号）。
    Acl(u32),
    Opaque(OpaqueTy),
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
    Mint(u32),
    Dmint(i32),
}

impl NumTy {
    pub fn ty(self) -> Ty {
        match self {
            NumTy::Int => Ty::Int,
            NumTy::I128 => Ty::I128,
            NumTy::Float => Ty::Float,
            NumTy::F80 => Ty::F80,
            NumTy::Mint(p) => Ty::Mint(p),
            NumTy::Dmint(k) => Ty::Dmint(k),
        }
    }

    /// 上限（join）。上限が無い組は None（3.4 の表）。
    pub fn join(self, other: NumTy) -> Option<NumTy> {
        use NumTy::*;
        Some(match (self, other) {
            (a, b) if a == b => a,
            (Int, b) | (b, Int) => b,
            (I128, Float) | (Float, I128) => Float,
            (I128, F80) | (F80, I128) | (Float, F80) | (F80, Float) => F80,
            _ => return None,
        })
    }

    /// `self` から `other` へ広げられるか（`self ⊔ other == other`）。
    pub fn widens_to(self, other: NumTy) -> bool {
        self.join(other) == Some(other)
    }

    /// 下限（meet）。`T ⊔ U = U` なら `T ⊓ U = T`。上限が無い組は `Int`（3.4）。
    pub fn meet(self, other: NumTy) -> NumTy {
        if self.widens_to(other) {
            self
        } else if other.widens_to(self) {
            other
        } else {
            NumTy::Int
        }
    }

    pub fn is_int(self) -> bool {
        matches!(self, NumTy::Int | NumTy::I128)
    }

    pub fn is_float(self) -> bool {
        matches!(self, NumTy::Float | NumTy::F80)
    }

    pub fn is_modint(self) -> bool {
        matches!(self, NumTy::Mint(_) | NumTy::Dmint(_))
    }
}

impl Ty {
    pub fn num(&self) -> Option<NumTy> {
        Some(match self {
            Ty::Int => NumTy::Int,
            Ty::I128 => NumTy::I128,
            Ty::Float => NumTy::Float,
            Ty::F80 => NumTy::F80,
            Ty::Mint(p) => NumTy::Mint(*p),
            Ty::Dmint(k) => NumTy::Dmint(*k),
            _ => return None,
        })
    }

    pub fn is_error(&self) -> bool {
        match self {
            Ty::Error => true,
            Ty::Tuple(ts) | Ty::Coll(_, ts) | Ty::Struct(_, ts) => ts.iter().any(Ty::is_error),
            Ty::Vec(t) => t.is_error(),
            _ => false,
        }
    }

    /// コレクションなら種類と要素の型。
    pub fn coll(&self) -> Option<(CollTy, &[Ty])> {
        match self {
            Ty::Vec(t) => Some((CollTy::Vec, std::slice::from_ref(&**t))),
            Ty::Coll(k, ts) => Some((*k, ts)),
            _ => None,
        }
    }

    /// 構造体のフィールドの型（定義順）。`args` は構造体の型引数。
    pub fn fields(hir: &Hir, s: StructId, args: &[Ty]) -> Vec<Ty> {
        hir.structs[s.index()]
            .fields
            .iter()
            .map(|f| Ty::from_hir(hir, &f.ty, args))
            .collect()
    }

    /// 型注釈（構造体のフィールドなど）を型にする。`params` は型引数の名前の指す型。
    pub fn from_hir(hir: &Hir, t: &crate::hir::HirType, params: &[Ty]) -> Ty {
        use crate::hir::HirTypeKind as K;
        match &t.kind {
            K::Int => Ty::Int,
            K::I128 => Ty::I128,
            K::Float => Ty::Float,
            K::F80 => Ty::F80,
            K::Bool => Ty::Bool,
            K::Char => Ty::Char,
            K::Str => Ty::Str,
            K::Range => Ty::Range,
            K::Mint(p) => Ty::Mint(p.or(hir.settings.modulus).unwrap_or(0) as u32),
            K::Dmint(k) => Ty::Dmint(k.unwrap_or(0) as i32),
            K::Vec(e) => Ty::Vec(Box::new(Ty::from_hir(hir, e, params))),
            K::Tuple(ts) => Ty::Tuple(ts.iter().map(|x| Ty::from_hir(hir, x, params)).collect()),
            K::Coll { kind, args } => Ty::Coll(
                CollTy::from_kw(*kind),
                args.iter().map(|x| Ty::from_hir(hir, x, params)).collect(),
            ),
            K::Struct(s, args) => Ty::Struct(
                *s,
                args.iter().map(|x| Ty::from_hir(hir, x, params)).collect(),
            ),
            K::Param(i, _) => params.get(*i as usize).cloned().unwrap_or(Ty::Error),
            K::Enum(e) => Ty::Enum(*e),
        }
    }

    /// 型の名前（C++出力 5.3）。キーと補助関数の名前に使う。
    pub fn mangle(&self, hir: &Hir, interner: &Interner) -> String {
        let mut s = String::new();
        self.mangle_into(&mut s, hir, interner);
        s
    }

    fn mangle_into(&self, s: &mut String, hir: &Hir, interner: &Interner) {
        match self {
            Ty::Int => s.push_str("int"),
            Ty::I128 => s.push_str("i128"),
            Ty::Float => s.push_str("float"),
            Ty::F80 => s.push_str("f80"),
            Ty::Mint(p) => s.push_str(&format!("mint{p}")),
            Ty::Dmint(k) if *k < 0 => s.push_str(&format!("dmint_m{}", -(*k as i64))),
            Ty::Dmint(k) => s.push_str(&format!("dmint{k}")),
            Ty::Bool => s.push_str("bool"),
            Ty::Char => s.push_str("char"),
            Ty::Str => s.push_str("str"),
            Ty::Range => s.push_str("range"),
            Ty::Tuple(ts) => {
                s.push_str("tup");
                for t in ts {
                    s.push('_');
                    t.mangle_into(s, hir, interner);
                }
                s.push_str("_end");
            }
            Ty::Vec(t) => {
                s.push_str("vec_");
                t.mangle_into(s, hir, interner);
            }
            Ty::Coll(k, ts) => {
                s.push_str(k.mangle());
                for t in ts {
                    s.push('_');
                    t.mangle_into(s, hir, interner);
                }
            }
            Ty::Struct(id, args) => {
                let n = interner.resolve(hir.structs[id.index()].name);
                s.push_str(&format!("u{}_{n}", n.len()));
                for t in args {
                    s.push('_');
                    t.mangle_into(s, hir, interner);
                }
            }
            Ty::Enum(id) => {
                let n = interner.resolve(hir.enums[id.index()].name);
                s.push_str(&format!("u{}_{n}", n.len()));
            }
            Ty::Closure(c) => s.push_str(&format!("clos{c}")),
            Ty::Acl(a) => s.push_str(&format!("seg{a}")),
            Ty::Opaque(o) => s.push_str(o.mangle()),
            Ty::Unit | Ty::Never | Ty::Error => unreachable!("名前に現れない型"),
        }
    }

    /// 利用者に見せる形（構造体・列挙型の名前を引く）。
    pub fn show<'a>(&'a self, hir: &'a Hir, interner: &'a Interner) -> ShowTy<'a> {
        ShowTy {
            ty: self,
            names: Some((hir, interner)),
        }
    }
}

/// 型を利用者に見せる形で書く（[`Ty::show`]）。
pub struct ShowTy<'a> {
    ty: &'a Ty,
    names: Option<(&'a Hir, &'a Interner)>,
}

impl ShowTy<'_> {
    fn sub<'b>(&'b self, ty: &'b Ty) -> ShowTy<'b> {
        ShowTy {
            ty,
            names: self.names,
        }
    }
}

impl fmt::Display for ShowTy<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.ty {
            Ty::Int => write!(f, "int"),
            Ty::I128 => write!(f, "i128"),
            Ty::Float => write!(f, "float"),
            Ty::F80 => write!(f, "f80"),
            Ty::Mint(p) => write!(f, "mint<{p}>"),
            Ty::Dmint(0) => write!(f, "dmint"),
            Ty::Dmint(k) => write!(f, "dmint<{k}>"),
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
                    write!(f, "{}", self.sub(t))?;
                }
                write!(f, ")")
            }
            Ty::Vec(t) => write!(f, "[{}]", self.sub(t)),
            Ty::Coll(k, ts) => {
                write!(f, "{}<", k.name())?;
                for (i, t) in ts.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", self.sub(t))?;
                }
                write!(f, ">")
            }
            Ty::Struct(id, args) => {
                match self.names {
                    Some((hir, i)) => write!(f, "{}", i.resolve(hir.structs[id.index()].name))?,
                    None => write!(f, "struct#{}", id.0)?,
                }
                for (i, t) in args.iter().enumerate() {
                    write!(f, "{}{}", if i == 0 { "<" } else { ", " }, self.sub(t))?;
                }
                if args.is_empty() {
                    Ok(())
                } else {
                    write!(f, ">")
                }
            }
            Ty::Enum(id) => match self.names {
                Some((hir, i)) => write!(f, "{}", i.resolve(hir.enums[id.index()].name)),
                None => write!(f, "enum#{}", id.0),
            },
            Ty::Closure(c) => write!(f, "クロージャ#{c}"),
            Ty::Acl(a) => write!(f, "セグ木#{a}"),
            Ty::Opaque(o) => write!(f, "{}", o.name()),
            Ty::Error => write!(f, "<誤り>"),
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}",
            ShowTy {
                ty: self,
                names: None
            }
        )
    }
}

/// 文字列にできる型（f 文字列と `dbg` で `print` と同じ形に書けるもの）：数値・`bool`・`char`・
/// `str` と、それらのタプル・配列。
pub fn strable(t: &Ty) -> bool {
    match t {
        Ty::Int
        | Ty::I128
        | Ty::Float
        | Ty::F80
        | Ty::Mint(_)
        | Ty::Dmint(_)
        | Ty::Bool
        | Ty::Char
        | Ty::Str => true,
        Ty::Tuple(ts) => ts.iter().all(strable),
        Ty::Vec(e) => strable(e),
        _ => false,
    }
}
