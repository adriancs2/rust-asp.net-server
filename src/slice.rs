//! Span<T>, Memory<T> and their helpers. A view of text is a string; a view of an array is a `Slice` that shares
//! the array, so a write through the view reaches the array.
use std::sync::{Arc, Mutex};

use crate::bcl::Ret;
use crate::value::{ObjData, RefTarget, Value, ObjRef, ObjWeak};
use crate::vm::{throw, Vm};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn yes(b: bool) -> Option<Ret> { some(Value::Bool(b)) }
fn int(n: usize) -> Option<Ret> { some(Value::I4(n as i32)) }
fn at(p: Option<usize>) -> Option<Ret> { some(Value::I4(p.map(|i| i as i32).unwrap_or(-1))) }
fn range(what: &str) -> Option<Ret> { Some(throw("System.ArgumentOutOfRangeException", format!("Specified argument was out of the range of valid values.\r\nParameter name: {}", what))) }
const VOID: Option<Ret> = Some(Ok(None));

type Obj = ObjRef;

pub struct Slice { arr: Obj, start: usize, len: usize }

/// Entries of a ConditionalWeakTable: the key does not keep itself alive.
type Weaks = Mutex<Vec<(ObjWeak, Value)>>;

fn make(arr: Obj, start: usize, len: usize) -> Value { Value::native(Arc::new(Slice { arr, start, len })) }

/// The array behind a view, with the part it covers.
fn view(v: &Value) -> Option<(Obj, usize, usize)> {
    let Value::Obj(o) = v else { return None };
    if let ObjData::Array { items, .. } = &*o.lock().unwrap() { return Some((o.clone(), 0, items.len())); }
    v.as_native::<Slice>().map(|s| (s.arr.clone(), s.start, s.len))
}

fn elem(o: &Obj) -> String { match &*o.lock().unwrap() { ObjData::Array { elem_type, .. } => elem_type.clone().to_string(), _ => "System.Object".into() } }

fn elems(v: &Value) -> Vec<Value> {
    match v {
        Value::Str(s) => s.encode_utf16().map(Value::Char).collect(),
        v => match view(v) {
            Some((o, s, n)) => match &*o.lock().unwrap() { ObjData::Array { items, .. } => items[s.min(items.len())..(s + n).min(items.len())].to_vec(), _ => vec![] },
            None => vec![],
        },
    }
}

fn units(v: &Value) -> Vec<u16> { match v { Value::Str(s) => s.encode_utf16().collect(), v => elems(v).iter().map(|x| x.as_i32() as u16).collect() } }
fn length(v: &Value) -> usize { match v { Value::Str(s) => if s.is_ascii() { s.len() } else { s.encode_utf16().count() }, v => view(v).map(|x| x.2).unwrap_or(0) } }
fn text(v: &Value) -> String { match v { Value::Str(s) => s.clone().to_string(), v => String::from_utf16_lossy(&units(v)) } }

/// The text of a view of characters, or None for any other value.
pub fn as_text(n: &crate::value::Native) -> Option<String> {
    let s = n.0.downcast_ref::<Slice>()?;
    match &*s.arr.lock().unwrap() { ObjData::Array { items, .. } => Some(String::from_utf16_lossy(&items[s.start..s.start + s.len].iter().map(|x| x.as_i32() as u16).collect::<Vec<_>>())), _ => None }
}

/// `start` and `count` of a part; None when it lies outside.
fn part(v: &Value, args: &[Value]) -> Option<(usize, usize)> {
    let n = length(v) as i64;
    let start = args.first().map(|a| a.as_i32() as i64).unwrap_or(0);
    let count = args.get(1).map(|a| a.as_i32() as i64).unwrap_or(n - start);
    (start >= 0 && count >= 0 && start + count <= n).then_some((start as usize, count as usize))
}

fn sub(v: &Value, args: &[Value]) -> Option<Ret> {
    let Some((start, count)) = part(v, args) else { return range("start") };
    some(match v {
        Value::Str(s) if s.is_ascii() => Value::str(&s[start..start + count]),
        Value::Str(_) => Value::str(String::from_utf16_lossy(&units(v)[start..start + count])),
        v => match view(v) { Some((o, s, _)) => make(o, s + start, count), None => Value::str("") },
    })
}

