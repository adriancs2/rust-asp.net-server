//! Base class library shims used by classic Web Forms code-behind. Anything not handled here falls through to
//! the Web Forms layer and then to the original shims in `shims.rs`.
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use crate::datetime::{ticks_to_ymdhms, TICKS_PER_SEC};
use crate::decimal::Decimal;
use crate::format;
use crate::obj;
use crate::value::{compare_text, ObjData, OrdMap, Value};
use crate::vm::{throw, Vm};
use crate::xml::Xml;

pub type Ret = Result<Option<Value>, String>;

fn some<T: Into<V>>(v: T) -> Option<Ret> {
    Some(Ok(Some(v.into().0)))
}
pub struct V(pub Value);
impl From<Value> for V { fn from(v: Value) -> V { V(v) } }
impl From<String> for V { fn from(v: String) -> V { V(Value::Str(v)) } }
impl From<&str> for V { fn from(v: &str) -> V { V(Value::str(v)) } }
impl From<bool> for V { fn from(v: bool) -> V { V(Value::Bool(v)) } }
impl From<i32> for V { fn from(v: i32) -> V { V(Value::I4(v)) } }
impl From<usize> for V { fn from(v: usize) -> V { V(Value::I4(v as i32)) } }
impl From<f64> for V { fn from(v: f64) -> V { V(Value::R8(v)) } }

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }

const VOID: Option<Ret> = Some(Ok(None));

fn bad_format<T>() -> Result<T, String> {
    throw("System.FormatException", "Input string was not in a correct format.")
}

pub fn static_field(class: &str, name: &str) -> Option<Value> {
    Some(match (class, name) {
        ("System.String", "Empty") => Value::str(""),
        ("System.DBNull", "Value") => Value::Null,
        ("System.DateTime", "MinValue") => Value::date(0),
        ("System.DateTime", "MaxValue") | ("System.Web.Caching.Cache", "NoAbsoluteExpiration") => Value::date(3_155_378_975_999_999_999),
        ("System.TimeSpan", "Zero") | ("System.Web.Caching.Cache", "NoSlidingExpiration") => Value::obj(ObjData::TimeSpan(0)),
        ("System.EventArgs", "Empty") => Value::managed("System.EventArgs"),
        ("System.Decimal", "Zero") => Value::Dec(Decimal::new(0, 0)),
        ("System.Decimal", "One") => Value::Dec(Decimal::new(1, 0)),
        ("System.Decimal", "MinusOne") => Value::Dec(Decimal::new(-1, 0)),
        ("System.Type", "EmptyTypes") => Value::array("System.Type", vec![]),
        ("System.Guid", "Empty") => Value::str("00000000-0000-0000-0000-000000000000"),
        ("System.Drawing.Color", "Empty") | ("System.Web.UI.WebControls.Unit", "Empty") | ("System.Web.UI.WebControls.FontUnit", "Empty") => Value::str(""),
        ("System.IO.Path", "DirectorySeparatorChar") => Value::Char('\\' as u16),
        _ if class.starts_with("System.Web.") => return crate::webforms::static_field(class, name),
        _ => return None,
    })
}

pub fn pair(k: Value, v: Value) -> Value {
    Value::managed("System.Collections.Generic.KeyValuePair`2").with("Key", k).with("Value", v)
}

impl Vm {
    /// Enumerates any IEnumerable.
    pub fn iterate(&mut self, v: &Value) -> Result<Vec<Value>, String> {
        let Value::Obj(o) = v else {
            return match v {
                Value::Str(s) => Ok(s.encode_utf16().map(Value::Char).collect()),
                _ => Ok(Vec::new()),
            };
        };
        match &*o.lock().unwrap() {
            ObjData::List(i) | ObjData::Array { items: i, .. } => return Ok(i.clone()),
            ObjData::Enumerator { items, .. } => return Ok(items.clone()),
            ObjData::Map(m) => {
                return Ok(m
                    .pairs()
                    .into_iter()
                    .map(|(k, v)| {
                        if m.is_set {
                            k
                        } else if m.untyped {
                            Value::managed("System.Collections.DictionaryEntry").with("Key", k).with("Value", v)
                        } else {
                            pair(k, v)
                        }
                    })
                    .collect())
            }
            _ => {}
        }
        if v.f_opt("$items").is_some() {
            return Ok(v.items());
        }
        let ty = self.type_name(v);
        if self.is_user_type(&ty) && self.resolve_virtual(&ty, "GetEnumerator", 0, None).is_some() {
            let e = self.call_method(v, "GetEnumerator", vec![])?;
            let ety = self.type_name(&e);
            if !self.is_user_type(&ety) {
                return self.iterate(&e);
            }
            let mut out = Vec::new();
            let current = self.type_to_asm.get(&ety).copied().and_then(|asm_id| {
                let asm = &self.assemblies[asm_id];
                (0..asm.method_defs.len())
                    .find(|&i| {
                        let m = &asm.method_defs[i];
                        m.owner_type == ety && m.name.ends_with(".get_Current") && m.name.contains('<') || m.owner_type == ety && m.name == "get_Current"
                    })
                    .map(|m| (asm_id, m))
            });
            while self.call_method(&e, "MoveNext", vec![])?.as_bool() {
                let item = match current {
                    Some((asm_id, m)) => {
                        let ret = self.assemblies[asm_id].method_defs[m].sig.ret_type.clone();
                        let v = self.exec_method_def(asm_id, m, vec![e.clone()])?.unwrap_or(Value::Null);
                        self.coerce(v, &ret)
                    }
                    None => self.call_method(&e, "get_Current", vec![])?,
                };
                out.push(item);
                if out.len() > 1_000_000 {
                    return Err("Enumeration is too long".into());
                }
            }
            return Ok(out);
        }
        if let Some(d) = table_rows(v) {
            return Ok(d);
        }
        Ok(v.items())
    }

    fn call(&mut self, f: &Value, args: Vec<Value>) -> Result<Value, String> {
        Ok(self.invoke_delegate(f, args)?.unwrap_or(Value::Null))
    }

    fn arity(&self, f: &Value) -> usize {
        if let Value::Obj(o) = f {
            if let ObjData::Delegate { asm_id, method_token, target } = &*o.lock().unwrap() {
                if method_token >> 24 == 6 {
                    let m = &self.assemblies[*asm_id].method_defs[(method_token & 0xFF_FFFF) as usize - 1];
                    let closed = !m.sig.has_this && !target.is_null();
                    return m.sig.param_count - closed as usize;
                }
            }
        }
        1
    }

    /// String.Format with IFormattable support.
    pub fn string_format(&mut self, fmt: &str, args: &[Value]) -> Result<String, String> {
        format::composite(fmt, |i, f| match args.get(i) {
            None => throw("System.FormatException", "Index (zero based) must be greater than or equal to zero and less than the size of the argument list."),
            Some(v) => match format::value(v, f) {
                Some(s) => Ok(s),
                None => self.to_s(v),
            },
        })
    }

    /// Public properties in declaration order, base classes last (TypeDescriptor order for simple classes).
    pub fn property_names(&self, ty: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut cur = ty.to_string();
        while self.is_user_type(&cur) {
            if let Some(&asm_id) = self.type_to_asm.get(&cur) {
                let asm = &self.assemblies[asm_id];
                for (owner, name) in &asm.properties {
                    if owner == &cur {
                        if let Some(m) = asm.find_method(&cur, &format!("get_{}", name)) {
                            let md = &asm.method_defs[m];
                            if md.flags & 7 == 6 && md.flags & 0x10 == 0 && md.sig.param_count == 0 {
                                out.push((name.clone(), md.sig.ret_type.clone()));
                            }
                        }
                    }
                }
            }
            cur = self.base_of(&cur).unwrap_or_default();
        }
        out
    }

    fn json(&mut self, v: &Value) -> Result<String, String> {
        let quote = |s: &str| {
            let mut o = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' => o.push_str("\\\""),
                    '\\' => o.push_str("\\\\"),
                    '\n' => o.push_str("\\n"),
                    '\r' => o.push_str("\\r"),
                    '\t' => o.push_str("\\t"),
                    '<' | '>' | '&' | '\'' => o.push_str(&format!("\\u{:04x}", c as u32)),
                    c if (c as u32) < 32 => o.push_str(&format!("\\u{:04x}", c as u32)),
                    c => o.push(c),
                }
            }
            o + "\""
        };
        Ok(match v {
            Value::Null | Value::Ref(_) => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Str(s) => quote(s),
            Value::Char(_) => quote(&v.to_display_string()),
            Value::Enum(_, n) => n.to_string(),
            Value::Obj(_) => {
                if let Some(t) = v.ticks() {
                    return Ok(format!("\"\\/Date({})\\/\"", (t - crate::datetime::UNIX_EPOCH_TICKS) / 10_000));
                }
                if let Some(pairs) = v.map(|m| if m.is_set { None } else { Some(m.pairs()) }).flatten() {
                    let mut parts = Vec::new();
                    for (k, x) in pairs {
                        parts.push(format!("{}:{}", quote(&k.to_display_string()), self.json(&x)?));
                    }
                    return Ok(format!("{{{}}}", parts.join(",")));
                }
                let ty = self.type_name(v);
                let props = self.property_names(&ty);
                if self.is_user_type(&ty) && !props.is_empty() {
                    let mut parts = Vec::new();
                    for (n, _) in props {
                        let x = self.get_member(v, &n)?;
                        parts.push(format!("{}:{}", quote(&n), self.json(&x)?));
                    }
                    return Ok(format!("{{{}}}", parts.join(",")));
                }
                let mut parts = Vec::new();
                for x in self.iterate(v)? {
                    parts.push(self.json(&x)?);
                }
                format!("[{}]", parts.join(","))
            }
            n => n.to_display_string(),
        })
    }

    pub fn parse_as(&mut self, text: &str, ty: &str) -> Result<Value, String> {
        let t = text.trim();
        Ok(match ty {
            "System.String" => Value::str(text),
            "System.Int32" | "System.Int16" | "System.Byte" => match t.parse::<i32>() {
                Ok(n) => Value::I4(n),
                Err(_) => return if t.parse::<i64>().is_ok() { throw("System.OverflowException", "Value was either too large or too small for an Int32.") } else { bad_format() },
            },
            "System.Int64" => t.parse().map(Value::I8).or_else(|_| bad_format())?,
            "System.Double" | "System.Single" => t.replace(',', "").parse().map(Value::R8).or_else(|_| bad_format())?,
            "System.Decimal" => Decimal::parse(t).map(Value::Dec).ok_or(()).or_else(|_| bad_format())?,
            "System.Boolean" => match t.to_ascii_lowercase().as_str() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => return throw("System.FormatException", "String was not recognized as a valid Boolean."),
            },
            "System.DateTime" => match format::parse_date(t) {
                Some(d) => Value::date(d),
                None => return throw("System.FormatException", "String was not recognized as a valid DateTime."),
            },
            "System.Char" => Value::Char(text.encode_utf16().next().unwrap_or(0)),
            _ if self.is_enum(ty) => {
                let members = self.enum_members(ty);
                match t.parse::<i64>().ok().or_else(|| members.iter().find(|m| m.0.eq_ignore_ascii_case(t)).map(|m| m.1)) {
                    Some(n) => Value::Enum(ty.into(), n),
                    None => return throw("System.ArgumentException", format!("Requested value '{}' was not found.", t)),
                }
            }
            _ => match ty.strip_prefix("System.Nullable`1<").and_then(|x| x.strip_suffix('>')) {
                Some(inner) if !t.is_empty() => self.parse_as(text, inner)?,
                Some(_) => Value::Null,
                None => Value::str(text),
            },
        })
    }

    /// Convert.ChangeType.
    pub fn convert(&mut self, v: &Value, ty: &str) -> Result<Value, String> {
        Ok(match (v, ty) {
            (Value::Str(s), _) => self.parse_as(s, ty)?,
            (Value::Null, "System.String") => Value::str(""),
            (Value::Null, _) => self.default_of(ty),
            (_, "System.String") => Value::Str(self.to_s(v)?),
            (Value::R8(f), "System.Int32") => Value::I4(round_even(*f) as i32),
            (Value::Dec(d), "System.Int32") => Value::I4(d.round(0, true).trunc() as i32),
            (_, "System.Int32" | "System.Byte" | "System.Int16") => Value::I4(v.as_i32()),
            (_, "System.Int64") => Value::I8(v.as_i64()),
            (_, "System.Double" | "System.Single") => Value::R8(v.as_f64()),
            (Value::Dec(_), "System.Decimal") => v.clone(),
            (Value::R8(f), "System.Decimal") => Value::Dec(Decimal::from_f64(*f)),
            (_, "System.Decimal") => Value::Dec(Decimal::new(v.as_i64() as i128, 0)),
            (_, "System.Boolean") => Value::Bool(v.as_f64() != 0.0 || v.as_bool() && !matches!(v, Value::R8(_) | Value::Dec(_))),
            _ => self.coerce(v.clone(), ty),
        })
    }
}

