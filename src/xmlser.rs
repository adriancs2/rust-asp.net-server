//! System.Xml.Serialization.XmlSerializer: public fields and properties of application classes as XML and back.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::bcl::Ret;
use crate::metadata::generic_args;
use crate::value::{ObjData, Value};
use crate::vm::{throw, Vm};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
const VOID: Option<Ret> = Some(Ok(None));
type R<T> = Result<T, String>;

const NS: &str = "System.Xml.Serialization.";
const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
const XSD: &str = "http://www.w3.org/2001/XMLSchema";

#[derive(Clone, Copy, PartialEq)]
enum Kind { Element, Attribute, Text, Flat }

/// One field or property as the serializer sees it.
struct Member { name: String, ty: String, kind: Kind, xml: String, item: String, default: Value, should: bool, specified: bool }

fn strip(t: &str) -> &str { t.split('<').next().unwrap_or(t) }
fn call(vm: &mut Vm, class: &str, name: &str, args: Vec<Value>) -> R<Value> { Ok(vm.external(class, name, args, None)?.unwrap_or(Value::Null)) }

fn attribute(vm: &mut Vm, m: &Value, name: &str) -> R<Option<Value>> {
    Ok(crate::attrs::find(vm, m, &format!("{}{}", NS, name), false, true)?.into_iter().next())
}

fn members(vm: &mut Vm, ty: &str) -> R<Arc<Vec<Member>>> {
    static KNOWN: Mutex<Option<HashMap<String, Arc<Vec<Member>>>>> = Mutex::new(None);
    if let Some(m) = KNOWN.lock().unwrap().as_ref().and_then(|k| k.get(ty)) { return Ok(m.clone()); }
    let mut chain = vec![ty.to_string()];
    while let Some(b) = vm.base_full(chain.last().unwrap()) { if !vm.is_user_type(strip(&b)) { break; } chain.push(b); }
    let mut out: Vec<Member> = Vec::new();
    for t in chain.iter().rev() {
        // DeclaredOnly, Instance and Public
        let flags = Value::I4(2 | 4 | 16);
        let props = call(vm, "System.Type", "GetProperties", vec![Value::str(t.as_str()), flags.clone()])?.items();
        let fields = call(vm, "System.Type", "GetFields", vec![Value::str(t.as_str()), flags])?.items();
        for (m, prop) in props.into_iter().map(|p| (p, true)).chain(fields.into_iter().map(|f| (f, false))) {
            let name = m.gs("Name");
            if out.iter().any(|o| o.name == name) { continue; }
            let class = if prop { "System.Reflection.PropertyInfo" } else { "System.Reflection.FieldInfo" };
            let mt = call(vm, class, if prop { "get_PropertyType" } else { "get_FieldType" }, vec![m.clone()])?.to_display_string();
            if prop {
                if !call(vm, class, "GetIndexParameters", vec![m.clone()])?.items().is_empty() { continue; }
                if call(vm, class, "GetGetMethod", vec![m.clone()])?.is_null() { continue; }
                // Without a setter, only a collection can be filled.
                if call(vm, class, "GetSetMethod", vec![m.clone()])?.is_null() && item_type(vm, &mt)?.is_none() { continue; }
            }
            if attribute(vm, &m, "XmlIgnoreAttribute")?.is_some() { continue; }
            let named = |a: &Value, p: &str| { let n = a.gs(p); if n.is_empty() { name.clone() } else { n } };
            let mut e = Member { name: name.clone(), ty: mt.clone(), kind: Kind::Element, xml: name.clone(), item: String::new(), default: Value::Null, should: false, specified: false };
            if let Some(a) = attribute(vm, &m, "XmlAttributeAttribute")? { e.kind = Kind::Attribute; e.xml = named(&a, "AttributeName"); }
            else if attribute(vm, &m, "XmlTextAttribute")?.is_some() { e.kind = Kind::Text; }
            else if let Some(a) = attribute(vm, &m, "XmlElementAttribute")? { e.xml = named(&a, "ElementName"); if item_type(vm, &mt)?.is_some() { e.kind = Kind::Flat; } }
            else if let Some(a) = attribute(vm, &m, "XmlArrayAttribute")? { e.xml = named(&a, "ElementName"); }
            if let Some(a) = attribute(vm, &m, "XmlArrayItemAttribute")? { e.item = a.gs("ElementName"); }
            e.default = crate::attrs::find(vm, &m, "System.ComponentModel.DefaultValueAttribute", false, true)?.first().map(|a| a.get("Value")).unwrap_or(Value::Null);
            e.should = vm.resolve_virtual(strip(ty), &format!("ShouldSerialize{}", name), 0, None).is_some();
            out.push(e);
        }
    }
    let names: Vec<String> = out.iter().map(|m| m.name.clone()).collect();
    for m in &mut out { m.specified = names.contains(&format!("{}Specified", m.name)); }
    let out = Arc::new(out);
    KNOWN.lock().unwrap().get_or_insert_with(HashMap::new).insert(ty.to_string(), out.clone());
    Ok(out)
}

