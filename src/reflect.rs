//! System.Reflection over the metadata of the application's assemblies: members with binding flags and inheritance,
//! generic arguments, default values, late-bound calls and delegates. A type is its full name with arguments.
use crate::text::{Name, Targs};
use crate::bcl::Ret;
use crate::metadata::{generic_args, strip_args, MethodDef};
use crate::value::{ObjData, RefTarget, Value};
use crate::vm::{host_delegate, subst_params, throw, Vm, ABORT};
use std::sync::Arc;

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn yes(b: bool) -> Option<Ret> { some(Value::Bool(b)) }
fn text(t: impl Into<String>) -> Option<Ret> { some(Value::str(t.into())) }
fn types(l: Vec<String>) -> Option<Ret> { some(Value::array("System.Type", l.into_iter().map(Value::str).collect())) }
const VOID: Option<Ret> = Some(Ok(None));

const IGNORE_CASE: i32 = 1;
const DECLARED: i32 = 2;
const INSTANCE: i32 = 4;
const STATIC: i32 = 8;
const PUBLIC: i32 = 16;
const HIDDEN: i32 = 32;
const FLATTEN: i32 = 64;

const METHOD: &str = "System.Reflection.MethodInfo";
const CTOR: &str = "System.Reflection.ConstructorInfo";
const PROPERTY: &str = "System.Reflection.PropertyInfo";
const FIELD: &str = "System.Reflection.FieldInfo";
const PARAM: &str = "System.Reflection.ParameterInfo";

// ---- Types ----

/// The interfaces of framework collections, with `!0` and `!1` for their arguments.
fn framework_interfaces(base: &str) -> &'static [&'static str] {
    const LIST: &[&str] = &["System.Collections.Generic.IList`1<!0>", "System.Collections.Generic.ICollection`1<!0>", "System.Collections.Generic.IEnumerable`1<!0>", "System.Collections.IEnumerable", "System.Collections.IList", "System.Collections.ICollection", "System.Collections.Generic.IReadOnlyList`1<!0>", "System.Collections.Generic.IReadOnlyCollection`1<!0>"];
    match base {
        "System.Collections.Generic.List`1" | "System.Collections.ObjectModel.Collection`1" | "System.Collections.ObjectModel.ReadOnlyCollection`1" | "System.Collections.ObjectModel.ObservableCollection`1" | "[]" => LIST,
        "System.Collections.Generic.IList`1" => &["System.Collections.Generic.ICollection`1<!0>", "System.Collections.Generic.IEnumerable`1<!0>", "System.Collections.IEnumerable"],
        "System.Collections.Generic.ICollection`1" | "System.Collections.Generic.IReadOnlyCollection`1" | "System.Linq.IQueryable`1" | "System.Linq.IOrderedEnumerable`1" => &["System.Collections.Generic.IEnumerable`1<!0>", "System.Collections.IEnumerable"],
        "System.Collections.Generic.IReadOnlyList`1" => &["System.Collections.Generic.IReadOnlyCollection`1<!0>", "System.Collections.Generic.IEnumerable`1<!0>", "System.Collections.IEnumerable"],
        "System.Collections.Generic.IEnumerable`1" => &["System.Collections.IEnumerable"],
        "System.Collections.Generic.HashSet`1" | "System.Collections.Generic.SortedSet`1" => &["System.Collections.Generic.ICollection`1<!0>", "System.Collections.Generic.IEnumerable`1<!0>", "System.Collections.IEnumerable", "System.Collections.Generic.ISet`1<!0>", "System.Collections.Generic.IReadOnlyCollection`1<!0>"],
        "System.Collections.Generic.ISet`1" => &["System.Collections.Generic.ICollection`1<!0>", "System.Collections.Generic.IEnumerable`1<!0>", "System.Collections.IEnumerable"],
        "System.Collections.Generic.Queue`1" | "System.Collections.Generic.Stack`1" | "System.Collections.Concurrent.ConcurrentBag`1" | "System.Collections.Concurrent.ConcurrentQueue`1" => &["System.Collections.Generic.IEnumerable`1<!0>", "System.Collections.IEnumerable", "System.Collections.ICollection", "System.Collections.Generic.IReadOnlyCollection`1<!0>"],
        "System.Collections.Generic.Dictionary`2" | "System.Collections.Concurrent.ConcurrentDictionary`2" | "System.Collections.Generic.SortedDictionary`2" | "System.Collections.Generic.SortedList`2" => &["System.Collections.Generic.IDictionary`2<!0,!1>", "System.Collections.Generic.ICollection`1<System.Collections.Generic.KeyValuePair`2<!0,!1>>", "System.Collections.Generic.IEnumerable`1<System.Collections.Generic.KeyValuePair`2<!0,!1>>", "System.Collections.IEnumerable", "System.Collections.IDictionary", "System.Collections.ICollection", "System.Collections.Generic.IReadOnlyDictionary`2<!0,!1>", "System.Collections.Generic.IReadOnlyCollection`1<System.Collections.Generic.KeyValuePair`2<!0,!1>>"],
        "System.Collections.Generic.IDictionary`2" | "System.Collections.Generic.IReadOnlyDictionary`2" => &["System.Collections.Generic.ICollection`1<System.Collections.Generic.KeyValuePair`2<!0,!1>>", "System.Collections.Generic.IEnumerable`1<System.Collections.Generic.KeyValuePair`2<!0,!1>>", "System.Collections.IEnumerable"],
        "System.Web.Routing.RouteValueDictionary" | "System.Dynamic.ExpandoObject" => &["System.Collections.Generic.IDictionary`2<System.String,System.Object>", "System.Collections.Generic.ICollection`1<System.Collections.Generic.KeyValuePair`2<System.String,System.Object>>", "System.Collections.Generic.IEnumerable`1<System.Collections.Generic.KeyValuePair`2<System.String,System.Object>>", "System.Collections.IEnumerable"],
        "System.Collections.Hashtable" | "System.Collections.SortedList" => &["System.Collections.IDictionary", "System.Collections.ICollection", "System.Collections.IEnumerable", "System.ICloneable"],
        "System.Collections.ArrayList" => &["System.Collections.IList", "System.Collections.ICollection", "System.Collections.IEnumerable", "System.ICloneable"],
        "System.Collections.IList" | "System.Collections.IDictionary" => &["System.Collections.ICollection", "System.Collections.IEnumerable"],
        "System.Collections.ICollection" | "System.Collections.Specialized.NameValueCollection" => &["System.Collections.IEnumerable"],
        "System.String" => &["System.IComparable", "System.ICloneable", "System.IConvertible", "System.IComparable`1<System.String>", "System.Collections.Generic.IEnumerable`1<System.Char>", "System.Collections.IEnumerable", "System.IEquatable`1<System.String>"],
        "System.Boolean" | "System.Char" => &["System.IComparable", "System.IConvertible"],
        "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16" | "System.Int32" | "System.UInt32" | "System.Int64" | "System.UInt64" | "System.Single" | "System.Double" | "System.Decimal" | "System.DateTime" => &["System.IComparable", "System.IFormattable", "System.IConvertible"],
        "System.Guid" | "System.TimeSpan" | "System.DateTimeOffset" => &["System.IComparable", "System.IFormattable"],
        "System.Exception" => &["System.Runtime.Serialization.ISerializable"],
        _ => &[],
    }
}