fn round_even(f: f64) -> f64 {
    let r = f.round();
    if (f - f.trunc()).abs() == 0.5 && r % 2.0 != 0.0 { r - f.signum() } else { r }
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    match class {
        "System.Object" | "System.ValueType" | "System.Enum" if name != ".ctor" => object(vm, class, name, args),
        "System.String" => string(vm, name, args),
        "System.Text.StringBuilder" => builder(vm, name, args),
        "System.Decimal" => decimal(vm, name, args),
        "System.Int32" | "System.Int64" | "System.Double" | "System.Boolean" | "System.Byte" | "System.Int16" | "System.Single" | "System.UInt32" => {
            match name {
                "Parse" => Some(vm.parse_as(&s(0), class).map(Some)),
                "TryParse" => {
                    let r = vm.parse_as(&s(0), class);
                    let ok = r.is_ok() && !args[0].is_null();
                    let v = r.unwrap_or_else(|_| vm.default_of(class));
                    tri!(vm.write_ref(args.last().unwrap(), v));
                    some(ok)
                }
                "ToString" => {
                    let v = vm.coerce(a(0), class);
                    let f = match args.get(1) { Some(Value::Str(f)) => f.clone(), _ => String::new() };
                    Some(match format::value(&v, &f) { Some(t) => Ok(Some(Value::Str(t))), None => vm.to_s(&v).map(|t| Some(Value::Str(t))) })
                }
                "CompareTo" => some(a(0).compare(&a(1)) as i32),
                "Equals" => some(a(0).equals(&a(1))),
                "GetHashCode" => some(a(0).as_i32()),
                "IsNaN" => some(a(0).as_f64().is_nan()),
                "IsInfinity" => some(a(0).as_f64().is_infinite()),
                _ => None,
            }
        }
        "System.Char" => {
            let c = char::from_u32(a(0).as_i32() as u32).unwrap_or('\0');
            let c = if let Some(Value::Str(t)) = args.first() { t.chars().nth(a(1).as_i32() as usize).unwrap_or('\0') } else { c };
            match name {
                "IsDigit" | "IsNumber" => some(c.is_numeric()),
                "IsLetter" => some(c.is_alphabetic()),
                "IsLetterOrDigit" => some(c.is_alphanumeric()),
                "IsWhiteSpace" => some(c.is_whitespace()),
                "IsUpper" => some(c.is_uppercase()),
                "IsLower" => some(c.is_lowercase()),
                "IsPunctuation" => some(c.is_ascii_punctuation()),
                "ToUpper" | "ToUpperInvariant" => some(Value::Char(c.to_uppercase().next().unwrap() as u16)),
                "ToLower" | "ToLowerInvariant" => some(Value::Char(c.to_lowercase().next().unwrap() as u16)),
                "ToString" => some(c.to_string()),
                "Equals" => some(a(0).as_i32() == a(1).as_i32()),
                "CompareTo" => some(a(0).as_i32() - a(1).as_i32()),
                _ => None,
            }
        }
        "System.Math" => math(name, args),
        "System.Convert" => match name {
            "ToString" => {
                let r = if args[0].is_null() { Ok(String::new()) } else { vm.to_s(&args[0]) };
                Some(r.map(|t| Some(Value::Str(t))))
            }
            "IsDBNull" => some(args[0].is_null()),
            "ChangeType" => Some(vm.convert(&args[0], &s(1)).map(Some)),
            "ToBase64String" | "FromBase64String" | "FromBase64CharArray" => None,
            _ => {
                let ty = format!("System.{}", name.strip_prefix("To")?);
                Some(vm.convert(&args[0], &ty).map(Some))
            }
        },
        "System.DateTime" => datetime(vm, name, args),
        "System.TimeSpan" => {
            let t = a(0).ticks().unwrap_or(0);
            let span = |t: i64| Value::obj(ObjData::TimeSpan(t));
            let unit = |n: &str| match n { "Days" => format::TICKS_PER_DAY, "Hours" => 3600 * TICKS_PER_SEC, "Minutes" => 60 * TICKS_PER_SEC, "Seconds" => TICKS_PER_SEC, _ => 10_000 };
            match name {
                ".ctor" if args.len() == 2 => some(span(a(1).as_i64())),
                ".ctor" if args.len() == 4 => some(span((a(1).as_i64() * 3600 + a(2).as_i64() * 60 + a(3).as_i64()) * TICKS_PER_SEC)),
                ".ctor" => some(span(((a(1).as_i64() * 24 + a(2).as_i64()) * 3600 + a(3).as_i64() * 60 + a(4).as_i64()) * TICKS_PER_SEC)),
                "ToString" => some(format::timespan(t)),
                "Add" | "op_Addition" => some(span(t + a(1).ticks()?)),
                "Subtract" | "op_Subtraction" => some(span(t - a(1).ticks()?)),
                "op_Equality" | "Equals" => some(t == a(1).ticks().unwrap_or(-1)),
                "CompareTo" => some(a(0).compare(&a(1)) as i32),
                "get_Days" => some((t / unit("Days")) as i32),
                "get_Hours" => some((t / unit("Hours") % 24) as i32),
                "get_Minutes" => some((t / unit("Minutes") % 60) as i32),
                "get_Seconds" => some((t / unit("Seconds") % 60) as i32),
                "get_Milliseconds" => some((t / 10_000 % 1000) as i32),
                _ => {
                    if let Some(u) = name.strip_prefix("get_Total") { return some(t as f64 / unit(u) as f64); }
                    if let Some(u) = name.strip_prefix("From").filter(|u| *u != "Ticks") { return some(span((a(0).as_f64() * unit(u) as f64) as i64)); }
                    None
                }
            }
        }
        "System.Array" => array(vm, name, args),
        "System.Nullable`1" => match name {
            ".ctor" if matches!(args[0], Value::Ref(_)) => { let v = nullable_value(vm, a(1)); tri!(vm.write_ref(&args[0], v)); VOID }
            ".ctor" => some(nullable_value(vm, a(1))),
            "get_HasValue" => some(!args[0].is_null()),
            "get_Value" if args[0].is_null() => Some(throw("System.InvalidOperationException", "Nullable object must have a value.")),
            "get_Value" => some(a(0)),
            "GetValueOrDefault" => some(if args[0].is_null() { if args.len() > 1 { a(1) } else { let t = vm.web.type_args.first().cloned().unwrap_or_default(); vm.default_of(&t) } } else { a(0) }),
            "ToString" => Some(vm.to_s(&args[0]).map(|t| Some(Value::Str(t)))),
            "Equals" => some(args[0].equals(&args[1])),
            _ => None,
        },
        "System.Delegate" | "System.MulticastDelegate" => {
            let parts = |v: &Value| match v {
                Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Multicast(l) => l.clone(), _ => vec![v.clone()] },
                _ => Vec::new(),
            };
            let same = |x: &Value, y: &Value| match (x, y) {
                (Value::Obj(p), Value::Obj(q)) => Arc::ptr_eq(p, q) || {
                    let key = |o: &Arc<std::sync::Mutex<ObjData>>| match &*o.lock().unwrap() { ObjData::Delegate { asm_id, method_token, target } => Some((*asm_id, *method_token, match &**target { Value::Obj(t) => Arc::as_ptr(t) as usize, _ => 0 })), _ => None };
                    key(p) == key(q)
                },
                _ => false,
            };
            match name {
                "Combine" => { let mut l = parts(&a(0)); l.extend(parts(&a(1))); some(match l.len() { 0 => Value::Null, 1 => l.remove(0), _ => Value::obj(ObjData::Multicast(l)) }) }
                "Remove" => { let mut l = parts(&a(0)); let gone = a(1); if let Some(i) = l.iter().rposition(|x| same(x, &gone)) { l.remove(i); } some(match l.len() { 0 => Value::Null, 1 => l.remove(0), _ => Value::obj(ObjData::Multicast(l)) }) }
                "op_Equality" | "Equals" => some(same(&a(0), &a(1))),
                "DynamicInvoke" => { let list = a(1).items(); Some(vm.invoke_delegate(&a(0), list)) }
                _ => None,
            }
        }
        "System.Threading.Interlocked" => {
            let cur = tri!(vm.read_maybe_ref(&args[0]));
            match name {
                "CompareExchange" => { let hit = cur.same(&args[2]) || cur.is_null() && args[2].is_null() || !matches!(cur, Value::Obj(_)) && cur.equals(&args[2]); if hit { tri!(vm.write_ref(&args[0], a(1))); } some(cur) }
                "Exchange" => { tri!(vm.write_ref(&args[0], a(1))); some(cur) }
                "Increment" | "Decrement" => { let v = tri!(crate::vm::arith(cur, Value::I4(1), if name == "Increment" { '+' } else { '-' })); tri!(vm.write_ref(&args[0], v.clone())); some(v) }
                _ => None,
            }
        }
        "System.Type" | "System.Reflection.MemberInfo" if args.first().map(|v| v.is_str()).unwrap_or(false) => {
            let full = s(0);
            match name {
                "get_Name" => some(full.rsplit(['.', '+']).next().unwrap_or("")),
                "get_FullName" | "ToString" => some(full),
                "get_Namespace" => some(full.rsplit_once('.').map(|x| x.0).unwrap_or("")),
                "get_IsEnum" => some(vm.is_enum(&full)),
                "IsInstanceOfType" => some(vm.is_instance(&a(1), &full)),
                "IsAssignableFrom" => some(vm.is_type(&s(1), &full)),
                "get_BaseType" => some(vm.base_of(&full).map(Value::Str).unwrap_or(Value::Null)),
                "Equals" => some(full == s(1)),
                _ => None,
            }
        }
        "System.Runtime.CompilerServices.RuntimeHelpers" if name == "InitializeArray" => {
            let packed = a(1).as_i64() as u64;
            let asm_id = (packed >> 32) as usize;
            let tok = (packed & 0xFF_FFFF) as usize;
            let asm = vm.assemblies.get(asm_id)?;
            let off = *asm.field_data.get(&(tok.checked_sub(1)?))?;
            if let Value::Obj(o) = &args[0] {
                if let ObjData::Array { elem_type, items } = &mut *o.lock().unwrap() {
                    let d = &asm.data[off..];
                    let read = |i: usize, n: usize| -> [u8; 8] { let mut b = [0u8; 8]; b[..n].copy_from_slice(&d[i * n..i * n + n]); b };
                    for (i, it) in items.iter_mut().enumerate() {
                        *it = match elem_type.split('|').next().unwrap() {
                            "System.Byte" | "System.SByte" => Value::I4(d[i] as i32),
                            "System.Boolean" => Value::Bool(d[i] != 0),
                            "System.Char" => Value::Char(u64::from_le_bytes(read(i, 2)) as u16),
                            "System.Int16" => Value::I4(u64::from_le_bytes(read(i, 2)) as i16 as i32),
                            "System.Int64" | "System.UInt64" => Value::I8(i64::from_le_bytes(read(i, 8))),
                            "System.Double" => Value::R8(f64::from_le_bytes(read(i, 8))),
                            "System.Single" => Value::R8(f32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap()) as f64),
                            _ => Value::I4(u64::from_le_bytes(read(i, 4)) as i32),
                        };
                    }
                }
            }
            VOID
        }
        "System.Environment" => match name { "get_NewLine" => some("\r\n"), "get_MachineName" => some("localhost"), "get_CurrentManagedThreadId" => some(1), "get_TickCount" => some(1), _ => None },
        "System.Globalization.CultureInfo" | "System.Threading.Thread" => match name {
            "get_CurrentCulture" | "get_CurrentUICulture" | "get_InvariantCulture" | "GetCultureInfo" | ".ctor" => some(Value::managed("System.Globalization.CultureInfo")),
            "get_CurrentThread" => some(Value::managed("System.Threading.Thread")),
            "get_Name" => some("en-US"),
            "Sleep" => { std::thread::sleep(std::time::Duration::from_millis(a(0).as_i32().clamp(0, 10_000) as u64)); VOID }
            n if n.starts_with("set_") => VOID,
            _ => None,
        },
        "System.StringComparer" => some(Value::managed("System.StringComparer").with("ignore", Value::Bool(name.contains("IgnoreCase")))),
        "System.Text.Encoding" if name == "GetString" => {
            let b: Vec<u8> = a(1).items().iter().map(|v| v.as_i32() as u8).collect();
            let b = if args.len() > 3 { b[a(2).as_i32() as usize..][..a(3).as_i32() as usize].to_vec() } else { b };
            some(String::from_utf8_lossy(&b).into_owned())
        }
        "System.Text.Encoding" if matches!(name, "get_ASCII" | "get_Unicode" | "get_Default") => some(Value::obj(ObjData::Encoding("utf-8".into()))),
        "System.Linq.Enumerable" => linq(vm, name, args),
        "System.Linq.IGrouping`2" if name == "get_Key" => some(a(0).get("Key")),
        "System.Collections.Specialized.NameValueCollection" | "System.Collections.Specialized.NameObjectCollectionBase" | "System.Collections.Specialized.NameObjectCollectionBase+KeysCollection"
            if args.first().map(|v| v.is_managed() || v.is_null()).unwrap_or(false) => name_value(name, args),
        "System.Xml.Linq.XElement" | "System.Xml.Linq.XContainer" | "System.Xml.Linq.XAttribute" | "System.Xml.Linq.XDocument" | "System.Xml.Linq.XName" | "System.Xml.Linq.XObject" => xlinq(vm, name, args),
        "System.Web.Script.Serialization.JavaScriptSerializer" => match name { "Serialize" => Some(vm.json(&args[1]).map(|t| Some(Value::Str(t)))), ".ctor" => some(Value::managed(class)), _ => None },
        "System.Text.RegularExpressions.Regex" | "System.Text.RegularExpressions.Match" | "System.Text.RegularExpressions.Group" | "System.Text.RegularExpressions.Capture" | "System.Text.RegularExpressions.MatchCollection" => regex(vm, name, args),
        "System.Random" => match name { ".ctor" => some(Value::managed(class)), "Next" => { let (lo, hi) = match args.len() { 3 => (a(1).as_i64(), a(2).as_i64()), 2 => (0, a(1).as_i64()), _ => (0, i32::MAX as i64) }; some((lo + (rand::random::<u32>() as i64) % (hi - lo).max(1)) as i32) }, "NextDouble" => some(rand::random::<f64>()), _ => None },
        "System.GC" | "System.Diagnostics.Debug" | "System.Diagnostics.Trace" => VOID,
        c if c.starts_with("System.Data.") && !c.contains("SQLite") => data(vm, c, name, args),
        "System.Data.SQLite.SQLiteDataAdapter" if name == "Fill" => data(vm, class, name, args),
        c if c.starts_with("System.Collections.") && !args.first().map(|v| v.ftype().starts_with("System.Net.Mail.")).unwrap_or(false) => collection(vm, c, name, args),
        c if c.starts_with("System.Collections.") && name == "get_Item" => some(a(0).items().get(a(1).as_i32() as usize).cloned().unwrap_or(Value::Null)),
        c if crate::webforms::types::is_a(c, "System.Exception") && !vm.is_user_type(c) => exception(vm, c, name, args),
        c if c.contains('[') && c.ends_with(']') => multi_array(vm, c, name, args),
        "System.Threading.Monitor" => match name { "Enter" => { if args.len() == 2 { tri!(vm.write_ref(&args[1], Value::Bool(true))); } VOID } "Exit" => VOID, _ => None },
        "System.IDisposable" if name == "Dispose" => {
            let ty = vm.type_name(&args[0]);
            if vm.is_user_type(&ty) || ty.starts_with("System.Object") { None } else { VOID }
        }
        "System.IComparable" | "System.IComparable`1" if name == "CompareTo" => some(a(0).compare(&a(1)) as i32),
        "System.IFormattable" if name == "ToString" => some(format::value(&a(0), &s(1)).unwrap_or_default()),
        _ => None,
    }
}