/// Element type of a collection, or None for anything else. Text and byte arrays are plain values.
fn item_type(vm: &mut Vm, ty: &str) -> R<Option<String>> {
    if ty == "System.String" || ty == "System.Byte[]" { return Ok(None); }
    if let Some(e) = ty.strip_suffix("[]") { return Ok(Some(e.to_string())); }
    let base = strip(ty);
    if matches!(base, "System.Collections.ArrayList" | "System.Collections.IList") { return Ok(Some("System.Object".into())); }
    if base.starts_with("System.Collections.") {
        let a = generic_args(ty);
        return Ok(if a.len() == 1 { a.into_iter().next() } else { None });
    }
    if !vm.is_user_type(base) || !vm.is_type(base, "System.Collections.IEnumerable") { return Ok(None); }
    // A class of the application: its indexer names the type, else the collection that it extends.
    let p = call(vm, "System.Type", "GetProperty", vec![Value::str(ty), Value::str("Item")])?;
    if !p.is_null() { return Ok(Some(call(vm, "System.Reflection.PropertyInfo", "get_PropertyType", vec![p])?.to_display_string())); }
    let mut t = ty.to_string();
    while let Some(b) = vm.base_full(&t) { if let Some(a) = generic_args(&b).into_iter().next() { return Ok(Some(a)); } t = b; }
    Ok(None)
}

fn schema_name(ty: &str) -> Option<&'static str> {
    Some(match ty {
        "System.String" => "string", "System.Boolean" => "boolean", "System.Int32" => "int", "System.Int64" => "long", "System.Int16" => "short", "System.UInt32" => "unsignedInt", "System.UInt64" => "unsignedLong", "System.UInt16" => "unsignedShort",
        "System.Byte" => "unsignedByte", "System.SByte" => "byte", "System.Double" => "double", "System.Single" => "float", "System.Decimal" => "decimal", "System.DateTime" => "dateTime", "System.Guid" => "guid", "System.Char" => "char", "System.Object" => "anyType",
        "System.Byte[]" => "base64Binary", _ => return None,
    })
}

/// Element name that a type gets where nothing else names it.
fn type_element(vm: &mut Vm, ty: &str, root: bool) -> R<String> {
    if let Some(n) = schema_name(ty) { return Ok(n.into()); }
    if let Some(n) = nullable(ty) { return type_element(vm, &n, root); }
    let t = Value::str(ty);
    if vm.is_user_type(strip(ty)) {
        if root { if let Some(a) = attribute(vm, &t, "XmlRootAttribute")? { let n = a.gs("ElementName"); if !n.is_empty() { return Ok(n); } } }
        if let Some(a) = attribute(vm, &t, "XmlTypeAttribute")? { let n = a.gs("TypeName"); if !n.is_empty() { return Ok(n); } }
    }
    if let Some(e) = item_type(vm, ty)? { let n = type_element(vm, &e, false)?; let mut c = n.chars(); return Ok(format!("ArrayOf{}{}", c.next().map(|x| x.to_uppercase().to_string()).unwrap_or_default(), c.as_str())); }
    let short = strip(ty).rsplit(['.', '+', '/']).next().unwrap_or(ty);
    let Some((n, _)) = short.split_once('`') else { return Ok(short.to_string()) };
    let mut out = format!("{}Of", n);
    for a in generic_args(ty) { let n = type_element(vm, &a, false)?; let mut c = n.chars(); out.push_str(&format!("{}{}", c.next().map(|x| x.to_uppercase().to_string()).unwrap_or_default(), c.as_str())); }
    Ok(out)
}

fn nullable(ty: &str) -> Option<String> { if strip(ty) == "System.Nullable`1" { generic_args(ty).into_iter().next() } else { None } }