/// Every interface of a type, inherited ones included.
pub fn interfaces(vm: &Vm, full: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let add = |i: String, out: &mut Vec<String>| if !out.contains(&i) { out.push(i); };
    if let Some(el) = full.strip_suffix("[]") {
        for i in framework_interfaces("[]") { add(subst_params(i, &[el.to_string()], &[]), &mut out); }
        return out;
    }
    let mut cur = Some(full.to_string());
    while let Some(c) = cur {
        let (base, args) = (strip_args(&c).to_string(), generic_args(&c));
        let mut direct: Vec<String> = framework_interfaces(&base).iter().map(|i| subst_params(i, &args, &[])).collect();
        if let Some(&id) = vm.type_to_asm.get(&base) {
            let asm = &vm.assemblies[id];
            let generic = asm.generic_interfaces.get(&base);
            for i in asm.interfaces.get(&base).into_iter().flatten() {
                match generic.into_iter().flatten().find(|g| strip_args(g) == i) { Some(_) => {} None => direct.push(i.clone().to_string()) }
            }
            for g in generic.into_iter().flatten() { direct.push(subst_params(g, &args, &[])); }
        } else {
            for t in crate::webforms::types::chain(&base) { direct.extend(t.interfaces.iter().cloned()); }
        }
        for i in direct { for x in interfaces(vm, &i) { add(x, &mut out); } add(i, &mut out); }
        cur = vm.base_full(&c);
    }
    out
}

/// Type.IsAssignableFrom: `want` can hold a `have`.
pub fn assignable(vm: &Vm, have: &str, want: &str) -> bool {
    if have == want || want == "System.Object" { return true; }
    if let (Some(h), Some(w)) = (have.strip_suffix("[]"), want.strip_suffix("[]")) { return assignable(vm, h, w) && !is_value(vm, h); }
    // Lists and dictionaries do not remember what they were created as; `<System.Object>` says so.
    let base = strip_args(want);
    if have == "System.Collections.Generic.List`1<System.Object>" && (matches!(base, "System.Collections.ArrayList" | "System.Linq.IOrderedEnumerable`1" | "System.Linq.IQueryable`1" | "System.Linq.IQueryable" | "System.Linq.IOrderedQueryable`1") || base.starts_with("System.Collections.") && (base.ends_with("KeyCollection") || base.ends_with("ValueCollection") || base.ends_with("Collection`1"))) { return true; }
    if have == "System.Collections.Generic.Dictionary`2<System.Object,System.Object>" && base.starts_with("System.Collections.") && (base.ends_with("Dictionary`2") || base.ends_with("Hashtable") || base.ends_with("SortedList`2") || base.ends_with("SortedList")) { return true; }
    if strip_args(want) == "System.Nullable`1" { return generic_args(want).first().map(|w| w == have).unwrap_or(false); }
    let same = |t: &str| {
        if t == want { return true; }
        let (a, b) = (generic_args(t), generic_args(want));
        // Covariant interfaces accept more specific reference types.
        strip_args(t) == strip_args(want) && !a.is_empty() && a.len() == b.len() && (want.contains(".I") || have.starts_with("System.Collections.")) && a.iter().zip(&b).all(|(x, y)| x == y || x == "System.Object" && (have.starts_with("System.Collections.") || have.starts_with("System.Linq.")) || !is_value(vm, x) && !want.starts_with("System.Collections.Generic.IList") && !want.starts_with("System.Collections.Generic.ICollection") && assignable(vm, x, y))
    };
    let mut cur = Some(have.to_string());
    while let Some(c) = cur { if same(&c) { return true; } cur = vm.base_full(&c); }
    if want.contains('`') && !want.contains('<') { return false; }
    if have.ends_with(']') && want == "System.Array" { return true; }
    if interfaces(vm, have).iter().any(|i| same(i)) { return true; }
    !want.contains('<') && !have.contains('<') && vm.is_type(have, want) || is_value(vm, have) && want == "System.ValueType" || vm.is_enum(have) && matches!(want, "System.Enum" | "System.IConvertible" | "System.IComparable" | "System.IFormattable")
}

pub fn is_value(vm: &Vm, t: &str) -> bool {
    let b = strip_args(t);
    vm.is_enum(b) || matches!(vm.base_of(b).as_deref(), Some("System.ValueType" | "System.Enum")) || matches!(b, "System.Boolean" | "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16" | "System.Int32" | "System.UInt32" | "System.Int64" | "System.UInt64" | "System.Single" | "System.Double" | "System.Decimal" | "System.Char" | "System.DateTime" | "System.DateTimeOffset" | "System.TimeSpan" | "System.Guid" | "System.IntPtr" | "System.UIntPtr" | "System.Nullable`1" | "System.Void" | "System.Collections.Generic.KeyValuePair`2" | "System.Collections.DictionaryEntry" | "System.Threading.CancellationToken")
}

fn def(vm: &Vm, base: &str) -> Option<(usize, usize)> { let &id = vm.type_to_asm.get(base)?; Some((id, *vm.assemblies[id].type_by_name.get(base)?)) }

// ---- Members ----

fn member(vm: &mut Vm, key: String, make: impl FnOnce() -> Value) -> Value {
    if let Some(v) = vm.infos.get(&key) { return v.clone(); }
    let v = make();
    vm.infos.insert(key, v.clone());
    v
}

pub fn method_info(vm: &mut Vm, asm: usize, row: usize, owner: &str, reflected: &str) -> Value {
    let name = vm.assemblies[asm].method_defs[row].name.clone();
    if owner == reflected && !owner.contains('<') { return vm.method_info(asm, 0x0600_0000 | (row as u32 + 1), name == ".ctor", owner, &name); }
    member(vm, format!("m:{}:{}:{}:{}", asm, row, owner, reflected), || {
        let v = Value::managed(if name == ".ctor" { CTOR } else { METHOD });
        for (k, x) in [("$asmId", Value::I4(asm as i32)), ("$tok", Value::I4((0x0600_0000 | (row as u32 + 1)) as i32)), ("$owner", Value::str(owner)), ("$name", Value::str(name)), ("$reflected", Value::str(reflected))] { v.set(k, x); }
        v
    })
}

fn visible(flags: u16, want: i32, base: bool) -> bool {
    let access = flags & 7;
    let public = access == 6;
    let is_static = flags & 0x10 != 0;
    if base && (access <= 1 || is_static && want & FLATTEN == 0) { return false; }
    want & if public { PUBLIC } else { HIDDEN } != 0 && want & if is_static { STATIC } else { INSTANCE } != 0
}

/// Methods of a type and its base classes; an override hides what it overrides.
fn methods(vm: &mut Vm, full: &str, want: i32) -> Vec<(usize, usize, String)> {
    let mut out: Vec<(usize, usize, String)> = Vec::new();
    let mut cur = Some(full.to_string());
    let mut base = false;
    while let Some(c) = cur {
        let Some((id, ti)) = def(vm, strip_args(&c)) else { break };
        let asm = vm.assemblies[id].clone();
        let td = &asm.type_defs[ti];
        for m in td.method_list..td.method_end {
            let md = &asm.method_defs[m - 1];
            if md.name.starts_with(".c") || !visible(md.flags, want, base) { continue; }
            if base && md.flags & 0x40 != 0 && out.iter().any(|(a, r, _)| { let o = &vm.assemblies[*a].method_defs[*r]; o.name == md.name && o.flags & 0x40 != 0 && o.sig.param_types == md.sig.param_types }) { continue; }
            out.push((id, m - 1, c.clone()));
        }
        if want & DECLARED != 0 { break; }
        base = true;
        cur = vm.base_full(&c);
    }
    out
}

