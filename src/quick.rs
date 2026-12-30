//! Shortcuts to the framework members that pages call most. A call site finds its shortcut once; the general dispatch
//! compares class and member names again on every call. A shortcut answers None for everything unusual, and then the
//! general dispatch decides. Both see the same prepared arguments, and their results are finished in the same way.
use crate::bcl::Ret;
use crate::name;
use crate::sites::{CallSite, Fast, Quick};
use crate::text::Name;
use crate::value::{ObjData, Value};
use crate::vm::Vm;

fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn yes(b: bool) -> Option<Ret> { some(Value::Bool(b)) }
const VOID: Option<Ret> = Some(Ok(None));

pub fn find(class: &str, member: &str, argc: usize) -> Option<Quick> {
    let q: Quick = match (class, member, argc) {
        // Answers about a type never change while the same assemblies are loaded.
        ("System.Type", "op_Equality" | "op_Inequality", 2) => |_, s, a| if plain(&a[0]) && plain(&a[1]) { yes(a[0].equals(&a[1]) == (s.name == name!("op_Equality"))) } else { None },
        ("System.Type", "GetTypeFromHandle", 1) => type_of,
        ("System.Type", "IsAssignableFrom" | "IsSubclassOf" | "IsAssignableTo", 2) => remembered,
        ("System.Type", "get_IsClass" | "get_IsAbstract" | "get_IsInterface" | "get_IsGenericType" | "get_IsGenericTypeDefinition" | "get_ContainsGenericParameters" | "get_IsValueType" | "get_IsEnum" | "get_IsArray" | "get_IsByRef" | "get_IsPointer" | "get_IsPublic" | "get_IsNestedPublic"
            | "get_IsSealed" | "get_IsPrimitive" | "get_FullName" | "get_Namespace" | "get_AssemblyQualifiedName" | "get_BaseType" | "GetGenericTypeDefinition" | "get_HasElementType" | "GetElementType", 1) => remembered,
        ("System.Object", "GetType", 1) => class_name,
        ("System.Object", "ReferenceEquals", 2) => |_, _, a| yes(a[0].same(&a[1]) || a[0].is_str() && a[0].equals(&a[1]) || a[0].is_null() && a[1].is_null()),
        ("System.GC", "SuppressFinalize", 1) => |_, _, _| VOID,
        ("System.String", "IsNullOrEmpty", 1) => |_, _, a| match &a[0] { Value::Null => yes(true), Value::Str(t) => yes(t.is_empty()), _ => None },
        ("System.String", "get_Length", 1) => |_, _, a| match &a[0] { Value::Str(t) if t.is_ascii() => some(Value::I4(t.len() as i32)), _ => None },
        ("System.String", "get_Chars", 2) => |_, _, a| match (&a[0], &a[1]) { (Value::Str(t), Value::I4(i)) if t.is_ascii() => t.as_bytes().get(*i as usize).and_then(|c| some(Value::Char(*c as u16))), _ => None },
        ("System.String", "op_Equality" | "op_Inequality" | "Equals", 2) => |_, s, a| if plain(&a[0]) && plain(&a[1]) { yes(a[0].equals(&a[1]) == (s.name != name!("op_Inequality"))) } else { None },
        ("System.String", _, _) if member != ".ctor" => |vm, s, a| crate::bcl::string(vm, &s.name, a),
        ("System.Text.StringBuilder", _, _) => |vm, s, a| crate::bcl::builder(vm, &s.name, a),
        ("System.Nullable`1", "get_HasValue", 1) => |_, _, a| yes(!a[0].is_null()),
        ("System.Nullable`1", "get_Value" | "GetValueOrDefault", 1) => |_, _, a| if a[0].is_null() { None } else { some(a[0].clone()) },
        ("System.TimeSpan", "FromMilliseconds", 1) => |_, _, a| match &a[0] { Value::R8(x) if x.fract() == 0.0 && x.abs() < 1e12 => some(Value::obj(ObjData::TimeSpan(*x as i64 * 10_000))), _ => None },
        ("System.Web.HttpContext", "get_Current", 0) => |vm, _, _| some(if vm.thread.background { Value::Null } else { vm.context.clone() }),
        ("System.Threading.ReaderWriterLockSlim" | "System.Threading.Monitor", _, _) => |vm, s, a| crate::threads::dispatch(vm, &s.class, &s.name, a),
        ("System.Globalization.CultureInfo", _, _) if member != ".ctor" => |vm, s, a| crate::netfx::culture(vm, &s.name, a),
        ("System.Globalization.NumberFormatInfo", _, _) => |_, s, a| crate::netfx::number_info(&s.name, a),
        (c, "MoveNext" | "get_Current", 1) if c.starts_with("System.Collections.") && c.contains("Enumerator") => enumerator,
        (c, "get_Count" | "get_Item" | "TryGetValue" | "ContainsKey" | "Add", _) if c.starts_with("System.Collections.") && !c.starts_with("System.Collections.Specialized.") && !c.ends_with("KeyedCollection`2") => collection,
        _ => return None,
    };
    Some(q)
}