fn nullable_value(vm: &Vm, v: Value) -> Value {
    match vm.web.type_args.first() { Some(t) => vm.coerce(v, t), None => v }
}

fn object(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    match name {
        "ToString" => {
            if class == "System.Object" && !vm.strict && matches!(&args[0], Value::Obj(_)) { return None; }
            if args.len() > 1 { if let Value::Enum(t, n) = &args[0] { return some(if a(1).to_display_string().eq_ignore_ascii_case("d") { n.to_string() } else { vm.enum_text(t, *n) }); } }
            // Called from an override through base.ToString(): avoid dispatching to the override again.
            let ty = vm.type_name(&args[0]);
            if vm.is_user_type(&ty) && !matches!(args[0], Value::Enum(..)) { return some(ty); }
            Some(vm.to_s(&args[0]).map(|s| Some(Value::Str(s))))
        }
        "GetType" => { let t = vm.type_name(&args[0]); some(t) }
        "Equals" => {
            if args[0].equals(&args[1]) { return some(true); }
            if let (Value::Obj(x), Value::Obj(y)) = (&args[0], &args[1]) {
                let (tx, ty) = (vm.type_name(&args[0]), vm.type_name(&args[1]));
                if tx == ty && vm.base_of(&tx).as_deref() == Some("System.ValueType") {
                    let f = |o: &Arc<std::sync::Mutex<ObjData>>| match &*o.lock().unwrap() { ObjData::Managed { fields, .. } => fields.clone(), _ => HashMap::new() };
                    let (fx, fy) = (f(x), f(y));
                    return some(fx.len() == fy.len() && fx.iter().all(|(k, v)| fy.get(k).map(|w| v.equals(w)).unwrap_or(false)));
                }
            }
            some(false)
        }
        "ReferenceEquals" => some(args[0].same(&args[1]) || args[0].is_null() && args[1].is_null()),
        "GetHashCode" => some(match &args[0] { Value::Obj(o) => Arc::as_ptr(o) as *const () as usize as i32, Value::Str(s) => s.bytes().fold(5381i32, |h, b| h.wrapping_mul(33) ^ b as i32), v => v.as_i32() }),
        "MemberwiseClone" => {
            let Value::Obj(o) = &args[0] else { return some(a(0)) };
            let copy = match &*o.lock().unwrap() { ObjData::Managed { type_name, fields } => ObjData::Managed { type_name: type_name.clone(), fields: fields.clone() }, _ => return None };
            some(Value::obj(copy))
        }
        "Finalize" => VOID,
        "Parse" | "ToObject" => { let t = a(0).to_display_string(); let v = a(1); if v.is_str() { let mut r = vm.parse_as(&v.to_display_string(), &t); if r.is_err() && v.to_display_string().contains(',') { let m = vm.enum_members(&t); let n = v.to_display_string().split(',').filter_map(|p| m.iter().find(|x| x.0 == p.trim()).map(|x| x.1)).fold(0, |x, y| x | y); r = Ok(Value::Enum(t.as_str().into(), n)); } Some(r.map(Some)) } else { some(Value::Enum(t.as_str().into(), v.as_i64())) } }
        "TryParse" => { let t = vm.web.type_args.first().cloned().unwrap_or_default(); let r = vm.parse_as(&a(0).to_display_string(), &t); let ok = r.is_ok(); if let Err(e) = vm.write_ref(args.last().unwrap(), r.unwrap_or(Value::I4(0))) { return Some(Err(e)); } some(ok) }
        "GetNames" => { let m = vm.enum_members(&a(0).to_display_string()); some(Value::array("System.String", m.into_iter().map(|x| Value::Str(x.0)).collect())) }
        "GetValues" => { let t = a(0).to_display_string(); let m = vm.enum_members(&t); some(Value::array(&t, m.into_iter().map(|x| Value::Enum(t.as_str().into(), x.1)).collect())) }
        "GetName" => { let t = a(0).to_display_string(); let m = vm.enum_members(&t); some(m.into_iter().find(|x| x.1 == a(1).as_i64()).map(|x| Value::Str(x.0)).unwrap_or(Value::Null)) }
        "IsDefined" => { let t = a(0).to_display_string(); let m = vm.enum_members(&t); let v = a(1); some(m.iter().any(|x| if v.is_str() { Value::str(x.0.as_str()).equals(&v) } else { x.1 == v.as_i64() })) }
        "HasFlag" => some(a(0).as_i64() & a(1).as_i64() == a(1).as_i64()),
        _ => None,
    }
}

fn chars_of(v: &Value) -> Vec<char> {
    match v {
        Value::Char(_) | Value::I4(_) => char::from_u32(v.as_i32() as u32).into_iter().collect(),
        Value::Str(s) => s.chars().collect(),
        _ => v.items().iter().filter_map(|c| char::from_u32(c.as_i32() as u32)).collect(),
    }
}

fn text_of(v: &Value) -> String {
    match v { Value::I4(n) => char::from_u32(*n as u32).map(String::from).unwrap_or_default(), _ => v.to_display_string() }
}

fn string(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let ignore = |v: Value| match v { Value::Bool(b) => b, v => matches!(v.as_i32(), 1 | 3 | 5) };
    let range = || throw("System.ArgumentOutOfRangeException", "Index was out of range.");
    let utf = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
    let back = |u: &[u16]| String::from_utf16_lossy(u);
    match name {
        ".ctor" => some(match args.len() {
            3 => chars_of(&a(1)).iter().collect::<String>().repeat(a(2).as_i32().max(0) as usize),
            4 => chars_of(&a(1)).into_iter().skip(a(2).as_i32() as usize).take(a(3).as_i32() as usize).collect(),
            _ => chars_of(&a(1)).into_iter().collect(),
        }),
        "Concat" => {
            let parts = if args.len() == 1 && !args[0].is_str() { tri!(vm.iterate(&args[0])) } else { args.to_vec() };
            let mut out = String::new();
            for p in &parts { if !p.is_null() { out.push_str(&tri!(vm.to_s(p))); } }
            some(out)
        }
        "Format" => {
            let k = !args[0].is_str() as usize;
            let rest = if args.len() == k + 2 && matches!(&args[k + 1], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { .. })) { args[k + 1].items() } else { args[k + 1..].to_vec() };
            Some(vm.string_format(&s(k), &rest).map(|t| Some(Value::Str(t))))
        }
        "Join" => {
            let list = if args.len() == 2 { tri!(vm.iterate(&args[1])) } else { a(1).items().into_iter().skip(a(2).as_i32() as usize).take(a(3).as_i32() as usize).collect() };
            let mut parts = Vec::new();
            for p in &list { parts.push(if p.is_null() { String::new() } else { tri!(vm.to_s(p)) }); }
            some(parts.join(&s(0)))
        }
        "Split" => {
            let (count, opts) = match args.len() { 4 => (a(2).as_i32().max(0) as usize, a(3).as_i32()), 3 => if matches!(args[2], Value::I4(_)) && !matches!(&args[1], Value::Obj(_)) { (usize::MAX, a(2).as_i32()) } else { (usize::MAX, a(2).as_i32()) }, _ => (usize::MAX, 0) };
            let text = s(0);
            let seps: Vec<String> = match &args[1] {
                Value::Obj(_) => a(1).items().iter().map(text_of).filter(|x| !x.is_empty()).collect(),
                Value::Null => vec![],
                v => vec![text_of(v)],
            };
            let mut parts = Vec::new();
            let (mut last, mut i) = (0, 0);
            while i < text.len() {
                if parts.len() + 1 >= count { break; }
                let rest = &text[i..];
                let hit = if seps.is_empty() { rest.chars().next().filter(|c| c.is_whitespace()).map(|c| c.len_utf8()) } else { seps.iter().find(|x| rest.starts_with(x.as_str())).map(|x| x.len()) };
                match hit {
                    Some(n) => { if opts & 1 == 0 || last < i { parts.push(text[last..i].to_string()); } i += n; last = i; }
                    None => i += rest.chars().next().unwrap().len_utf8(),
                }
            }
            if opts & 1 == 0 || last < text.len() { parts.push(text[last..].to_string()); }
            some(Value::array("System.String", parts.into_iter().map(Value::Str).collect()))
        }
        "Contains" => some(s(0).contains(&text_of(&args[1]))),
        "IndexOf" | "LastIndexOf" => {
            let (t, n) = (utf(&s(0)), utf(&text_of(&args[1])));
            let mut start = 0;
            let mut ic = false;
            for v in &args[2..] { match v { Value::I4(k) if args.len() == 3 && args[1].is_str() && *k <= 5 && name == "IndexOf" && false => ic = ignore(v.clone()), Value::I4(k) => start = *k as usize, _ => {} } }
            if args.len() == 3 && args[1].is_str() && a(2).as_i32() == 5 { ic = true; start = 0; }
            let low = |u: &[u16]| if ic { utf(&back(u).to_lowercase()) } else { u.to_vec() };
            let (t, n) = (low(&t), low(&n));
            if n.is_empty() { return some(if name == "IndexOf" { start } else { t.len().saturating_sub(1) }); }
            let mut hits = (0..(t.len() + 1).saturating_sub(n.len())).filter(|&i| t[i..i + n.len()] == n[..]);
            some(if name == "IndexOf" { hits.find(|&i| i >= start) } else { hits.last() }.map(|i| i as i32).unwrap_or(-1))
        }
        "IndexOfAny" => { let set = chars_of(&a(1)); some(s(0).chars().position(|c| set.contains(&c)).map(|i| i as i32).unwrap_or(-1)) }
        "Substring" | "Remove" => {
            let t = utf(&s(0));
            let (i, n) = (a(1).as_i32(), if args.len() > 2 { a(2).as_i32() } else { t.len() as i32 - a(1).as_i32() });
            if i < 0 || n < 0 || (i + n) as usize > t.len() { return Some(range()); }
            let (i, n) = (i as usize, n as usize);
            some(if name == "Substring" { back(&t[i..i + n]) } else { back(&[&t[..i], &t[i + n..]].concat()) })
        }
        "Insert" => { let t = utf(&s(0)); let i = a(1).as_i32() as usize; if i > t.len() { return Some(range()); } some(back(&[&t[..i], &utf(&s(2)), &t[i..]].concat())) }
        "PadLeft" | "PadRight" => {
            let t = s(0);
            let c = if args.len() > 2 { chars_of(&a(2)).first().copied().unwrap_or(' ') } else { ' ' };
            let pad: String = std::iter::repeat(c).take((a(1).as_i32().max(0) as usize).saturating_sub(t.chars().count())).collect();
            some(if name == "PadLeft" { pad + &t } else { t + &pad })
        }
        "Replace" => some(s(0).replace(&text_of(&args[1]), &if args[2].is_null() { String::new() } else { text_of(&args[2]) })),
        "Trim" if args.len() > 1 && !args[1].is_null() => { let set = chars_of(&a(1)); some(s(0).trim_matches(|c| set.contains(&c))) }
        "TrimEnd" if args.len() > 1 && !args[1].is_null() => { let set = chars_of(&a(1)); some(s(0).trim_end_matches(|c| set.contains(&c))) }
        "TrimStart" if args.len() > 1 && !args[1].is_null() => { let set = chars_of(&a(1)); some(s(0).trim_start_matches(|c| set.contains(&c))) }
        "CompareTo" => some(compare_text(&s(0), &s(1)) as i32),
        "Compare" => { let ic = args.get(2).map(|v| ignore(v.clone())).unwrap_or(false); some(if ic { s(0).to_lowercase().cmp(&s(1).to_lowercase()) } else { compare_text(&s(0), &s(1)) } as i32) }
        "CompareOrdinal" => some(s(0).cmp(&s(1)) as i32),
        "StartsWith" | "EndsWith" => {
            let ic = args.get(2).map(|v| ignore(v.clone())).unwrap_or(false);
            let (t, p) = if ic { (s(0).to_lowercase(), s(1).to_lowercase()) } else { (s(0), text_of(&args[1])) };
            some(if name == "StartsWith" { t.starts_with(&p) } else { t.ends_with(&p) })
        }
        "get_Chars" => match s(0).encode_utf16().nth(a(1).as_i32() as usize) { Some(c) => some(Value::Char(c)), None => Some(throw("System.IndexOutOfRangeException", "Index was outside the bounds of the array.")) },
        "ToCharArray" => some(Value::array("System.Char", s(0).encode_utf16().map(Value::Char).collect())),
        "ToString" | "Clone" | "Copy" | "Intern" => some(a(0)),
        "GetHashCode" => some(s(0).bytes().fold(5381i32, |h, b| h.wrapping_mul(33) ^ b as i32)),
        "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: s(0).encode_utf16().map(Value::Char).collect(), index: -1 })),
        _ => None,
    }
}