fn property(vm: &mut Vm, asm: usize, owner: &str, name: &str, reflected: &str) -> Option<(Value, u16)> {
    let a = vm.assemblies[asm].clone();
    let base = strip_args(owner);
    let (dot, short) = name.rfind('.').map(|i| (&name[..=i], &name[i + 1..])).unwrap_or(("", name));
    let (g, s) = (a.find_method(base, &format!("{}get_{}", dot, short)), a.find_method(base, &format!("{}set_{}", dot, short)));
    let main = g.or(s)?;
    // The more visible accessor decides.
    let flags = match (g, s) { (Some(g), Some(s)) if a.method_defs[s].flags & 7 > a.method_defs[g].flags & 7 => a.method_defs[s].flags, _ => a.method_defs[main].flags };
    let targs = generic_args(owner);
    let raw = match g { Some(g) => a.method_defs[g].sig.ret_type.clone(), None => a.method_defs[main].sig.param_types.last().cloned().unwrap_or_default() };
    let tok = |m: Option<usize>| Value::I4(m.map(|m| (0x0600_0000u32 | (m as u32 + 1)) as i32).unwrap_or(0));
    let v = member(vm, format!("p:{}:{}:{}:{}", asm, owner, name, reflected), || {
        let v = Value::managed(PROPERTY);
        for (k, x) in [("Name", Value::str(name)), ("DeclaringType", Value::str(owner)), ("ReflectedType", Value::str(reflected)), ("PropertyType", Value::str(subst_params(&raw, &targs, &[]))), ("CanRead", Value::Bool(g.is_some())), ("CanWrite", Value::Bool(s.is_some())), ("$getAsm", Value::I4(asm as i32)), ("$setAsm", Value::I4(asm as i32)), ("$getTok", tok(g)), ("$setTok", tok(s))] { v.set(k, x); }
        v
    });
    Some((v, flags))
}

/// Properties of a type and its base classes. The list is made once.
fn properties(vm: &mut Vm, full: &str, want: i32) -> Vec<Value> {
    let key = (b'p', full.to_string(), want);
    if let Some(l) = vm.members.get(&key) { return l.clone(); }
    let l = find_properties(vm, full, want);
    vm.members.insert(key, l.clone());
    l
}

fn find_properties(vm: &mut Vm, full: &str, want: i32) -> Vec<Value> {
    let (mut out, mut seen) = (Vec::new(), Vec::<(String, usize)>::new());
    let mut cur = Some(full.to_string());
    let mut base = false;
    while let Some(c) = cur {
        let plain = strip_args(&c).to_string();
        let Some((id, _)) = def(vm, &plain) else { break };
        let names: Vec<String> = vm.assemblies[id].properties.iter().filter(|p| p.0 == plain).map(|p| p.1.to_string()).collect();
        for n in names {
            let Some((v, flags)) = property(vm, id, &c, &n, full) else { continue };
            if !visible(flags, want, base) { continue; }
            // A redeclared or overridden property hides the one of the base class.
            let index = index_params(vm, &v).len();
            if seen.contains(&(n.clone(), index)) { continue; }
            seen.push((n, index));
            out.push(v);
        }
        if want & DECLARED != 0 { break; }
        base = true;
        cur = vm.base_full(&c);
    }
    out
}

fn fields(vm: &mut Vm, full: &str, want: i32) -> Vec<Value> {
    let mut out = Vec::new();
    let mut cur = Some(full.to_string());
    let mut base = false;
    while let Some(c) = cur {
        let Some((id, ti)) = def(vm, strip_args(&c)) else { break };
        let asm = vm.assemblies[id].clone();
        let td = &asm.type_defs[ti];
        for f in td.field_list..td.field_end {
            let fd = &asm.field_defs[f - 1];
            if !visible(fd.flags as u16, want, base) { continue; }
            let targs = generic_args(&c);
            out.push(member(vm, format!("f:{}:{}:{}:{}", id, f, c, full), || {
                let v = Value::managed(FIELD);
                for (k, x) in [("Name", Value::str(fd.name.as_str())), ("DeclaringType", Value::str(c.as_str())), ("ReflectedType", Value::str(full)), ("FieldType", Value::str(subst_params(&fd.type_name, &targs, &[]))), ("$asm", Value::I4(id as i32)), ("$row", Value::I4(f as i32)), ("$flags", Value::I4(fd.flags as i32))] { v.set(k, x); }
                v
            }));
        }
        if want & DECLARED != 0 { break; }
        base = true;
        cur = vm.base_full(&c);
    }
    out
}

fn md_of(vm: &Vm, m: &Value) -> Option<(usize, usize, Arc<MethodDef>)> {
    let (asm, tok) = (m.f("$$asmId").as_i32(), m.f("$$tok").as_i32() as u32);
    if asm < 0 || tok >> 24 != 6 { return None; }
    let row = (tok & 0xFF_FFFF) as usize - 1;
    Some((asm as usize, row, vm.assemblies.get(asm as usize)?.method_defs.get(row)?.clone()))
}

fn args_of(m: &Value) -> (Vec<String>, Vec<String>) {
    (generic_args(&m.f("$$owner").to_display_string()), m.f("$$margs").items().iter().map(|v| v.to_display_string()).collect())
}

/// A constant of the metadata as a value of type `ty`.
fn literal(vm: &Vm, kind: u8, b: &[u8], ty: &str) -> Value {
    let int = || { let mut raw = [if matches!(kind, 4 | 6 | 8 | 10) && b.last().map(|x| x & 0x80 != 0).unwrap_or(false) { 0xFF } else { 0u8 }; 8]; raw[..b.len().min(8)].copy_from_slice(&b[..b.len().min(8)]); i64::from_le_bytes(raw) };
    let ty = if strip_args(ty) == "System.Nullable`1" { generic_args(ty).first().cloned().unwrap_or_default() } else { ty.to_string() };
    match kind {
        0x02 => Value::Bool(int() != 0),
        0x03 => Value::Char(int() as u16),
        0x0E => Value::str(String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())),
        0x0C if b.len() == 4 => Value::R8(f32::from_le_bytes(b.try_into().unwrap()) as f64),
        0x0D if b.len() == 8 => Value::R8(f64::from_le_bytes(b.try_into().unwrap())),
        0x04..=0x0B => if vm.is_enum(&ty) { Value::Enum(ty.as_str().into(), int()) } else if matches!(kind, 9..=11) { Value::I8(int()) } else { crate::vm::box_small(Value::I4(int() as i32), &ty).unwrap_or_else(|v| v) },
        _ => Value::Null,
    }
}

fn parameters(vm: &mut Vm, m: &Value) -> Vec<Value> {
    let Some((asm, row, md)) = md_of(vm, m) else { return vec![] };
    let (targs, margs) = args_of(m);
    let key = format!("a:{}:{}:{}:{}", asm, row, targs.join(","), margs.join(","));
    let list = if let Some(l) = vm.infos.get(&key) { l.clone() } else {
        let a = vm.assemblies[asm].clone();
        let l: Vec<Value> = md.sig.param_types.iter().enumerate().map(|(i, t)| {
            let info = md.param_rows.iter().find(|p| p.0 as usize == i + 1);
            let ty = subst_params(t, &targs, &margs);
            let (flags, prow) = info.map(|p| (p.1, p.2)).unwrap_or((0, 0));
            let name = md.param_names.get(i).cloned().unwrap_or_default();
            let v = Value::managed(PARAM);
            let lit = a.literals.get(&(((prow as u32) << 2) | 1)).filter(|_| prow > 0).map(|(k, b)| literal(vm, *k, b, &ty));
            for (k, x) in [("Name", Value::str(name)), ("ParameterType", Value::str(ty.clone())), ("Position", Value::I4(i as i32)), ("$asmId", Value::I4(asm as i32)), ("$row", Value::I4(prow as i32)), ("$flags", Value::I4(flags as i32)), ("HasDefaultValue", Value::Bool(lit.is_some() || flags & 0x1000 != 0)),
                ("DefaultValue", match lit { Some(Value::Null) if is_value(vm, &ty) && !ty.starts_with("System.Nullable") => vm.default_of(&ty), Some(v) => v.zero(), None => crate::bcl::dbnull() })] { v.set(k, x); }
            v
        }).collect();
        let l = Value::list(l);
        vm.infos.insert(key, l.clone());
        l
    };
    list.items().into_iter().map(|p| { if p.get("Member").is_null() { p.set("Member", m.clone()); } p }).collect()
}