fn fold(u: Vec<u16>, ignore: bool) -> Vec<u16> { if ignore { String::from_utf16_lossy(&u).to_uppercase().encode_utf16().collect() } else { u } }

fn helpers(name: &str, args: &[Value]) -> Option<Ret> {
    let this = args.first()?;
    // StringComparison: the odd values ignore case.
    let ignore = args.get(2).map(|v| v.as_i32() % 2 == 1).unwrap_or(false);
    // A needle is one element or a view of several.
    let needle = |v: &Value| if v.is_str() || view(v).is_some() { units(v) } else { vec![v.as_i32() as u16] };
    let any = || args[1..].iter().flat_map(needle).collect::<Vec<_>>();
    match name {
        "AsSpan" | "AsMemory" => sub(this, &args[1..]),
        "CompareTo" => { let c = if ignore { fold(units(this), true).cmp(&fold(units(&args[1]), true)) } else { units(this).cmp(&units(&args[1])) }; some(Value::I4(c as i32)) }
        "Equals" | "SequenceEqual" => yes(length(this) == length(&args[1]) && fold(units(this), ignore) == fold(units(&args[1]), ignore)),
        "StartsWith" => yes(fold(units(this), ignore).starts_with(&fold(units(&args[1]), ignore))),
        "EndsWith" => yes(fold(units(this), ignore).ends_with(&fold(units(&args[1]), ignore))),
        "IndexOf" | "Contains" => {
            let (x, y) = (fold(units(this), ignore), fold(needle(&args[1]), ignore));
            let p = if y.is_empty() { Some(0) } else { x.windows(y.len()).position(|w| w == y) };
            if name == "Contains" { yes(p.is_some()) } else { at(p) }
        }
        "LastIndexOf" => { let (x, y) = (units(this), needle(&args[1])); at(if y.is_empty() { Some(0) } else { x.windows(y.len()).rposition(|w| w == y) }) }
        "IndexOfAny" => { let n = any(); at(units(this).iter().position(|c| n.contains(c))) }
        "LastIndexOfAny" => { let n = any(); at(units(this).iter().rposition(|c| n.contains(c))) }
        "Trim" | "TrimStart" | "TrimEnd" => {
            let (u, n) = (units(this), if args.len() > 1 { any() } else { vec![] });
            let drop = |c: &u16| if args.len() > 1 { n.contains(c) } else { char::from_u32(*c as u32).map(char::is_whitespace).unwrap_or(false) };
            let from = if name == "TrimEnd" { 0 } else { u.iter().position(|c| !drop(c)).unwrap_or(u.len()) };
            let to = if name == "TrimStart" { u.len() } else { u.iter().rposition(|c| !drop(c)).map(|i| i + 1).unwrap_or(from) };
            sub(this, &[Value::I4(from as i32), Value::I4((to.max(from) - from) as i32)])
        }
        "IsWhiteSpace" => yes(text(this).chars().all(char::is_whitespace)),
        _ => None,
    }
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let short = class.strip_prefix("System.")?;
    let kind = short.split(['`', '/', '+']).next()?;
    match kind {
        "MemoryExtensions" => { let a: Vec<Value> = tri!(args.iter().map(|v| vm.read_maybe_ref(v)).collect()); return helpers(name, &a); }
        "Span" | "ReadOnlySpan" | "Memory" | "ReadOnlyMemory" => {}
        "ArraySegment" => return segment(vm, class, name, args),
        "Buffers.ArrayPool" => return match name {
            "get_Shared" | "Create" => some(Value::managed(class)),
            "Rent" => { let t = vm.web.type_args.first().cloned().unwrap_or("System.Byte".into()); let n = (args[1].as_i32().max(0) as usize).next_power_of_two().max(16); let d = vm.default_of(&t); some(Value::array(&t, vec![d; n])) }
            "Return" => VOID,
            _ => None,
        },
        "Runtime.InteropServices.MemoryMarshal" if name == "TryGetArray" => {
            let v = tri!(vm.read_maybe_ref(&args[0]));
            let Some((o, s, n)) = view(&v) else { tri!(vm.write_ref(&args[1], Value::Null)); return yes(false) };
            let seg = Value::managed("System.ArraySegment`1").with("Array", Value::Obj(o)).with("Offset", Value::I4(s as i32)).with("Count", Value::I4(n as i32));
            tri!(vm.write_ref(&args[1], seg));
            return yes(true);
        }
        "Runtime.CompilerServices.ConditionalWeakTable" => return weak_table(vm, class, name, args),
        _ => return None,
    }
    if name == ".ctor" {
        let first = args.get(1).cloned().unwrap_or(Value::Null);
        let v = match args.len() {
            // A pointer and a length; the memory comes from stackalloc.
            3 if matches!(first, Value::Obj(_)) => { let t = vm.web.type_args.first().cloned().unwrap_or("System.Char".into()); let d = vm.default_of(&t); Value::array(&t, vec![d; args[2].as_i32().max(0) as usize]) }
            3 => match sub(&first, &[Value::I4(0), args[2].clone()]) { Some(Ok(Some(v))) => v, r => return r },
            4 => match sub(&first, &args[2..]) { Some(Ok(Some(v))) => v, r => return r },
            _ => match sub(&first, &[]) { Some(Ok(Some(v))) => v, r => return r },
        };
        if let Value::Ref(_) = &args[0] { tri!(vm.write_ref(&args[0], v)); return VOID; }
        return some(v);
    }
    if class.contains("Enumerator") {
        let Value::Obj(o) = tri!(vm.read_maybe_ref(&args[0])) else { return None };
        let ObjData::Enumerator { items, index } = &mut *o.lock().unwrap() else { return None };
        return match name { "MoveNext" => { *index += 1; yes((*index as usize) < items.len()) } "get_Current" => some(items.get((*index).max(0) as usize).cloned().unwrap_or(Value::Null)), _ => None };
    }
    if name == "get_Empty" { return some(Value::str("")); }
    let this = tri!(vm.read_maybe_ref(args.first()?));
    match name {
        "op_Implicit" => if matches!(this, Value::Str(_)) { some(this) } else { sub(&this, &[]) },
        "get_Span" => some(this),
        "get_Length" => int(length(&this)),
        "get_IsEmpty" => yes(length(&this) == 0),
        "Slice" => sub(&this, &args[1..]),
        "ToArray" => { let t = view(&this).map(|x| elem(&x.0)).unwrap_or("System.Char".into()); some(Value::array(&t, elems(&this))) }
        "ToString" => some(Value::str(text(&this))),
        "Equals" => { let y = tri!(vm.read_maybe_ref(&args[1])); yes(match (view(&this), view(&y)) { (Some(a), Some(b)) => ObjRef::ptr_eq(&a.0, &b.0) && a.1 == b.1 && a.2 == b.2, (None, None) => text(&this) == text(&y), _ => false }) }
        "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: elems(&this), index: -1 })),
        "get_Item" => {
            let i = args[1].as_i32() as u32 as usize;
            if let Value::Str(s) = &this {
                let c = if s.is_ascii() { s.as_bytes().get(i).map(|b| *b as u16) } else { s.encode_utf16().nth(i) };
                if let Some(c) = c { return some(Value::Char(c)); }
            } else if let Some((o, s, n)) = view(&this).filter(|v| i < v.2) {
                let _ = n;
                return some(Value::Ref(RefTarget::ArrayElem(o, s + i)));
            }
            Some(throw("System.IndexOutOfRangeException", "Index was outside the bounds of the array."))
        }
        "Clear" | "Fill" => {
            let (o, s, n) = view(&this)?;
            let v = if name == "Fill" { args[1].clone() } else { vm.default_of(&elem(&o)) };
            if let ObjData::Array { items, .. } = &mut *o.lock().unwrap() { items[s..s + n].fill(v); }
            VOID
        }
        "CopyTo" | "TryCopyTo" => {
            let from = elems(&this);
            let to = tri!(vm.read_maybe_ref(&args[1]));
            if from.len() > length(&to) { return if name == "CopyTo" { Some(throw("System.ArgumentException", "Destination is too short.")) } else { yes(false) }; }
            if let Some((o, s, _)) = view(&to) {
                if let ObjData::Array { items, .. } = &mut *o.lock().unwrap() { for (i, v) in from.into_iter().enumerate() { items[s + i] = v; } }
            }
            if name == "CopyTo" { VOID } else { yes(true) }
        }
        _ => None,
    }
}

