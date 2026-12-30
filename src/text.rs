//! The small types that every managed value is made of: interned names, shared texts and the fields of an object.
use std::borrow::Borrow;
use std::collections::hash_map::Entry;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use rustc_hash::FxHashMap;

use crate::value::Value;

/// The name of a type, member or field. Every text exists once, so names are compared by address.
/// Names are never freed: programs have a limited number of them.
#[derive(Clone, Copy)]
pub struct Name(&'static NameData);

struct NameData {
    text: &'static str,
    flags: AtomicU8,
    /// The type without its generic arguments
    plain: OnceLock<Name>,
}

/// The name of a structure that an assembly defines.
pub const STRUCT: u8 = 1;
/// The text contains a generic parameter (`!0` or `!!0`).
const OPEN: u8 = 2;

/// A name that the runtime itself uses; it is looked up only once.
#[macro_export]
macro_rules! name { ($t:literal) => {{ static N: std::sync::OnceLock<$crate::text::Name> = std::sync::OnceLock::new(); *N.get_or_init(|| $crate::text::Name::new($t)) }}; }

fn table() -> &'static Mutex<FxHashMap<&'static str, Name>> {
    static T: OnceLock<Mutex<FxHashMap<&'static str, Name>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

impl Name {
    pub fn new(text: &str) -> Name {
        let mut t = table().lock().unwrap();
        if let Some(n) = t.get(text) { return *n; }
        let text: &'static str = Box::leak(text.into());
        let flags = if text.contains('!') { OPEN } else { 0 };
        let n = Name(Box::leak(Box::new(NameData { text, flags: AtomicU8::new(flags), plain: OnceLock::new() })));
        if let Entry::Vacant(e) = t.entry(text) { e.insert(n); }
        n
    }

    /// The name with this text, if there is one.
    pub fn find(text: &str) -> Option<Name> { table().lock().unwrap().get(text).copied() }

    pub fn as_str(&self) -> &'static str { self.0.text }
    pub fn has(self, flag: u8) -> bool { self.0.flags.load(Relaxed) & flag != 0 }
    pub fn mark(self, flag: u8) { self.0.flags.fetch_or(flag, Relaxed); }
    pub fn is_open(self) -> bool { self.has(OPEN) }
    /// `List`1<System.Int32>` -> `List`1`
    pub fn plain(self) -> Name { *self.0.plain.get_or_init(|| { let p = crate::metadata::strip_args(self.0.text); if p.len() == self.0.text.len() { self } else { Name::new(p) } }) }
    fn address(self) -> usize { self.0 as *const NameData as usize }

    /// `List`1` with arguments -> `List`1<System.Int32>`
    pub fn closed(self, targs: Targs) -> Name {
        static T: OnceLock<Mutex<FxHashMap<(Name, Targs), Name>>> = OnceLock::new();
        if targs.is_empty() { return self; }
        let t = T.get_or_init(Default::default);
        if let Some(n) = t.lock().unwrap().get(&(self, targs)) { return *n; }
        let n = Name::from(format!("{}<{}>", self, crate::metadata::join(&targs)));
        t.lock().unwrap().insert((self, targs), n);
        n
    }
}

impl Deref for Name { type Target = str; fn deref(&self) -> &str { self.0.text } }
impl PartialEq for Name { fn eq(&self, o: &Name) -> bool { std::ptr::eq(self.0, o.0) } }
impl Eq for Name {}
impl Hash for Name { fn hash<H: Hasher>(&self, h: &mut H) { h.write_usize(self.address() >> 3) } }
impl PartialEq<str> for Name { fn eq(&self, o: &str) -> bool { self.0.text == o } }
impl PartialEq<&str> for Name { fn eq(&self, o: &&str) -> bool { self.0.text == *o } }
impl PartialEq<String> for Name { fn eq(&self, o: &String) -> bool { self.0.text == o.as_str() } }
impl PartialEq<Name> for str { fn eq(&self, o: &Name) -> bool { self == o.0.text } }
impl PartialEq<Name> for &str { fn eq(&self, o: &Name) -> bool { *self == o.0.text } }
impl PartialEq<Name> for String { fn eq(&self, o: &Name) -> bool { self.as_str() == o.0.text } }
impl PartialOrd for Name { fn partial_cmp(&self, o: &Name) -> Option<std::cmp::Ordering> { Some(self.cmp(o)) } }
impl Ord for Name { fn cmp(&self, o: &Name) -> std::cmp::Ordering { self.0.text.cmp(o.0.text) } }
impl AsRef<str> for Name { fn as_ref(&self) -> &str { self.0.text } }
impl fmt::Debug for Name { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(self.0.text, f) } }
impl fmt::Display for Name { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.pad(self.0.text) } }
impl Default for Name { fn default() -> Name { static E: OnceLock<Name> = OnceLock::new(); *E.get_or_init(|| Name::new("")) } }
impl From<&str> for Name { fn from(t: &str) -> Name { Name::new(t) } }
impl From<String> for Name { fn from(t: String) -> Name { Name::new(&t) } }
impl From<&String> for Name { fn from(t: &String) -> Name { Name::new(t) } }
impl From<&Name> for Name { fn from(n: &Name) -> Name { *n } }
impl From<Name> for String { fn from(n: Name) -> String { n.0.text.to_string() } }