/// The arguments of a call that leaves out optional parameters, completed with their defaults.
pub fn with_defaults(vm: &mut Vm, ty: &str, name: &str, args: &[Value]) -> Option<Vec<Value>> {
    let mut cur = ty.to_string();
    while let Some(&asm) = vm.type_to_asm.get(&cur) {
        let a = vm.assemblies[asm].clone();
        let td = &a.type_defs[*a.type_by_name.get(&cur)?];
        for m in td.method_list..td.method_end {
            let md = &a.method_defs[m - 1];
            if md.name != name || md.sig.param_count <= args.len() { continue; }
            let info = method_info(vm, asm, m - 1, &cur, &cur);
            let rest: Vec<Value> = parameters(vm, &info).into_iter().skip(args.len()).collect();
            if rest.iter().all(|p| p.f("$$flags").as_i32() & 0x10 != 0) { return Some(args.iter().cloned().chain(rest.iter().map(|p| { let d = p.get("DefaultValue").unzero(); if d.ftype() == "System.DBNull" { Value::Null } else { d } })).collect()); }
        }
        cur = vm.base_of(&cur)?.to_string();
    }
    None
}

fn index_params(vm: &mut Vm, p: &Value) -> Vec<Value> {
    let (g, s) = (p.f("$$getTok").as_i32(), p.f("$$setTok").as_i32());
    if g == 0 && s == 0 { return vec![]; }
    let asm = p.f("$$getAsm").as_i32().max(0) as usize;
    let n = vm.assemblies[asm].method_defs[(if g != 0 { g } else { s } & 0xFF_FFFF) as usize - 1].sig.param_count - (g == 0) as usize;
    if n == 0 { return vec![]; }
    let m = method_info(vm, asm, (if g != 0 { g } else { s } & 0xFF_FFFF) as usize - 1, &p.gs("DeclaringType"), &p.gs("DeclaringType"));
    parameters(vm, &m).into_iter().take(n).collect()
}

// ---- Calls ----

/// An argument as the parameter expects it: null for a value type becomes its default.
fn fit(vm: &Vm, v: Value, ty: &str) -> Value {
    if v.is_null() { return if is_value(vm, ty) && !ty.starts_with("System.Nullable`1") { vm.default_of(ty) } else { v }; }
    let v = v.unzero();
    match v { Value::Enum(_, n) if !vm.is_enum(ty) && ty != "System.Object" && ty != "System.Enum" => vm.coerce(Value::I4(n as i32), ty), v => vm.coerce(v, ty) }
}

/// Calls a method without wrapping what it throws. Errors of the callee come through as they are.
pub fn call(vm: &mut Vm, m: &Value, target: &Value, args: Vec<Value>) -> Result<Value, String> {
    let Some((asm, row, md)) = md_of(vm, m) else {
        return Ok(vm.external(&m.f("$$owner").to_display_string(), &m.f("$$name").to_display_string(), if target.is_null() { args } else { std::iter::once(target.clone()).chain(args).collect() }, None)?.unwrap_or(Value::Null));
    };
    let (targs, margs) = args_of(m);
    let mut all = Vec::with_capacity(args.len() + 1);
    let (mut a, mut r) = (asm, row);
    if md.sig.has_this {
        if target.is_null() { return throw("System.Reflection.TargetException", "Non-static method requires a target."); }
        if md.flags & 0x40 != 0 {
            let ty = vm.type_name(target);
            if let Some(x) = vm.resolve_virtual_gen(&ty, &md.name, md.sig.param_count, Some(&md.sig.param_types), Some(md.sig.generic_param_count)) { (a, r) = x; }
        }
        all.push(target.clone());
    }
    for (v, t) in args.into_iter().zip(&md.sig.param_types) {
        all.push(if matches!(v, Value::Ref(_)) { v } else { let t = subst_params(t, &targs, &margs); fit(vm, v, &t) });
    }
    let v = vm.exec_method_def_generic(a, r, all, Targs::of(&targs), Targs::of(&margs))?.unwrap_or(Value::Null);
    let ret = subst_params(&md.sig.ret_type, &targs, &margs);
    let v = vm.coerce(v, &ret);
    Ok(crate::vm::box_small(v, &ret).unwrap_or_else(|v| v.zero()))
}

/// Invoke: the caller sees a TargetInvocationException around the failure.
fn invoke(vm: &mut Vm, m: &Value, target: &Value, list: &Value) -> Result<Value, String> {
    let Some((_, _, md)) = md_of(vm, m) else { return call(vm, m, target, list.items()) };
    let items = list.items();
    if items.len() != md.sig.param_count { return throw("System.Reflection.TargetParameterCountException", "Parameter count mismatch."); }
    // `ref` and `out` parameters write back into the array.
    let args = items.into_iter().enumerate().map(|(i, v)| match list { Value::Obj(o) if md.sig.param_types[i].ends_with('&') => Value::Ref(RefTarget::ArrayElem(o.clone(), i)), _ => v }).collect();
    call(vm, m, target, args).map_err(|e| wrap(vm, e))
}

fn wrap(vm: &mut Vm, e: String) -> String {
    if e == ABORT || e.starts_with("Unimplemented") { return e; }
    let inner = vm.exception_value(&e);
    let x = Value::managed("System.Reflection.TargetInvocationException").with_raw("_message", Value::str("Exception has been thrown by the target of an invocation.")).with_raw("_inner", inner);
    vm.raise(x)
}

fn construct(vm: &mut Vm, m: &Value, list: Vec<Value>) -> Result<Value, String> {
    let owner = m.f("$$owner").to_display_string();
    let Some((asm, row, md)) = md_of(vm, m) else { return vm.new_object(&owner, list) };
    let targs = generic_args(&owner);
    let o = vm.new_object_raw(strip_args(&owner));
    o.set_targs(Targs::of(&targs));
    let mut all = vec![o.clone()];
    for (v, t) in list.into_iter().zip(&md.sig.param_types) { let t = subst_params(t, &targs, &[]); all.push(fit(vm, v, &t)); }
    vm.exec_method_def_generic(asm, row, all, Targs::of(&targs), Targs::default())?;
    Ok(o)
}

/// Delegate.CreateDelegate. An instance method without a target takes it as its first argument.
pub fn delegate(vm: &mut Vm, ty: &str, target: Value, m: &Value) -> Value {
    let Some((asm, row, md)) = md_of(vm, m) else { return Value::Null };
    if md.sig.has_this && target.is_null() {
        let m = m.clone();
        return host_delegate(md.sig.param_count + 1, move |vm, mut a| { let t = vm.read_maybe_ref(&a.remove(0))?; call(vm, &m, &t, a).map(Some) });
    }
    let (type_args, method_args) = args_of(m);
    let (mut a, mut r) = (asm, row);
    if md.flags & 0x40 != 0 { let t = vm.type_name(&target); if let Some(x) = vm.resolve_virtual(&t, &md.name, md.sig.param_count, Some(&md.sig.param_types)) { (a, r) = x; } }
    Value::obj(ObjData::Delegate { asm_id: a as u32, method_token: 0x0600_0000 | (r as u32 + 1), target: Box::new(target), type_args: Targs::of(&type_args), method_args: Targs::of(&method_args), declared: ty.into() })
}