/// Members that work on the stack of values directly.
pub fn fast(class: &str, member: &str, argc: usize) -> Option<Fast> {
    let f: Fast = match (class, member, argc) {
        ("System.Type", "GetTypeFromHandle", 1) => |vm, _, b| {
            let Value::I8(h) = &vm.vals[b] else { return None };
            if let Some(v) = vm.type_handles.get(h) { return Some(v.clone()); }
            let f = vm.call_stack.last()?;
            vm.open_handles.get(&(*h, f.type_args, f.method_type_args)).cloned()
        },
        ("System.Type", "op_Equality", 2) | ("System.String", "op_Equality", 2) => |vm, _, b| same_text(vm, b).map(Value::Bool),
        ("System.Type", "op_Inequality", 2) | ("System.String", "op_Inequality", 2) => |vm, _, b| same_text(vm, b).map(|y| Value::Bool(!y)),
        ("System.Type", _, 1 | 2) if find(class, member, argc).is_some() => known_answer,
        ("System.Object", "GetType", 1) => |vm, _, b| {
            let Value::Obj(o) = &vm.vals[b] else { return None };
            let ObjData::Managed { type_name, targs, .. } = &*o.lock().unwrap() else { return None };
            if *type_name == name!("System.Linq.IOrderedEnumerable`1") { return None; }
            vm.type_texts.get(&type_name.closed(*targs)).cloned()
        },
        ("System.Object", "ReferenceEquals", 2) => |vm, _, b| match (&vm.vals[b], &vm.vals[b + 1]) {
            (Value::Null, Value::Null) => Some(Value::Bool(true)),
            (Value::Null, Value::Obj(_) | Value::Str(_)) | (Value::Obj(_) | Value::Str(_), Value::Null) => Some(Value::Bool(false)),
            (Value::Obj(x), Value::Obj(y)) if crate::value::ObjRef::ptr_eq(x, y) => Some(Value::Bool(true)),
            _ => None,
        },
        ("System.GC", "SuppressFinalize", 1) => |vm, _, b| if vm.vals[b].is_null() { None } else { Some(Value::Null) },
        ("System.String", "IsNullOrEmpty", 1) => |vm, _, b| match &vm.vals[b] { Value::Null => Some(Value::Bool(true)), Value::Str(t) => Some(Value::Bool(t.is_empty())), _ => None },
        ("System.String", "get_Length", 1) => |vm, _, b| match &vm.vals[b] { Value::Str(t) if t.is_ascii() => Some(Value::I4(t.len() as i32)), _ => None },
        ("System.String", "get_Chars", 2) => |vm, _, b| match (&vm.vals[b], &vm.vals[b + 1]) { (Value::Str(t), Value::I4(i)) if t.is_ascii() => t.as_bytes().get(*i as usize).map(|c| Value::Char(*c as u16)), _ => None },
        ("System.Nullable`1", "get_HasValue", 1) => |vm, _, b| if let Value::Ref(r) = &vm.vals[b] { vm.read_ref(r).ok().map(|v| Value::Bool(!v.is_null())) } else { None },
        ("System.Nullable`1", "get_Value" | "GetValueOrDefault", 1) => |vm, _, b| {
            let Value::Ref(r) = &vm.vals[b] else { return None };
            match vm.read_ref(r).ok()? { v @ (Value::I4(_) | Value::I8(_) | Value::R8(_) | Value::Bool(_)) => Some(v), Value::Enum(_, n) => Some(Value::I4(n as i32)), v => reference(&v) }
        },
        ("System.TimeSpan", "FromMilliseconds", 1) => |vm, _, b| match &vm.vals[b] { Value::R8(x) if x.fract() == 0.0 && x.abs() < 1e12 => Some(Value::obj(ObjData::TimeSpan(*x as i64 * 10_000))), _ => None },
        ("System.Web.HttpContext", "get_Current", 0) => |vm, _, _| if vm.thread.background { None } else { Some(vm.context.clone()) },
        ("System.Threading.ReaderWriterLockSlim", _, _) => crate::threads::fast_lock(member)?,
        ("System.Collections.IEnumerator", "MoveNext", 1) => |vm, _, b| {
            let Value::Obj(o) = &vm.vals[b] else { return None };
            let ObjData::Enumerator { items, index } = &mut *o.lock().unwrap() else { return None };
            *index += 1;
            Some(Value::Bool((*index as usize) < items.len()))
        },
        (c, "get_Current", 1) if c.starts_with("System.Collections.") => |vm, _, b| {
            let Value::Obj(o) = &vm.vals[b] else { return None };
            let ObjData::Enumerator { items, index } = &*o.lock().unwrap() else { return None };
            items.get((*index).max(0) as usize).and_then(reference)
        },
        (c, "get_Count", 1) if c.starts_with("System.Collections.") && !c.starts_with("System.Collections.Specialized.") => |vm, _, b| {
            let Value::Obj(o) = &vm.vals[b] else { return None };
            match &*o.lock().unwrap() { ObjData::List(l) => Some(Value::I4(l.len() as i32)), ObjData::Map(m) => Some(Value::I4(m.len() as i32)), _ => None }
        },
        (c, "get_Item" | "TryGetValue" | "ContainsKey" | "GetOrAdd", _) if c.starts_with("System.Collections.") && !c.starts_with("System.Collections.Specialized.") && !c.ends_with("KeyedCollection`2") => look_up,
        _ => return None,
    };
    Some(f)
}