fn builder(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let edit = |f: &mut dyn FnMut(&mut String)| if let Value::Obj(o) = &args[0] { if let ObjData::StringBuilder(b) = &mut *o.lock().unwrap() { f(b); } };
    let add;
    match name {
        "Append" if args.len() == 3 => add = a(1).to_display_string().repeat(a(2).as_i32() as usize),
        "Append" => add = if args[1].is_null() { String::new() } else { tri!(vm.to_s(&args[1])) },
        "AppendLine" => add = if args.len() > 1 { a(1).to_display_string() } else { String::new() } + "\r\n",
        "AppendFormat" => {
            let k = 1 + !args[1].is_str() as usize;
            let rest = if args.len() == k + 2 && matches!(&args[k + 1], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { .. })) { args[k + 1].items() } else { args[k + 1..].to_vec() };
            add = tri!(vm.string_format(&args[k].to_display_string(), &rest));
        }
        "Insert" => { let t = tri!(vm.to_s(&args[2])); edit(&mut |b| { let i = b.char_indices().nth(a(1).as_i32() as usize).map(|x| x.0).unwrap_or(b.len()); b.insert_str(i, &t); }); return some(a(0)); }
        "Replace" => { let (x, y) = (text_of(&args[1]), text_of(&args[2])); edit(&mut |b| *b = b.replace(&x, &y)); return some(a(0)); }
        "Remove" => { edit(&mut |b| { let c: Vec<char> = b.chars().collect(); let (i, n) = (a(1).as_i32() as usize, a(2).as_i32() as usize); *b = c[..i].iter().chain(&c[i + n..]).collect(); }); return some(a(0)); }
        "Clear" => { edit(&mut |b| b.clear()); return some(a(0)); }
        "get_Length" => { let mut n = 0; edit(&mut |b| n = b.encode_utf16().count()); return some(n); }
        "set_Length" => { edit(&mut |b| *b = b.chars().take(a(1).as_i32() as usize).collect()); return VOID; }
        _ => return None,
    }
    edit(&mut |b| b.push_str(&add));
    some(a(0))
}

fn dec(v: &Value) -> Decimal {
    match v { Value::Dec(d) => *d, Value::R8(f) => Decimal::from_f64(*f), Value::Null => Decimal::new(0, 0), v => Decimal::new(v.as_i64() as i128, 0) }
}

fn decimal(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let (x, y) = (args.first().map(dec)?, args.get(1).map(dec).unwrap_or(Decimal::new(0, 0)));
    let d = |d: Decimal| some(Value::Dec(d));
    let zero = || Some(throw("System.DivideByZeroException", "Attempted to divide by zero."));
    match name {
        ".ctor" => {
            let v = if args.len() == 6 {
                let p = |i: usize| args[i].as_i32() as u32 as i128;
                let m = p(1) | p(2) << 32 | p(3) << 64;
                Decimal::new(if args[4].as_bool() { -m } else { m }, args[5].as_i32() as u32)
            } else { y };
            if let Value::Ref(_) = args[0] { tri!(vm.write_ref(&args[0], Value::Dec(v))); return VOID; }
            d(v)
        }
        "op_Addition" | "Add" => d(x.add(y)),
        "op_Subtraction" | "Subtract" => d(x.sub(y)),
        "op_Multiply" | "Multiply" => d(x.mul(y)),
        "op_Division" | "Divide" => x.div(y).map(d).unwrap_or_else(zero),
        "op_Modulus" | "Remainder" => x.rem(y).map(d).unwrap_or_else(zero),
        "op_UnaryNegation" | "Negate" => d(x.neg()),
        "op_Increment" => d(x.add(Decimal::new(1, 0))),
        "op_Decrement" => d(x.sub(Decimal::new(1, 0))),
        "op_Implicit" => d(x),
        "op_Explicit" => some(if matches!(args[0], Value::Dec(_)) { if vm.web.ret_hint.ends_with("Double") { Value::R8(x.to_f64()) } else { Value::I4(x.trunc() as i32) } } else { Value::Dec(x) }),
        "ToInt32" => some(x.trunc() as i32),
        "ToDouble" => some(x.to_f64()),
        "op_Equality" | "Equals" => some(x.cmp(y).is_eq()),
        "op_Inequality" => some(x.cmp(y).is_ne()),
        "op_LessThan" => some(x.cmp(y).is_lt()),
        "op_LessThanOrEqual" => some(x.cmp(y).is_le()),
        "op_GreaterThan" => some(x.cmp(y).is_gt()),
        "op_GreaterThanOrEqual" => some(x.cmp(y).is_ge()),
        "CompareTo" | "Compare" => some(x.cmp(y) as i32),
        "Round" => d(x.round(args.get(1).map(|v| v.as_i32() as u32).unwrap_or(0), args.len() < 3)),
        "Floor" => { let t = Decimal::new(x.trunc(), 0); d(if t.cmp(x).is_gt() { t.sub(Decimal::new(1, 0)) } else { t }) }
        "Truncate" => d(Decimal::new(x.trunc(), 0)),
        "Parse" => Some(vm.parse_as(&args[0].to_display_string(), "System.Decimal").map(Some)),
        "TryParse" => { let r = Decimal::parse(&args[0].to_display_string()); tri!(vm.write_ref(args.last().unwrap(), Value::Dec(r.unwrap_or(Decimal::new(0, 0))))); some(r.is_some()) }
        "ToString" => some(format::number(&Value::Dec(x), &match args.get(1) { Some(Value::Str(f)) => f.clone(), _ => String::new() })),
        "GetHashCode" => some(x.trunc() as i32),
        _ => None,
    }
}

fn math(name: &str, args: &[Value]) -> Option<Ret> {
    let x = &args[0];
    let f = x.as_f64();
    if let Value::Dec(d) = x {
        return match name {
            "Round" => some(Value::Dec(d.round(args.get(1).map(|v| v.as_i32() as u32).unwrap_or(0), args.len() < 3))),
            "Abs" => some(Value::Dec(if d.mant < 0 { d.neg() } else { *d })),
            "Max" => some(if d.cmp(dec(&args[1])).is_ge() { x.clone() } else { args[1].clone() }),
            "Min" => some(if d.cmp(dec(&args[1])).is_le() { x.clone() } else { args[1].clone() }),
            "Floor" => { let t = Decimal::new(d.trunc(), 0); some(Value::Dec(if t.cmp(*d).is_gt() { t.sub(Decimal::new(1, 0)) } else { t })) }
            "Ceiling" => { let t = Decimal::new(d.trunc(), 0); some(Value::Dec(if t.cmp(*d).is_lt() { t.add(Decimal::new(1, 0)) } else { t })) }
            _ => None,
        };
    }
    some(match name {
        "Max" => if x.compare(&args[1]).is_ge() { x.clone() } else { args[1].clone() },
        "Min" => if x.compare(&args[1]).is_le() { x.clone() } else { args[1].clone() },
        "Abs" => match x { Value::R8(f) => Value::R8(f.abs()), Value::I8(n) => Value::I8(n.abs()), v => Value::I4(v.as_i32().abs()) },
        "Sign" => Value::I4(if f > 0.0 { 1 } else if f < 0.0 { -1 } else { 0 }),
        "Sqrt" => Value::R8(f.sqrt()), "Pow" => Value::R8(f.powf(args[1].as_f64())), "Floor" => Value::R8(f.floor()), "Ceiling" => Value::R8(f.ceil()),
        "Truncate" => Value::R8(f.trunc()), "Sin" => Value::R8(f.sin()), "Cos" => Value::R8(f.cos()), "Tan" => Value::R8(f.tan()), "Atan2" => Value::R8(f.atan2(args[1].as_f64())),
        "Exp" => Value::R8(f.exp()), "Log" => Value::R8(if args.len() > 1 { f.log(args[1].as_f64()) } else { f.ln() }), "Log10" => Value::R8(f.log10()),
        "Round" => { let digits = args.get(1).map(|v| v.as_i32()).unwrap_or(0); let p = 10f64.powi(digits); Value::R8(if args.len() > 2 { (f * p).round() / p } else { round_even(f * p) / p }) }
        _ => return None,
    })
}

fn datetime(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    if name == ".ctor" {
        let n: Vec<i64> = args[1..].iter().map(|v| v.as_i64()).collect();
        let t = if n.len() == 1 { n[0] } else {
            if !(1..=12).contains(&n[1]) || n[2] < 1 || n[2] > format::days_in_month(n[0], n[1]) { return Some(throw("System.ArgumentOutOfRangeException", "Year, Month, and Day parameters describe an un-representable DateTime.")); }
            let g = |i: usize| n.get(i).copied().unwrap_or(0);
            format::ymd_to_ticks(n[0], n[1], n[2]) + (g(3) * 3600 + g(4) * 60 + g(5)) * TICKS_PER_SEC + if n.len() > 7 { g(6) * 10_000 } else { 0 }
        };
        if let Value::Ref(_) = args[0] { tri!(vm.write_ref(&args[0], Value::date(t))); return VOID; }
        return some(Value::date(t));
    }
    let t = a(0).ticks().unwrap_or(0);
    let (y, m, d, h, mi, s) = ticks_to_ymdhms(t);
    let day = format::TICKS_PER_DAY;
    let months = |n: i64| {
        let total = y * 12 + m as i64 - 1 + n;
        let (y2, m2) = (total.div_euclid(12), total.rem_euclid(12) + 1);
        Value::date(format::ymd_to_ticks(y2, m2, (d as i64).min(format::days_in_month(y2, m2))) + t % day)
    };
    match name {
        "get_Today" => some(Value::date(crate::datetime::now_utc_ticks() / day * day)),
        "get_Date" => some(Value::date(t / day * day)),
        "get_Hour" => some(h as i32),
        "get_Minute" => some(mi as i32),
        "get_Second" => some(s as i32),
        "get_Millisecond" => some((t / 10_000 % 1000) as i32),
        "get_TimeOfDay" => some(Value::obj(ObjData::TimeSpan(t % day))),
        "get_DayOfWeek" => some(Value::Enum("System.DayOfWeek".into(), format::day_of_week(t) as i64)),
        "get_DayOfYear" => some(((t / day) - format::ymd_to_ticks(y, 1, 1) / day + 1) as i32),
        "AddYears" => some(months(a(1).as_i64() * 12)),
        "AddMonths" => some(months(a(1).as_i64())),
        "AddMilliseconds" => some(Value::date(t + (a(1).as_f64() * 10_000.0) as i64)),
        "AddTicks" => some(Value::date(t + a(1).as_i64())),
        "Subtract" | "op_Subtraction" => {
            let span = matches!(&args[1], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::TimeSpan(_)));
            some(if span { Value::date(t - a(1).ticks()?) } else { Value::obj(ObjData::TimeSpan(t - a(1).ticks()?)) })
        }
        "op_Addition" => some(Value::date(t + a(1).ticks()?)),
        "op_Inequality" => some(!a(0).equals(&a(1))),
        "op_GreaterThanOrEqual" => some(a(0).compare(&a(1)).is_ge()),
        "op_LessThanOrEqual" => some(a(0).compare(&a(1)).is_le()),
        "Equals" => some(a(0).equals(&a(1))),
        "CompareTo" | "Compare" => some(a(0).compare(&a(1)) as i32),
        "DaysInMonth" => some(format::days_in_month(a(0).as_i64(), a(1).as_i64()) as i32),
        "IsLeapYear" => some(format::days_in_month(a(0).as_i64(), 2) == 29),
        "Parse" | "ParseExact" => Some(vm.parse_as(&a(0).to_display_string(), "System.DateTime").map(Some)),
        "TryParse" | "TryParseExact" => { let r = format::parse_date(&a(0).to_display_string()); tri!(vm.write_ref(args.last().unwrap(), Value::date(r.unwrap_or(0)))); some(r.is_some()) }
        "ToString" if vm.strict || args.len() > 1 => some(format::date(t, &match args.get(1) { Some(Value::Str(f)) => f.clone(), _ => String::new() })),
        "ToShortDateString" => some(format::date(t, "d")),
        "ToLongDateString" => some(format::date(t, "D")),
        "ToShortTimeString" => some(format::date(t, "t")),
        "ToLongTimeString" => some(format::date(t, "T")),
        "ToUniversalTime" | "ToLocalTime" => some(a(0)),
        "SpecifyKind" => some(a(0)),
        "GetHashCode" => some(t as i32),
        _ => None,
    }
}