// ---- Dispatch ----

/// The parameter types a caller asked for, when it named them.
fn wanted_types(args: &[Value]) -> Option<Vec<String>> {
    args.iter().find_map(|a| match a { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Array { items, elem_type } if elem_type.starts_with("System.Type") => Some(items.iter().map(|t| t.to_display_string()).collect()), _ => None }, _ => None })
}

fn pick(vm: &mut Vm, found: Vec<Value>, want: Option<Vec<String>>) -> Result<Value, String> {
    let Some(want) = want else {
        // The most derived declaration comes first; two in the same class are ambiguous.
        if found.len() > 1 && found[0].f("$$owner").equals(&found[1].f("$$owner")) { return throw("System.Reflection.AmbiguousMatchException", "Ambiguous match found."); }
        return Ok(found.into_iter().next().unwrap_or(Value::Null));
    };
    let mut loose = Value::Null;
    for m in found {
        let have: Vec<String> = parameters(vm, &m).iter().map(|p| p.gs("ParameterType")).collect();
        if have == want { return Ok(m); }
        if loose.is_null() && have.len() == want.len() && have.iter().zip(&want).all(|(h, w)| assignable(vm, w, h)) { loose = m; }
    }
    Ok(loose)
}

fn type_member(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let full = args[0].to_display_string();
    let base = strip_args(&full).to_string();
    let flags = |d: i32| args[1..].iter().find(|v| matches!(v, Value::I4(_) | Value::Enum(..))).map(|v| v.as_i32()).unwrap_or(d);
    let all = PUBLIC | INSTANCE | STATIC;
    let user = vm.is_user_type(&base);
    let s1 = || args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
    match name {
        "GetMethods" | "get_DeclaredMethods" if user => {
            let f = if name.starts_with("get") { all | HIDDEN | DECLARED } else { flags(all) };
            let l = methods(vm, &full, f).into_iter().map(|(a, r, o)| method_info(vm, a, r, &o, &full)).collect();
            some(Value::array(METHOD, l))
        }
        "GetMethod" | "GetRuntimeMethod" if user => {
            let (n, f) = (s1(), flags(all));
            let l: Vec<Value> = methods(vm, &full, f).into_iter().filter(|(a, r, _)| { let x = &vm.assemblies[*a].method_defs[*r].name; if f & IGNORE_CASE != 0 { x.eq_ignore_ascii_case(&n) } else { *x == n } }).collect::<Vec<_>>().into_iter().map(|(a, r, o)| method_info(vm, a, r, &o, &full)).collect();
            some(tri!(pick(vm, l, wanted_types(&args[1..]))))
        }
        "GetConstructors" | "get_DeclaredConstructors" | "GetConstructor" if user => {
            let f = flags(PUBLIC | INSTANCE);
            let (id, ti) = def(vm, &base)?;
            let asm = vm.assemblies[id].clone();
            let td = &asm.type_defs[ti];
            let l: Vec<Value> = (td.method_list..td.method_end).filter(|m| asm.method_defs[*m - 1].name == ".ctor" && visible(asm.method_defs[*m - 1].flags, if name.starts_with("get") { f | HIDDEN } else { f }, false)).map(|m| method_info(vm, id, m - 1, &full, &full)).collect();
            if name != "GetConstructor" { return some(Value::array(CTOR, l)); }
            some(tri!(pick(vm, l, Some(wanted_types(&args[1..]).unwrap_or_default()))))
        }
        "GetProperties" | "get_DeclaredProperties" if user => { let l = properties(vm, &full, if name.starts_with("get") { all | HIDDEN | DECLARED } else { flags(all) }); some(Value::array(PROPERTY, l)) }
        "GetProperty" | "GetRuntimeProperty" if user => {
            let (n, f) = (s1(), flags(all));
            let l: Vec<Value> = properties(vm, &full, f).into_iter().filter(|p| { let x = p.gs("Name"); x == n || f & IGNORE_CASE != 0 && x.eq_ignore_ascii_case(&n) }).collect();
            if let Some(w) = wanted_types(&args[1..]) { for p in &l { if index_params(vm, p).iter().map(|x| x.gs("ParameterType")).eq(w.iter().cloned()) { return some(p.clone()); } } }
            some(l.into_iter().next().unwrap_or(Value::Null))
        }
        "GetFields" | "get_DeclaredFields" if user => { let l = fields(vm, &full, if name.starts_with("get") { all | HIDDEN | DECLARED } else { flags(all) }); some(Value::array(FIELD, l)) }
        "GetField" if user => { let (n, f) = (s1(), flags(all)); some(fields(vm, &full, f).into_iter().find(|p| p.gs("Name") == n || f & IGNORE_CASE != 0 && p.gs("Name").eq_ignore_ascii_case(&n)).unwrap_or(Value::Null)) }
        "GetMembers" | "GetMember" if user => {
            let f = if name == "GetMember" { flags(all) } else { flags(all) };
            let mut l: Vec<Value> = methods(vm, &full, f).into_iter().map(|(a, r, o)| method_info(vm, a, r, &o, &full)).collect();
            l.extend(properties(vm, &full, f));
            l.extend(fields(vm, &full, f));
            if name == "GetMember" { let n = s1(); l.retain(|m| m.gs("Name") == n || m.f("$$name").to_display_string() == n); }
            some(Value::array("System.Reflection.MemberInfo", l))
        }
        "GetInterfaces" | "get_ImplementedInterfaces" => types(interfaces(vm, &full)),
        "GetInterface" => {
            let want = s1();
            some(interfaces(vm, &full).into_iter().find(|i| { let b = strip_args(i); b == want || i == &want || b.rsplit('.').next() == Some(want.as_str()) }).map(Value::str).unwrap_or(Value::Null))
        }
        "IsAssignableFrom" => { if args[1].is_null() { return yes(false); } yes(assignable(vm, &s1(), &full)) }
        "IsAssignableTo" => yes(assignable(vm, &full, &s1())),
        "IsSubclassOf" => { let w = s1(); let mut c = vm.base_full(&full); while let Some(b) = c { if b == w { return yes(true); } c = vm.base_full(&b); } yes(w == "System.Object" && full != "System.Object" && !user || !user && vm.is_type(&base, &w) && base != w) }
        "get_BaseType" if user => some(if def(vm, &base).map(|(a, t)| vm.assemblies[a].type_defs[t].flags & 0x20 != 0).unwrap_or(false) { Value::Null } else { vm.base_full(&full).map(Value::str).unwrap_or(Value::Null) }),
        "get_IsValueType" => yes(is_value(vm, &full)),
        "get_IsClass" => yes(!is_value(vm, &full) && !matches!(tri!(type_flags(vm, &base)), Some(f) if f & 0x20 != 0) && !(user || base.rsplit(['.', '+']).next().map(|n| n.starts_with('I') && n.chars().nth(1).map(|c| c.is_uppercase()).unwrap_or(false)).unwrap_or(false) && !full.ends_with(']')) || user && matches!(tri!(type_flags(vm, &base)), Some(f) if f & 0x20 == 0) && !is_value(vm, &full)),
        "GetGenericArguments" | "get_GenericTypeArguments" | "get_GenericTypeParameters" => {
            let a = generic_args(&full);
            if !a.is_empty() || name == "get_GenericTypeArguments" || full.ends_with(']') { return types(a); }
            let n = base.rsplit('`').next().filter(|_| base.contains('`')).and_then(|n| n.split('+').next()).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
            types((0..n).map(|i| format!("!{}", i)).collect())
        }
        "get_IsGenericType" => yes(base.contains('`') && !full.ends_with(']')),
        "get_IsGenericTypeDefinition" => yes(base.contains('`') && !full.contains('<') && !full.ends_with(']')),
        "GetGenericTypeDefinition" => if base.contains('`') { text(base) } else { Some(throw("System.InvalidOperationException", "This operation is only valid on generic types.")) },
        "get_ReflectedType" => some(full.rsplit_once('+').map(|x| Value::Str(x.0.into())).unwrap_or(Value::Null)),
        "get_IsEnum" => yes(vm.is_enum(&base)),
        "get_IsNestedPrivate" | "get_IsNestedAssembly" => { let f = tri!(type_flags(vm, &base)).unwrap_or(0) & 7; yes(f == if name.ends_with("Private") { 3 } else { 5 }) }
        "get_IsNotPublic" => yes(tri!(type_flags(vm, &base)).unwrap_or(1) & 7 == 0),
        "get_IsVisible" => { let mut n = base.as_str(); loop { if let Ok(Some(f)) = type_flags(vm, n) { if !matches!(f & 7, 1 | 2) { return yes(false); } } match n.rsplit_once('+') { Some((o, _)) => n = o, None => return yes(true) } } }
        "get_IsSpecialName" | "get_IsCOMObject" | "get_IsMarshalByRef" | "get_IsContextful" | "get_IsImport" => yes(false),
        "get_HasElementType" => yes(full.ends_with(']') || full.ends_with('&') || full.ends_with('*')),
        "GetArrayRank" => some(Value::I4(full.rsplit('[').next().map(|r| r.matches(',').count() as i32 + 1).unwrap_or(1))),
        "GetElementType" => some(if full.ends_with(['&', '*']) { Value::str(&full[..full.len() - 1]) } else if full.ends_with(']') { Value::str(&full[..full.rfind('[').unwrap()]) } else { Value::Null }),
        "get_Attributes" => some(Value::I4(tri!(type_flags(vm, &base)).unwrap_or(1) as i32)),
        "get_Module" => { let id = vm.type_to_asm.get(&base).map(|i| *i as i32).unwrap_or(-1); some(module(vm, id)) }
        // A handle only identifies its type, so the type stands for it.
        "GetTypeInfo" | "AsType" | "get_UnderlyingSystemType" | "get_TypeHandle" => text(full),
        "get_MemberType" => some(Value::Enum("System.Reflection.MemberTypes".into(), if base.contains('+') { 128 } else { 32 })),
        "get_MetadataToken" => some(Value::I4(def(vm, &base).map(|(_, t)| 0x0200_0001 + t as i32).unwrap_or(0))),
        "GetEnumNames" => some(Value::array("System.String", vm.enum_members(&base).into_iter().map(|m| Value::str(m.0)).collect())),
        "GetEnumUnderlyingType" => text("System.Int32"),
        "IsEquivalentTo" => yes(full == s1()),
        "GetHashCode" => Some(vm.external("System.String", "GetHashCode", vec![args[0].clone()], None)),
        _ => None,
    }
}