/// A value that needs no conversion on the way to the evaluation stack.
fn reference(v: &Value) -> Option<Value> { if matches!(v, Value::Obj(_) | Value::Str(_)) { Some(v.clone()) } else { None } }

fn same_text(vm: &Vm, b: usize) -> Option<bool> {
    match (&vm.vals[b], &vm.vals[b + 1]) {
        (Value::Str(x), Value::Str(y)) => Some(x == y),
        (Value::Null, Value::Null) => Some(true),
        (Value::Null, Value::Str(_)) | (Value::Str(_), Value::Null) => Some(false),
        _ => None,
    }
}

/// The name of a type that a value holds as text.
fn name_of(vm: &mut Vm, at: usize) -> Option<Name> {
    let Value::Str(t) = &vm.vals[at] else { return None };
    let address = t.as_ptr() as usize;
    if let Some((_, n)) = vm.text_names.get(&address) { return Some(*n); }
    let (t, n) = (t.clone(), Name::find(t)?);
    if vm.text_names.len() > 100_000 { vm.text_names.clear(); }
    vm.text_names.insert(address, (t, n));
    Some(n)
}

/// What `remembered` has answered before.
fn known_answer(vm: &mut Vm, s: &CallSite, b: usize) -> Option<Value> {
    let ty = name_of(vm, b)?;
    let other = if s.argc == 1 { Name::default() } else { name_of(vm, b + 1)? };
    vm.type_answers.get(&(s.name, ty, other)).cloned()
}

/// An entry of a list or of a dictionary with simple keys. Whatever is missing goes the long way.
fn look_up(vm: &mut Vm, s: &CallSite, b: usize) -> Option<Value> {
    let found = {
        let (Value::Obj(o), Some(k)) = (&vm.vals[b], vm.vals.get(b + 1)) else { return None };
        match (&*o.lock().unwrap(), k) {
            (ObjData::List(l), Value::I4(i)) if s.name == name!("get_Item") => return l.get(*i as usize).and_then(reference),
            (ObjData::Map(m), Value::Str(_)) if m.cmp.is_none() => reference(&m.get(k)?)?,
            _ => return None,
        }
    };
    if s.name == name!("get_Item") || s.name == name!("GetOrAdd") { return Some(found); }
    if s.name == name!("TryGetValue") {
        let target = vm.vals[b + 2].clone();
        vm.write_ref(&target, found).ok()?;
    }
    Some(Value::Bool(true))
}