/// Names of enum values, changed by XmlEnumAttribute.
fn enum_names(vm: &mut Vm, ty: &str) -> R<Vec<(String, i64)>> {
    let mut out = Vec::new();
    for (n, v) in vm.enum_members(ty) {
        let f = call(vm, "System.Type", "GetField", vec![Value::str(ty), Value::str(n.as_str())])?;
        let x = if f.is_null() { None } else { attribute(vm, &f, "XmlEnumAttribute")? }.map(|a| a.gs("Name")).filter(|x| !x.is_empty());
        out.push((x.unwrap_or(n), v));
    }
    Ok(out)
}

/// Text of a plain value, or None for objects and collections.
fn plain(vm: &mut Vm, v: &Value, ty: &str) -> R<Option<String>> {
    if let Some(n) = nullable(ty) { return plain(vm, v, &n); }
    if vm.is_enum(ty) && vm.is_user_type(ty) {
        let n = v.as_i64();
        let all = enum_names(vm, ty)?;
        if let Some(x) = all.iter().find(|x| x.1 == n) { return Ok(Some(x.0.clone())); }
        return Ok(Some(all.iter().filter(|x| x.1 != 0 && n & x.1 == x.1).map(|x| x.0.as_str()).collect::<Vec<_>>().join(" ")));
    }
    Ok(Some(match ty {
        "System.String" | "System.Guid" => vm.to_s(v)?,
        "System.Boolean" => v.as_bool().to_string(),
        "System.Char" => v.as_i32().to_string(),
        "System.DateTime" => call(vm, "System.DateTime", "ToString", vec![v.clone(), Value::str("yyyy-MM-ddTHH:mm:ss.FFFFFFFK")])?.to_display_string(),
        "System.Byte[]" => call(vm, "System.Convert", "ToBase64String", vec![v.clone()])?.to_display_string(),
        "System.Double" | "System.Single" => { let x = v.as_f64(); if x.is_infinite() { if x > 0.0 { "INF" } else { "-INF" }.into() } else { vm.to_s(v)? } }
        t if vm.is_enum(t) => vm.enum_text(t, v.as_i64()),
        t if schema_name(t).is_some() && t != "System.Object" => vm.to_s(v)?,
        _ => return Ok(None),
    }))
}

// ---- Writing ----

fn w(vm: &mut Vm, x: &Value, name: &str, args: &[&str]) -> R<()> { vm.call_method(x, name, args.iter().map(|a| Value::str(*a)).collect()).map(|_| ()) }