fn type_flags(vm: &Vm, base: &str) -> Result<Option<u32>, String> { Ok(def(vm, base).map(|(a, t)| vm.assemblies[a].type_defs[t].flags)) }

fn method_member(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let m = args.first()?.clone();
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let same = |a: &Value, b: &Value| a.is_null() && b.is_null() || !a.is_null() && !b.is_null() && (a.same(b) || a.f("$$tok").equals(&b.f("$$tok")) && a.f("$$asmId").equals(&b.f("$$asmId")) && a.f("$$owner").equals(&b.f("$$owner")) && a.f("$$margs").items().iter().map(|v| v.to_display_string()).eq(b.f("$$margs").items().iter().map(|v| v.to_display_string())));
    match name { "op_Equality" | "Equals" => return yes(same(&m, &arg(1))), "op_Inequality" => return yes(!same(&m, &arg(1))), _ => {} }
    let Some((asm, row, md)) = md_of(vm, &m) else {
        // The constructor of a framework class
        if m.ftype() != CTOR { return None; }
        return match name {
            "Invoke" => Some(construct(vm, &m, args.last()?.items()).map(Some)),
            "GetParameters" => some(Value::array(PARAM, vec![])),
            "get_IsPublic" => yes(true),
            "get_IsStatic" | "get_IsPrivate" => yes(false),
            "get_Name" => text(".ctor"),
            "get_DeclaringType" | "get_ReflectedType" => some(m.f("$$owner")),
            _ => None,
        };
    };
    let owner = m.f("$$owner").to_display_string();
    let f = md.flags;
    Some(Ok(Some(match name {
        "get_Name" => Value::str(md.name.as_str()),
        "get_DeclaringType" => Value::str(owner),
        "get_ReflectedType" => { let r = m.f("$$reflected"); if r.is_null() { Value::str(owner) } else { r } }
        "get_ReturnType" => { let (t, g) = args_of(&m); Value::str(subst_params(&md.sig.ret_type, &t, &g)) }
        "get_ReturnParameter" => { let (t, g) = args_of(&m); let prow = md.param_rows.iter().find(|p| p.0 == 0).map(|p| p.2).unwrap_or(0); Value::managed(PARAM).with("ParameterType", Value::str(subst_params(&md.sig.ret_type, &t, &g))).with("Position", Value::I4(-1)).with("$asmId", Value::I4(asm as i32)).with("$row", Value::I4(prow as i32)) }
        "get_IsPublic" => Value::Bool(f & 7 == 6),
        "get_IsPrivate" => Value::Bool(f & 7 == 1),
        "get_IsFamily" => Value::Bool(f & 7 == 4),
        "get_IsAssembly" => Value::Bool(f & 7 == 3),
        "get_IsFamilyOrAssembly" => Value::Bool(f & 7 == 5),
        "get_IsFamilyAndAssembly" => Value::Bool(f & 7 == 2),
        "get_IsStatic" => Value::Bool(f & 0x10 != 0),
        "get_IsFinal" => Value::Bool(f & 0x20 != 0),
        "get_IsVirtual" => Value::Bool(f & 0x40 != 0),
        "get_IsHideBySig" => Value::Bool(f & 0x80 != 0),
        "get_IsAbstract" => Value::Bool(f & 0x400 != 0),
        "get_IsSpecialName" => Value::Bool(f & 0x800 != 0),
        "get_IsConstructor" => Value::Bool(md.name == ".ctor"),
        "get_Attributes" => Value::I4(f as i32),
        "get_MemberType" => Value::Enum("System.Reflection.MemberTypes".into(), if md.name == ".ctor" { 1 } else { 8 }),
        "get_MetadataToken" => Value::I4(0x0600_0001 + row as i32),
        "get_IsGenericMethod" => Value::Bool(md.sig.generic_param_count > 0),
        "get_IsGenericMethodDefinition" => Value::Bool(md.sig.generic_param_count > 0 && m.f("$$margs").is_null()),
        "get_ContainsGenericParameters" => Value::Bool(md.sig.generic_param_count > 0 && m.f("$$margs").is_null() || owner.contains('`') && !owner.contains('<')),
        "GetGenericArguments" => { let g = args_of(&m).1; Value::array("System.Type", if g.is_empty() { (0..md.sig.generic_param_count).map(|i| Value::str(format!("!!{}", i))).collect() } else { g.into_iter().map(Value::str).collect() }) }
        "GetGenericMethodDefinition" => { let r = m.f("$$reflected").as_str().unwrap_or_else(|| owner.clone()); method_info(vm, asm, row, &owner, &r) }
        "MakeGenericMethod" => {
            let g = arg(1).items();
            let key = format!("g:{}:{}:{}:{}", asm, row, owner, g.iter().map(|v| v.to_display_string()).collect::<Vec<_>>().join(","));
            let r = m.f("$$reflected");
            member(vm, key, || { let v = Value::managed(METHOD); for (k, x) in [("$asmId", m.f("$$asmId")), ("$tok", m.f("$$tok")), ("$owner", m.f("$$owner")), ("$name", m.f("$$name")), ("$margs", Value::list(g))] { v.set(k, x); } if !r.is_null() { v.set("$reflected", r); } v })
        }
        "GetBaseDefinition" => {
            let (mut a, mut r, mut o) = (asm, row, owner.clone());
            if f & 0x40 != 0 && f & 0x100 == 0 {
                let mut cur = vm.base_full(&owner);
                while let Some(c) = cur {
                    let Some((id, ti)) = def(vm, strip_args(&c)) else { break };
                    let x = vm.assemblies[id].clone();
                    let td = &x.type_defs[ti];
                    if let Some(k) = (td.method_list..td.method_end).find(|k| { let y = &x.method_defs[*k - 1]; y.name == md.name && y.flags & 0x40 != 0 && y.sig.param_types == md.sig.param_types }) { (a, r, o) = (id, k - 1, c.clone()); if x.method_defs[k - 1].flags & 0x100 != 0 { break; } }
                    cur = vm.base_full(&c);
                }
            }
            method_info(vm, a, r, &o, &o)
        }
        "GetParameters" => Value::array(PARAM, parameters(vm, &m)),
        "Invoke" => {
            // (object[]) of a constructor, (target, object[]) or (target, flags, binder, object[], culture)
            let list = args[1..].iter().rev().find(|v| matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { .. }))).cloned().unwrap_or(Value::Null);
            if md.name == ".ctor" && (args.len() == 2 || arg(1).is_null() || matches!(args[1], Value::I4(_) | Value::Enum(..))) { return Some(construct(vm, &m, list.items()).map(Some).map_err(|e| wrap(vm, e))); }
            return Some(invoke(vm, &m, &arg(1), &list).map(Some));
        }
        "CreateDelegate" => delegate(vm, &arg(1).to_display_string(), arg(2), &m),
        "GetHashCode" => Value::I4(row as i32 ^ (asm as i32) << 20),
        "ToString" => { let p: Vec<String> = parameters(vm, &m).iter().map(|p| short(&p.gs("ParameterType"))).collect(); Value::str(format!("{} {}({})", short(&md.sig.ret_type), md.name, p.join(", "))) }
        _ => return None,
    })))
}