fn sort_values(vm: &mut Vm, items: &mut Vec<Value>, by: Option<&Value>) -> Result<(), String> {
    // Insertion into a sorted vector keeps the comparison callback free of borrow problems.
    let mut out: Vec<Value> = Vec::with_capacity(items.len());
    for v in items.drain(..) {
        let (mut lo, mut hi) = (0, out.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            let c = match by {
                Some(f) => vm.call(f, vec![out[mid].clone(), v.clone()])?.as_i32().cmp(&0),
                None => out[mid].compare(&v),
            };
            if c == Ordering::Greater { hi = mid } else { lo = mid + 1 }
        }
        out.insert(lo, v);
    }
    *items = out;
    Ok(())
}

fn array(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    match name {
        "get_Length" | "GetLength" | "get_LongLength" => some(if name == "GetLength" { dims(&args[0]).get(a(1).as_i32() as usize).copied().unwrap_or(a(0).items().len()) } else { a(0).items().len() }),
        "get_Rank" => some(dims(&args[0]).len().max(1)),
        "Sort" => { let mut l = a(0).items(); let by = args.get(1).filter(|v| !v.is_null()).cloned(); tri!(sort_values(vm, &mut l, by.as_ref())); a(0).edit_items(|i| *i = l); VOID }
        "Reverse" => { a(0).edit_items(|i| i.reverse()); VOID }
        "IndexOf" => some(a(0).items().iter().position(|x| x.equals(&a(1)) || !matches!(x, Value::Obj(_)) && x.as_str().is_none() && x.as_i64() == a(1).as_i64()).map(|i| i as i32).unwrap_or(-1)),
        "Copy" => { let (src, si, dst, di, n) = if args.len() == 3 { (a(0), 0, a(1), 0, a(2)) } else { (a(0), a(1).as_i32() as usize, a(2), a(3).as_i32() as usize, a(4)) }; let part: Vec<Value> = src.items().into_iter().skip(si).take(n.as_i32() as usize).collect(); dst.edit_items(|d| for (i, v) in part.into_iter().enumerate() { if di + i < d.len() { d[di + i] = v; } }); VOID }
        "CopyTo" => { let src = a(0).items(); let at = a(2).as_i32() as usize; a(1).edit_items(|d| for (i, v) in src.into_iter().enumerate() { d[at + i] = v; }); VOID }
        "Resize" => { let cur = tri!(vm.read_maybe_ref(&args[0])); let mut l = cur.items(); let t = vm.web.type_args.first().cloned().unwrap_or_default(); let d = vm.default_of(&t); l.resize(a(1).as_i32() as usize, d); tri!(vm.write_ref(&args[0], Value::array(&t, l))); VOID }
        "Clone" => some(Value::array(vm.type_name(&args[0]).trim_end_matches("[]"), a(0).items())),
        "GetValue" => some(a(0).items().get(a(1).as_i32() as usize).cloned().unwrap_or(Value::Null)),
        "SetValue" => { a(0).edit_items(|i| i[a(2).as_i32() as usize] = a(1)); VOID }
        "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: a(0).items(), index: -1 })),
        "Find" | "Exists" | "FindIndex" | "FindAll" | "ConvertAll" | "ForEach" | "TrueForAll" => list_query(vm, name, args),
        "Empty" => some(Value::array("System.Object", vec![])),
        _ => None,
    }
}

fn dims(v: &Value) -> Vec<usize> {
    match v {
        Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Array { elem_type, .. } => elem_type.split_once('|').map(|x| x.1.split(',').filter_map(|n| n.parse().ok()).collect()).unwrap_or_default(), _ => vec![] },
        _ => vec![],
    }
}

fn multi_array(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let index = |args: &[Value]| dims(&args[0]).iter().zip(&args[1..]).fold(0usize, |acc, (d, i)| acc * d + i.as_i32() as usize);
    match name {
        ".ctor" => {
            let d: Vec<String> = args[1..].iter().map(|v| v.as_i32().to_string()).collect();
            let n: i32 = args[1..].iter().map(|v| v.as_i32()).product();
            let et = &class[..class.rfind('[')?];
            let def = vm.default_of(et);
            some(Value::array(&format!("{}|{}", et, d.join(",")), vec![def; n as usize]))
        }
        "Get" => some(args[0].items().get(index(args)).cloned().unwrap_or(Value::Null)),
        "Set" => { let i = index(&args[..args.len() - 1]); args[0].edit_items(|l| l[i] = args[args.len() - 1].clone()); VOID }
        "Address" => { let Value::Obj(o) = &args[0] else { return None }; some(Value::Ref(crate::value::RefTarget::ArrayElem(o.clone(), index(args)))) }
        _ => None,
    }
}

fn exception(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let this = a(0);
    match name {
        ".ctor" => {
            let ex = if this.is_null() { Value::managed(class) } else { this.clone() };
            let ty = vm.type_name(&ex);
            let texts: Vec<String> = args[1..].iter().filter(|v| v.is_str()).map(|v| v.to_display_string()).collect();
            let msg = match (class, texts.as_slice()) {
                ("System.ArgumentNullException", [p]) => format!("Value cannot be null.\r\nParameter name: {}", p),
                ("System.ArgumentOutOfRangeException", [p]) => format!("Specified argument was out of the range of valid values.\r\nParameter name: {}", p),
                ("System.ArgumentNullException" | "System.ArgumentOutOfRangeException", [p, m]) | ("System.ArgumentException", [m, p]) => format!("{}\r\nParameter name: {}", m, p),
                (_, [m, ..]) => m.clone(),
                ("System.NotSupportedException", _) => "Specified method is not supported.".into(),
                ("System.NotImplementedException", _) => "The method or operation is not implemented.".into(),
                ("System.InvalidOperationException", _) => "Operation is not valid due to the current state of the object.".into(),
                _ => format!("Exception of type '{}' was thrown.", ty),
            };
            ex.setf("_message", Value::Str(msg));
            if let Some(inner) = args[1..].iter().find(|v| matches!(v, Value::Obj(_))) { ex.setf("_inner", inner.clone()); }
            if this.is_null() { some(ex) } else { VOID }
        }
        "get_Message" => match this.f_opt("_message") { Some(m) => some(m), None => if this.is_managed() { some(format!("Exception of type '{}' was thrown.", vm.type_name(&this))) } else { None } },
        "get_InnerException" => some(this.f("_inner")),
        "GetBaseException" => { let mut e = this; while !e.f("_inner").is_null() { e = e.f("_inner"); } some(e) }
        "get_StackTrace" | "get_Source" | "get_HelpLink" => some(""),
        "get_Data" => some(Value::new_map(false)),
        "GetType" => some(vm.type_name(&this)),
        "ToString" => { let m = this.f("_message").to_display_string(); some(format!("{}: {}", vm.type_name(&this), m)) }
        _ => None,
    }
}

fn list_query(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let list = tri!(vm.iterate(&args[0]));
    let f = &args[1];
    let mut out = Vec::new();
    for (i, x) in list.into_iter().enumerate() {
        let r = tri!(vm.call(f, vec![x.clone()]));
        match name {
            "Find" if r.as_bool() => return some(x),
            "Exists" if r.as_bool() => return some(true),
            "TrueForAll" if !r.as_bool() => return some(false),
            "FindIndex" if r.as_bool() => return some(i),
            "FindAll" if r.as_bool() => out.push(x),
            "ConvertAll" => out.push(r),
            _ => {}
        }
    }
    some(match name { "Find" => Value::Null, "Exists" => Value::Bool(false), "TrueForAll" => Value::Bool(true), "FindIndex" => Value::I4(-1), "ForEach" => return VOID, _ => Value::list(out) })
}