fn write(vm: &mut Vm, x: &Value, name: &str, v: &Value, ty: &str, root: Option<&[(String, String)]>) -> R<()> {
    let real = vm.type_name(v);
    // A value of a derived class is announced; so is anything behind System.Object.
    let real_full = if v.is_null() { ty.to_string() } else if ty == "System.Object" || !ty.contains('<') && vm.is_user_type(&real) && real != ty { real.to_string() } else { ty.to_string() };
    let declare = |vm: &mut Vm| -> R<()> { for (p, ns) in root.unwrap_or(&[]) { w(vm, x, "WriteAttributeString", &[&if p.is_empty() { "xmlns".into() } else { format!("xmlns:{}", p) }, ns])?; } Ok(()) };
    w(vm, x, "WriteStartElement", &[name])?;
    declare(vm)?;
    if v.is_null() {
        w(vm, x, "WriteAttributeString", &["xsi:nil", "true"])?;
        return w(vm, x, "WriteEndElement", &[]);
    }
    if vm.is_type(strip(&real_full), "System.Xml.Serialization.IXmlSerializable") {
        vm.call_method(v, "WriteXml", vec![x.clone()])?;
        return w(vm, x, "WriteEndElement", &[]);
    }
    if real_full != ty && nullable(ty).is_none() {
        let n = type_element(vm, &real_full, false)?;
        w(vm, x, "WriteAttributeString", &["xsi:type", &if schema_name(&real_full).is_some() { format!("xsd:{}", n) } else { n }])?;
    }
    if let Some(t) = plain(vm, v, &real_full)? {
        if !t.is_empty() { w(vm, x, "WriteString", &[&t])?; }
        return w(vm, x, "WriteEndElement", &[]);
    }
    if let Some(e) = item_type(vm, &real_full)? {
        let n = type_element(vm, &e, false)?;
        items(vm, x, &n, v, &e)?;
        return w(vm, x, "WriteEndElement", &[]);
    }
    if vm.is_type(strip(&real_full), "System.Collections.IDictionary") { return throw("System.NotSupportedException", format!("The type {} is not supported because it implements IDictionary.", strip(&real_full))); }
    let list = members(vm, &real_full)?;
    let mut body = Vec::new();
    for m in list.iter() {
        if m.should && !vm.call_method(v, &format!("ShouldSerialize{}", m.name), vec![])?.as_bool() { continue; }
        if m.specified && !vm.get_member(v, &format!("{}Specified", m.name))?.as_bool() { continue; }
        let x = vm.get_member(v, &m.name)?;
        let x = vm.coerce(x, &m.ty);
        if !m.default.is_null() && (x.equals(&m.default) || vm.is_enum(&m.ty) && x.as_i64() == m.default.as_i64()) { continue; }
        body.push((m, x));
    }
    for (m, y) in body.iter().filter(|b| b.0.kind == Kind::Attribute && !b.1.is_null()) {
        if let Some(t) = plain(vm, y, &m.ty)? { w(vm, x, "WriteAttributeString", &[&m.xml, &t])?; }
    }
    for (m, y) in &body {
        match m.kind {
            Kind::Attribute => {}
            Kind::Text => if let Some(t) = plain(vm, y, &m.ty)? { if !t.is_empty() { w(vm, x, "WriteString", &[&t])?; } },
            Kind::Flat => { let e = item_type(vm, &m.ty)?.unwrap_or_default(); items(vm, x, &m.xml, y, &e)?; }
            Kind::Element if y.is_null() => if nullable(&m.ty).is_some() { write(vm, x, &m.xml, y, &m.ty, None)?; },
            Kind::Element if !m.item.is_empty() => {
                w(vm, x, "WriteStartElement", &[&m.xml])?;
                let e = item_type(vm, &m.ty)?.unwrap_or_default();
                items(vm, x, &m.item, y, &e)?;
                w(vm, x, "WriteEndElement", &[])?;
            }
            Kind::Element => write(vm, x, &m.xml, y, &m.ty, None)?,
        }
    }
    w(vm, x, "WriteEndElement", &[])
}

fn items(vm: &mut Vm, x: &Value, name: &str, v: &Value, e: &str) -> R<()> {
    if v.is_null() { return Ok(()); }
    for i in call(vm, "System.Linq.Enumerable", "ToList", vec![v.clone()])?.items() { let i = vm.coerce(i, e); write(vm, x, name, &i, e, None)?; }
    Ok(())
}

fn serialize(vm: &mut Vm, s: &Value, to: &Value, v: &Value, names: Option<&Value>) -> R<()> {
    let own = to.f("$b").is_null();
    let x = if own {
        let text = matches!(to, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::StringBuilder(_) | ObjData::Writer(_))) || to.ftype().ends_with("StringWriter");
        let x = call(vm, "System.Xml.XmlTextWriter", ".ctor", vec![Value::Null, to.clone(), Value::Null])?;
        // A stream has no encoding of its own to name.
        x.setf("$enc", Value::str(if text { "utf-16" } else if to.ftype().ends_with("Writer") { "utf-8" } else { "" }));
        x.set("Formatting", Value::I4(1));
        x
    } else { to.clone() };
    if !x.f("$any").as_bool() { vm.call_method(&x, "WriteStartDocument", vec![])?; }
    let ty = s.f("$type").to_display_string();
    let name = match s.f("$root") { Value::Null => type_element(vm, &ty, true)?, r => r.to_display_string() };
    let given = names.filter(|n| n.is_managed()).map(|n| n.f("$list").items().iter().map(|p| (p.gs("Name"), p.gs("Namespace"))).collect::<Vec<_>>()).filter(|l| !l.is_empty());
    let declared: Vec<(String, String)> = match given {
        // One empty name is the usual way to ask for no declarations at all.
        Some(l) => l.into_iter().filter(|p| !p.1.is_empty()).collect(),
        None => vec![("xsi".into(), XSI.into()), ("xsd".into(), XSD.into())],
    };
    write(vm, &x, &name, v, &ty, Some(&declared))?;
    vm.call_method(&x, "Flush", vec![])?;
    Ok(())
}

// ---- Reading ----

fn name_of(n: &Value) -> String { let t = n.f("$name").to_display_string(); t.rsplit(':').next().unwrap_or("").to_string() }
fn elements(n: &Value) -> Vec<Value> { n.f("$kids").items().into_iter().filter(|k| k.ftype() == "System.Xml.XmlElement").collect() }
fn attr(n: &Value, name: &str) -> Option<String> { n.f("$attrs").items().iter().find(|a| name_of(a) == name).map(|a| a.f("$value").to_display_string()) }