fn module(vm: &Vm, asm: i32) -> Value {
    let name = vm.assemblies.get(asm.max(0) as usize).filter(|_| asm >= 0).map(|a| a.name.clone()).unwrap_or_else(|| "mscorlib".into());
    // Any value that changes with the file will do as version id.
    let size = vm.assemblies.get(asm.max(0) as usize).map(|a| a.source.data.len()).unwrap_or(0);
    let id = format!("{:08x}-0000-4000-8000-{:012x}", asm as u32, size);
    Value::managed("System.Reflection.Module").with("Name", Value::str(format!("{}.dll", name))).with("ScopeName", Value::str(format!("{}.dll", name))).with("ModuleVersionId", Value::str(id))
}

/// Primitive types print without their namespace in signatures.
fn short(t: &str) -> String { if t.starts_with("System.") && t.matches('.').count() == 1 && !matches!(t, "System.String" | "System.Object" | "System.Decimal" | "System.DateTime" | "System.Guid") { t[7..].to_string() } else { t.to_string() } }

fn property_member(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let p = args.first()?.clone();
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let same = |a: &Value, b: &Value| a.is_null() && b.is_null() || !a.is_null() && !b.is_null() && a.gs("Name") == b.gs("Name") && a.gs("DeclaringType") == b.gs("DeclaringType");
    let accessor = |vm: &mut Vm, set: bool, hidden: bool| -> Value {
        let (a, t) = if set { ("$$setAsm", "$$setTok") } else { ("$$getAsm", "$$getTok") };
        let tok = p.f(t).as_i32();
        if tok == 0 { return Value::Null; }
        let (asm, row) = (p.f(a).as_i32().max(0) as usize, (tok & 0xFF_FFFF) as usize - 1);
        if !hidden && vm.assemblies[asm].method_defs[row].flags & 7 != 6 { return Value::Null; }
        method_info(vm, asm, row, &p.gs("DeclaringType"), &p.get("ReflectedType").as_str().unwrap_or_else(|| p.gs("DeclaringType")))
    };
    let raw = |vm: &mut Vm, e: Result<Value, String>| e.map(Some).map_err(|e| wrap(vm, e));
    match name {
        "op_Equality" | "Equals" => yes(same(&p, &arg(1))),
        "op_Inequality" => yes(!same(&p, &arg(1))),
        "get_SetMethod" => some(accessor(vm, true, true)),
        // A property of a framework class has a getter, but no method behind it.
        "get_GetMethod" | "GetGetMethod" if p.f("$$getTok").as_i32() == 0 && p.gb("CanRead") && !vm.is_user_type(strip_args(&p.gs("DeclaringType"))) => {
            let m = Value::managed(METHOD).with("$name", Value::str(format!("get_{}", p.gs("Name")))).with("$owner", p.get("DeclaringType")).with("Params", Value::list(vec![]));
            m.setf("$fx", Value::Bool(true));
            some(m)
        }
        "get_GetMethod" => some(accessor(vm, false, true)),
        "GetGetMethod" => some(accessor(vm, false, arg(1).as_bool())),
        "GetSetMethod" => some(accessor(vm, true, arg(1).as_bool())),
        "GetAccessors" => { let h = arg(1).as_bool(); let l = [false, true].into_iter().map(|s| accessor(vm, s, h)).filter(|m| !m.is_null()).collect(); some(Value::array(METHOD, l)) }
        "GetIndexParameters" => { let l = index_params(vm, &p); some(Value::array(PARAM, l)) }
        "GetValue" | "SetValue" => {
            let set = name == "SetValue";
            let m = accessor(vm, set, true);
            // (target[, value][, index]) or with flags, binder, index and culture
            let index = args.iter().skip(2 + set as usize).rev().find(|v| matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { .. }))).map(|v| v.items()).unwrap_or_default();
            if m.is_null() {
                if vm.is_user_type(strip_args(&p.gs("DeclaringType"))) { return Some(throw("System.ArgumentException", format!("Property {} method was not found.", if set { "set" } else { "get" }))); }
                let n = p.gs("Name");
                return if set { Some(vm.set_member(&arg(1), &n, arg(2)).map(|_| None)) } else { let v = vm.get_member(&arg(1), &n).map(|v| v.zero()); Some(raw(vm, v)) };
            }
            let mut a = index;
            if set { a.push(arg(2)); }
            let r = call(vm, &m, &arg(1), a);
            if set { Some(raw(vm, r).map(|_| None)) } else { Some(raw(vm, r)) }
        }
        "get_MemberType" => some(Value::Enum("System.Reflection.MemberTypes".into(), 16)),
        "get_ReflectedType" => some(if p.get("ReflectedType").is_null() { p.get("DeclaringType") } else { p.get("ReflectedType") }),
        "get_Attributes" => some(Value::I4(0)),
        "get_IsSpecialName" => yes(false),
        "GetHashCode" => Some(vm.external("System.String", "GetHashCode", vec![Value::str(p.gs("DeclaringType") + "." + &p.gs("Name"))], None)),
        "ToString" => text(format!("{} {}", short(&p.gs("PropertyType")), p.gs("Name"))),
        "get_Name" | "get_DeclaringType" | "get_PropertyType" | "get_CanRead" | "get_CanWrite" => some(p.get(&name[4..])),
        _ => None,
    }
}

