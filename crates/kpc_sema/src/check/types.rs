//! 型についての判定（比較・ハッシュ・print・memo のキー・クロージャ）。仕様書
//! 「構造体・列挙型・演算子オーバーロード」の表、全体 6.3、C++出力 4.3。

use crate::hir::*;
use crate::ty::{CollTy, OpaqueTy, Ty};
use crate::typed::TypedHir;
use std::collections::HashSet;

/// 構造体が自分で定義した比較とハッシュ。
#[derive(Clone, Copy, Default)]
pub(super) struct UserOps {
    pub eq: bool,
    pub lt: bool,
    pub hash: bool,
}

pub(super) fn user_ops(hir: &Hir, interner: &kpc_base::Interner, sid: StructId) -> UserOps {
    let mut o = UserOps::default();
    for &m in &hir.structs[sid.index()].methods {
        let f = hir.func(m);
        match f.method {
            Some((_, Some(OverloadOp::Eq))) => o.eq = true,
            Some((_, Some(OverloadOp::Lt))) => o.lt = true,
            Some((_, None)) if interner.resolve(f.name) == "hash" => o.hash = true,
            _ => {}
        }
    }
    o
}

/// 比較が使えない理由。
pub(super) enum CmpProblem {
    /// `fn ==` だけを定義した構造体の順序の比較。
    EqOnly(StructId),
    /// modint の大小（ACL の modint には大小の比較が無い）。
    Modint(Ty),
    /// 比べられない型（クロージャ・ACL の型・range など）。
    Other(Ty),
}

/// 比較とハッシュの判定。構造体の再帰は「判定中なら使える」とみなして止める。
pub(super) struct Judge<'a> {
    pub hir: &'a Hir,
    pub interner: &'a kpc_base::Interner,
}

impl Judge<'_> {
    fn fields(&self, sid: StructId, args: &[Ty]) -> Vec<Ty> {
        Ty::fields(self.hir, sid, args)
    }

    /// `==` / `!=` で比べられるか。
    pub fn eq(&self, t: &Ty) -> Result<(), CmpProblem> {
        self.eq_in(t, &mut HashSet::new())
    }

    fn eq_in(&self, t: &Ty, busy: &mut HashSet<Ty>) -> Result<(), CmpProblem> {
        match t {
            Ty::Int
            | Ty::I128
            | Ty::Float
            | Ty::F80
            | Ty::Mint(_)
            | Ty::Dmint(_)
            | Ty::Bool
            | Ty::Char
            | Ty::Str
            | Ty::Enum(_)
            | Ty::Error
            | Ty::Never => Ok(()),
            Ty::Tuple(ts) => ts.iter().try_for_each(|x| self.eq_in(x, busy)),
            Ty::Vec(e) => self.eq_in(e, busy),
            Ty::Coll(
                CollTy::Deque
                | CollTy::Set
                | CollTy::MultiSet
                | CollTy::Map
                | CollTy::HashSet
                | CollTy::HashMap
                | CollTy::Option,
                ts,
            ) => ts.iter().try_for_each(|x| self.eq_in(x, busy)),
            Ty::Struct(s, args) => {
                let o = user_ops(self.hir, self.interner, *s);
                if o.eq || o.lt || !busy.insert(t.clone()) {
                    return Ok(());
                }
                let r = self
                    .fields(*s, args)
                    .iter()
                    .try_for_each(|x| self.eq_in(x, busy));
                busy.remove(t);
                r
            }
            _ => Err(CmpProblem::Other(t.clone())),
        }
    }

    /// `<` などの順序で比べられるか（並べ替え・順序付きのコレクションのキーも）。
    pub fn ord(&self, t: &Ty) -> Result<(), CmpProblem> {
        self.ord_in(t, &mut HashSet::new())
    }

    fn ord_in(&self, t: &Ty, busy: &mut HashSet<Ty>) -> Result<(), CmpProblem> {
        match t {
            Ty::Int
            | Ty::I128
            | Ty::Float
            | Ty::F80
            | Ty::Bool
            | Ty::Char
            | Ty::Str
            | Ty::Enum(_)
            | Ty::Error
            | Ty::Never => Ok(()),
            Ty::Mint(_) | Ty::Dmint(_) => Err(CmpProblem::Modint(t.clone())),
            Ty::Tuple(ts) => ts.iter().try_for_each(|x| self.ord_in(x, busy)),
            Ty::Vec(e) => self.ord_in(e, busy),
            Ty::Coll(
                CollTy::Deque | CollTy::Set | CollTy::MultiSet | CollTy::Map | CollTy::Option,
                ts,
            ) => ts.iter().try_for_each(|x| self.ord_in(x, busy)),
            Ty::Struct(s, args) => {
                let o = user_ops(self.hir, self.interner, *s);
                if o.lt || !busy.insert(t.clone()) {
                    return Ok(());
                }
                if o.eq {
                    busy.remove(t);
                    return Err(CmpProblem::EqOnly(*s));
                }
                let r = self
                    .fields(*s, args)
                    .iter()
                    .try_for_each(|x| self.ord_in(x, busy));
                busy.remove(t);
                r
            }
            _ => Err(CmpProblem::Other(t.clone())),
        }
    }

    /// hashset / hashmap のキーにできるか。Err は（`fn hash` が要る構造体、または
    /// ハッシュを作れない型）。
    pub fn hash(&self, t: &Ty) -> Result<(), HashProblem> {
        self.hash_in(t, &mut HashSet::new())
    }

    fn hash_in(&self, t: &Ty, busy: &mut HashSet<Ty>) -> Result<(), HashProblem> {
        match t {
            Ty::Int
            | Ty::I128
            | Ty::Mint(_)
            | Ty::Dmint(_)
            | Ty::Bool
            | Ty::Char
            | Ty::Str
            | Ty::Enum(_)
            | Ty::Error
            | Ty::Never => Ok(()),
            Ty::Tuple(ts) => ts.iter().try_for_each(|x| self.hash_in(x, busy)),
            Ty::Vec(e) => self.hash_in(e, busy),
            Ty::Coll(CollTy::Option, ts) => self.hash_in(&ts[0], busy),
            Ty::Struct(s, args) => {
                let o = user_ops(self.hir, self.interner, *s);
                if o.hash || !busy.insert(t.clone()) {
                    return Ok(());
                }
                if o.eq || o.lt {
                    busy.remove(t);
                    return Err(HashProblem::NeedsFnHash(*s));
                }
                let r = self
                    .fields(*s, args)
                    .iter()
                    .try_for_each(|x| self.hash_in(x, busy));
                busy.remove(t);
                r
            }
            _ => Err(HashProblem::NotHashable(t.clone())),
        }
    }
}