fn value(vm: &mut Vm, t: &str, ty: &str) -> R<Option<Value>> {
    if let Some(n) = nullable(ty) { return value(vm, t, &n); }
    if vm.is_enum(ty) {
        let all = enum_names(vm, ty)?;
        let mut n = 0;
        for p in t.split_whitespace() { match all.iter().find(|x| x.0 == p) { Some(x) => n |= x.1, None => return throw("System.InvalidOperationException", format!("Instance validation error: '{}' is not a valid value for {}.", p, ty.rsplit(['.', '+']).next().unwrap_or(ty))) } }
        return Ok(Some(Value::Enum(ty.into(), n)));
    }
    Ok(Some(match ty {
        "System.String" => Value::str(t),
        "System.Boolean" => Value::Bool(matches!(t.trim(), "true" | "1")),
        "System.Char" => Value::Char(t.trim().parse().unwrap_or(0)),
        "System.Byte[]" => call(vm, "System.Convert", "FromBase64String", vec![Value::str(t)])?,
        "System.DateTime" => call(vm, "System.DateTime", "Parse", vec![Value::str(t.trim()), Value::Null, Value::I4(128)])?,
        "System.Object" => return Ok(None),
        x if schema_name(x).is_some() => call(vm, x, "Parse", vec![Value::str(t.trim())])?,
        _ => return Ok(None),
    }))
}

fn read(vm: &mut Vm, n: &Value, ty: &str, item: &str) -> R<Value> {
    if attr(n, "nil").as_deref() == Some("true") { return Ok(Value::Null); }
    let mut ty = ty.to_string();
    if let Some(t) = attr(n, "type").filter(|_| n.f("$attrs").items().iter().any(|a| a.f("$name").to_display_string() == "xsi:type")) {
        let t = t.rsplit(':').next().unwrap_or("").to_string();
        ty = match ["String", "Boolean", "Int32", "Int64", "Double", "Decimal", "DateTime", "Guid"].iter().map(|x| format!("System.{}", x)).find(|x| schema_name(x) == Some(t.as_str())) {
            Some(x) => x,
            None => { let ns = ty.rsplit_once(['.', '+']).map(|p| p.0.to_string()).unwrap_or_default(); let k = format!("{}.{}", ns, t); if vm.is_user_type(&k) { k } else { ty } }
        };
    }
    let text = call(vm, "System.Xml.XmlNode", "get_InnerText", vec![n.clone()])?.to_display_string();
    if let Some(v) = value(vm, &text, &ty)? { return Ok(v); }
    if vm.is_type(strip(&ty), "System.Xml.Serialization.IXmlSerializable") {
        let o = vm.activate(&ty)?;
        let xml = call(vm, "System.Xml.XmlNode", "get_OuterXml", vec![n.clone()])?;
        let src = call(vm, "System.IO.StringReader", ".ctor", vec![Value::Null, xml])?;
        let r = call(vm, "System.Xml.XmlReader", "Create", vec![src])?;
        vm.call_method(&r, "MoveToContent", vec![])?;
        vm.call_method(&o, "ReadXml", vec![r])?;
        return Ok(o);
    }
    if let Some(e) = item_type(vm, &ty)? {
        let mut list = Vec::new();
        for k in elements(n) { if item.is_empty() || name_of(&k) == item { list.push(read(vm, &k, &e, "")?); } }
        return collection(vm, &ty, &e, list);
    }
    if ty == "System.Object" { return Ok(Value::str(text)); }
    let o = vm.activate(&ty)?;
    let list = members(vm, &ty)?;
    for m in list.iter() {
        let v = match m.kind {
            Kind::Attribute => match attr(n, &m.xml) { Some(t) => value(vm, &t, &m.ty)?, None => None },
            Kind::Text => value(vm, &text, &m.ty)?,
            Kind::Flat => {
                let e = item_type(vm, &m.ty)?.unwrap_or_default();
                let mut l = Vec::new();
                for k in elements(n) { if name_of(&k) == m.xml { l.push(read(vm, &k, &e, "")?); } }
                if l.is_empty() { None } else { Some(collection(vm, &m.ty, &e, l)?) }
            }
            Kind::Element => match elements(n).into_iter().find(|k| name_of(k) == m.xml) { Some(k) => Some(read(vm, &k, &m.ty, &m.item)?), None => None },
        };
        let Some(v) = v else { continue };
        let class = vm.type_name(&o);
        // A collection without a setter gets its items one by one.
        if item_type(vm, &m.ty)?.is_some() && vm.resolve_virtual(&class, &format!("set_{}", m.name), 1, None).is_none() && vm.resolve_virtual(&class, &format!("get_{}", m.name), 0, None).is_some() {
            let have = vm.get_member(&o, &m.name)?;
            for i in call(vm, "System.Linq.Enumerable", "ToList", vec![v])?.items() { vm.call_method(&have, "Add", vec![i])?; }
            continue;
        }
        vm.set_member(&o, &m.name, v)?;
        if m.specified { vm.set_member(&o, &format!("{}Specified", m.name), Value::Bool(true))?; }
    }
    Ok(o)
}