fn field_member(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let p = args.first()?.clone();
    if !p.has("$row") { return None; }
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let flags = p.f("$$flags").as_i32();
    let (asm, row) = (p.f("$$asm").as_i32() as usize, p.f("$$row").as_i32() as u32);
    let same = |a: &Value, b: &Value| a.is_null() && b.is_null() || !a.is_null() && !b.is_null() && a.f("$$row").equals(&b.f("$$row")) && a.gs("DeclaringType") == b.gs("DeclaringType");
    let owner = p.gs("DeclaringType");
    let base = strip_args(&owner).to_string();
    match name {
        "op_Equality" | "Equals" => yes(same(&p, &arg(1))),
        "op_Inequality" => yes(!same(&p, &arg(1))),
        "get_IsStatic" => yes(flags & 0x10 != 0),
        "get_IsPublic" => yes(flags & 7 == 6),
        "get_IsPrivate" => yes(flags & 7 == 1),
        "get_IsFamily" => yes(flags & 7 == 4),
        "get_IsAssembly" => yes(flags & 7 == 3),
        "get_IsInitOnly" => yes(flags & 0x20 != 0),
        "get_IsLiteral" => yes(flags & 0x40 != 0),
        "get_IsNotSerialized" => yes(flags & 0x80 != 0),
        "get_IsSpecialName" => yes(flags & 0x200 != 0),
        "get_Attributes" => some(Value::I4(flags)),
        "get_MemberType" => some(Value::Enum("System.Reflection.MemberTypes".into(), 4)),
        "GetValue" | "GetRawConstantValue" => {
            let ty = p.gs("FieldType");
            if flags & 0x40 != 0 {
                let a = vm.assemblies[asm].clone();
                let (k, b) = a.literals.get(&(row << 2))?;
                let v = literal(vm, *k, b, &ty);
                return some(match v { Value::Enum(_, n) if name != "GetValue" => Value::I4(n as i32), v => v.zero() });
            }
            if flags & 0x10 != 0 {
                let targs = generic_args(&owner);
                tri!(vm.ensure_cctor_generic(Name::new(&base), Targs::of(&targs)));
                let v = vm.statics.get(&((&owner).into(), p.gs("Name").into())).cloned().unwrap_or_else(|| vm.default_of(&ty));
                return some(vm.coerce(v, &ty).zero());
            }
            let v = arg(1).f_opt(&p.gs("Name")).unwrap_or_else(|| vm.default_of(&ty));
            some(crate::vm::box_small(vm.coerce(v, &ty), &ty).unwrap_or_else(|v| v.zero()))
        }
        "SetValue" => {
            let v = fit(vm, arg(2), &p.gs("FieldType"));
            if flags & 0x10 != 0 { vm.statics.insert((owner.into(), p.gs("Name").into()), v); } else { arg(1).setf(&p.gs("Name"), v); }
            VOID
        }
        "GetHashCode" => some(Value::I4(row as i32)),
        "ToString" => text(format!("{} {}", short(&p.gs("FieldType")), p.gs("Name"))),
        "get_Name" | "get_DeclaringType" | "get_ReflectedType" | "get_FieldType" => some(p.get(&name[4..])),
        _ => None,
    }
}

fn param_member(name: &str, args: &[Value]) -> Option<Ret> {
    let p = args.first()?;
    let flags = p.f("$$flags").as_i32();
    match name {
        "get_IsOptional" => yes(flags & 0x10 != 0),
        "get_IsOut" => yes(flags & 2 != 0),
        "get_IsIn" => yes(flags & 1 != 0),
        "get_IsRetval" => yes(false),
        "get_RawDefaultValue" => some(p.get("DefaultValue")),
        "get_Attributes" => some(Value::I4(flags)),
        "get_Name" | "get_ParameterType" | "get_Position" | "get_HasDefaultValue" | "get_DefaultValue" | "get_Member" => some(p.get(&name[4..])),
        "op_Equality" | "Equals" => yes(args.get(1).map(|o| o.same(p)).unwrap_or(false)),
        "op_Inequality" => yes(!args.get(1).map(|o| o.same(p)).unwrap_or(false)),
        "GetHashCode" => some(Value::I4(p.f("$$row").as_i32())),
        "ToString" => text(format!("{} {}", short(&p.gs("ParameterType")), p.gs("Name"))),
        _ => None,
    }
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    // A field of a framework class has no row in any metadata.
    if class == "System.Reflection.MemberInfo" && args.first().map(|a| a.ftype() == "System.Reflection.FieldInfo" && !a.has("$row")).unwrap_or(false) { return crate::bcl::dispatch(vm, "System.Reflection.FieldInfo", name, args); }
    if class == "System.Delegate" && name == "CreateDelegate" {
        // (type, method), (type, target, method), (type, target, name) or (type, type, name)
        let ty = args[0].to_display_string();
        let last = args.iter().rposition(|a| a.is_managed() && a.f_opt("$$tok").is_some());
        if let Some(i) = last { let t = if i == 2 { args[1].clone() } else { Value::Null }; return some(delegate(vm, &ty, t, &args[i])); }
        let n = args.get(2)?.to_display_string();
        let owner = if args[1].is_str() { args[1].to_display_string() } else { vm.type_name(&args[1]).to_string() };
        let (a, r, o) = methods(vm, &owner, PUBLIC | HIDDEN | INSTANCE | STATIC).into_iter().find(|(a, r, _)| vm.assemblies[*a].method_defs[*r].name == n)?;
        let m = method_info(vm, a, r, &o, &o);
        return some(delegate(vm, &ty, if args[1].is_str() { Value::Null } else { args[1].clone() }, &m));
    }
    if class == "System.Nullable" && name == "GetUnderlyingType" { let t = args[0].to_display_string(); return some(if strip_args(&t) == "System.Nullable`1" { generic_args(&t).into_iter().next().map(Value::str).unwrap_or(Value::Null) } else { Value::Null }); }
    if !class.starts_with("System.Reflection.") && class != "System.Type" && class != "System.Object" { return None; }
    let first = args.first()?;
    if matches!(name, "get_CustomAttributes" | "GetCustomAttributesData") { return some(crate::attrs::data(vm, first)); }
    if matches!(first.ftype().as_str(), "System.Reflection.CustomAttributeData" | "System.Reflection.CustomAttributeTypedArgument") { return name.strip_prefix("get_").and_then(|n| some(first.get(n))); }
    if matches!(name, "op_Equality" | "op_Inequality") && class != "System.Object" && args.iter().all(|a| a.is_null() || a.is_str()) { return yes(first.equals(&args[1]) == (name == "op_Equality")); }
    if first.is_str() { return if class == "System.Object" { None } else { type_member(vm, name, args) }; }
    // `null == method` and the like
    let probe = if first.is_null() { args.get(1).unwrap_or(first) } else { first };
    match probe.ftype().as_str() {
        METHOD | CTOR | "System.Reflection.MethodBase" => if probe.f("$fx").as_bool() { None } else { method_member(vm, name, args) },
        PROPERTY => property_member(vm, name, args),
        FIELD => field_member(vm, name, args),
        PARAM => param_member(name, args),
        _ => None,
    }
}