pub(super) enum HashProblem {
    NeedsFnHash(StructId),
    NotHashable(Ty),
}

/// `print` に渡せる型（全体 6.3、未決事項 14）。
pub(super) fn printable(t: &Ty) -> bool {
    fn scalar(t: &Ty) -> bool {
        matches!(
            t,
            Ty::Int
                | Ty::I128
                | Ty::Float
                | Ty::F80
                | Ty::Mint(_)
                | Ty::Dmint(_)
                | Ty::Bool
                | Ty::Char
                | Ty::Str
        )
    }
    fn tuple(t: &Ty) -> bool {
        match t {
            Ty::Tuple(ts) => ts.iter().all(|x| scalar(x) || tuple(x)),
            _ => false,
        }
    }
    match t {
        t if scalar(t) || tuple(t) => true,
        Ty::Vec(e) => match &**e {
            e if scalar(e) || tuple(e) => true,
            Ty::Vec(e2) => scalar(e2),
            _ => false,
        },
        _ => false,
    }
}

/// `dbg` に渡せる型：クロージャと ACL の型（とローリングハッシュ）以外（open-questions Q28）。
pub(super) fn dbg_showable(hir: &Hir, t: &Ty) -> bool {
    fn go(hir: &Hir, t: &Ty, seen: &mut Vec<Ty>) -> bool {
        match t {
            Ty::Closure(_) | Ty::Acl(_) | Ty::Unit => false,
            Ty::Opaque(o) => *o == OpaqueTy::IntervalSet,
            Ty::Tuple(ts) | Ty::Coll(_, ts) => ts.iter().all(|x| go(hir, x, seen)),
            Ty::Vec(e) => go(hir, e, seen),
            Ty::Struct(s, args) => {
                if seen.contains(t) {
                    return true;
                }
                seen.push(t.clone());
                Ty::fields(hir, *s, args).iter().all(|f| go(hir, f, seen))
            }
            _ => true,
        }
    }
    go(hir, t, &mut Vec::new())
}

/// memo fn（ハッシュ版）のキーにできる型：整数・char・bool・str・それらのタプル（仕様書「memo fn」）。
pub(super) fn memo_key(t: &Ty) -> bool {
    match t {
        Ty::Int | Ty::I128 | Ty::Char | Ty::Bool | Ty::Str | Ty::Error => true,
        Ty::Tuple(ts) => ts.iter().all(memo_key),
        _ => false,
    }
}

/// 型に含まれる、外側の変数をキャプチャしたクロージャ（型付きのクロージャの表の番号）。
pub(super) fn capturing_closures(hir: &Hir, typed: &TypedHir, t: &Ty, out: &mut Vec<u32>) {
    match t {
        Ty::Closure(c) => {
            let cl = hir.closure(typed.closures[*c as usize].closure);
            if !cl.captures.is_empty() && !out.contains(c) {
                out.push(*c);
            }
        }
        Ty::Tuple(ts) | Ty::Coll(_, ts) => {
            for x in ts {
                capturing_closures(hir, typed, x, out);
            }
        }
        Ty::Vec(e) => capturing_closures(hir, typed, e, out),
        _ => {}
    }
}