fn collection(vm: &mut Vm, ty: &str, e: &str, list: Vec<Value>) -> R<Value> {
    if ty.ends_with("[]") { return Ok(Value::array(e, list)); }
    if !vm.is_user_type(strip(ty)) && !strip(ty).ends_with("HashSet`1") { return Ok(Value::list(list)); }
    let o = vm.activate(ty)?;
    for i in list { vm.call_method(&o, "Add", vec![i])?; }
    Ok(o)
}

fn deserialize(vm: &mut Vm, s: &Value, from: &Value) -> R<Value> {
    let d = crate::dom::new_doc();
    let loaded = vm.call_method(&d, "Load", vec![from.clone()]);
    if let Err(e) = loaded {
        let inner = vm.exception_value(&e);
        let ex = call(vm, "System.InvalidOperationException", ".ctor", vec![Value::Null, Value::str("There is an error in XML document (0, 0)."), inner])?;
        return Err(vm.raise(ex));
    }
    let ty = s.f("$type").to_display_string();
    let Some(root) = elements(&d).into_iter().next() else { return throw("System.InvalidOperationException", "There is an error in XML document (0, 0).") };
    let want = match s.f("$root") { Value::Null => type_element(vm, &ty, true)?, r => r.to_display_string() };
    if name_of(&root) != want { return throw("System.InvalidOperationException", "There is an error in XML document (1, 2)."); }
    read(vm, &root, &ty, "")
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    match (class.strip_prefix(NS)?, name) {
        ("XmlSerializer", ".ctor") => {
            let s = Value::managed(class);
            s.setf("$type", a.get(1)?.clone());
            if let Some(r) = a.iter().skip(2).find(|r| r.ftype() == "System.Xml.Serialization.XmlRootAttribute") { s.setf("$root", r.get("ElementName")); }
            some(s)
        }
        ("XmlSerializer", "Serialize") => { tri!(serialize(vm, &a[0], &a[1], &a[2], a.get(3))); VOID }
        ("XmlSerializer", "Deserialize") => some(tri!(deserialize(vm, &a[0], &a[1]))),
        ("XmlSerializer", "CanDeserialize") => {
            let ty = a[0].f("$type").to_display_string();
            let want = match a[0].f("$root") { Value::Null => tri!(type_element(vm, &ty, true)), r => r.to_display_string() };
            tri!(vm.call_method(&a[1], "MoveToContent", vec![]));
            some(Value::Bool(tri!(vm.get_member(&a[1], "LocalName")).to_display_string() == want))
        }
        ("XmlSerializer", "add_UnknownElement" | "add_UnknownAttribute" | "add_UnknownNode") => VOID,
        ("XmlSerializerNamespaces", ".ctor") => some(Value::managed(class).with_raw("$list", Value::list(vec![]))),
        ("XmlSerializerNamespaces", "Add") => { a[0].f("$list").edit_items(|l| l.push(Value::managed("System.Object").with("Name", a[1].clone()).with("Namespace", a[2].clone()))); VOID }
        ("XmlRootAttribute" | "XmlElementAttribute" | "XmlAttributeAttribute", ".ctor") => some(Value::managed(class).with(if class.ends_with("XmlAttributeAttribute") { "AttributeName" } else { "ElementName" }, a.get(1).cloned().unwrap_or(Value::Null))),
        (_, n) if n.starts_with("set_") => { a.first()?.set(&n[4..], a[1].clone()); VOID }
        (_, n) if n.starts_with("get_") => some(a.first()?.get(&n[4..])),
        _ => None,
    }
}