fn collection(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let short = class.rsplit('.').next().unwrap_or("");
    if name == ".ctor" {
        let source = args[1..].iter().find(|v| matches!(v, Value::Obj(_)) && !v.is_managed()).cloned();
        let ic = args[1..].iter().any(|v| v.is_managed() && v.f("$ignore").as_bool() || matches!(v, Value::I4(1)) && !vm.strict);
        let this = a(0);
        let made = match short {
            "Dictionary`2" | "SortedDictionary`2" | "SortedList`2" | "ConcurrentDictionary`2" | "Hashtable" | "HashSet`1" | "SortedSet`1" | "OrderedDictionary" | "ListDictionary" | "HybridDictionary" | "SortedList" => {
                let mut m = OrdMap { ignore_case: ic, sorted: short.starts_with("Sorted"), is_set: short.contains("Set"), untyped: !short.contains('`'), ..Default::default() };
                if let Some(src) = source {
                    if m.is_set { for v in tri!(vm.iterate(&src)) { m.set(v, Value::Null); } } else if let Some(p) = src.map(|x| x.pairs()) { for (k, v) in p { m.set(k, v); } }
                }
                Value::obj(ObjData::Map(m))
            }
            "List`1" | "ArrayList" | "Queue`1" | "Stack`1" | "Queue" | "Stack" | "Collection`1" | "LinkedList`1" => {
                let src = args.get(1).filter(|v| matches!(v, Value::Obj(_) | Value::Str(_))).cloned();
                Value::list(match src { Some(s) => tri!(vm.iterate(&s)), None => vec![] })
            }
            "KeyValuePair`2" => pair(a(1), a(2)),
            "DictionaryEntry" => Value::managed(class).with("Key", a(1)).with("Value", a(2)),
            _ => return None,
        };
        if this.is_managed() { this.setf(if made.map(|_| ()).is_some() { "$map" } else { "$items" }, made); return VOID; }
        if let Value::Ref(_) = this { tri!(vm.write_ref(&this, made)); return VOID; }
        return some(made);
    }
    if name == "get_Default" { return some(Value::managed(class)); }
    if class.contains("Comparer") {
        return match name { "Equals" => { let (x, y) = (a(1), a(2)); object(vm, "System.Object", "Equals", &[x, y]) } "Compare" => some(a(1).compare(&a(2)) as i32), "GetHashCode" => object(vm, "System.Object", name, &[a(1)]), _ => None };
    }
    let this = a(0);
    if matches!(short, "KeyValuePair`2" | "DictionaryEntry") {
        let part = |n: &str, i: usize| if this.is_managed() { this.get(n) } else { this.items().get(i).cloned().unwrap_or(Value::Null) };
        return match name { "get_Key" => some(part("Key", 0)), "get_Value" => some(part("Value", 1)), "ToString" => { let (k, v) = (tri!(vm.to_s(&part("Key", 0))), tri!(vm.to_s(&part("Value", 1)))); some(format!("[{}, {}]", k, v)) } _ => None };
    }
    if name == "GetEnumerator" { let items = tri!(vm.iterate(&this)); return some(Value::obj(ObjData::Enumerator { items, index: -1 })); }
    if class.contains("Enumerator") {
        let Value::Obj(o) = &this else { return None };
        if let ObjData::Enumerator { items, index } = &mut *o.lock().unwrap() {
            return match name {
                "MoveNext" => { *index += 1; some((*index as usize) < items.len()) }
                "get_Current" | "get_Entry" => some(items.get((*index).max(0) as usize).cloned().unwrap_or(Value::Null)),
                "get_Key" | "get_Value" => some(items.get((*index).max(0) as usize).map(|p| p.get(&name[4..])).unwrap_or(Value::Null)),
                "Reset" => { *index = -1; VOID }
                "Dispose" => VOID,
                _ => None,
            };
        }
        return if name == "Dispose" { VOID } else { None };
    }
    // Dictionaries and sets
    if this.map(|_| ()).is_some() {
        let missing = || Some(throw("System.Collections.Generic.KeyNotFoundException", "The given key was not present in the dictionary."));
        return match name {
            "Add" if short.contains("Set") || this.map(|m| m.is_set).unwrap() => some(this.map(|m| { let n = m.len(); m.set(a(1), Value::Null); m.len() > n })?),
            "Add" => { if this.map(|m| m.get(&a(1)).is_some())? { return Some(throw("System.ArgumentException", "An item with the same key has already been added.")); } this.map(|m| m.set(a(1), a(2))); VOID }
            "set_Item" => { this.map(|m| if let Value::I4(i) = &args[1] { if m.untyped && m.get(&args[1]).is_none() && short == "OrderedDictionary" { if let Some(k) = m.pairs().get(*i as usize).map(|p| p.0.clone()) { m.set(k, a(2)); return; } } m.set(a(1), a(2)) } else { m.set(a(1), a(2)) }); VOID }
            "get_Item" => match this.map(|m| m.get(&a(1)))? {
                Some(v) => some(v),
                None if this.map(|m| m.untyped)? || class.ends_with("IDictionary") => some(match &args[1] { Value::I4(i) => this.map(|m| m.pairs().get(*i as usize).map(|p| p.1.clone()))?.unwrap_or(Value::Null), _ => Value::Null }),
                None => missing(),
            },
            "TryGetValue" => { let v = this.map(|m| m.get(&a(1)))?; let ok = v.is_some(); let d = vm.web.type_args.get(1).cloned().unwrap_or_default(); let v = v.unwrap_or_else(|| vm.default_of(&d)); tri!(vm.write_ref(&args[2], v)); some(ok) }
            "ContainsKey" | "Contains" => some(this.map(|m| m.get(&a(1)).is_some())?),
            "ContainsValue" => some(this.map(|m| m.pairs().iter().any(|p| p.1.equals(&a(1))))?),
            "Remove" => some(this.map(|m| m.remove(&a(1)).is_some())?),
            "RemoveAt" => { let k = this.map(|m| m.pairs().get(a(1).as_i32() as usize).map(|p| p.0.clone()))??; this.map(|m| m.remove(&k)); VOID }
            "TryAdd" => some(this.map(|m| { if m.get(&a(1)).is_some() { false } else { m.set(a(1), a(2)); true } })?),
            "TryRemove" => { let v = this.map(|m| m.remove(&a(1)))?; let ok = v.is_some(); tri!(vm.write_ref(&args[2], v.unwrap_or(Value::Null))); some(ok) }
            "GetOrAdd" => { if let Some(v) = this.map(|m| m.get(&a(1)))? { return some(v); } let v = if matches!(&args[2], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. })) { tri!(vm.call(&args[2], vec![a(1)])) } else { a(2) }; this.map(|m| m.set(a(1), v.clone())); some(v) }
            "AddOrUpdate" => { let old = this.map(|m| m.get(&a(1)))?; let is_del = matches!(&args[2], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. })); let v = match old { Some(v) => tri!(vm.call(&args[3], vec![a(1), v])), None if is_del => tri!(vm.call(&args[2], vec![a(1)])), None => a(2) }; this.map(|m| m.set(a(1), v.clone())); some(v) }
            "Clear" => { this.map(|m| m.clear()); VOID }
            "get_Count" => some(this.map(|m| m.len())?),
            "get_Keys" => some(Value::list(this.map(|m| m.pairs().into_iter().map(|p| p.0).collect())?)),
            "get_Values" => some(Value::list(this.map(|m| m.pairs().into_iter().map(|p| p.1).collect())?)),
            "UnionWith" => { for v in tri!(vm.iterate(&args[1])) { this.map(|m| m.set(v, Value::Null)); } VOID }
            "get_IsReadOnly" => some(false),
            _ => None,
        };
    }
    // Lists
    let is_list = matches!(&this, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::List(_) | ObjData::Array { .. })) || this.f_opt("$items").is_some() || vm.is_user_type(&vm.type_name(&this));
    if !is_list { return None; }
    let range = || Some(throw("System.ArgumentOutOfRangeException", "Index was out of range. Must be non-negative and less than the size of the collection.\r\nParameter name: index"));
    match name {
        "Add" => { let n = this.edit_items(|i| { i.push(a(1)); i.len() - 1 }); some(n?) }
        "AddRange" => { let more = tri!(vm.iterate(&args[1])); this.edit_items(|i| i.extend(more)); VOID }
        "Enqueue" | "Push" | "AddLast" => { this.edit_items(|i| i.push(a(1))); VOID }
        "Dequeue" => match this.edit_items(|i| if i.is_empty() { None } else { Some(i.remove(0)) })? { Some(v) => some(v), None => Some(throw("System.InvalidOperationException", "Queue empty.")) },
        "Pop" => match this.edit_items(|i| i.pop())? { Some(v) => some(v), None => Some(throw("System.InvalidOperationException", "Stack empty.")) },
        "Peek" => some(if short.starts_with("Stack") { this.items().last().cloned() } else { this.items().first().cloned() }.unwrap_or(Value::Null)),
        "get_Count" => some(this.items().len()),
        "get_Item" => { let i = a(1).as_i32(); match this.items().get(i as usize) { Some(v) => some(v.clone()), None => range() } }
        "set_Item" => { if a(1).as_i32() as usize >= this.items().len() { return range(); } this.edit_items(|i| i[a(1).as_i32() as usize] = a(2)); VOID }
        "Insert" => { if a(1).as_i32() as usize > this.items().len() { return range(); } this.edit_items(|i| i.insert(a(1).as_i32() as usize, a(2))); VOID }
        "InsertRange" => { let more = tri!(vm.iterate(&args[2])); this.edit_items(|i| { let at = a(1).as_i32() as usize; i.splice(at..at, more); }); VOID }
        "RemoveAt" => { if a(1).as_i32() as usize >= this.items().len() { return range(); } this.edit_items(|i| i.remove(a(1).as_i32() as usize)); VOID }
        "RemoveRange" => { this.edit_items(|i| { let s = a(1).as_i32() as usize; i.drain(s..s + a(2).as_i32() as usize); }); VOID }
        "Remove" => { let v = a(1); some(this.edit_items(|i| match i.iter().position(|x| x.equals(&v)) { Some(p) => { i.remove(p); true } None => false })?) }
        "RemoveAll" => { let (mut keep, mut n) = (Vec::new(), 0); for x in this.items() { if tri!(vm.call(&args[1], vec![x.clone()])).as_bool() { n += 1; } else { keep.push(x); } } this.edit_items(|i| *i = keep); some(n) }
        "Clear" => { this.edit_items(|i| i.clear()); VOID }
        "Contains" => { let v = a(1); some(this.items().iter().any(|x| x.equals(&v))) }
        "IndexOf" => { let v = a(1); some(this.items().iter().position(|x| x.equals(&v)).map(|i| i as i32).unwrap_or(-1)) }
        "ToArray" => { let l = if short.starts_with("Stack") { this.items().into_iter().rev().collect() } else { this.items() }; let t = vm.web.type_args.first().cloned().unwrap_or("System.Object".into()); some(Value::array(&t, l)) }
        "Sort" => { let mut l = this.items(); let by = args.get(1).filter(|v| !v.is_null() && !v.is_managed()).cloned(); tri!(sort_values(vm, &mut l, by.as_ref())); this.edit_items(|i| *i = l); VOID }
        "Reverse" => { this.edit_items(|i| i.reverse()); VOID }
        "GetRange" => some(Value::list(this.items().into_iter().skip(a(1).as_i32() as usize).take(a(2).as_i32() as usize).collect())),
        "Find" | "Exists" | "FindIndex" | "FindAll" | "ConvertAll" | "ForEach" | "TrueForAll" => list_query(vm, name, args),
        "CopyTo" => { let src = this.items(); let at = args.get(2).map(|v| v.as_i32() as usize).unwrap_or(0); a(1).edit_items(|d| for (i, v) in src.into_iter().enumerate() { d[at + i] = v; }); VOID }
        "AsReadOnly" => some(this),
        "get_Capacity" => some(this.items().len()),
        "set_Capacity" | "TrimExcess" => VOID,
        "get_IsReadOnly" | "get_IsFixedSize" => some(false),
        _ => None,
    }
}