fn plain(v: &Value) -> bool { matches!(v, Value::Null | Value::Str(_)) }

/// A question about one or two types. The general dispatch answers it once.
fn remembered(vm: &mut Vm, s: &CallSite, a: &[Value]) -> Option<Ret> {
    let Value::Str(t) = &a[0] else { return None };
    let other = match a.get(1) { None => Name::default(), Some(Value::Str(o)) => Name::new(o), _ => return None };
    let key = (s.name, Name::new(t), other);
    if let Some(v) = vm.type_answers.get(&key) { return some(v.clone()); }
    let r = vm.dispatch(&s.class, &s.name, a.to_vec());
    if let Ok(Some(v)) = &r { if !matches!(v, Value::Obj(_)) { vm.type_answers.insert(key, v.clone()); } }
    Some(r)
}

/// typeof. A type with open parameters depends on the running method.
fn type_of(vm: &mut Vm, s: &CallSite, a: &[Value]) -> Option<Ret> {
    let Value::I8(h) = &a[0] else { return None };
    if let Some(v) = vm.type_handles.get(h) { return some(v.clone()); }
    let (asm, tok) = ((*h as u64 >> 32) as usize, *h as u32);
    let r = vm.dispatch(&s.class, &s.name, a.to_vec());
    let open = tok >> 24 == 0x1B && vm.assemblies.get(asm).is_some_and(|x| { let row = (tok & 0x00FF_FFFF) as usize - 1; x.type_specs.get(row).is_some_and(|t| t.is_open()) || x.type_spec_args.get(row).is_some_and(|l| l.iter().any(|t| t.is_open())) });
    if let Ok(Some(v)) = &r {
        if !open { vm.type_handles.insert(*h, v.clone()); }
        else if let Some(f) = vm.call_stack.last() { let key = (*h, f.type_args, f.method_type_args); vm.open_handles.insert(key, v.clone()); }
    }
    Some(r)
}

fn class_name(vm: &mut Vm, _: &CallSite, a: &[Value]) -> Option<Ret> {
    let Value::Obj(o) = &a[0] else { return None };
    let ObjData::Managed { type_name, targs, .. } = &*o.lock().unwrap() else { return None };
    if *type_name == name!("System.Linq.IOrderedEnumerable`1") { return None; }
    let full = type_name.closed(*targs);
    some(vm.type_texts.entry(full).or_insert_with(|| Value::str(full)).clone())
}

fn enumerator(_: &mut Vm, s: &CallSite, a: &[Value]) -> Option<Ret> {
    let Value::Obj(o) = &a[0] else { return None };
    let ObjData::Enumerator { items, index } = &mut *o.lock().unwrap() else { return None };
    if s.name == name!("MoveNext") { *index += 1; return yes((*index as usize) < items.len()); }
    some(items.get((*index).max(0) as usize).cloned().unwrap_or(Value::Null))
}

/// Lists and dictionaries of the framework with simple keys. Whatever is missing or out of range goes the long way.
fn collection(vm: &mut Vm, s: &CallSite, a: &[Value]) -> Option<Ret> {
    let Value::Obj(o) = &a[0] else { return None };
    let found = {
        let mut g = o.lock().unwrap();
        match (&mut *g, s.name.as_str()) {
            (ObjData::List(l), "get_Count") => return some(Value::I4(l.len() as i32)),
            (ObjData::List(l), "get_Item") => { let Value::I4(i) = &a[1] else { return None }; return l.get(*i as usize).and_then(|v| some(v.clone())); }
            (ObjData::Map(m), "get_Count") => return some(Value::I4(m.len() as i32)),
            (ObjData::Map(m), "get_Item" | "TryGetValue" | "ContainsKey") if m.cmp.is_none() && matches!(a[1], Value::Str(_) | Value::I4(_)) => m.get(&a[1])?,
            _ => return None,
        }
    };
    match s.name.as_str() {
        "get_Item" => some(found),
        "ContainsKey" => yes(true),
        _ => { if let Err(e) = vm.write_ref(&a[2], found) { return Some(Err(e)); } yes(true) }
    }
}