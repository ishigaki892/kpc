use std::collections::HashMap;

/// 識別子の表の番号。同じ綴りは同じ番号になる。
///
/// 番号は登録した順なので、同じ入力・同じ登録順なら決定的。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sym(pub u32);

impl std::fmt::Debug for Sym {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sym({})", self.0)
    }
}

/// 識別子の表。名前を一度だけ保存して番号で比べる（全体 3 章）。
///
/// 浮動小数点リテラルの綴りもここに入れる（字句・構文 2.3）。
#[derive(Default)]
pub struct Interner {
    names: Vec<Box<str>>,
    // 引くだけに使い、反復はしない（決定性のため。CLAUDE.md 4 章の 4）。
    map: HashMap<Box<str>, Sym>,
}

impl Interner {
    pub fn new() -> Interner {
        Interner::default()
    }

    pub fn intern(&mut self, s: &str) -> Sym {
        if let Some(&sym) = self.map.get(s) {
            return sym;
        }
        let sym = Sym(self.names.len() as u32);
        self.names.push(s.into());
        self.map.insert(s.into(), sym);
        sym
    }

    /// すでに登録された綴りなら番号を返す。
    pub fn get(&self, s: &str) -> Option<Sym> {
        self.map.get(s).copied()
    }

    pub fn resolve(&self, sym: Sym) -> &str {
        &self.names[sym.0 as usize]
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

/// 文字列リテラルの中身の表の番号（字句・構文 2.3）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StrId(pub u32);

impl std::fmt::Debug for StrId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StrId({})", self.0)
    }
}

/// 文字列リテラルの中身（エスケープを解いたバイト列）の表。
///
/// 文字列はバイト列なので UTF-8 として正しいとは限らない（字句・構文 2.1）。
/// 同じ中身は同じ番号にまとめる。
#[derive(Default)]
pub struct StrTable {
    items: Vec<Box<[u8]>>,
    map: HashMap<Box<[u8]>, StrId>,
}

impl StrTable {
    pub fn new() -> StrTable {
        StrTable::default()
    }

    pub fn intern(&mut self, bytes: &[u8]) -> StrId {
        if let Some(&id) = self.map.get(bytes) {
            return id;
        }
        let id = StrId(self.items.len() as u32);
        self.items.push(bytes.into());
        self.map.insert(bytes.into(), id);
        id
    }

    pub fn get(&self, id: StrId) -> &[u8] {
        &self.items[id.0 as usize]
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intern_is_stable() {
        let mut i = Interner::new();
        let a = i.intern("a");
        let b = i.intern("b");
        assert_eq!(i.intern("a"), a);
        assert_ne!(a, b);
        assert_eq!(i.resolve(b), "b");
        assert_eq!(i.get("c"), None);
    }

    #[test]
    fn str_table() {
        let mut t = StrTable::new();
        let x = t.intern(b"x\n");
        assert_eq!(t.intern(b"x\n"), x);
        assert_eq!(t.get(x), b"x\n");
    }
}