fn linq(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let types = vm.web.type_args.clone();
    match name {
        "Range" => return some(Value::list((0..a(1).as_i32()).map(|i| Value::I4(a(0).as_i32() + i)).collect())),
        "Repeat" => return some(Value::list(vec![a(0); a(1).as_i32() as usize])),
        "Empty" => return some(Value::list(vec![])),
        _ => {}
    }
    if args[0].is_null() { return Some(throw("System.ArgumentNullException", "Value cannot be null.\r\nParameter name: source")); }
    let list = tri!(vm.iterate(&args[0]));
    let empty = || Some(throw("System.InvalidOperationException", "Sequence contains no elements"));
    let has_fn = args.len() > 1 && matches!(&args[1], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. } | ObjData::Multicast(_)));
    let l = |v: Vec<Value>| some(Value::list(v));
    // Operators that take an optional predicate first filter the sequence.
    let filtered = matches!(name, "First" | "FirstOrDefault" | "Last" | "LastOrDefault" | "Single" | "SingleOrDefault" | "Any" | "Count" | "LongCount" | "Where") && has_fn;
    let list = if filtered {
        let two = vm.arity(&args[1]) == 2;
        let mut out = Vec::new();
        for (i, x) in list.into_iter().enumerate() {
            let p = if two { vec![x.clone(), Value::I4(i as i32)] } else { vec![x.clone()] };
            if tri!(vm.call(&args[1], p)).as_bool() {
                out.push(x);
                if matches!(name, "First" | "FirstOrDefault" | "Any") { break; }
            }
        }
        out
    } else { list };
    let or_default = |vm: &Vm, v: Option<Value>| some(v.unwrap_or_else(|| types.last().map(|t| vm.default_of(t)).unwrap_or(Value::Null)));
    match name {
        "Where" | "ToList" | "AsEnumerable" | "Cast" | "AsQueryable" => l(list),
        "OfType" => { let t = types.first().cloned().unwrap_or_default(); let out = list.into_iter().filter(|x| vm.is_instance(x, &t)).collect(); l(out) }
        "ToArray" => some(Value::array(types.first().map(|s| s.as_str()).unwrap_or("System.Object"), list)),
        "First" => list.into_iter().next().map(some).unwrap_or_else(empty),
        "FirstOrDefault" => or_default(vm, list.into_iter().next()),
        "Last" => list.into_iter().last().map(some).unwrap_or_else(empty),
        "LastOrDefault" => or_default(vm, list.into_iter().last()),
        "Single" | "SingleOrDefault" if list.len() > 1 => Some(throw("System.InvalidOperationException", "Sequence contains more than one element")),
        "Single" => list.into_iter().next().map(some).unwrap_or_else(empty),
        "SingleOrDefault" => or_default(vm, list.into_iter().next()),
        "ElementAt" => match list.get(a(1).as_i32() as usize) { Some(v) => some(v.clone()), None => Some(throw("System.ArgumentOutOfRangeException", "Index was out of range.")) },
        "ElementAtOrDefault" => or_default(vm, list.get(a(1).as_i32() as usize).cloned()),
        "Any" => some(!list.is_empty()),
        "Count" => some(list.len()),
        "LongCount" => some(Value::I8(list.len() as i64)),
        "All" => { for x in list { if !tri!(vm.call(&args[1], vec![x])).as_bool() { return some(false); } } some(true) }
        "Contains" => some(list.iter().any(|x| x.equals(&a(1)))),
        "Skip" => l(list.into_iter().skip(a(1).as_i32().max(0) as usize).collect()),
        "Take" => l(list.into_iter().take(a(1).as_i32().max(0) as usize).collect()),
        "SkipWhile" | "TakeWhile" => {
            let mut n = 0;
            for x in &list { if !tri!(vm.call(&args[1], vec![x.clone()])).as_bool() { break; } n += 1; }
            l(if name == "SkipWhile" { list[n..].to_vec() } else { list[..n].to_vec() })
        }
        "Reverse" => l(list.into_iter().rev().collect()),
        "Concat" => { let more = tri!(vm.iterate(&args[1])); l(list.into_iter().chain(more).collect()) }
        "Distinct" | "Union" | "Except" | "Intersect" => {
            let other = if args.len() > 1 { tri!(vm.iterate(&args[1])) } else { vec![] };
            let src: Vec<Value> = if name == "Union" { list.into_iter().chain(other.clone()).collect() } else { list };
            let mut out: Vec<Value> = Vec::new();
            for x in src {
                let inside = other.iter().any(|o| o.equals(&x));
                if out.iter().any(|o| o.equals(&x)) || name == "Except" && inside || name == "Intersect" && !inside { continue; }
                out.push(x);
            }
            l(out)
        }
        "Select" | "SelectMany" => {
            let two = vm.arity(&args[1]) == 2;
            let mut out = Vec::new();
            for (i, x) in list.into_iter().enumerate() {
                let p = if two { vec![x.clone(), Value::I4(i as i32)] } else { vec![x.clone()] };
                let r = tri!(vm.call(&args[1], p));
                if name == "Select" { out.push(r); continue; }
                for y in tri!(vm.iterate(&r)) { out.push(if args.len() > 2 { tri!(vm.call(&args[2], vec![x.clone(), y])) } else { y }); }
            }
            l(out)
        }
        "OrderBy" | "OrderByDescending" | "ThenBy" | "ThenByDescending" => {
            let ranks: Vec<i32> = if name.starts_with("Then") { args[0].f("$ranks").items().iter().map(|v| v.as_i32()).collect() } else { vec![0; list.len()] };
            let mut keyed = Vec::new();
            for (x, r) in list.into_iter().zip(ranks) { let k = tri!(vm.call(&args[1], vec![x.clone()])); keyed.push((r, k, x)); }
            let desc = name.ends_with("Descending");
            keyed.sort_by(|p, q| p.0.cmp(&q.0).then_with(|| if desc { q.1.compare(&p.1) } else { p.1.compare(&q.1) }));
            let mut ranks = Vec::new();
            for i in 0..keyed.len() { let same = i > 0 && keyed[i].0 == keyed[i - 1].0 && keyed[i].1.compare(&keyed[i - 1].1).is_eq(); ranks.push(if i == 0 { 0 } else { ranks[i - 1] + !same as i32 }); }
            let o = Value::managed("System.Linq.IOrderedEnumerable`1");
            o.setf("$ranks", Value::list(ranks.into_iter().map(Value::I4).collect()));
            o.setf("$items", Value::list(keyed.into_iter().map(|k| k.2).collect()));
            some(o)
        }
        "GroupBy" => {
            let mut groups: Vec<(Value, Vec<Value>)> = Vec::new();
            for x in list {
                let k = tri!(vm.call(&args[1], vec![x.clone()]));
                let v = if args.len() == 3 && vm.arity(&args[2]) == 1 { tri!(vm.call(&args[2], vec![x])) } else { x };
                match groups.iter_mut().find(|g| g.0.equals(&k)) { Some(g) => g.1.push(v), None => groups.push((k, vec![v])) }
            }
            l(groups.into_iter().map(|(k, v)| { let g = Value::managed("System.Linq.IGrouping`2").with("Key", k); g.setf("$items", Value::list(v)); g }).collect())
        }
        "ToDictionary" | "ToLookup" => {
            let m = Value::new_map(false);
            for x in list { let k = tri!(vm.call(&args[1], vec![x.clone()])); let v = if args.len() > 2 { tri!(vm.call(&args[2], vec![x])) } else { x }; m.map(|d| d.set(k, v)); }
            some(m)
        }
        "ToHashSet" => { let mut m = OrdMap { is_set: true, ..Default::default() }; for x in list { m.set(x, Value::Null); } some(Value::obj(ObjData::Map(m))) }
        "Zip" => { let more = tri!(vm.iterate(&args[1])); let mut out = Vec::new(); for (x, y) in list.into_iter().zip(more) { out.push(tri!(vm.call(&args[2], vec![x, y]))); } l(out) }
        "Join" => {
            let inner = tri!(vm.iterate(&args[1]));
            let mut keys = Vec::new();
            for y in &inner { keys.push(tri!(vm.call(&args[3], vec![y.clone()]))); }
            let mut out = Vec::new();
            for x in list { let k = tri!(vm.call(&args[2], vec![x.clone()])); for (y, q) in inner.iter().zip(&keys) { if q.equals(&k) { out.push(tri!(vm.call(&args[4], vec![x.clone(), y.clone()]))); } } }
            l(out)
        }
        "Aggregate" => {
            let (mut acc, rest, f) = if args.len() == 2 { let mut it = list.into_iter(); let Some(first) = it.next() else { return empty() }; (first, it.collect::<Vec<_>>(), a(1)) } else { (a(1), list, a(2)) };
            for x in rest { acc = tri!(vm.call(&f, vec![acc, x])); }
            some(if args.len() == 4 { tri!(vm.call(&args[3], vec![acc])) } else { acc })
        }
        "SequenceEqual" => { let o = tri!(vm.iterate(&args[1])); some(o.len() == list.len() && o.iter().zip(&list).all(|(x, y)| x.equals(y))) }
        "DefaultIfEmpty" => l(if list.is_empty() { vec![a(1)] } else { list }),
        "Sum" | "Average" | "Min" | "Max" => {
            let mut vals = Vec::new();
            for x in list { let v = if has_fn { tri!(vm.call(&args[1], vec![x])) } else { x }; if !v.is_null() { vals.push(v); } }
            if matches!(name, "Min" | "Max") {
                let best = vals.into_iter().reduce(|x, y| if (name == "Min") == y.compare(&x).is_lt() && !y.compare(&x).is_eq() { y } else { x });
                return best.map(some).unwrap_or_else(empty);
            }
            let is_dec = vals.iter().any(|v| matches!(v, Value::Dec(_))) || vm.web.ret_hint == "System.Decimal";
            if name == "Average" && vals.is_empty() { return empty(); }
            let n = vals.len();
            if is_dec {
                let t = vals.iter().fold(Decimal::new(0, 0), |s, v| s.add(dec(v)));
                return some(Value::Dec(if name == "Sum" { t } else { t.div(Decimal::new(n as i128, 0))? }));
            }
            let mut t = Value::I4(0);
            for v in vals { t = tri!(crate::vm::arith(t, v, '+')); }
            some(if name == "Sum" { t } else { Value::R8(t.as_f64() / n as f64) })
        }
        _ => None,
    }
}

fn name_value(name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let this = a(0);
    let at = |i: i32| this.map(|m| m.pairs().get(i as usize).map(|p| p.0.to_display_string())).flatten();
    match name {
        ".ctor" => { if this.is_managed() { this.setf("$map", Value::new_map(true)); VOID } else { some(obj::name_values([])) } }
        "get_Item" | "Get" => { let k = match &args[1] { Value::I4(i) => at(*i)?, _ => s(1) }; some(obj::nv_get(&this, &k).map(Value::Str).unwrap_or(Value::Null)) }
        "GetValues" => some(this.map(|m| m.get(&a(1))).flatten().map(|l| Value::array("System.String", l.items())).unwrap_or(Value::Null)),
        "set_Item" | "Set" => { this.map(|m| m.set(a(1), Value::list(vec![Value::Str(s(2))]))); VOID }
        "Add" => { obj::nv_add(&this, &s(1), &s(2)); VOID }
        "Remove" => { this.map(|m| m.remove(&a(1))); VOID }
        "Clear" => { this.map(|m| m.clear()); VOID }
        "GetKey" => some(at(a(1).as_i32()).map(Value::Str).unwrap_or(Value::Null)),
        "get_Count" => some(this.map(|m| m.len())?),
        "get_AllKeys" => some(Value::array("System.String", this.map(|m| m.pairs().into_iter().map(|p| p.0).collect())?)),
        "get_Keys" | "GetEnumerator" => { let k = this.map(|m| m.pairs().into_iter().map(|p| p.0).collect::<Vec<_>>())?; some(if name == "get_Keys" { Value::list(k) } else { Value::obj(ObjData::Enumerator { items: k, index: -1 }) }) }
        "HasKeys" => some(this.map(|m| m.len() > 0)?),
        "ToString" => some(this.map(|m| m.pairs().into_iter().flat_map(|(k, v)| v.items().into_iter().map(move |x| format!("{}={}", k.to_display_string(), rusthttp::utility::url_encode(&x.to_display_string())))).collect::<Vec<_>>().join("&"))?),
        _ => None,
    }
}

pub fn xml_value(x: Arc<Xml>) -> Value {
    let v = Value::managed("System.Xml.Linq.XElement");
    v.setf("$xml", Value::native(x));
    v
}

fn xlinq(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let fail = |e: String| throw("System.Xml.XmlException", e);
    match name {
        "op_Implicit" | "Get" => return some(s(0)),
        "Parse" => return Some(crate::xml::parse(&s(0)).map(|x| Some(xml_value(x))).or_else(fail)),
        "Load" => return Some(std::fs::read_to_string(s(0)).map_err(|e| e.to_string()).and_then(|t| crate::xml::parse(&t)).map(|x| Some(xml_value(x))).or_else(fail)),
        _ => {}
    }
    let x: Arc<Xml> = match args[0].f("$xml").as_native() { Some(x) => x, None => return match name { "get_Value" => some(args[0].f("$v")), "get_Name" => some(args[0].f("$n")), _ => None } };
    let _ = vm;
    match name {
        "get_Root" => some(args[0].clone()),
        "Elements" | "Descendants" => { let l: Vec<Value> = if name == "Elements" { x.elements().cloned().collect() } else { x.select("//*") }.into_iter().filter(|e| args.len() < 2 || e.name == s(1)).map(xml_value).collect(); some(Value::list(l)) }
        "Element" => { let r = x.elements().find(|e| e.name == s(1)).cloned(); some(r.map(xml_value).unwrap_or(Value::Null)) }
        "Attribute" => some(match x.attr(&s(1)) { Some(v) => { let r = Value::managed("System.Xml.Linq.XAttribute"); r.setf("$v", Value::str(v)); r.setf("$n", Value::Str(s(1))); r } None => Value::Null }),
        "get_Value" => some(x.value()),
        "get_Name" => some(x.name.clone()),
        _ => None,
    }
}

fn regex(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let compile = |p: &str, opts: i32| regex::Regex::new(&format!("{}{}", if opts & 1 != 0 { "(?i)" } else { "" }, p)).map_err(|e| format!("{}System.ArgumentException|{}", crate::vm::EX, e));
    let is_instance = args.first().map(|v| v.is_managed()).unwrap_or(false);
    let groups = |c: Option<regex::Captures>, t: &str| match c {
        Some(c) => Value::obj(ObjData::Tuple((0..c.len()).map(|i| Value::str(c.get(i).map(|g| g.as_str()).unwrap_or(""))).chain([Value::I4(t[..c.get(0).unwrap().start()].chars().count() as i32)]).collect())),
        None => Value::Null,
    };
    match name {
        "Match" | "Matches" => {
            let (text, pat, o) = if is_instance { (s(1), args[0].f("pattern").to_display_string(), 0) } else { (s(0), s(1), args.get(2).map(|v| v.as_i32()).unwrap_or(0)) };
            let re = tri!(compile(&pat, o));
            if name == "Match" { return some(match re.captures(&text) { Some(c) => groups(Some(c), &text), None => Value::obj(ObjData::Tuple(vec![])) }); }
            let all: Vec<Value> = re.captures_iter(&text).map(|c| groups(Some(c), &text)).collect();
            some(Value::list(all))
        }
        "get_Success" => some(match &args[0] { Value::Str(t) => !t.is_empty(), v => !v.items().is_empty() }),
        "get_Index" => some(args[0].items().last().cloned().unwrap_or(Value::I4(0))),
        "get_Count" => some(args[0].items().len()),
        "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: args[0].items(), index: -1 })),
        "Split" => { let (text, pat) = if is_instance { (s(1), args[0].f("pattern").to_display_string()) } else { (s(0), s(1)) }; let re = tri!(compile(&pat, 0)); some(Value::array("System.String", re.split(&text).map(Value::str).collect())) }
        "Escape" => some(regex::escape(&s(0))),
        _ => { let _ = vm; None }
    }
}

// ---- System.Data ----

/// Rows of a DataTable or DataView as DataRowView objects.
pub fn table_rows(v: &Value) -> Option<Vec<Value>> {
    match v.ftype().as_str() {
        "System.Data.DataTable" => Some(v.f("$rows").items().into_iter().map(row_view).collect()),
        "System.Data.DataView" => Some(v.f("$view").items().into_iter().map(row_view).collect()),
        _ => None,
    }
}

fn row_view(row: Value) -> Value {
    Value::managed("System.Data.DataRowView").with("Row", row)
}

pub fn new_table(name: &str, cols: Vec<(String, String)>) -> Value {
    let t = Value::managed("System.Data.DataTable").with("TableName", Value::str(name));
    t.setf("$cols", Value::list(cols.into_iter().map(|(n, ty)| Value::managed("System.Data.DataColumn").with("ColumnName", Value::Str(n)).with("DataType", Value::Str(ty))).collect()));
    t.setf("$rows", Value::list(vec![]));
    t
}

pub fn columns_of(v: &Value) -> Vec<(String, String)> {
    let c = if v.f("$cols").is_null() { v.get("Table").f("$cols") } else { v.f("$cols") };
    c.items().iter().map(|c| (c.gs("ColumnName"), c.gs("DataType"))).collect()
}

pub fn add_row(t: &Value, vals: Vec<Value>) -> Value {
    let row = Value::managed("System.Data.DataRow");
    row.setf("$cols", t.f("$cols"));
    row.setf("$vals", Value::list(vals));
    t.f("$rows").edit_items(|r| r.push(row.clone()));
    row
}