fn segment(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    if name == ".ctor" {
        let n = args[1].items().len() as i32;
        let v = Value::managed(class).with("Array", args[1].clone()).with("Offset", args.get(2).cloned().unwrap_or(Value::I4(0))).with("Count", args.get(3).cloned().unwrap_or(Value::I4(n)));
        if let Value::Ref(_) = &args[0] { tri!(vm.write_ref(&args[0], v)); return VOID; }
        return some(v);
    }
    let this = tri!(vm.read_maybe_ref(args.first()?));
    match name {
        "get_Array" | "get_Offset" | "get_Count" => { let v = if this.is_null() { Value::Null } else { this.get(&name[4..]) }; some(if v.is_null() && name != "get_Array" { Value::I4(0) } else { v }) }
        _ => None,
    }
}

fn weak_table(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    if name == ".ctor" {
        let v = if args[0].is_managed() { args[0].clone() } else { Value::managed(class) };
        v.setf("$weak", Value::native(Arc::new(Weaks::default())));
        return if args[0].is_managed() { VOID } else { some(v) };
    }
    let list = args[0].f("$weak").as_native::<Weaks>()?;
    let Value::Obj(key) = args.get(1)? else { return Some(throw("System.ArgumentNullException", "Value cannot be null.\r\nParameter name: key")) };
    let same = |w: &ObjWeak| w.upgrade().map(|o| ObjRef::ptr_eq(&o, key)).unwrap_or(false);
    let found = list.lock().unwrap().iter().find(|e| same(&e.0)).map(|e| e.1.clone());
    let add = |v: Value| { let mut l = list.lock().unwrap(); l.retain(|e| e.0.strong_count() > 0); l.push((ObjRef::downgrade(key), v)); };
    match name {
        "TryGetValue" => { let ok = found.is_some(); tri!(vm.write_ref(&args[2], found.unwrap_or(Value::Null))); yes(ok) }
        "Add" => { if found.is_some() { return Some(throw("System.ArgumentException", "An item with the same key has already been added.")); } add(args[2].clone()); VOID }
        "Remove" => { list.lock().unwrap().retain(|e| !same(&e.0)); yes(found.is_some()) }
        "GetValue" | "GetOrCreateValue" => {
            if let Some(v) = found { return some(v); }
            let v = if name == "GetValue" { tri!(vm.invoke_delegate(&args[2], vec![args[1].clone()])).unwrap_or(Value::Null) } else { let t = vm.web.type_args.get(1).cloned().unwrap_or_default(); tri!(vm.activate(&t)) };
            add(v.clone());
            some(v)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_shares_its_array() {
        let a = Value::array("System.Char", "hello world".encode_utf16().map(Value::Char).collect());
        let tail = match sub(&a, &[Value::I4(6)]) { Some(Ok(Some(v))) => v, _ => panic!() };
        assert_eq!((length(&tail), text(&tail).as_str()), (5, "world"));
        a.edit_items(|i| i[6] = Value::Char('W' as u16));
        assert_eq!(text(&tail), "World");
        let two = match sub(&tail, &[Value::I4(1), Value::I4(2)]) { Some(Ok(Some(v))) => v, _ => panic!() };
        assert_eq!(text(&two), "or");
        assert!(matches!(sub(&tail, &[Value::I4(2), Value::I4(4)]), Some(Err(_))));
        assert!(matches!(helpers("IndexOf", &[tail.clone(), Value::Char('l' as u16)]), Some(Ok(Some(Value::I4(3))))));
        assert!(matches!(helpers("Equals", &[tail, Value::str("WORLD"), Value::I4(5)]), Some(Ok(Some(Value::Bool(true))))));
    }
}