/// Generic arguments. Every list exists once, so lists are compared by address, too.
#[derive(Clone, Copy)]
pub struct Targs(&'static Box<[Name]>);

impl Targs {
    pub fn new(list: &[Name]) -> Targs {
        static T: OnceLock<Mutex<FxHashMap<&'static [Name], Targs>>> = OnceLock::new();
        if list.is_empty() { return Targs::default(); }
        let mut t = T.get_or_init(Default::default).lock().unwrap();
        if let Some(x) = t.get(list) { return *x; }
        let own: &'static Box<[Name]> = Box::leak(Box::new(list.into()));
        t.insert(own, Targs(own));
        Targs(own)
    }
    pub fn of(list: &[String]) -> Targs { Targs::new(&list.iter().map(Name::from).collect::<Vec<_>>()) }
    pub fn strings(self) -> Vec<String> { self.iter().map(|n| n.to_string()).collect() }
    pub fn values(self) -> Vec<Value> { self.iter().map(|n| Value::str(*n)).collect() }
    fn address(self) -> usize { self.0 as *const Box<[Name]> as usize }
}

impl Default for Targs { fn default() -> Targs { static E: OnceLock<Targs> = OnceLock::new(); *E.get_or_init(|| Targs(Box::leak(Box::new([].into())))) } }
impl Deref for Targs { type Target = [Name]; fn deref(&self) -> &[Name] { self.0 } }
impl PartialEq for Targs { fn eq(&self, o: &Targs) -> bool { std::ptr::eq(self.0, o.0) } }
impl Eq for Targs {}
impl Hash for Targs { fn hash<H: Hasher>(&self, h: &mut H) { h.write_usize(self.address() >> 3) } }
impl fmt::Debug for Targs { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.debug_list().entries(self.iter()).finish() } }

/// `ty` with `!n` replaced by `targs[n]` and `!!n` by `margs[n]`. Answers are kept.
pub fn subst(ty: Name, targs: Targs, margs: Targs) -> Name {
    static T: OnceLock<Mutex<FxHashMap<(Name, Targs, Targs), Name>>> = OnceLock::new();
    if !ty.is_open() || targs.is_empty() && margs.is_empty() { return ty; }
    let t = T.get_or_init(Default::default);
    if let Some(n) = t.lock().unwrap().get(&(ty, targs, margs)) { return *n; }
    let n = Name::from(crate::vm::subst_params(&ty, &targs, &margs));
    t.lock().unwrap().insert((ty, targs, margs), n);
    n
}

/// `subst` for every type of a list.
pub fn subst_all(list: &[Name], targs: Targs, margs: Targs) -> Targs {
    if !list.iter().any(|t| t.is_open()) { return Targs::new(list); }
    Targs::new(&list.iter().map(|t| subst(*t, targs, margs)).collect::<Vec<_>>())
}

/// A table by name that can also be asked with a plain text.
#[derive(Clone, Debug)]
pub struct NameMap<V>(FxHashMap<Name, V>);

impl<V> Default for NameMap<V> { fn default() -> Self { NameMap(FxHashMap::default()) } }
impl<V> NameMap<V> {
    pub fn get(&self, key: &str) -> Option<&V> { self.0.get(&Name::find(key)?) }
    pub fn at(&self, key: Name) -> Option<&V> { self.0.get(&key) }
    pub fn contains_key(&self, key: &str) -> bool { self.get(key).is_some() }
    pub fn has(&self, key: Name) -> bool { self.0.contains_key(&key) }
    pub fn insert(&mut self, key: impl Into<Name>, v: V) -> Option<V> { self.0.insert(key.into(), v) }
    pub fn entry(&mut self, key: impl Into<Name>) -> Entry<'_, Name, V> { self.0.entry(key.into()) }
    pub fn iter(&self) -> impl Iterator<Item = (&Name, &V)> { self.0.iter() }
}