pub fn row_get(row: &Value, key: &Value) -> Option<Value> {
    let i = match key { Value::I4(i) => *i as usize, k => columns_of(row).iter().position(|c| c.0.eq_ignore_ascii_case(&k.to_display_string()))? };
    row.f("$vals").items().get(i).cloned()
}

/// Evaluates the DataColumn expression subset: comparisons, LIKE, AND, OR, NOT and parentheses.
fn row_filter(row: &Value, expr: &str) -> bool {
    fn tokens(e: &str) -> Vec<String> {
        let re = regex::Regex::new(r"'(?:[^']|'')*'|\[[^\]]+\]|<>|<=|>=|[=<>()]|[\w.\-%]+").unwrap();
        re.find_iter(e).map(|m| m.as_str().to_string()).collect()
    }
    fn operand(row: &Value, t: &str) -> Value {
        if let Some(s) = t.strip_prefix('\'') { return Value::Str(s[..s.len() - 1].replace("''", "'")); }
        if let Ok(f) = t.parse::<f64>() { return Value::R8(f); }
        match t.to_ascii_lowercase().as_str() { "true" => return Value::Bool(true), "false" => return Value::Bool(false), _ => {} }
        row_get(row, &Value::str(t.trim_matches(['[', ']']))).unwrap_or(Value::Null)
    }
    fn or(row: &Value, t: &[String], p: &mut usize) -> bool { let mut v = and(row, t, p); while t.get(*p).map(|x| x.eq_ignore_ascii_case("or")).unwrap_or(false) { *p += 1; let r = and(row, t, p); v = v || r; } v }
    fn and(row: &Value, t: &[String], p: &mut usize) -> bool { let mut v = one(row, t, p); while t.get(*p).map(|x| x.eq_ignore_ascii_case("and")).unwrap_or(false) { *p += 1; let r = one(row, t, p); v = v && r; } v }
    fn one(row: &Value, t: &[String], p: &mut usize) -> bool {
        let Some(tok) = t.get(*p) else { return true };
        if tok.eq_ignore_ascii_case("not") { *p += 1; return !one(row, t, p); }
        if tok == "(" { *p += 1; let v = or(row, t, p); *p += 1; return v; }
        let l = operand(row, tok);
        let (op, r) = (t.get(*p + 1).cloned().unwrap_or_default(), t.get(*p + 2).map(|x| operand(row, x)).unwrap_or(Value::Null));
        *p += 3;
        if op.eq_ignore_ascii_case("like") {
            let (a, b) = (l.to_display_string().to_lowercase(), r.to_display_string().to_lowercase());
            let core = b.trim_matches(['%', '*']);
            return match (b.starts_with(['%', '*']), b.ends_with(['%', '*'])) { (true, true) => a.contains(core), (true, _) => a.ends_with(core), (_, true) => a.starts_with(core), _ => a == core };
        }
        let c = if l.is_str() && r.is_str() { l.to_display_string().to_lowercase().cmp(&r.to_display_string().to_lowercase()) } else { l.compare(&r) };
        match op.as_str() { "=" => c.is_eq(), "<>" => c.is_ne(), "<" => c.is_lt(), ">" => c.is_gt(), "<=" => c.is_le(), _ => c.is_ge() }
    }
    or(row, &tokens(expr), &mut 0)
}

fn sort_rows(rows: &mut [Value], sort: &str) {
    if sort.trim().is_empty() { return; }
    let keys: Vec<(String, bool)> = sort.split(',').map(|k| { let mut p = k.trim().split_whitespace(); (p.next().unwrap_or("").trim_matches(['[', ']']).to_string(), p.next().map(|d| d.eq_ignore_ascii_case("desc")).unwrap_or(false)) }).collect();
    rows.sort_by(|x, y| keys.iter().map(|(k, d)| { let k = Value::str(k.as_str()); let c = row_get(x, &k).unwrap_or(Value::Null).compare(&row_get(y, &k).unwrap_or(Value::Null)); if *d { c.reverse() } else { c } }).find(|c| c.is_ne()).unwrap_or(Ordering::Equal));
}

pub fn refresh_view(v: &Value) {
    let f = v.gs("RowFilter");
    let mut rows: Vec<Value> = v.get("Table").f("$rows").items().into_iter().filter(|r| f.is_empty() || row_filter(r, &f)).collect();
    sort_rows(&mut rows, &v.gs("Sort"));
    v.setf("$view", Value::list(rows));
}

fn data(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let this = a(0);
    if name == "Fill" && args.get(1).map(|t| t.is_managed()).unwrap_or(false) {
        let legacy = Value::obj(ObjData::DataTable { columns: vec![], rows: vec![] });
        tri!(crate::sqlite_shim::dispatch_sqlite(class, name, vec![this.clone(), legacy.clone()])?);
        let Value::Obj(o) = legacy else { return None };
        let filled = std::mem::replace(&mut *o.lock().unwrap(), ObjData::Rng);
        if let ObjData::DataTable { columns, rows } = &filled {
            let t = a(1);
            let target = if t.ftype() == "System.Data.DataSet" { let n = new_table("Table", vec![]); t.f("$tables").edit_items(|x| x.push(n.clone())); n } else { t };
            let types: Vec<String> = (0..columns.len()).map(|i| rows.iter().map(|r| &r[i]).find(|v| !v.is_null()).map(|v| vm.type_name(v)).unwrap_or("System.String".into())).collect();
            target.setf("$cols", new_table("", columns.iter().cloned().zip(types).collect()).f("$cols"));
            for r in rows { add_row(&target, r.clone()); }
            return some(rows.len());
        }
    }
    match class {
        "System.Data.DataTable" => match name {
            ".ctor" => { let t = new_table(&s(1), vec![]); some(t) }
            "get_Columns" | "get_Rows" => { let c = Value::managed(if name == "get_Rows" { "System.Data.DataRowCollection" } else { "System.Data.DataColumnCollection" }); c.set("Table", this.clone()); c.setf("$items", this.f(if name == "get_Rows" { "$rows" } else { "$cols" })); some(c) }
            "NewRow" => { let n = columns_of(&this).len(); let r = Value::managed("System.Data.DataRow"); r.setf("$cols", this.f("$cols")); r.setf("$vals", Value::list(vec![Value::Null; n])); some(r) }
            "get_DefaultView" => { let v = Value::managed("System.Data.DataView").with("Table", this); refresh_view(&v); some(v) }
            "Select" => { let mut rows: Vec<Value> = this.f("$rows").items().into_iter().filter(|r| args.len() < 2 || s(1).is_empty() || row_filter(r, &s(1))).collect(); sort_rows(&mut rows, &s(2)); some(Value::array("System.Data.DataRow", rows)) }
            "Compute" => {
                let e = s(1);
                let (f, col) = e.split_once('(').map(|(f, c)| (f.trim().to_uppercase(), c.trim_end_matches(')').trim().to_string()))?;
                let vals: Vec<Value> = this.f("$rows").items().iter().filter(|r| s(2).is_empty() || row_filter(r, &s(2))).filter_map(|r| row_get(r, &Value::Str(col.clone()))).filter(|v| !v.is_null()).collect();
                if f == "COUNT" { return some(vals.len()); }
                if vals.is_empty() { return some(Value::Null); }
                if f == "MIN" || f == "MAX" { return some(vals.into_iter().reduce(|x, y| if (f == "MIN") == y.compare(&x).is_lt() { y } else { x })?); }
                let n = vals.len();
                let mut t = Value::I4(0);
                let whole = vals.iter().all(|v| matches!(v, Value::I4(_)));
                for v in vals { t = tri!(crate::vm::arith(t, v, '+')); }
                some(if f == "AVG" { if whole { Value::I4(t.as_i32() / n as i32) } else { Value::R8(t.as_f64() / n as f64) } } else if whole { Value::I8(t.as_i64()) } else { t })
            }
            "Clear" => { this.f("$rows").edit_items(|r| r.clear()); VOID }
            "AcceptChanges" | "Dispose" => VOID,
            "get_TableName" => some(this.gs("TableName")),
            "set_TableName" => { this.set("TableName", a(1)); VOID }
            _ => None,
        },
        "System.Data.DataColumnCollection" => match name {
            "Add" => { let c = if args[1].is_managed() { a(1) } else { Value::managed("System.Data.DataColumn").with("ColumnName", a(1)).with("DataType", if args.len() > 2 { a(2) } else { Value::str("System.String") }) }; this.edit_items(|i| i.push(c.clone())); some(c) }
            "get_Item" => some(match &args[1] { Value::I4(i) => this.items().get(*i as usize).cloned(), k => this.items().into_iter().find(|c| c.gs("ColumnName").eq_ignore_ascii_case(&k.to_display_string())) }.unwrap_or(Value::Null)),
            "Contains" => some(this.items().iter().any(|c| c.gs("ColumnName").eq_ignore_ascii_case(&s(1)))),
            _ => None,
        },
        "System.Data.DataColumn" => match name { ".ctor" => some(Value::managed(class).with("ColumnName", a(1)).with("DataType", if args.len() > 2 { a(2) } else { Value::str("System.String") })), n => { if let Some(p) = n.strip_prefix("get_") { some(this.get(p)) } else if let Some(p) = n.strip_prefix("set_") { this.set(p, a(1)); VOID } else { None } } },
        "System.Data.DataRowCollection" => match name {
            "Add" => { if args[1].is_managed() { this.edit_items(|i| i.push(a(1))); VOID } else { some(add_row(&this.get("Table"), a(1).items())) } }
            "get_Item" => match this.items().get(a(1).as_i32() as usize) { Some(r) => some(r.clone()), None => Some(throw("System.IndexOutOfRangeException", format!("There is no row at position {}.", s(1)))) },
            "Remove" => { this.edit_items(|i| i.retain(|r| !r.same(&args[1]))); VOID }
            "RemoveAt" => { this.edit_items(|i| i.remove(a(1).as_i32() as usize)); VOID }
            "Clear" => { this.edit_items(|i| i.clear()); VOID }
            "get_Count" => some(this.items().len()),
            "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: this.items(), index: -1 })),
            _ => None,
        },
        "System.Data.InternalDataCollectionBase" if this.is_managed() => match name { "get_Count" => some(this.items().len()), "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: this.items(), index: -1 })), _ => None },
        "System.Data.DataRow" | "System.Data.DataRowView" if this.is_managed() => {
            let row = if this.has("Row") { this.get("Row") } else { this.clone() };
            let key = if args.get(1).map(|v| v.is_managed()).unwrap_or(false) { Value::Str(args[1].gs("ColumnName")) } else { a(1) };
            match name {
                "get_Item" => match row_get(&row, &key) { Some(v) => some(v), None => Some(throw("System.ArgumentException", format!("Column '{}' does not belong to table .", key.to_display_string()))) },
                "set_Item" => { let i = match &key { Value::I4(i) => *i as usize, k => columns_of(&row).iter().position(|c| c.0.eq_ignore_ascii_case(&k.to_display_string()))? }; row.f("$vals").edit_items(|v| v[i] = a(2)); VOID }
                "get_ItemArray" => some(Value::array("System.Object", row.f("$vals").items())),
                "IsNull" => some(row_get(&row, &key).map(|v| v.is_null()).unwrap_or(true)),
                "get_Row" => some(row),
                "Delete" | "AcceptChanges" => VOID,
                _ => None,
            }
        }
        "System.Data.DataView" => match name {
            ".ctor" => { let v = Value::managed(class).with("Table", a(1)); if !args[1..].is_empty() { refresh_view(&v); } some(v) }
            "set_RowFilter" | "set_Sort" | "set_Table" => { this.set(&name[4..], a(1)); refresh_view(&this); VOID }
            "get_Count" => some(this.f("$view").items().len()),
            "get_Item" => some(this.f("$view").items().get(a(1).as_i32() as usize).cloned().map(row_view).unwrap_or(Value::Null)),
            "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: table_rows(&this)?, index: -1 })),
            "ToTable" => { let t = new_table("", columns_of(&this)); for r in this.f("$view").items() { add_row(&t, r.f("$vals").items()); } some(t) }
            "get_RowFilter" | "get_Sort" | "get_Table" => some(this.get(&name[4..])),
            _ => None,
        },
        "System.Data.DataSet" => match name { ".ctor" => { let d = Value::managed(class); d.setf("$tables", Value::list(vec![])); some(d) } "get_Tables" => some(this.f("$tables")), _ => None },
        "System.Data.DataTableCollection" => match name { "get_Item" => some(match &args[1] { Value::I4(i) => this.items().get(*i as usize).cloned(), k => this.items().into_iter().find(|t| t.gs("TableName") == k.to_display_string()) }.unwrap_or(Value::Null)), "Add" => { this.edit_items(|i| i.push(a(1))); VOID } "get_Count" => some(this.items().len()), _ => None },
        "System.Data.DataTableExtensions" | "System.Data.DataRowExtensions" => match name { "AsEnumerable" => some(Value::list(this.f("$rows").items())), "Field" => some(row_get(&this, &args[1]).unwrap_or(Value::Null)), _ => None },
        _ => None,
    }
}