impl<V> std::ops::Index<&str> for NameMap<V> { type Output = V; fn index(&self, key: &str) -> &V { self.get(key).expect("a known name") } }

/// The text of a string. Copies share it.
#[derive(Clone)]
pub struct Text(Arc<str>);

impl Text {
    pub fn as_str(&self) -> &str { &self.0 }
}

impl Deref for Text { type Target = str; fn deref(&self) -> &str { &self.0 } }
impl Default for Text { fn default() -> Text { static E: OnceLock<Text> = OnceLock::new(); E.get_or_init(|| Text(Arc::from(""))).clone() } }
impl PartialEq for Text { fn eq(&self, o: &Text) -> bool { Arc::ptr_eq(&self.0, &o.0) || self.0 == o.0 } }
impl Eq for Text {}
impl Hash for Text { fn hash<H: Hasher>(&self, h: &mut H) { self.as_str().hash(h) } }
impl Borrow<str> for Text { fn borrow(&self) -> &str { &self.0 } }
impl AsRef<str> for Text { fn as_ref(&self) -> &str { &self.0 } }
impl PartialEq<str> for Text { fn eq(&self, o: &str) -> bool { self.as_str() == o } }
impl PartialEq<&str> for Text { fn eq(&self, o: &&str) -> bool { self.as_str() == *o } }
impl PartialEq<String> for Text { fn eq(&self, o: &String) -> bool { self.as_str() == o.as_str() } }
impl PartialEq<Text> for String { fn eq(&self, o: &Text) -> bool { self.as_str() == o.as_str() } }
impl PartialEq<Text> for &str { fn eq(&self, o: &Text) -> bool { *self == o.as_str() } }
impl fmt::Debug for Text { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(self.as_str(), f) } }
impl fmt::Display for Text { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.pad(self.as_str()) } }
impl From<&str> for Text { fn from(t: &str) -> Text { if t.is_empty() { Text::default() } else { Text(Arc::from(t)) } } }
impl From<String> for Text { fn from(t: String) -> Text { Text::from(t.as_str()) } }
impl From<&String> for Text { fn from(t: &String) -> Text { Text::from(t.as_str()) } }
impl From<Name> for Text { fn from(n: Name) -> Text { Text::from(n.as_str()) } }
impl From<&Text> for Text { fn from(t: &Text) -> Text { t.clone() } }
impl From<Text> for String { fn from(t: Text) -> String { t.as_str().to_string() } }
impl From<std::borrow::Cow<'_, str>> for Text { fn from(t: std::borrow::Cow<'_, str>) -> Text { Text::from(&*t) } }

/// The fields of an object in the order in which they were first assigned. Most objects have a handful, so a search
/// from the start is faster than a hash table and takes far less memory.
#[derive(Clone, Default)]
pub struct Fields(Vec<(Name, Value)>);

impl Fields {
    pub fn with_capacity(n: usize) -> Fields { Fields(Vec::with_capacity(n)) }

    fn at(&self, key: &str) -> Option<usize> {
        // Looking the name up once is cheaper than comparing many texts.
        if self.0.len() > 8 { let n = Name::find(key)?; return self.position(n); }
        self.0.iter().position(|e| e.0.as_str() == key)
    }
    pub fn position(&self, key: Name) -> Option<usize> { self.0.iter().position(|e| e.0 == key) }

    /// The value of `key`, which was at position `hint` in an object of the same class before.
    pub fn near(&self, key: Name, hint: usize) -> Option<(usize, &Value)> {
        match self.0.get(hint) {
            Some(e) if e.0 == key => Some((hint, &e.1)),
            _ => self.position(key).map(|i| (i, &self.0[i].1)),
        }
    }
    pub fn near_mut(&mut self, key: Name, hint: usize) -> Option<(usize, &mut Value)> {
        let i = match self.0.get(hint) { Some(e) if e.0 == key => hint, _ => self.position(key)? };
        Some((i, &mut self.0[i].1))
    }

    pub fn get(&self, key: &str) -> Option<&Value> { self.at(key).map(|i| &self.0[i].1) }
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> { self.at(key).map(|i| &mut self.0[i].1) }
    pub fn contains_key(&self, key: &str) -> bool { self.at(key).is_some() }
    pub fn has(&self, key: Name) -> bool { self.position(key).is_some() }

    /// Adds a field that is not there yet.
    pub fn append(&mut self, key: Name, v: Value) { self.0.push((key, v)); }

    pub fn insert(&mut self, key: impl Into<Name>, v: Value) -> Option<Value> {
        let key = key.into();
        match self.position(key) {
            Some(i) => Some(std::mem::replace(&mut self.0[i].1, v)),
            None => { self.0.push((key, v)); None }
        }
    }
    pub fn get_or_insert_with(&mut self, key: &str, make: impl FnOnce() -> Value) -> &mut Value {
        let i = match self.at(key) { Some(i) => i, None => { self.0.push((Name::new(key), make())); self.0.len() - 1 } };
        &mut self.0[i].1
    }
    pub fn remove(&mut self, key: &str) -> Option<Value> { self.at(key).map(|i| self.0.remove(i).1) }
    pub fn retain(&mut self, mut keep: impl FnMut(&Name, &mut Value) -> bool) { self.0.retain_mut(|e| keep(&e.0, &mut e.1)) }
    pub fn clear(&mut self) { self.0.clear() }
    pub fn len(&self) -> usize { self.0.len() }
    pub fn iter(&self) -> impl Iterator<Item = (&Name, &Value)> { self.0.iter().map(|e| (&e.0, &e.1)) }
}

impl fmt::Debug for Fields { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.debug_map().entries(self.iter()).finish() } }
impl FromIterator<(Name, Value)> for Fields { fn from_iter<I: IntoIterator<Item = (Name, Value)>>(i: I) -> Fields { let mut f = Fields::default(); f.extend(i); f } }
impl Extend<(Name, Value)> for Fields { fn extend<I: IntoIterator<Item = (Name, Value)>>(&mut self, i: I) { for (k, v) in i { self.insert(k, v); } } }
impl IntoIterator for Fields { type Item = (Name, Value); type IntoIter = std::vec::IntoIter<(Name, Value)>; fn into_iter(self) -> Self::IntoIter { self.0.into_iter() } }

/// Static fields by class and name. A field keeps its number, so that code can remember it.
#[derive(Default)]
pub struct Statics {
    numbers: FxHashMap<(Name, Name), usize>,
    values: Vec<Option<Value>>,
}

impl Statics {
    pub fn number(&self, key: &(Name, Name)) -> Option<usize> { self.numbers.get(key).copied() }
    pub fn at(&self, n: usize) -> Option<&Value> { self.values[n].as_ref() }
    pub fn set_at(&mut self, n: usize, v: Value) { self.values[n] = Some(v); }
    pub fn get(&self, key: &(Name, Name)) -> Option<&Value> { self.at(self.number(key)?) }
    pub fn insert(&mut self, key: (Name, Name), v: Value) -> Option<Value> {
        let n = *self.numbers.entry(key).or_insert_with(|| { self.values.push(None); self.values.len() - 1 });
        self.values[n].replace(v)
    }
    pub fn remove(&mut self, key: &(Name, Name)) -> Option<Value> { let n = self.number(key)?; self.values[n].take() }
    pub fn get_or_insert_with(&mut self, key: (Name, Name), make: impl FnOnce() -> Value) -> &Value {
        if self.get(&key).is_none() { self.insert(key, make()); }
        self.get(&key).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique() {
        let (a, b) = (Name::new("System.Int32"), Name::new(&String::from("System.Int32")));
        assert!(a == b && a.address() == b.address() && a == "System.Int32");
        assert!(Name::find("no such name was made").is_none());
    }

    #[test]
    fn fields_keep_order_and_values() {
        let mut f = Fields::default();
        for i in 0..20 { f.insert(format!("f{}", i), Value::I4(i)); }
        assert_eq!(f.insert("f7", Value::I4(70)).unwrap().as_i32(), 7);
        assert_eq!((f.len(), f.get("f7").unwrap().as_i32(), f.get("f19").unwrap().as_i32()), (20, 70, 19));
        assert!(f.get("f20").is_none());
        assert_eq!(f.remove("f0").unwrap().as_i32(), 0);
        assert_eq!(f.iter().next().unwrap().0.as_str(), "f1");
        let n = Name::new("f5");
        assert_eq!(f.near(n, 0).unwrap().0, 4);
        assert_eq!(f.near(n, 4).unwrap().1.as_i32(), 5);
    }

    #[test]
    fn values_are_small() {
        assert_eq!(std::mem::size_of::<Value>(), 24);
        assert!(std::mem::size_of::<crate::value::ObjData>() <= 48, "an object no longer fits one cache line");
    }
}
