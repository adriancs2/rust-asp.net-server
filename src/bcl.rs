//! Base class library shims used by classic Web Forms code-behind. Anything not handled here falls through to
//! the Web Forms layer and then to the original shims in `shims.rs`.
use std::cmp::Ordering;
use rustc_hash::FxHashMap as HashMap;
use std::sync::Arc;

use crate::text::Targs;
use crate::datetime::{ticks_to_ymdhms, TICKS_PER_SEC};
use crate::decimal::Decimal;
use crate::format;
use crate::obj;
use crate::value::{compare_text, ObjData, OrdMap, Value, ObjRef, ObjWeak};
use crate::vm::{throw, Vm};
use crate::xml::Xml;

pub type Ret = Result<Option<Value>, String>;

fn some<T: Into<V>>(v: T) -> Option<Ret> {
    Some(Ok(Some(v.into().0)))
}
pub struct V(pub Value);
impl From<Value> for V { fn from(v: Value) -> V { V(v) } }
impl From<String> for V { fn from(v: String) -> V { V(Value::str(v)) } }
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

pub fn dbnull() -> Value {
    static INSTANCE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    INSTANCE.get_or_init(|| Value::managed("System.DBNull")).clone()
}

pub fn static_field(class: &str, name: &str) -> Option<Value> {
    Some(match (class, name) {
        ("System.String", "Empty") => Value::str(""),
        ("System.DBNull", "Value") => dbnull(),
        ("System.DateTime", "MinValue") => Value::date(0),
        ("System.DateTime", "MaxValue") | ("System.Web.Caching.Cache", "NoAbsoluteExpiration") => Value::date(3_155_378_975_999_999_999),
        ("System.Data.SqlTypes.SqlDateTime", "MinValue") => Value::date(552_877_920_000_000_000),
        ("System.Data.SqlTypes.SqlDateTime", "MaxValue") => Value::date(3_155_378_975_999_970_000),
        ("System.TimeSpan", "Zero") | ("System.Web.Caching.Cache", "NoSlidingExpiration") => Value::obj(ObjData::TimeSpan(0)),
        ("System.EventArgs", "Empty") => Value::managed("System.EventArgs"),
        ("System.Decimal", "Zero") => Value::Dec(Decimal::new(0, 0)),
        ("System.Decimal", "One") => Value::Dec(Decimal::new(1, 0)),
        ("System.Decimal", "MinusOne") => Value::Dec(Decimal::new(-1, 0)),
        ("System.Type", "EmptyTypes") => Value::array("System.Type", vec![]),
        ("System.Guid", "Empty") => Value::str("00000000-0000-0000-0000-000000000000"),
        ("System.Drawing.Color", "Empty") | ("System.Web.UI.WebControls.Unit", "Empty") | ("System.Web.UI.WebControls.FontUnit", "Empty") => Value::str(""),
        ("System.Net.IPAddress", "Any") => crate::netfx::ip_value("0.0.0.0"),
        ("System.Net.IPAddress", "None") => crate::netfx::ip_value("255.255.255.255"),
        ("System.Net.IPAddress", "Loopback") => crate::netfx::ip_value("127.0.0.1"),
        ("System.Net.IPAddress", "IPv6Loopback") => crate::netfx::ip_value("::1"),
        ("System.Net.IPAddress", "IPv6Any") => crate::netfx::ip_value("::"),
        ("System.BitConverter", "IsLittleEndian") => Value::Bool(true),
        ("System.IO.Stream", "Null") => crate::io::memory(vec![]),
        ("System.IO.Path", "DirectorySeparatorChar") => Value::Char(std::path::MAIN_SEPARATOR as u16),
        ("System.IO.Path", "AltDirectorySeparatorChar") => Value::Char('/' as u16),
        ("System.IO.Path", "VolumeSeparatorChar") => Value::Char(if cfg!(windows) { ':' } else { '/' } as u16),
        ("System.IO.Path", "PathSeparator") => Value::Char(if cfg!(windows) { ';' } else { ':' } as u16),
        ("System.Data.SqlClient.SqlClientFactory", "Instance") => Value::managed("System.Data.SqlClient.SqlClientFactory"),
        _ if class.starts_with("System.Web.") => return crate::webforms::static_field(class, name),
        _ => return None,
    })
}

/// A Lazy<T> that already has its value.
pub fn lazy_of(v: Value) -> Value {
    Value::managed("System.Lazy`1").with("$created", Value::Bool(true)).with("$val", v)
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
        if let Some(l) = crate::linked::values(v) {
            return Ok(l);
        }
        if let Some(m) = v.f_opt("$map") {
            // A NameValueCollection yields its names; a class derived from Dictionary yields pairs.
            if v.ftype().contains("NameValueCollection") || v.ftype().contains("NameObjectCollection") { return Ok(m.map(|m| m.pairs().into_iter().map(|p| p.0).collect()).unwrap_or_default()); }
            let ty = self.type_name(v);
            if !self.is_user_type(&ty) || self.resolve_virtual(&ty, "GetEnumerator", 0, None).is_none() { return self.iterate(&m); }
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
                        m.owner_type == ety && m.name.ends_with("IEnumerator`1.get_Current") || m.owner_type == ety && m.name == "get_Current"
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

    pub fn arity(&self, f: &Value) -> usize {
        if let Value::Obj(o) = f {
            if let ObjData::Delegate { asm_id, method_token, target, .. } = &*o.lock().unwrap() {
                let asm_id = &(*asm_id as usize);
                if *asm_id == crate::vm::HOST { return *method_token as usize; }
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
                                out.push((name.to_string(), md.sig.ret_type.to_string()));
                            }
                        }
                    }
                }
            }
            cur = self.base_of(&cur).unwrap_or_default().to_string();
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
            "System.DateTime" => match format::parse_date_styled(t, 0) {
                Some(d) => Value::date_k(d.0, d.1),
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
            (_, "System.String") => Value::str(self.to_s(v)?),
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
    if args.first().map(|v| v.f_opt("$sql_kind").is_some()).unwrap_or(false) {
        if let Some(r) = crate::sqlclient_shim::dispatch_sqlclient(class, name, args) {
            return Some(r);
        }
    }
    if let Some(r) = crate::netfx::dispatch(vm, class, name, args) {
        return Some(r);
    }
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
                    let f = match args.get(1) { Some(Value::Str(f)) => f.clone(), _ => String::new().into() };
                    Some(match format::value(&v, &f) { Some(t) => Ok(Some(Value::str(t))), None => vm.to_s(&v).map(|t| Some(Value::str(t))) })
                }
                "CompareTo" => some(a(0).compare(&a(1)) as i32),
                "Equals" => some(a(0).equals(&a(1))),
                "GetHashCode" => some(a(0).as_i32()),
                "IsNaN" => some(a(0).as_f64().is_nan()),
                "IsInfinity" => some(a(0).as_f64().is_infinite()),
                "IsPositiveInfinity" => some(a(0).as_f64() == f64::INFINITY),
                "IsNegativeInfinity" => some(a(0).as_f64() == f64::NEG_INFINITY),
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
                "IsControl" => some(c.is_control()),
                "IsSeparator" => some(matches!(c, ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}')),
                "IsSurrogate" => some((0xD800..0xE000).contains(&a(0).as_i32())),
                "IsHighSurrogate" => some((0xD800..0xDC00).contains(&a(0).as_i32())),
                "IsLowSurrogate" => some((0xDC00..0xE000).contains(&a(0).as_i32())),
                "ConvertFromUtf32" => match char::from_u32(a(0).as_i32() as u32) {
                    Some(c) => some(c.to_string()),
                    None => Some(throw("System.ArgumentOutOfRangeException", "A valid UTF32 value is between 0x000000 and 0x10ffff, inclusive, and should not include surrogate codepoint values (0x00d800 ~ 0x00dfff).\r\nParameter name: utf32")),
                },
                "ConvertToUtf32" if !args[0].is_str() => some(0x10000 + ((a(0).as_i32() - 0xD800) << 10) + (a(1).as_i32() - 0xDC00)),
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
                Some(r.map(|t| Some(Value::str(t))))
            }
            "IsDBNull" => some(args[0].is_null() || args[0].ftype() == "System.DBNull"),
            "ChangeType" => Some(vm.convert(&args[0], &s(1)).map(Some)),
            "ToBase64String" | "FromBase64String" | "FromBase64CharArray" => None,
            _ => {
                let ty = format!("System.{}", name.strip_prefix("To")?);
                Some(vm.convert(&args[0], &ty).map(Some))
            }
        },
        "System.DateTime" => datetime(vm, name, args),
        "System.DateTimeOffset" => {
            let t = a(0).ticks().unwrap_or(0);
            match name {
                ".ctor" => {
                    let ticks = if args.len() >= 2 && args[1].ticks().is_some() { match args.get(2).and_then(|o| o.ticks()) { Some(o) => args[1].ticks().unwrap() - o, None => args[1].utc_ticks().unwrap() } } else { crate::datetime::now_utc_ticks() };
                    some(Value::date(ticks))
                }
                "get_Now" | "get_UtcNow" => some(Value::date(crate::datetime::now_utc_ticks())),
                "get_MinValue" => some(Value::date(0)),
                "get_UtcDateTime" => some(Value::date_k(t, 1)),
                "get_LocalDateTime" => some(Value::date_k(crate::datetime::to_local(t), 2)),
                "op_Implicit" => some(Value::date(a(0).utc_ticks()?)),
                "FromUnixTimeSeconds" => some(Value::date(crate::datetime::UNIX_EPOCH_TICKS + a(0).as_i64() * TICKS_PER_SEC)),
                "FromUnixTimeMilliseconds" => some(Value::date(crate::datetime::UNIX_EPOCH_TICKS + a(0).as_i64() * 10_000)),
                "get_DateTime" | "ToUniversalTime" | "ToLocalTime" => some(Value::date(t)),
                "get_Ticks" | "get_UtcTicks" => some(Value::I8(t)),
                "get_Offset" => some(Value::obj(ObjData::TimeSpan(0))),
                "ToUnixTimeMilliseconds" => some(Value::I8((t - crate::datetime::UNIX_EPOCH_TICKS) / 10_000)),
                "ToUnixTimeSeconds" => some(Value::I8((t - crate::datetime::UNIX_EPOCH_TICKS) / TICKS_PER_SEC)),
                "ToString" => some(format::date(t, &match args.get(1) { Some(Value::Str(f)) => f.clone(), _ => String::new().into() })),
                "op_Equality" | "Equals" => some(t == a(1).ticks().unwrap_or(-1)),
                "op_Inequality" => some(t != a(1).ticks().unwrap_or(-1)),
                "op_LessThan" => some(t < a(1).ticks().unwrap_or(0)),
                "op_GreaterThan" => some(t > a(1).ticks().unwrap_or(0)),
                "op_LessThanOrEqual" => some(t <= a(1).ticks().unwrap_or(0)),
                "op_GreaterThanOrEqual" => some(t >= a(1).ticks().unwrap_or(0)),
                "CompareTo" => some(t.cmp(&a(1).ticks().unwrap_or(0)) as i32),
                _ => None,
            }
        }
        "System.TimeSpan" => {
            let t = a(0).ticks().unwrap_or(0);
            let span = |t: i64| Value::obj(ObjData::TimeSpan(t));
            let unit = |n: &str| match n { "Days" => format::TICKS_PER_DAY, "Hours" => 3600 * TICKS_PER_SEC, "Minutes" => 60 * TICKS_PER_SEC, "Seconds" => TICKS_PER_SEC, _ => 10_000 };
            match name {
                ".ctor" if args.len() == 2 => some(span(a(1).as_i64())),
                ".ctor" if args.len() == 4 => some(span((a(1).as_i64() * 3600 + a(2).as_i64() * 60 + a(3).as_i64()) * TICKS_PER_SEC)),
                ".ctor" => some(span(((a(1).as_i64() * 24 + a(2).as_i64()) * 3600 + a(3).as_i64() * 60 + a(4).as_i64()) * TICKS_PER_SEC)),
                "ToString" => some(format::timespan_as(t, &args.get(1).filter(|f| f.is_str()).map(|f| f.to_display_string()).unwrap_or_default())),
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
        "System.Array" => match name {
            "GetUpperBound" => some(a(0).items().len() as i32 - 1),
            "GetLowerBound" => some(0),
            _ => array(vm, name, args),
        },
        "System.Nullable`1" => match name {
            ".ctor" if matches!(args[0], Value::Ref(_)) => { let v = nullable_value(vm, a(1)); tri!(vm.write_ref(&args[0], v)); VOID }
            ".ctor" => some(nullable_value(vm, a(1))),
            "get_HasValue" => some(!args[0].is_null()),
            "get_Value" if args[0].is_null() => Some(throw("System.InvalidOperationException", "Nullable object must have a value.")),
            "get_Value" => some(a(0)),
            "GetValueOrDefault" => some(if args[0].is_null() { if args.len() > 1 { a(1) } else { let t = vm.web.type_args.first().cloned().unwrap_or_default(); vm.default_of(&t) } } else { a(0) }),
            "ToString" => Some(vm.to_s(&args[0]).map(|t| Some(Value::str(t)))),
            "Equals" => some(args[0].equals(&args[1])),
            _ => None,
        },
        "System.Delegate" | "System.MulticastDelegate" => {
            let parts = |v: &Value| match v {
                Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Multicast(l) => l.clone(), _ => vec![v.clone()] },
                _ => Vec::new(),
            };
            let same = |x: &Value, y: &Value| match (x, y) {
                (Value::Obj(p), Value::Obj(q)) => ObjRef::ptr_eq(p, q) || {
                    let key = |o: &ObjRef| match &*o.lock().unwrap() { ObjData::Delegate { asm_id, method_token, target, .. } => Some((*asm_id, *method_token, match &**target { Value::Obj(t) => ObjRef::as_ptr(t) as usize, _ => 0 })), _ => None };
                    key(p) == key(q)
                },
                _ => false,
            };
            match name {
                "Combine" => { let mut l = parts(&a(0)); l.extend(parts(&a(1))); some(match l.len() { 0 => Value::Null, 1 => l.remove(0), _ => Value::obj(ObjData::Multicast(l)) }) }
                "Remove" => { let mut l = parts(&a(0)); let gone = a(1); if let Some(i) = l.iter().rposition(|x| same(x, &gone)) { l.remove(i); } some(match l.len() { 0 => Value::Null, 1 => l.remove(0), _ => Value::obj(ObjData::Multicast(l)) }) }
                "op_Equality" | "Equals" => some(same(&a(0), &a(1))),
                "DynamicInvoke" => { let list = a(1).items(); Some(vm.invoke_delegate(&a(0), list)) }
                "get_Method" => {
                    if let Value::Obj(o) = &a(0) {
                        let info = match &*o.lock().unwrap() {
                            ObjData::Delegate { asm_id, method_token, .. } => Some((*asm_id as usize, *method_token)),
                            ObjData::Multicast(l) => l.last().and_then(|d| if let Value::Obj(o2) = d { if let ObjData::Delegate { asm_id, method_token, .. } = &*o2.lock().unwrap() { Some((*asm_id as usize, *method_token)) } else { None } } else { None }),
                            _ => None,
                        };
                        if let Some((asm_id, tok)) = info.filter(|i| i.0 != crate::vm::HOST) {
                            let row = (tok & 0x00FF_FFFF) as usize;
                            let (owner, mname) = if tok >> 24 == 0x06 {
                                let md = &vm.assemblies[asm_id].method_defs[row - 1];
                                (md.owner_type.clone(), md.name.clone())
                            } else if tok >> 24 == 0x0A {
                                let mr = &vm.assemblies[asm_id].member_refs[row - 1];
                                (mr.class_name.clone(), mr.name.clone())
                            } else {
                                Default::default()
                            };
                            return some(vm.method_info(asm_id, tok, mname == ".ctor", &owner, &mname));
                        }
                    }
                    some(Value::Null)
                }
                "get_Target" => {
                    if let Value::Obj(o) = &a(0) {
                        if let ObjData::Delegate { target, .. } = &*o.lock().unwrap() {
                            return some((**target).clone());
                        }
                    }
                    some(Value::Null)
                }
                _ => None,
            }
        }
        c if c.starts_with("System.ComponentModel.Composition.") => crate::mef::dispatch(vm, c, name, args),
        "System.Threading.Interlocked" => {
            let cur = tri!(vm.read_maybe_ref(&args[0]));
            match name {
                "CompareExchange" => { let hit = cur.same(&args[2]) || cur.is_null() && args[2].is_null() || !matches!(cur, Value::Obj(_)) && cur.equals(&args[2]); if hit { tri!(vm.write_ref(&args[0], a(1))); } some(cur) }
                "Exchange" => { tri!(vm.write_ref(&args[0], a(1))); some(cur) }
                "Read" => some(cur),
                "Add" => { let v = tri!(crate::vm::arith(cur, a(1), '+')); tri!(vm.write_ref(&args[0], v.clone())); some(v) }
                "Increment" | "Decrement" => { let v = tri!(crate::vm::arith(cur, Value::I4(1), if name == "Increment" { '+' } else { '-' })); tri!(vm.write_ref(&args[0], v.clone())); some(v) }
                _ => None,
            }
        }
        "System.Type" | "System.Reflection.MemberInfo" | "System.Reflection.TypeInfo" if args.first().map(|v| v.is_str()).unwrap_or(false) => {
            let full = s(0);
            let base_full = crate::metadata::strip_args(&full).to_string();
            match name {
                "GetType" => {
                    let tname = full.split(',').next().unwrap_or("").trim().to_string();
                    let _ = vm.ensure_type(&full);
                    if vm.is_user_type(&tname) || crate::webforms::types::get(&tname).is_some() || crate::netfx::is_known_type(&tname) || tname.starts_with("System.Data.SqlClient.") {
                        some(tname)
                    } else {
                        some(Value::Null)
                    }
                }
                "get_Name" => some(base_full.rsplit(['.', '+']).next().unwrap_or("")),
                "get_FullName" | "ToString" => some(full),
                "get_Namespace" => some(base_full.rsplit_once('.').map(|x| x.0).unwrap_or("")),
                "get_AssemblyQualifiedName" => some(full),
                "get_Assembly" => {
                    if let Some(&id) = vm.type_to_asm.get(&base_full) {
                        let n = vm.assemblies[id].name.clone();
                        some(Value::managed("System.Reflection.Assembly").with("$asmId", Value::I4(id as i32)).with("$name", Value::str(n)))
                    } else {
                        some(Value::managed("System.Reflection.Assembly").with("$asmId", Value::I4(-1)).with("$name", Value::str("mscorlib")))
                    }
                }
                "get_IsEnum" => some(vm.is_enum(&base_full)),
                "get_IsGenericType" => some(full.contains('`') || full.contains('<')),
                "get_IsGenericTypeDefinition" => some(full.contains('`') && !full.contains('<')),
                "get_IsConstructedGenericType" => some(full.contains('`') && full.contains('<') && !full.contains('!')),
                "get_IsGenericParameter" => some(full.starts_with('!')),
                "MakeGenericType" => {
                    let targs: Vec<String> = a(1).items().into_iter().map(|v| v.to_display_string()).collect();
                    some(format!("{}<{}>", base_full, targs.join(",")))
                }
                "MakeArrayType" => some(format!("{}[]", full)),
                "get_GenericTypeArguments" => {
                    let gargs = crate::metadata::generic_args(&full);
                    some(Value::array("System.Type", gargs.into_iter().map(Value::str).collect()))
                }
                "get_IsArray" => some(full.ends_with(']')),
                "get_IsNested" => some(base_full.contains('+')),
                "get_IsByRef" => some(full.ends_with('&')),
                "get_IsPointer" => some(full.ends_with('*')),
                "get_IsValueType" => some(vm.is_enum(&base_full) || vm.base_of(&base_full).as_deref() == Some("System.ValueType") || matches!(base_full.as_str(), "System.Boolean" | "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16" | "System.Int32" | "System.UInt32" | "System.Int64" | "System.UInt64" | "System.Single" | "System.Double" | "System.Decimal" | "System.Char" | "System.DateTime" | "System.TimeSpan" | "System.Guid")),
                "get_IsPrimitive" => some(matches!(base_full.as_str(), "System.Boolean" | "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16" | "System.Int32" | "System.UInt32" | "System.Int64" | "System.UInt64" | "System.Single" | "System.Double" | "System.Char" | "System.IntPtr" | "System.UIntPtr")),
                "get_IsInterface" => {
                    let iface = vm.type_to_asm.get(&base_full).and_then(|&id| vm.assemblies[id].type_by_name.get(&base_full).map(|&ti| vm.assemblies[id].type_defs[ti].flags & 0x20 != 0)).unwrap_or_else(|| base_full.rsplit(['.', '+']).next().map(|n| n.starts_with('I') && n.chars().nth(1).map(|c| c.is_uppercase()).unwrap_or(false)).unwrap_or(false));
                    some(iface)
                }
                "get_IsAbstract" => {
                    let abs = vm.type_to_asm.get(&base_full).and_then(|&id| vm.assemblies[id].type_by_name.get(&base_full).map(|&ti| vm.assemblies[id].type_defs[ti].flags & 0x80 != 0)).unwrap_or(false);
                    some(abs)
                }
                "get_IsSealed" => {
                    let sealed = vm.type_to_asm.get(&base_full).and_then(|&id| vm.assemblies[id].type_by_name.get(&base_full).map(|&ti| vm.assemblies[id].type_defs[ti].flags & 0x100 != 0)).unwrap_or(false);
                    some(sealed)
                }
                "get_IsPublic" | "get_IsNestedPublic" | "get_IsVisible" => {
                    let pub_ = vm.type_to_asm.get(&base_full).and_then(|&id| vm.assemblies[id].type_by_name.get(&base_full).map(|&ti| matches!(vm.assemblies[id].type_defs[ti].flags & 7, 1 | 2))).unwrap_or(true);
                    some(pub_)
                }
                "get_IsClass" => {
                    let is_c = vm.type_to_asm.get(&base_full).and_then(|&id| vm.assemblies[id].type_by_name.get(&base_full).map(|&ti| vm.assemblies[id].type_defs[ti].flags & 0x20 == 0)).unwrap_or(true)
                        && !vm.is_enum(&base_full)
                        && vm.base_of(&base_full).as_deref() != Some("System.ValueType");
                    some(is_c)
                }
                "get_ContainsGenericParameters" => some(full.contains('!') || (full.contains('`') && !full.contains('<'))),
                "GetConstructors" | "get_DeclaredConstructors" => {
                    let flags_filter = if args.len() > 1 { a(1).as_i32() } else { 0x14 }; // Public | Instance
                    let want_public = flags_filter & 0x10 != 0;
                    let want_nonpublic = flags_filter & 0x20 != 0;
                    let mut raw_ctors: Vec<(usize, u32)> = Vec::new();
                    if let Some(&id) = vm.type_to_asm.get(&base_full) {
                        let asm = &vm.assemblies[id];
                        if let Some(&ti) = asm.type_by_name.get(&base_full) {
                            let td = &asm.type_defs[ti];
                            for m in td.method_list..td.method_end {
                                let md = &asm.method_defs[m - 1];
                                if md.name == ".ctor" {
                                    let is_pub = md.flags & 7 == 6;
                                    if (is_pub && want_public) || (!is_pub && want_nonpublic) || (!want_public && !want_nonpublic) {
                                        raw_ctors.push((id, 0x0600_0000u32 | (m as u32)));
                                    }
                                }
                            }
                        }
                    }
                    let ctors: Vec<Value> = raw_ctors.into_iter().map(|(id, tok)| {
                        if full == base_full {
                            vm.method_info(id, tok, true, &full, ".ctor")
                        } else {
                            Value::managed("System.Reflection.ConstructorInfo")
                                .with("$asmId", Value::I4(id as i32))
                                .with("$tok", Value::I4(tok as i32))
                                .with("$owner", Value::str(full.clone()))
                                .with("$name", Value::str(".ctor"))
                        }
                    }).collect();
                    // A collection of the framework can be created without arguments.
                    if ctors.is_empty() && !vm.is_user_type(&base_full) && base_full.starts_with("System.Collections.") && !vm.is_interface(&base_full) {
                        let c = Value::managed("System.Reflection.ConstructorInfo").with("$asmId", Value::I4(-1)).with("$owner", Value::str(full.clone())).with("$name", Value::str(".ctor"));
                        return some(Value::array("System.Reflection.ConstructorInfo", vec![c]));
                    }
                    some(Value::array("System.Reflection.ConstructorInfo", ctors))
                }
                "GetConstructor" => {
                    let want_types: Vec<String> = args.last().map(|v| v.items().into_iter().map(|t| t.to_display_string()).collect()).unwrap_or_default();
                    let mut found_tok = None;
                    if let Some(&id) = vm.type_to_asm.get(&base_full) {
                        let asm = &vm.assemblies[id];
                        if let Some(&ti) = asm.type_by_name.get(&base_full) {
                            let td = &asm.type_defs[ti];
                            for m in td.method_list..td.method_end {
                                let md = &asm.method_defs[m - 1];
                                if md.name == ".ctor" && md.sig.param_types == want_types {
                                    found_tok = Some((id, 0x0600_0000u32 | (m as u32)));
                                    break;
                                }
                            }
                        }
                    }
                    some(found_tok.map(|(id, tok)| vm.method_info(id, tok, true, &full, ".ctor")).unwrap_or(Value::Null))
                }
                // A framework class only knows its properties here.
                "GetMember" => {
                    let p = tri!(vm.external("System.Type", "GetProperty", vec![a(0), a(1)], None)).unwrap_or(Value::Null);
                    some(Value::array("System.Reflection.MemberInfo", if p.is_null() { vec![] } else { vec![p] }))
                }
                "GetMethods" | "GetMembers" if !crate::netfx::framework_methods(&base_full).is_empty() => some(Value::array("System.Reflection.MethodInfo", crate::netfx::framework_methods(&base_full))),
                "GetMethods" => {
                    let mut raw_methods: Vec<(usize, u32, String)> = Vec::new();
                    if let Some(&id) = vm.type_to_asm.get(&base_full) {
                        let asm = &vm.assemblies[id];
                        if let Some(&ti) = asm.type_by_name.get(&base_full) {
                            let td = &asm.type_defs[ti];
                            for m in td.method_list..td.method_end {
                                let md = &asm.method_defs[m - 1];
                                if md.name != ".ctor" && md.name != ".cctor" {
                                    raw_methods.push((id, 0x0600_0000u32 | (m as u32), md.name.clone().to_string()));
                                }
                            }
                        }
                    }
                    let out: Vec<Value> = raw_methods.into_iter().map(|(id, tok, n)| vm.method_info(id, tok, false, &full, &n)).collect();
                    some(Value::array("System.Reflection.MethodInfo", out))
                }
                "GetMethod" => {
                    let mname = s(1);
                    if let Some(m) = crate::netfx::framework_methods(&base_full).into_iter().find(|m| m.gs("$name") == mname) { return some(m); }
                    let found = vm.find_method(&base_full, &mname).map(|(id, m_idx)| vm.method_info(id, 0x0600_0000u32 | ((m_idx + 1) as u32), false, &full, &mname)).unwrap_or(Value::Null);
                    some(found)
                }
                "GetProperty" => {
                    let pname = s(1);
                    let getter_name = format!("get_{}", pname);
                    let setter_name = format!("set_{}", pname);
                    let mut found = Value::Null;
                    let mut cur = base_full.clone();
                    while let Some(&id) = vm.type_to_asm.get(&cur) {
                        let asm = &vm.assemblies[id];
                        let g_idx = asm.find_method(&cur, &getter_name);
                        let s_idx = asm.find_method(&cur, &setter_name);
                        if g_idx.is_some() || s_idx.is_some() {
                            let pt = g_idx
                                .map(|m| asm.method_defs[m].sig.ret_type.clone())
                                .or_else(|| s_idx.and_then(|m| asm.method_defs[m].sig.param_types.first().cloned()))
                                .unwrap_or_else(|| "System.Object".into());
                            let g_tok = g_idx.map(|m| (0x0600_0000u32 | ((m + 1) as u32)) as i32).unwrap_or(0);
                            let s_tok = s_idx.map(|m| (0x0600_0000u32 | ((m + 1) as u32)) as i32).unwrap_or(0);
                            found = Value::managed("System.Reflection.PropertyInfo")
                                .with("Name", Value::str(pname))
                                .with("DeclaringType", Value::str(cur.clone()))
                                .with("PropertyType", Value::str(pt))
                                .with("CanRead", Value::Bool(g_idx.is_some()))
                                .with("CanWrite", Value::Bool(s_idx.is_some()))
                                .with("$getAsm", Value::I4(id as i32))
                                .with("$getTok", Value::I4(g_tok))
                                .with("$setAsm", Value::I4(id as i32))
                                .with("$setTok", Value::I4(s_tok));
                            break;
                        }
                        cur = vm.base_of(&cur).unwrap_or_default().to_string();
                    }
                    // A property of a framework class. It has no method tokens.
                    if found.is_null() && !vm.is_user_type(&base_full) {
                        let pair = base_full == "System.Collections.Generic.KeyValuePair`2";
                        let known = crate::webforms::types::prop(&base_full, &s(1)).map(|p| p.ty.clone())
                            .or_else(|| { let at = match s(1).as_str() { "Key" => 0, "Value" => 1, _ => return None }; if !pair { return None; } Some(crate::metadata::generic_args(&full).get(at).cloned().unwrap_or_else(|| "System.Object".into())) }).or_else(|| (s(1) == "Item" && base_full.starts_with("System.Collections.")).then(|| "System.Object".to_string()));
                        if let Some(pt) = known {
                            found = Value::managed("System.Reflection.PropertyInfo").with("Name", a(1)).with("DeclaringType", Value::str(base_full.clone())).with("PropertyType", Value::str(pt)).with("CanRead", Value::Bool(true)).with("CanWrite", Value::Bool(true));
                        }
                    }
                    some(found)
                }
                "GetProperties" => {
                    let flags_filter = if args.len() > 1 { a(1).as_i32() } else { 0x1C }; // Public | Instance | Static
                    let want_public = flags_filter & 0x10 != 0;
                    let want_nonpublic = flags_filter & 0x20 != 0;
                    let declared_only = flags_filter & 0x02 != 0;
                    let owner_gargs = crate::metadata::generic_args(&full);
                    let mut seen = std::collections::HashSet::new();
                    let mut out = Vec::new();
                    let mut cur = base_full.clone();
                    while let Some(&id) = vm.type_to_asm.get(&cur) {
                        let asm = &vm.assemblies[id];
                        for (owner, pname) in &asm.properties {
                            if owner != &cur || !seen.insert(pname.clone()) {
                                continue;
                            }
                            let g_idx = asm.find_method(&cur, &format!("get_{}", pname)).filter(|&m| asm.method_defs[m].sig.param_count == 0);
                            let s_idx = asm.find_method(&cur, &format!("set_{}", pname)).filter(|&m| asm.method_defs[m].sig.param_count == 1);
                            if g_idx.is_none() && s_idx.is_none() {
                                continue;
                            }
                            let is_pub = g_idx.map(|m| asm.method_defs[m].flags & 7 == 6).unwrap_or(false)
                                || s_idx.map(|m| asm.method_defs[m].flags & 7 == 6).unwrap_or(false);
                            if !((is_pub && want_public) || (!is_pub && want_nonpublic) || (!want_public && !want_nonpublic)) {
                                continue;
                            }
                            let mut pt = g_idx
                                .map(|m| asm.method_defs[m].sig.ret_type.clone())
                                .or_else(|| s_idx.and_then(|m| asm.method_defs[m].sig.param_types.first().cloned()))
                                .unwrap_or_else(|| "System.Object".into());
                            for (idx, ga) in owner_gargs.iter().enumerate() {
                                pt = pt.replace(&format!("!{}", idx), ga).into();
                            }
                            let g_tok = g_idx.map(|m| (0x0600_0000u32 | ((m + 1) as u32)) as i32).unwrap_or(0);
                            let s_tok = s_idx.map(|m| (0x0600_0000u32 | ((m + 1) as u32)) as i32).unwrap_or(0);
                            out.push(
                                Value::managed("System.Reflection.PropertyInfo")
                                    .with("Name", Value::str(pname.clone()))
                                    .with("DeclaringType", Value::str(cur.clone()))
                                    .with("PropertyType", Value::str(pt))
                                    .with("CanRead", Value::Bool(g_idx.is_some()))
                                    .with("CanWrite", Value::Bool(s_idx.is_some()))
                                    .with("$getAsm", Value::I4(id as i32))
                                    .with("$getTok", Value::I4(g_tok))
                                    .with("$setAsm", Value::I4(id as i32))
                                    .with("$setTok", Value::I4(s_tok)),
                            );
                        }
                        if declared_only {
                            break;
                        }
                        cur = vm.base_of(&cur).unwrap_or_default().to_string();
                    }
                    some(Value::array("System.Reflection.PropertyInfo", out))
                }
                "GetFields" => {
                    let mut out = Vec::new();
                    let public: &[&str] = match base_full.as_str() { "System.Web.UI.Pair" => &["First", "Second"], "System.Web.UI.Triplet" => &["First", "Second", "Third"], _ => &[] };
                    // One object per field: callers look for the same member in two lists.
                    for f in public { out.push(vm.infos.entry(format!("fx:{}.{}", base_full, f)).or_insert_with(|| Value::managed("System.Reflection.FieldInfo").with("Name", Value::str(*f)).with("DeclaringType", Value::str(base_full.clone())).with("FieldType", Value::str("System.Object"))).clone()); }
                    if let Some(&id) = vm.type_to_asm.get(&base_full) {
                        let asm = &vm.assemblies[id];
                        if let Some(&ti) = asm.type_by_name.get(&base_full) {
                            let td = &asm.type_defs[ti];
                            for f in td.field_list..td.field_end {
                                let fd = &asm.field_defs[f - 1];
                                if !fd.name.starts_with('<') {
                                    out.push(
                                        Value::managed("System.Reflection.FieldInfo")
                                            .with("Name", Value::str(fd.name.clone()))
                                            .with("DeclaringType", Value::str(full.clone()))
                                            .with("FieldType", Value::str(fd.type_name.clone())),
                                    );
                                }
                            }
                        }
                    }
                    some(Value::array("System.Reflection.FieldInfo", out))
                }
                "GetField" => {
                    let fname = s(1);
                    let mut found = Value::Null;
                    if let Some(&id) = vm.type_to_asm.get(&base_full) {
                        let asm = &vm.assemblies[id];
                        if let Some(&ti) = asm.type_by_name.get(&base_full) {
                            let td = &asm.type_defs[ti];
                            for f in td.field_list..td.field_end {
                                let fd = &asm.field_defs[f - 1];
                                if fd.name == fname {
                                    found = Value::managed("System.Reflection.FieldInfo")
                                        .with("Name", Value::str(fname.clone()))
                                        .with("DeclaringType", Value::str(full.clone()))
                                        .with("FieldType", Value::str(fd.type_name.clone()));
                                    break;
                                }
                            }
                        }
                    }
                    if found.is_null() && base_full == "System.Data.SqlClient.SqlClientFactory" && fname == "Instance" {
                        found = Value::managed("System.Reflection.FieldInfo")
                            .with("Name", Value::str("Instance"))
                            .with("DeclaringType", Value::str(base_full.clone()))
                            .with("FieldType", Value::str(base_full.clone()));
                    }
                    some(found)
                }
                "GetInterfaces" => {
                    let mut ifaces = Vec::new();
                    let mut cur = base_full.clone();
                    while let Some(&id) = vm.type_to_asm.get(&cur) {
                        if let Some(list) = vm.assemblies[id].interfaces.get(&cur) {
                            for i in list {
                                if !ifaces.contains(i) {
                                    ifaces.push(i.clone());
                                }
                            }
                        }
                        cur = vm.base_of(&cur).unwrap_or_default().to_string();
                    }
                    some(Value::array("System.Type", ifaces.into_iter().map(Value::str).collect()))
                }
                "GetCustomAttributes" => some(Value::array("System.Object", vec![])),
                "IsDefined" => some(false),
                "GetInterface" => {
                    let want = s(1);
                    let same = |i: &str| { let i = crate::metadata::strip_args(i); i == want || i.rsplit('.').next() == Some(want.as_str()) };
                    let mut cur = base_full.clone();
                    let mut hit = Value::Null;
                    while let Some(&id) = vm.type_to_asm.get(&cur) {
                        if let Some(i) = vm.assemblies[id].interfaces.get(&cur).and_then(|l| l.iter().find(|i| same(i))) { hit = Value::str(i.clone()); break; }
                        cur = vm.base_of(&cur).unwrap_or_default().to_string();
                    }
                    let basic = vm.is_enum(&base_full) || matches!(base_full.as_str(), "System.String" | "System.Boolean" | "System.Char" | "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16" | "System.Int32" | "System.UInt32" | "System.Int64" | "System.UInt64" | "System.Single" | "System.Double" | "System.Decimal" | "System.DateTime");
                    if basic { if let Some(i) = ["System.IConvertible", "System.IComparable", "System.IFormattable"].iter().find(|i| same(i)) { hit = Value::str(*i); } }
                    if hit.is_null() { if let Some(i) = crate::webforms::types::chain(&base_full).find_map(|t| t.interfaces.iter().find(|i| same(i))) { hit = Value::str(i.clone()); } }
                    some(hit)
                }
                "InvokeMember" => {
                    let mname = s(1);
                    let flags = a(2).as_i32();
                    let target = a(4);
                    let call_args = a(5).items();
                    if flags & 0x200 != 0 || mname.is_empty() {
                        let _ = vm.ensure_type(&base_full);
                        let inst = tri!(vm.new_object(&base_full, call_args));
                        some(inst)
                    } else if !target.is_null() {
                        some(tri!(vm.call_method(&target, &mname, call_args)))
                    } else {
                        some(tri!(vm.invoke_by_name(&base_full, &mname, call_args)).unwrap_or(Value::Null))
                    }
                }
                "get_DeclaringType" => some(full.rsplit_once('+').map(|x| Value::Str(x.0.into())).unwrap_or(Value::Null)),
                "GetElementType" => some(full.trim_end_matches(['&', '*']).split('[').next().unwrap_or(&full)),
                "GetGenericTypeDefinition" => some(crate::metadata::strip_args(&full)),
                "GetGenericArguments" => {
                    let gargs = crate::metadata::generic_args(&full);
                    some(Value::array("System.Type", gargs.into_iter().map(Value::str).collect()))
                }
                "IsInstanceOfType" => {
                    // A boxed Nullable<T> is a boxed T.
                    let t = if base_full == "System.Nullable`1" { crate::metadata::generic_args(&full).into_iter().next().unwrap_or_default() } else { full.clone() };
                    some(!args[1].is_null() && (vm.is_instance(&a(1), &t) || vm.is_enum(&t) && matches!(a(1).unzero(), Value::I4(_) | Value::Enum(..))))
                }
                "IsAssignableFrom" => some(vm.is_type(&s(1), &full)),
                "get_BaseType" => {
                    let bt = vm.base_of(&base_full).or_else(|| {
                        if base_full == "System.Object" || base_full.is_empty() {
                            None
                        } else if base_full.ends_with(']') {
                            Some("System.Array".into())
                        } else if matches!(
                            base_full.as_str(),
                            "System.Boolean" | "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16"
                                | "System.Int32" | "System.UInt32" | "System.Int64" | "System.UInt64"
                                | "System.Single" | "System.Double" | "System.Decimal" | "System.Char"
                                | "System.DateTime" | "System.DateTimeOffset" | "System.TimeSpan" | "System.Guid"
                                | "System.IntPtr" | "System.UIntPtr" | "System.Enum"
                        ) {
                            Some("System.ValueType".into())
                        } else {
                            Some("System.Object".into())
                        }
                    });
                    some(bt.map(Value::str).unwrap_or(Value::Null))
                }
                "Equals" => some(full == s(1)),
                _ => None,
            }
        }
        "System.Runtime.CompilerServices.RuntimeHelpers" if name == "get_OffsetToStringData" => some(0),
        "System.Runtime.CompilerServices.RuntimeHelpers" if name == "GetObjectValue" => some(a(0)),
        "System.Runtime.CompilerServices.RuntimeHelpers" if name == "EnsureSufficientExecutionStack" => VOID,
        "System.Runtime.CompilerServices.RuntimeHelpers" if name == "TryEnsureSufficientExecutionStack" => some(true),
        "System.ComponentModel.PropertyChangedEventArgs" => match name {
            ".ctor" => some(Value::managed(class).with("PropertyName", a(1))),
            "get_PropertyName" => some(a(0).get("PropertyName")),
            _ => None,
        },
        "System.Runtime.CompilerServices.RuntimeHelpers" if name == "InitializeArray" => {
            let packed = a(1).as_i64() as u64;
            let asm_id = (packed >> 32) as usize;
            let tok = (packed & 0xFF_FFFF) as usize;
            let asm = vm.assemblies.get(asm_id)?;
            let off = *asm.field_data.get(&(tok.checked_sub(1)?))?;
            if let Value::Obj(o) = &args[0] {
                if let ObjData::Array { elem_type, items } = &mut *o.lock().unwrap() {
                    let d = &asm.source.data[off..];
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
        "System.AppContext" => match name {
            "TryGetSwitch" => {
                let sw = s(0);
                let disable_dyn = sw.contains("DisableDynamicEngine") || sw.contains("IsDynamicCode");
                if let Some(r) = args.get(1) {
                    tri!(vm.write_ref(r, Value::Bool(disable_dyn)));
                }
                some(disable_dyn)
            }
            "get_BaseDirectory" => some(crate::webforms::services::map_path(vm, "~/")),
            "GetData" => some(Value::Null),
            "SetSwitch" => VOID,
            _ => None,
        },
        "System.Runtime.CompilerServices.RuntimeFeature" => match name {
            "get_IsDynamicCodeSupported" | "get_IsDynamicCodeCompiled" => some(false),
            "IsSupported" => some(false),
            _ => None,
        },
        "System.Runtime.CompilerServices.FormattableStringFactory" => match name {
            "Create" => {
                let fmt = s(0);
                let items = a(1).items();
                let formatted = tri!(vm.string_format(&fmt, &items));
                some(Value::managed("System.FormattableString").with("$text", Value::str(formatted)).with("$fmt", Value::str(fmt)).with("$args", a(1)))
            }
            _ => None,
        },
        "System.FormattableString" => match name {
            "Invariant" | "CurrentCulture" | "ToString" => some(a(0).get("$text")),
            "get_Format" => some(a(0).get("$fmt")),
            "GetArguments" => some(a(0).get("$args")),
            "get_ArgumentCount" => some(a(0).get("$args").items().len()),
            _ => None,
        },
        "System.Security.Cryptography.CryptoConfig" => match name {
            "get_AllowOnlyFipsAlgorithms" => some(false),
            _ => None,
        },
        "System.AppDomain" => match name {
            "get_CurrentDomain" => some(Value::managed("System.AppDomain")),
            "get_BaseDirectory" => some(crate::webforms::services::map_path(vm, "~/")),
            "get_RelativeSearchPath" => some(vm.app_root.join("bin").to_string_lossy().into_owned()),
            "get_SetupInformation" => some(Value::managed("System.AppDomainSetup")),
            "GetAssemblies" => {
                vm.ensure_bin_assemblies();
                let items: Vec<Value> = vm
                    .assemblies
                    .iter()
                    .enumerate()
                    .map(|(i, a)| Value::managed("System.Reflection.Assembly").with("$asmId", Value::I4(i as i32)).with("$name", Value::str(a.name.clone())))
                    .collect();
                some(Value::array("System.Reflection.Assembly", items))
            }
            "get_Id" => some(2),
            "get_FriendlyName" => some("/LM/W3SVC/1/ROOT-1"),
            "GetData" => some(Value::Null),
            n if n.starts_with("add_") || n.starts_with("remove_") => VOID,
            _ => None,
        },
        "System.Reflection.Assembly" if name == "GetManifestResourceStream" => {
            let id = a(0).get("$asmId").as_i32();
            let n = if args.len() > 2 { s(2) } else { s(1) };
            some(vm.assemblies.get(id.max(0) as usize).filter(|_| id >= 0).and_then(|x| x.resource(&n).map(|b| crate::io::memory(b.to_vec()))).unwrap_or(Value::Null))
        }
        // The size of a type or of a value: the sum of its fields for a structure.
        "System.Runtime.InteropServices.Marshal" if name == "SizeOf" => {
            fn size(vm: &Vm, t: &str) -> i32 {
                match t {
                    "System.Byte" | "System.SByte" => 1, "System.Int16" | "System.UInt16" | "System.Char" => 2, "System.Int64" | "System.UInt64" | "System.Double" | "System.IntPtr" | "System.UIntPtr" => 8,
                    "System.Decimal" | "System.Guid" => 16,
                    // A colour is four bytes that also have one common name.
                    t if t.ends_with("Color32") => 4,
                    t => match vm.type_to_asm.get(t).and_then(|a| { let a = &vm.assemblies[*a]; let d = &a.type_defs[*a.type_by_name.get(t)?]; Some((d.field_list..d.field_end).map(|f| &a.field_defs[f - 1]).filter(|f| f.flags & 0x10 == 0).map(|f| f.type_name.clone()).collect::<Vec<_>>()) }) { Some(f) if !vm.is_enum(t) => f.iter().map(|f| size(vm, f)).sum(), _ => 4 },
                }
            }
            let t = match args.first() { Some(v) if v.is_str() => s(0), Some(v) => vm.type_name(v).to_string(), None => vm.web.type_args.first().cloned().unwrap_or_default().to_string() };
            some(size(vm, &t))
        }
        // Offsets and length count bytes.
        "System.Buffer" if name == "BlockCopy" => {
            let size = |v: &Value| match v { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Array { elem_type, .. } => match elem_type.as_str() { "System.Byte" | "System.SByte" | "System.Boolean" => 1, "System.Char" | "System.Int16" | "System.UInt16" => 2, "System.Int64" | "System.UInt64" | "System.Double" => 8, _ => 4 }, _ => 1 }, _ => 1 };
            let (from, to) = (size(&args[0]), size(&args[2]));
            if [1, 3, 4].iter().any(|&i| a(i).as_i32() < 0) { return Some(throw("System.ArgumentOutOfRangeException", "Non-negative number required.")); }
            let (at, dest, n) = (a(1).as_i32() as usize, a(3).as_i32() as usize, a(4).as_i32() as usize);
            if at + n > args[0].items().len() * from || dest + n > args[2].items().len() * to { return Some(throw("System.ArgumentException", "Offset and length were out of bounds for the array or count is greater than the number of elements from index to the end of the source collection.")); }
            if from == to && at % from == 0 && dest % from == 0 && n % from == 0 {
                let part: Vec<Value> = args[0].items().into_iter().skip(at / from).take(n / from).collect();
                args[2].edit_items(|d| for (slot, v) in d.iter_mut().skip(dest / from).zip(part) { *slot = v; });
                return VOID;
            }
            let whole = |v: &Value, size: usize| -> Vec<u8> { v.items().iter().flat_map(|x| x.as_i64().to_le_bytes()[..size].to_vec()).collect() };
            let (src, mut dst) = (whole(&args[0], from), whole(&args[2], to));
            dst[dest..dest + n].copy_from_slice(&src[at..at + n]);
            args[2].edit_items(|d| for (slot, b) in d.iter_mut().zip(dst.chunks_exact(to)) { let mut raw = [0u8; 8]; raw[..to].copy_from_slice(b); let x = i64::from_le_bytes(raw); *slot = match slot { Value::Char(_) => Value::Char(x as u16), Value::I8(_) => Value::I8(x), _ => Value::I4(x as i32) }; });
            VOID
        }
        "System.Globalization.CharUnicodeInfo" if name == "GetUnicodeCategory" => {
            let c = if args.len() > 1 { chars_of(&args[0]).get(a(1).as_i32() as usize).copied().unwrap_or(' ') } else { chars_of(&args[0]).first().copied().unwrap_or(' ') };
            some(Value::Enum("System.Globalization.UnicodeCategory".into(), crate::netfx::category(c)))
        }
        "System.Reflection.Assembly" => match name {
            "GetEntryAssembly" => some(Value::Null), // In ASP.NET / IIS, GetEntryAssembly() is null
            "GetExecutingAssembly" | "GetCallingAssembly" => {
                let id = vm.cur_asm_id();
                let n = vm.assemblies[id].name.clone();
                some(Value::managed("System.Reflection.Assembly").with("$asmId", Value::I4(id as i32)).with("$name", Value::str(n)))
            }
            "Load" | "LoadWithPartialName" => {
                let target = if a(0).is_managed() { a(0).get("Name").to_display_string() } else { s(0) };
                if let Some(id) = vm.ensure_assembly(&target) {
                    let n = vm.assemblies[id].name.clone();
                    some(Value::managed("System.Reflection.Assembly").with("$asmId", Value::I4(id as i32)).with("$name", Value::str(n)))
                } else {
                    some(Value::Null)
                }
            }
            "GetName" => {
                let n = a(0).get("$name").to_display_string();
                some(Value::managed("System.Reflection.AssemblyName").with("Name", Value::str(n.clone())).with("FullName", Value::str(n)))
            }
            "get_FullName" | "ToString" => some(a(0).get("$name").to_display_string()),
            "get_IsDynamic" | "get_GlobalAssemblyCache" => some(false),
            "get_Location" | "get_CodeBase" => {
                let n = a(0).get("$name").to_display_string();
                some(vm.app_root.join("bin").join(format!("{}.dll", n)).to_string_lossy().into_owned())
            }
            "GetTypes" | "GetExportedTypes" | "get_ExportedTypes" | "get_DefinedTypes" => {
                let id = a(0).get("$asmId").as_i32().max(0) as usize;
                let Some(asm) = vm.assemblies.get(id).cloned() else { return some(Value::array("System.Type", vec![])) };
                // The same texts every time: what is known about them is found by address.
                let items = asm.type_defs.iter().map(|t| { let n = crate::text::Name::from(&t.full_name); vm.type_texts.entry(n).or_insert_with(|| Value::str(n)).clone() }).collect();
                some(Value::array("System.Type", items))
            }
            "GetType" => {
                let tname = s(1);
                let _ = vm.ensure_type(&tname);
                some(if vm.is_user_type(&tname) { Value::str(tname) } else { Value::Null })
            }
            "GetCustomAttributes" => some(Value::array("System.Object", vec![])),
            "GetReferencedAssemblies" => {
                let id = a(0).get("$asmId").as_i32().max(0) as usize;
                let items: Vec<Value> = vm
                    .assemblies
                    .get(id)
                    .map(|asm| {
                        asm.assembly_refs
                            .iter()
                            .map(|r| Value::managed("System.Reflection.AssemblyName").with("Name", Value::str(r.clone())).with("FullName", Value::str(r.clone())))
                            .collect()
                    })
                    .unwrap_or_default();
                some(Value::array("System.Reflection.AssemblyName", items))
            }
            "op_Equality" | "Equals" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.get("$name").to_display_string() == y.get("$name").to_display_string(),
                };
                some(eq)
            }
            "op_Inequality" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.get("$name").to_display_string() == y.get("$name").to_display_string(),
                };
                some(!eq)
            }
            _ => None,
        },
        "System.AppDomainSetup" => match name {
            "get_ApplicationBase" => some(vm.app_root.to_string_lossy().into_owned()),
            "get_PrivateBinPath" => some("bin"),
            "get_ConfigurationFile" => some(vm.app_root.join("web.config").to_string_lossy().into_owned()),
            _ => None,
        },
        "System.Reflection.IntrospectionExtensions" if name == "GetTypeInfo" => some(a(0)),
        "System.Reflection.CustomAttributeData" => match name {
            "GetCustomAttributes" => some(Value::list(vec![])),
            _ => None,
        },
        "System.Attribute" | "System.Reflection.CustomAttributeExtensions" => match name {
            ".ctor" => some(Value::managed(class)),
            "GetCustomAttribute" => some(Value::Null),
            "GetCustomAttributes" => some(Value::array("System.Attribute", vec![])),
            "IsDefined" => some(false),
            _ => None,
        },
        "System.Reflection.MethodInfo" | "System.Reflection.MethodBase" | "System.Reflection.ConstructorInfo" | "System.Reflection.MemberInfo" => match name {
            "get_Name" => some(if a(0).has("$name") { a(0).get("$name") } else { a(0).get("Name") }),
            "get_DeclaringType" => some(if a(0).has("$owner") { a(0).get("$owner") } else { a(0).get("DeclaringType") }),
            "get_IsGenericMethod" | "get_IsGenericMethodDefinition" => {
                let asm_id = a(0).gi("$asmId").max(0) as usize;
                let tok = a(0).gi("$tok") as u32;
                let g = if tok >> 24 == 0x06 {
                    vm.assemblies.get(asm_id).and_then(|a| a.method_defs.get((tok & 0x00FF_FFFF) as usize - 1)).map(|m| m.sig.generic_param_count > 0).unwrap_or(false)
                } else {
                    false
                };
                some(g)
            }
            "get_IsPublic" | "get_IsStatic" => {
                let asm_id = a(0).gi("$asmId").max(0) as usize;
                let tok = a(0).gi("$tok") as u32;
                let flags = if tok >> 24 == 0x06 {
                    vm.assemblies.get(asm_id).and_then(|a| a.method_defs.get((tok & 0x00FF_FFFF) as usize - 1)).map(|m| m.flags).unwrap_or(0)
                } else {
                    0
                };
                some(if name == "get_IsPublic" { flags & 7 == 6 } else { flags & 0x10 != 0 })
            }
            "GetParameters" => {
                let asm_id = a(0).gi("$asmId").max(0) as usize;
                let tok = a(0).gi("$tok") as u32;
                let owner = a(0).gs("$owner");
                let owner_gargs = crate::metadata::generic_args(&owner);
                let subst_owner = |pt: &str| -> String {
                    let mut out = pt.to_string();
                    for (idx, ga) in owner_gargs.iter().enumerate() {
                        out = out.replace(&format!("!{}", idx), ga);
                    }
                    out
                };
                let params: Vec<Value> = if tok >> 24 == 0x06 {
                    vm.assemblies.get(asm_id).and_then(|a| a.method_defs.get((tok & 0x00FF_FFFF) as usize - 1)).map(|m| {
                        m.sig.param_types.iter().enumerate().map(|(i, pt)| {
                            let pname = m.param_names.get(i).cloned().unwrap_or_else(|| format!("p{}", i).into());
                            Value::managed("System.Reflection.ParameterInfo")
                                .with("Name", Value::str(pname))
                                .with("ParameterType", Value::str(subst_owner(pt)))
                                .with("Position", Value::I4(i as i32))
                                .with("HasDefaultValue", Value::Bool(false))
                                .with("DefaultValue", Value::Null)
                        }).collect()
                    }).unwrap_or_default()
                } else {
                    Vec::new()
                };
                some(Value::array("System.Reflection.ParameterInfo", params))
            }
            "Invoke" => {
                let asm_id = a(0).gi("$asmId").max(0) as usize;
                let tok = a(0).gi("$tok") as u32;
                let row = (tok & 0x00FF_FFFF) as usize;
                let owner_full = a(0).gs("$owner");
                let owner_gargs = Targs::of(&crate::metadata::generic_args(&owner_full));
                if tok >> 24 == 0x06 && row > 0 {
                    let md = vm.assemblies[asm_id].method_defs[row - 1].clone();
                    if md.name == ".ctor" {
                        let owner_base = crate::metadata::strip_args(&owner_full).to_string();
                        let call_args = if args.len() == 2 { a(1).items() } else { a(2).items() };
                        if vm.is_user_type(&owner_base) {
                            let inst = vm.new_object_raw(&owner_base);
                            inst.set_targs(owner_gargs);
                            let mut all = vec![inst.clone()];
                            all.extend(call_args);
                            tri!(vm.exec_method_def_generic(asm_id, row - 1, all, owner_gargs, Targs::default()));
                            return some(inst);
                        }
                        let inst = tri!(vm.new_object(&owner_base, call_args));
                        return some(inst);
                    }
                    let mut call_args = Vec::new();
                    if md.sig.has_this {
                        call_args.push(a(1));
                    }
                    call_args.extend(a(2).items());
                    let r = tri!(vm.exec_method_def_generic(asm_id, row - 1, call_args, owner_gargs, Targs::default()));
                    return some(r.unwrap_or(Value::Null));
                }
                some(Value::Null)
            }
            "IsDefined" => some(false),
            "GetCustomAttributes" => some(Value::array("System.Object", vec![])),
            "op_Equality" | "Equals" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.gi("$asmId") == y.gi("$asmId") && x.gi("$tok") == y.gi("$tok"),
                };
                some(eq)
            }
            "op_Inequality" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.gi("$asmId") == y.gi("$asmId") && x.gi("$tok") == y.gi("$tok"),
                };
                some(!eq)
            }
            _ => None,
        },
        "System.Reflection.ParameterInfo" => match name {
            "get_Name" => some(a(0).get("Name")),
            "get_ParameterType" => some(a(0).get("ParameterType")),
            "get_Position" => some(a(0).get("Position")),
            "get_HasDefaultValue" => some(a(0).get("HasDefaultValue")),
            "get_DefaultValue" => some(a(0).get("DefaultValue")),
            "get_IsOptional" => some(false),
            "IsDefined" => some(false),
            "GetCustomAttributes" => some(Value::array("System.Object", vec![])),
            "op_Equality" | "Equals" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.gi("$asmId") == y.gi("$asmId") && x.gi("$tok") == y.gi("$tok"),
                };
                some(eq)
            }
            "op_Inequality" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.gi("$asmId") == y.gi("$asmId") && x.gi("$tok") == y.gi("$tok"),
                };
                some(!eq)
            }
            _ => None,
        },
        "System.Reflection.PropertyInfo" => match name {
            "get_Name" => some(a(0).get("Name")),
            "get_DeclaringType" => some(a(0).get("DeclaringType")),
            "get_PropertyType" => some(a(0).get("PropertyType")),
            "get_CanRead" => some(a(0).gb("CanRead")),
            "get_CanWrite" => some(a(0).gb("CanWrite")),
            "get_GetMethod" | "GetGetMethod" => {
                let id = a(0).gi("$getAsm").max(0) as usize;
                let tok = a(0).gi("$getTok") as u32;
                let owner = a(0).gs("DeclaringType");
                let gname = format!("get_{}", a(0).gs("Name"));
                if tok != 0 { return some(vm.method_info(id, tok, false, &owner, &gname)); }
                // A framework property has no token, but it does have a getter.
                if !a(0).gb("CanRead") || vm.is_user_type(crate::metadata::strip_args(&owner)) { return some(Value::Null); }
                let m = Value::managed("System.Reflection.MethodInfo").with("$name", Value::str(gname)).with("$owner", Value::str(owner)).with("Params", Value::list(vec![]));
                m.setf("$fx", Value::Bool(true));
                some(m)
            }
            "get_SetMethod" | "GetSetMethod" => {
                let id = a(0).gi("$setAsm").max(0) as usize;
                let tok = a(0).gi("$setTok") as u32;
                let owner = a(0).gs("DeclaringType");
                let sname = format!("set_{}", a(0).gs("Name"));
                some(if tok != 0 { vm.method_info(id, tok, false, &owner, &sname) } else { Value::Null })
            }
            "GetIndexParameters" => some(Value::array("System.Reflection.ParameterInfo", vec![])),
            "IsDefined" => some(false),
            "GetCustomAttributes" => some(Value::array("System.Object", vec![])),
            "GetValue" => {
                let pname = a(0).gs("Name");
                some(tri!(vm.get_member(&a(1), &pname)))
            }
            "SetValue" => {
                let pname = a(0).gs("Name");
                tri!(vm.set_member(&a(1), &pname, a(2)));
                VOID
            }
            "op_Equality" | "Equals" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.gs("DeclaringType") == y.gs("DeclaringType") && x.gs("Name") == y.gs("Name"),
                };
                some(eq)
            }
            "op_Inequality" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.gs("DeclaringType") == y.gs("DeclaringType") && x.gs("Name") == y.gs("Name"),
                };
                some(!eq)
            }
            _ => None,
        },
        "System.Reflection.FieldInfo" => match name {
            // A public field of a framework class
            "get_IsPublic" => some(true),
            "get_IsStatic" | "get_IsPrivate" | "get_IsLiteral" | "get_IsInitOnly" | "get_IsNotSerialized" | "get_IsAssembly" | "get_IsFamily" | "get_IsSpecialName" => some(false),
            "get_MemberType" => some(Value::Enum("System.Reflection.MemberTypes".into(), 4)),
            "get_Attributes" => some(6),
            "get_ReflectedType" => some(a(0).get("DeclaringType")),
            "get_Name" => some(a(0).get("Name")),
            "get_DeclaringType" => some(a(0).get("DeclaringType")),
            "get_FieldType" => some(a(0).get("FieldType")),
            "GetValue" => {
                let fname = a(0).gs("Name");
                if a(1).is_null() {
                    let owner = a(0).gs("DeclaringType");
                    let _ = vm.ensure_cctor(&owner);
                    let v = vm.statics.get(&((&owner).into(), (&fname).into())).cloned().or_else(|| static_field(&owner, &fname)).unwrap_or(Value::Null);
                    some(v)
                } else {
                    some(a(1).f(&fname))
                }
            }
            "SetValue" => {
                let fname = a(0).gs("Name");
                if a(1).is_null() {
                    let owner = a(0).gs("DeclaringType");
                    vm.statics.insert((owner.into(), fname.into()), a(2));
                } else {
                    a(1).setf(&fname, a(2));
                }
                VOID
            }
            _ => None,
        },
        "System.Reflection.AssemblyName" => match name {
            ".ctor" => {
                let full = s(1);
                let short = full.split(',').next().unwrap_or("").trim().to_string();
                some(Value::managed(class).with("Name", Value::str(short)).with("FullName", Value::str(full)))
            }
            "GetAssemblyName" => {
                let p = s(0);
                let stem = std::path::Path::new(&p).file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                some(Value::managed(class).with("Name", Value::str(stem.clone())).with("FullName", Value::str(stem)))
            }
            "get_Name" => some(a(0).get("Name")),
            "get_FullName" | "ToString" => some(a(0).get("FullName")),
            "get_Version" => some(Value::managed("System.Version").with("Major", Value::I4(10)).with("Minor", Value::I4(4)).with("Build", Value::I4(1)).with("Revision", Value::I4(0))),
            _ => None,
        },
        "System.Version" => match name {
            ".ctor" => {
                let (maj, min, bld, rev) = if args.len() == 2 && args[1].is_str() {
                    let parts: Vec<i32> = s(1).split('.').filter_map(|p| p.parse().ok()).collect();
                    (parts.first().copied().unwrap_or(0), parts.get(1).copied().unwrap_or(0), parts.get(2).copied().unwrap_or(-1), parts.get(3).copied().unwrap_or(-1))
                } else {
                    // Build and Revision are -1 when nobody gives them.
                    let n = |i: usize, none: i32| args.get(i).map(|v| v.as_i32()).unwrap_or(none);
                    (n(1, 0), n(2, 0), n(3, -1), n(4, -1))
                };
                some(Value::managed(class).with("Major", Value::I4(maj)).with("Minor", Value::I4(min)).with("Build", Value::I4(bld)).with("Revision", Value::I4(rev)))
            }
            "Parse" => {
                let parts: Vec<i32> = s(0).split('.').filter_map(|p| p.parse().ok()).collect();
                some(Value::managed(class).with("Major", Value::I4(parts.first().copied().unwrap_or(0))).with("Minor", Value::I4(parts.get(1).copied().unwrap_or(0))).with("Build", Value::I4(parts.get(2).copied().unwrap_or(-1))).with("Revision", Value::I4(parts.get(3).copied().unwrap_or(-1))))
            }
            "TryParse" => {
                let parts: Vec<i32> = s(0).split('.').filter_map(|p| p.parse().ok()).collect();
                if parts.len() >= 2 {
                    let v = Value::managed(class).with("Major", Value::I4(parts[0])).with("Minor", Value::I4(parts[1])).with("Build", Value::I4(parts.get(2).copied().unwrap_or(-1))).with("Revision", Value::I4(parts.get(3).copied().unwrap_or(-1)));
                    tri!(vm.write_ref(&args[1], v));
                    some(true)
                } else {
                    tri!(vm.write_ref(&args[1], Value::Null));
                    some(false)
                }
            }
            "get_Major" => some(a(0).get("Major")),
            "get_Minor" => some(a(0).get("Minor")),
            "get_Build" => some(a(0).get("Build")),
            "get_Revision" => some(a(0).get("Revision")),
            "ToString" => {
                let all = [a(0).gi("Major"), a(0).gi("Minor"), a(0).gi("Build"), a(0).gi("Revision")];
                let n = args.get(1).map(|n| n.as_i32() as usize).unwrap_or(4);
                some(all.iter().take(n).take_while(|x| **x >= 0).map(|x| x.to_string()).collect::<Vec<_>>().join("."))
            }
            "Equals" | "op_Equality" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.gi("Major") == y.gi("Major") && x.gi("Minor") == y.gi("Minor") && x.gi("Build") == y.gi("Build") && x.gi("Revision") == y.gi("Revision"),
                };
                some(eq)
            }
            "op_Inequality" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    (x, y) => x.gi("Major") == y.gi("Major") && x.gi("Minor") == y.gi("Minor") && x.gi("Build") == y.gi("Build") && x.gi("Revision") == y.gi("Revision"),
                };
                some(!eq)
            }
            "CompareTo" | "op_LessThan" | "op_GreaterThan" | "op_LessThanOrEqual" | "op_GreaterThanOrEqual" => {
                let t = |v: &Value| (v.gi("Major"), v.gi("Minor"), v.gi("Build"), v.gi("Revision"));
                let c = t(&a(0)).cmp(&t(&a(1)));
                match name {
                    "op_LessThan" => some(c.is_lt()),
                    "op_GreaterThan" => some(c.is_gt()),
                    "op_LessThanOrEqual" => some(c.is_le()),
                    "op_GreaterThanOrEqual" => some(c.is_ge()),
                    _ => some(c as i32),
                }
            }
            _ => None,
        },
        "System.Diagnostics.Stopwatch" => match name {
            ".ctor" => some(Value::managed(class).with("$start", Value::I8(0)).with("$running", Value::Bool(false))),
            "StartNew" => some(Value::managed(class).with("$start", Value::I8(crate::datetime::now_utc_ticks())).with("$running", Value::Bool(true))),
            "Start" => { a(0).set("$start", Value::I8(crate::datetime::now_utc_ticks())); a(0).set("$running", Value::Bool(true)); VOID }
            "Stop" => { a(0).set("$running", Value::Bool(false)); VOID }
            "Reset" => { a(0).set("$start", Value::I8(0)); a(0).set("$running", Value::Bool(false)); VOID }
            "Restart" => { a(0).set("$start", Value::I8(crate::datetime::now_utc_ticks())); a(0).set("$running", Value::Bool(true)); VOID }
            "get_IsRunning" => some(a(0).gb("$running")),
            "get_Elapsed" => {
                let dt = if a(0).gb("$running") { (crate::datetime::now_utc_ticks() - a(0).get("$start").as_i64()).max(0) } else { 0 };
                some(Value::obj(ObjData::TimeSpan(dt)))
            }
            "get_ElapsedMilliseconds" => {
                let dt = if a(0).gb("$running") { (crate::datetime::now_utc_ticks() - a(0).get("$start").as_i64()).max(0) / 10_000 } else { 0 };
                some(Value::I8(dt))
            }
            "get_ElapsedTicks" => {
                let dt = if a(0).gb("$running") { (crate::datetime::now_utc_ticks() - a(0).get("$start").as_i64()).max(0) } else { 0 };
                some(Value::I8(dt))
            }
            "GetTimestamp" => some(Value::I8(crate::datetime::now_utc_ticks())),
            _ => None,
        },
        c if c.starts_with("System.Diagnostics.Metrics.") || c.starts_with("System.Diagnostics.Tracing.") => match name {
            ".ctor" => some(Value::managed(c)),
            n if n.starts_with("Create") => some(Value::managed("System.Diagnostics.Metrics.Instrument")),
            "IsEnabled" => some(false),
            "Add" | "Record" | "Dispose" | "WriteEvent" => VOID,
            _ => some(Value::Null),
        },
        "System.Diagnostics.StackTrace" => match name {
            ".ctor" => some(Value::managed(class)),
            "GetFrames" => some(Value::array("System.Diagnostics.StackFrame", vec![])),
            "GetFrame" => some(Value::managed("System.Diagnostics.StackFrame")),
            "get_FrameCount" => some(0),
            "ToString" => some(""),
            _ => None,
        },
        "System.Diagnostics.StackFrame" => match name {
            ".ctor" => some(Value::managed(class)),
            // Frames do not record their method; callers only print the name.
            "GetMethod" => some(Value::managed("System.Reflection.MethodInfo").with("$name", Value::str("Unknown")).with("$owner", Value::str("System.Object"))),
            "GetFileName" => some(""),
            "GetFileLineNumber" | "GetFileColumnNumber" | "GetILOffset" | "GetNativeOffset" => some(0),
            "ToString" => some(""),
            _ => None,
        },
        "System.Diagnostics.Activity" => match name {
            "get_Current" => some(Value::Null),
            "get_Id" | "get_TraceId" | "get_SpanId" => some(""),
            _ => some(Value::Null),
        },
        "System.Diagnostics.FileVersionInfo" => match name {
            "GetVersionInfo" => some(
                Value::managed(class)
                    .with("FileVersion", Value::str("10.4.1.0"))
                    .with("ProductVersion", Value::str("10.4.1.0"))
                    .with("FileMajorPart", Value::I4(10))
                    .with("FileMinorPart", Value::I4(4))
                    .with("FileBuildPart", Value::I4(1))
                    .with("FilePrivatePart", Value::I4(0)),
            ),
            n if n.starts_with("get_") => some(a(0).get(&n[4..])),
            _ => None,
        },
        "System.Net.Dns" => match name {
            "GetHostName" => some(std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).ok().filter(|_| vm.strict).unwrap_or_else(|| "localhost".into())),
            "GetHostAddresses" => some(Value::array("System.Net.IPAddress", vec![])),
            "GetHostEntry" => some(Value::managed("System.Net.IPHostEntry").with("HostName", Value::str("localhost")).with("AddressList", Value::array("System.Net.IPAddress", vec![]))),
            _ => None,
        },
        "System.Uri" => match name {
            "op_Equality" | "Equals" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    _ => s(0) == s(1),
                };
                some(eq)
            }
            "op_Inequality" => {
                let eq = match (&a(0), &a(1)) {
                    (Value::Null, Value::Null) => true,
                    (Value::Null, _) | (_, Value::Null) => false,
                    _ => s(0) == s(1),
                };
                some(!eq)
            }
            _ => None,
        },
        "System.Text.Json.JsonDocumentOptions" => match name {
            ".ctor" => some(Value::managed(class)),
            n if n.starts_with("set_") => VOID,
            _ => some(Value::I4(0)),
        },
        "System.Text.Json.JsonDocument" => match name {
            "Parse" => {
                let raw = if let Some(buf) = a(0).f("$bytes").as_native::<std::sync::Mutex<Vec<u8>>>() {
                    let b = buf.lock().unwrap();
                    let slice = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { &b[3..] } else { &b[..] };
                    String::from_utf8_lossy(slice).into_owned()
                } else {
                    s(0)
                };
                let parsed: serde_json::Value = serde_json::from_str(&raw)
                    .or_else(|_| {
                        // Strip // line comments for JSONC config files
                        let stripped: String = raw
                            .lines()
                            .map(|l| {
                                let trimmed = l.trim_start();
                                if trimmed.starts_with("//") { "" } else { l }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        serde_json::from_str(&stripped)
                    })
                    .unwrap_or(serde_json::Value::Object(Default::default()));
                some(Value::obj(ObjData::Json(parsed)))
            }
            "get_RootElement" => some(a(0)),
            "Dispose" => VOID,
            _ => None,
        },
        "System.Text.Json.JsonElement" => {
            let jv = if let Value::Obj(o) = &a(0) {
                match &*o.lock().unwrap() {
                    ObjData::Json(j) => j.clone(),
                    _ => serde_json::Value::Null,
                }
            } else {
                serde_json::Value::Null
            };
            match name {
                "get_ValueKind" => {
                    let k = match &jv {
                        serde_json::Value::Object(_) => 1,
                        serde_json::Value::Array(_) => 2,
                        serde_json::Value::String(_) => 3,
                        serde_json::Value::Number(_) => 4,
                        serde_json::Value::Bool(true) => 5,
                        serde_json::Value::Bool(false) => 6,
                        serde_json::Value::Null => 7,
                    };
                    some(k)
                }
                "EnumerateObject" => {
                    let items: Vec<Value> = match jv {
                        serde_json::Value::Object(m) => m
                            .into_iter()
                            .map(|(k, v)| Value::managed("System.Text.Json.JsonProperty").with("Name", Value::str(k)).with("Value", Value::obj(ObjData::Json(v))))
                            .collect(),
                        _ => Vec::new(),
                    };
                    some(Value::obj(ObjData::Enumerator { items, index: -1 }))
                }
                "EnumerateArray" => {
                    let items: Vec<Value> = match jv {
                        serde_json::Value::Array(arr) => arr.into_iter().map(|v| Value::obj(ObjData::Json(v))).collect(),
                        _ => Vec::new(),
                    };
                    some(Value::obj(ObjData::Enumerator { items, index: -1 }))
                }
                "GetString" => some(match jv { serde_json::Value::String(st) => Value::str(st), serde_json::Value::Null => Value::Null, other => Value::str(other.to_string()) }),
                "GetRawText" | "ToString" => some(match jv { serde_json::Value::String(st) => st, serde_json::Value::Null => String::new(), other => other.to_string() }),
                "GetInt32" => some(jv.as_i64().unwrap_or(0) as i32),
                "GetInt64" => some(Value::I8(jv.as_i64().unwrap_or(0))),
                "GetBoolean" => some(jv.as_bool().unwrap_or(false)),
                "GetDouble" => some(jv.as_f64().unwrap_or(0.0)),
                _ => None,
            }
        }
        "System.Text.Json.JsonProperty" => match name {
            "get_Name" => some(a(0).get("Name")),
            "get_Value" => some(a(0).get("Value")),
            _ => None,
        },
        "System.Text.Json.JsonElement+ObjectEnumerator" | "System.Text.Json.JsonElement+ArrayEnumerator" => {
            if let Value::Obj(o) = &a(0) {
                if let ObjData::Enumerator { items, index } = &mut *o.lock().unwrap() {
                    return match name {
                        "GetEnumerator" => some(a(0)),
                        "MoveNext" => { *index += 1; some((*index as usize) < items.len()) }
                        "get_Current" => some(items.get((*index).max(0) as usize).cloned().unwrap_or(Value::Null)),
                        "Dispose" => VOID,
                        _ => None,
                    };
                }
            }
            if name == "Dispose" { VOID } else { None }
        }
        "System.Environment" => match name {
            "get_NewLine" => some("\r\n"),
            "GetLogicalDrives" => {
                let drives: Vec<Value> = if cfg!(windows) { ('A'..='Z').map(|c| format!("{}:\\", c)).filter(|d| std::path::Path::new(d).exists()).map(Value::str).collect() } else { vec![Value::str("/")] };
                some(Value::array("System.String", drives))
            }
            "get_MachineName" => some(std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).ok().filter(|_| vm.strict).unwrap_or_else(|| "localhost".into())),
            "get_CurrentManagedThreadId" => some(1),
            "get_TickCount" => some((crate::datetime::now_utc_ticks() / 10_000) as i32),
            "get_ProcessorCount" => some(std::thread::available_parallelism().map(|n| n.get() as i32).unwrap_or(4)),
            "get_CurrentDirectory" => some(std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()),
            "get_UserName" => some(std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_else(|_| "user".into())),
            "get_UserDomainName" => some(std::env::var("USERDOMAIN").unwrap_or_else(|_| "localhost".into())),
            "get_Is64BitProcess" | "get_Is64BitOperatingSystem" => some(true),
            "get_HasShutdownStarted" => some(false),
            "get_Version" => some(Value::managed("System.Version").with("Major", Value::I4(4)).with("Minor", Value::I4(0)).with("Build", Value::I4(30319)).with("Revision", Value::I4(42000))),
            "get_OSVersion" => some(
                Value::managed("System.OperatingSystem")
                    .with("Version", Value::managed("System.Version").with("Major", Value::I4(10)).with("Minor", Value::I4(0)).with("Build", Value::I4(22621)).with("Revision", Value::I4(0)))
                    .with("Platform", Value::I4(2))
                    .with("ServicePack", Value::str(""))
                    .with("VersionString", Value::str("Microsoft Windows NT 10.0.22621.0")),
            ),
            "GetEnvironmentVariable" => some(std::env::var(&s(0)).map(Value::str).unwrap_or(Value::Null)),
            "SetEnvironmentVariable" => {
                let k = s(0);
                if args.get(1).map(|v| v.is_null()).unwrap_or(true) {
                    std::env::remove_var(&k);
                } else {
                    std::env::set_var(&k, s(1));
                }
                VOID
            }
            "ExpandEnvironmentVariables" => {
                let (mut out, text) = (String::new(), s(0));
                let mut rest = text.as_str();
                while let Some(i) = rest.find('%') {
                    let Some(e) = rest[i + 1..].find('%') else { break };
                    out.push_str(&rest[..i]);
                    match std::env::var(&rest[i + 1..i + 1 + e]) {
                        Ok(v) if e > 0 => { out.push_str(&v); rest = &rest[i + e + 2..]; }
                        // An unknown name stays, and its second sign can start the next one.
                        _ => { out.push_str(&rest[i..i + 1 + e]); rest = &rest[i + 1 + e..]; }
                    }
                }
                some(out + rest)
            }
            _ => None,
        },
        "System.OperatingSystem" => match name {
            "get_Version" => some(a(0).get("Version")),
            "get_Platform" => some(a(0).get("Platform")),
            "get_ServicePack" => some(a(0).get("ServicePack")),
            "get_VersionString" | "ToString" => some(a(0).get("VersionString")),
            _ => None,
        },
        "System.Globalization.CultureInfo" => match name {
            "get_CurrentCulture" | "get_CurrentUICulture" | "get_InvariantCulture" | "GetCultureInfo" | ".ctor" => some(Value::managed("System.Globalization.CultureInfo")),
            "get_Name" | "get_TwoLetterISOLanguageName" => some("en-US"),
            "get_DisplayName" | "get_EnglishName" | "get_NativeName" => some("English (United States)"),
            "get_LCID" => some(1033),
            "get_IsNeutralCulture" => some(false),
            n if n.starts_with("set_") => VOID,
            _ => None,
        },
        "System.Threading.Thread" => match name {
            ".ctor" | "get_CurrentThread" => some(Value::managed("System.Threading.Thread")),
            "get_CurrentCulture" | "get_CurrentUICulture" => some(Value::managed("System.Globalization.CultureInfo")),
            "get_CurrentPrincipal" => some(if vm.web.principal.is_null() { Value::managed("System.Security.Principal.GenericPrincipal") } else { vm.web.principal.clone() }),
            "set_CurrentPrincipal" => { vm.web.principal = a(0); VOID }
            "get_Name" => some(a(0).gs("Name")),
            "get_ManagedThreadId" => some(1),
            "get_IsAlive" => some(false),
            "get_IsBackground" => some(true),
            "Start" | "Abort" | "Join" | "Interrupt" | "MemoryBarrier" => VOID,
            "Sleep" => { std::thread::sleep(std::time::Duration::from_millis(a(0).as_i32().clamp(0, 10_000) as u64)); VOID }
            n if n.starts_with("set_") => {
                if name == "set_Name" && args.len() > 1 { a(0).set("Name", a(1)); }
                VOID
            }
            _ => None,
        },
        "System.Threading.ThreadStart" | "System.Threading.ParameterizedThreadStart" => match name {
            ".ctor" => some(Value::managed(class)),
            _ => VOID,
        },
        "System.StringComparer" if args.len() > 1 => {
            let ic = args[0].gb("ignore");
            let key = |v: &Value| if ic && v.is_str() { Value::str(v.to_display_string().to_uppercase()) } else { v.clone() };
            match name {
                "Equals" => some(key(&args[1]).equals(&key(&args[2]))),
                "GetHashCode" => object(vm, "System.Object", "GetHashCode", &[key(&args[1])]),
                "Compare" => string(vm, "Compare", &[a(1), a(2), Value::Bool(ic)]),
                _ => None,
            }
        }
        "System.StringComparer" => some(Value::managed("System.StringComparer").with("ignore", Value::Bool(name.contains("IgnoreCase")))),
        "System.Text.Encoding" if name == "GetString" => {
            let b: Vec<u8> = a(1).items().iter().map(|v| v.as_i32() as u8).collect();
            let b = if args.len() > 3 { b[a(2).as_i32() as usize..][..a(3).as_i32() as usize].to_vec() } else { b };
            some(String::from_utf8_lossy(&b).into_owned())
        }
        "System.Text.Encoding" if matches!(name, "get_ASCII" | "get_Unicode" | "get_Default" | "GetEncoding") => some(Value::obj(ObjData::Encoding("utf-8".into()))),
        "System.Linq.Enumerable" => linq(vm, name, args),
        "System.Linq.IGrouping`2" if name == "get_Key" => some(a(0).get("Key")),
        "System.Linq.ILookup`2" | "System.Linq.Lookup`2" => {
            let (groups, cmp) = (a(0).items(), a(0).f("$cmp"));
            match name {
                "get_Count" => some(groups.len()),
                "get_Item" | "Contains" => {
                    let mut hit = None;
                    for g in groups { if tri!(vm.same_value(&g.get("Key"), &a(1), Some(&cmp))) { hit = Some(g); break; } }
                    if name == "Contains" { some(hit.is_some()) } else { some(hit.unwrap_or_else(|| Value::list(vec![]))) }
                }
                _ => None,
            }
        }
        "System.Collections.Specialized.NameValueCollection" | "System.Collections.Specialized.NameObjectCollectionBase" | "System.Collections.Specialized.NameObjectCollectionBase+KeysCollection"
            if args.first().map(|v| v.is_managed() || v.is_null()).unwrap_or(false) => name_value(name, args),
        "System.Resources.ResourceManager" => match name {
            // (base name, assembly) or (type)
            ".ctor" => {
                let asm = args.get(2).map(|x| x.get("$asmId").as_i32()).or_else(|| vm.type_to_asm.get(&s(1)).map(|i| *i as i32)).unwrap_or(-1);
                some(Value::managed(class).with("BaseName", a(1)).with_raw("$asm", Value::I4(asm)))
            }
            "GetString" => {
                let m = a(0);
                if m.f("$texts").is_null() {
                    let d = Value::new_map(false);
                    if let Some(asm) = vm.assemblies.get(m.f("$asm").as_i32().max(0) as usize).filter(|_| m.f("$asm").as_i32() >= 0) { for (k, v) in asm.resource_strings(&m.gs("BaseName")) { d.map(|x| x.set(Value::str(k), Value::str(v))); } }
                    m.setf("$texts", d);
                }
                some(m.f("$texts").map(|x| x.get(&Value::str(s(1)))).flatten().unwrap_or_else(|| Value::str(s(1))))
            }
            "GetObject" => some(Value::Null),
            _ => None,
        },
        "System.Web.Script.Serialization.JavaScriptSerializer" => match name { "Serialize" => Some(vm.json(&args[1]).map(|t| Some(Value::str(t)))), ".ctor" => some(Value::managed(class)), _ => None },
        "System.Random" => match name { ".ctor" => some(Value::managed(class)), "Next" => { let (lo, hi) = match args.len() { 3 => (a(1).as_i64(), a(2).as_i64()), 2 => (0, a(1).as_i64()), _ => (0, i32::MAX as i64) }; some((lo + (rand::random::<u32>() as i64) % (hi - lo).max(1)) as i32) }, "NextDouble" => some(rand::random::<f64>()), _ => None },
        "System.GC" | "System.Diagnostics.Debug" | "System.Diagnostics.Trace" => VOID,
        c if c.starts_with("System.Data.") && !c.contains("SQLite") && !c.contains("SqlClient") && !c.contains("DbProvider") => {
            if let Some(r) = crate::sqlclient_shim::dispatch_sqlclient(c, name, args) {
                Some(r)
            } else {
                data(vm, c, name, args)
            }
        }
        "System.Data.SQLite.SQLiteDataAdapter" if name == "Fill" => data(vm, class, name, args),
        c if c.starts_with("System.Collections.") && !args.first().map(|v| v.ftype().starts_with("System.Net.Mail.")).unwrap_or(false) => collection(vm, c, name, args),
        c if c.starts_with("System.Collections.") && name == "get_Item" => some(a(0).items().get(a(1).as_i32() as usize).cloned().unwrap_or(Value::Null)),
        c if crate::webforms::types::is_a(c, "System.Exception") && !vm.is_user_type(c) => exception(vm, c, name, args),
        c if c.contains('[') && c.ends_with(']') => multi_array(vm, c, name, args),
        "System.Threading.Monitor" => match name { "Enter" => { if args.len() == 2 { tri!(vm.write_ref(&args[1], Value::Bool(true))); } VOID } "Exit" => VOID, _ => None },
        "System.Threading.ReaderWriterLockSlim" => match name {
            ".ctor" => {
                let pol = args.get(1).map(|v| v.as_i32()).unwrap_or(0);
                some(Value::managed(class).with("$policy", Value::I4(pol)).with("$r", Value::I4(0)).with("$w", Value::I4(0)).with("$u", Value::I4(0)))
            }
            "EnterReadLock" => { a(0).set("$r", Value::I4(a(0).gi("$r") + 1)); VOID }
            "ExitReadLock" => { a(0).set("$r", Value::I4((a(0).gi("$r") - 1).max(0))); VOID }
            "EnterWriteLock" => { a(0).set("$w", Value::I4(a(0).gi("$w") + 1)); VOID }
            "ExitWriteLock" => { a(0).set("$w", Value::I4((a(0).gi("$w") - 1).max(0))); VOID }
            "EnterUpgradeableReadLock" => { a(0).set("$u", Value::I4(a(0).gi("$u") + 1)); VOID }
            "ExitUpgradeableReadLock" => { a(0).set("$u", Value::I4((a(0).gi("$u") - 1).max(0))); VOID }
            "TryEnterReadLock" => { a(0).set("$r", Value::I4(a(0).gi("$r") + 1)); some(true) }
            "TryEnterWriteLock" => { a(0).set("$w", Value::I4(a(0).gi("$w") + 1)); some(true) }
            "TryEnterUpgradeableReadLock" => { a(0).set("$u", Value::I4(a(0).gi("$u") + 1)); some(true) }
            "get_IsReadLockHeld" => some(a(0).gi("$r") > 0),
            "get_IsWriteLockHeld" => some(a(0).gi("$w") > 0),
            "get_IsUpgradeableReadLockHeld" => some(a(0).gi("$u") > 0),
            "get_RecursionPolicy" => some(Value::Enum("System.Threading.LockRecursionPolicy".into(), a(0).gi("$policy") as i64)),
            "get_CurrentReadCount" | "get_RecursiveReadCount" => some(a(0).gi("$r")),
            "get_RecursiveWriteCount" => some(a(0).gi("$w")),
            "get_RecursiveUpgradeCount" => some(a(0).gi("$u")),
            "Dispose" => VOID,
            _ => None,
        },
        "System.Threading.SemaphoreSlim" => match name {
            ".ctor" => some(Value::managed(class)),
            "Wait" => some(true),
            "WaitAsync" => some(crate::tasks::finished(Value::Bool(true))),
            "Release" | "get_CurrentCount" => some(1),
            "Dispose" => VOID,
            _ => None,
        },
        "System.Threading.CancellationTokenSource" => match name {
            ".ctor" => some(Value::managed(class).with("canceled", Value::Bool(false))),
            "get_Token" => some(Value::managed("System.Threading.CancellationToken").with("src", a(0))),
            "get_IsCancellationRequested" => some(a(0).gb("canceled")),
            "Cancel" => { a(0).set("canceled", Value::Bool(true)); VOID }
            "Dispose" => VOID,
            _ => None,
        },
        "System.Threading.CancellationToken" => match name {
            ".ctor" => some(Value::managed(class).with("canceled", Value::Bool(a(1).as_bool()))),
            "get_None" => some(Value::managed(class).with("canceled", Value::Bool(false))),
            "get_IsCancellationRequested" => some(a(0).gb("canceled") || a(0).get("src").gb("canceled")),
            "get_CanBeCanceled" => some(!a(0).get("src").is_null()),
            "Register" => some(Value::managed("System.Threading.CancellationTokenRegistration")),
            "ThrowIfCancellationRequested" => VOID,
            _ => None,
        },
        "System.Threading.CancellationTokenRegistration" => match name {
            "Dispose" => VOID,
            _ => None,
        },
        "System.Threading.ExecutionContext" => match name {
            "IsFlowSuppressed" => some(false),
            "SuppressFlow" => some(Value::managed("System.Threading.AsyncFlowControl")),
            "RestoreFlow" => VOID,
            "Capture" => some(Value::managed(class)),
            _ => None,
        },
        "System.Threading.AsyncFlowControl" => match name {
            "Undo" | "Dispose" => VOID,
            _ => None,
        },
        "System.Threading.Volatile" => match name {
            "Read" => some(tri!(vm.read_maybe_ref(&args[0]))),
            "Write" => { tri!(vm.write_ref(&args[0], a(1))); VOID }
            _ => None,
        },
        // One request runs at a time, so a mutex is always free.
        "System.Console" => match name { "OpenStandardOutput" | "OpenStandardError" | "OpenStandardInput" => some(crate::io::memory(vec![])), "get_Out" | "get_Error" => Some(vm.external("System.IO.StreamWriter", ".ctor", vec![Value::Null, crate::io::memory(vec![])], None)), _ => VOID },
        "System.Threading.Mutex" | "System.Threading.WaitHandle" | "System.Threading.Semaphore" | "System.Threading.ManualResetEvent" | "System.Threading.AutoResetEvent" | "System.Threading.EventWaitHandle" | "System.Threading.ManualResetEventSlim" => match name {
            ".ctor" => { if let Some(r @ Value::Ref(_)) = args.last() { tri!(vm.write_ref(r, Value::Bool(true))); } some(Value::managed(class)) }
            "WaitOne" | "Set" | "Reset" | "WaitAll" | "Wait" => some(true),
            "WaitAsync" => some(crate::tasks::finished(Value::Bool(true))),
            "WaitAny" | "Release" => some(0),
            "get_CurrentCount" => some(1),
            "get_IsSet" => some(true),
            _ => VOID,
        },
        // The context of a web request. Work is never spread over threads here, so what is sent to it runs at once.
        "System.Threading.SynchronizationContext" | "System.Web.AspNetSynchronizationContext" => match name {
            ".ctor" => some(Value::managed(class)),
            "get_Current" => some(if vm.thread.background { Value::Null } else { Value::managed("System.Web.AspNetSynchronizationContext") }),
            "Send" | "Post" => { tri!(vm.invoke_delegate(&a(1), vec![a(2)])); VOID }
            "CreateCopy" => some(a(0)),
            "IsWaitNotificationRequired" => some(false),
            _ => VOID,
        },
        "System.Threading.ThreadPool" => match name {
            "QueueUserWorkItem" | "UnsafeQueueUserWorkItem" => some(true),
            _ => VOID,
        },
        "System.WeakReference" | "System.WeakReference`1" => match name {
            ".ctor" => some(Value::managed(class).with_raw("$target", a(1))),
            "TryGetTarget" => {
                let t = a(0).f("$target");
                tri!(vm.write_ref(&args[1], t.clone()));
                some(!t.is_null())
            }
            "SetTarget" | "set_Target" => { a(0).setf("$target", a(1)); VOID }
            "get_Target" => some(a(0).f("$target")),
            "get_IsAlive" => some(!a(0).f("$target").is_null()),
            _ => None,
        },
        "System.Threading.ThreadLocal`1" | "System.Threading.AsyncLocal`1" => match name {
            ".ctor" => {
                let factory = args[1..].iter().find(|v| matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. } | ObjData::Multicast(_)))).cloned().unwrap_or(Value::Null);
                some(Value::managed(class).with("$factory", factory).with("$created", Value::Bool(false)).with("$val", Value::Null))
            }
            "get_IsValueCreated" => some(a(0).gb("$created")),
            "get_Value" => {
                if !a(0).gb("$created") {
                    let factory = a(0).get("$factory");
                    if !factory.is_null() {
                        let val = tri!(vm.invoke_delegate(&factory, vec![])).unwrap_or(Value::Null);
                        a(0).set("$val", val);
                        a(0).set("$created", Value::Bool(true));
                    }
                }
                some(a(0).get("$val"))
            }
            "set_Value" => {
                a(0).set("$val", a(1));
                a(0).set("$created", Value::Bool(true));
                VOID
            }
            "Dispose" => VOID,
            _ => None,
        },
        "System.Lazy`1" => match name {
            ".ctor" => {
                let factory = args[1..].iter().find(|v| matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. } | ObjData::Multicast(_)))).cloned().unwrap_or(Value::Null);
                let ty = vm.web.type_args.first().cloned().unwrap_or_default();
                let lazy = Value::managed(class)
                    .with("$factory", factory)
                    .with("$ltype", Value::str(ty))
                    .with("$created", Value::Bool(false))
                    .with("$val", Value::Null);
                some(lazy)
            }
            "get_IsValueCreated" => some(a(0).gb("$created")),
            "get_Value" => {
                if !a(0).gb("$created") {
                    let factory = a(0).get("$factory");
                    let val = if !factory.is_null() {
                        vm.thread.hold += 1;
                        let r = vm.invoke_delegate(&factory, vec![]);
                        vm.thread.hold -= 1;
                        tri!(r).unwrap_or(Value::Null)
                    } else {
                        let ty = a(0).get("$ltype").to_display_string();
                        if ty.is_empty() { Value::Null } else { tri!(vm.new_object(&ty, vec![])) }
                    };
                    a(0).set("$val", val);
                    a(0).set("$created", Value::Bool(true));
                }
                some(a(0).get("$val"))
            }
            _ => None,
        },
        "System.Threading.LazyInitializer" if name == "EnsureInitialized" => {
            let cur = tri!(vm.read_maybe_ref(&args[0]));
            // With a flag, the flag decides: the value itself may be null.
            let ready = if args.len() >= 3 && matches!(args[1], Value::Ref(_)) { tri!(vm.read_maybe_ref(&args[1])).as_bool() } else { !cur.is_null() };
            if ready {
                return some(cur);
            }
            let factory = args.iter().rev().find(|v| matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. } | ObjData::Multicast(_)))).cloned();
            let val = if let Some(f) = factory {
                tri!(vm.invoke_delegate(&f, vec![])).unwrap_or(Value::Null)
            } else {
                let ty = vm.web.type_args.first().cloned().unwrap_or_default();
                if ty.is_empty() { Value::Null } else { tri!(vm.new_object(&ty, vec![])) }
            };
            tri!(vm.write_ref(&args[0], val.clone()));
            if args.len() >= 3 && matches!(args[1], Value::Ref(_)) {
                tri!(vm.write_ref(&args[1], Value::Bool(true)));
            }
            some(val)
        }
        "System.IO.FileSystemWatcher" => match name {
            ".ctor" => some(Value::managed(class)),
            "Dispose" => VOID,
            n if n.starts_with("set_") || n.starts_with("add_") || n.starts_with("remove_") => VOID,
            n if n.starts_with("get_") => some(Value::Null),
            _ => None,
        },
        "System.IO.FileStream" | "System.IO.MemoryStream" | "System.IO.Stream" => {
            use std::sync::Mutex;
            type Buf = Mutex<Vec<u8>>;
            match name {
                ".ctor" => {
                    let data: Vec<u8> = if class == "System.IO.FileStream" {
                        let p = s(1);
                        std::fs::read(&p).unwrap_or_default()
                    } else if args.len() > 1 && matches!(&args[1], Value::Obj(_)) {
                        a(1).items().iter().map(|v| v.as_i32() as u8).collect()
                    } else {
                        Vec::new()
                    };
                    let st = Value::managed(class)
                        .with("$bytes", Value::native(Arc::new(Mutex::new(data))))
                        .with("$pos", Value::I8(0));
                    some(st)
                }
                "Read" => {
                    let Some(buf) = args[0].f("$bytes").as_native::<Buf>() else { return some(0) };
                    let bytes = buf.lock().unwrap();
                    let pos = args[0].f("$pos").as_i64().max(0) as usize;
                    let off = a(2).as_i32().max(0) as usize;
                    let count = a(3).as_i32().max(0) as usize;
                    let avail = bytes.len().saturating_sub(pos);
                    let n = count.min(avail);
                    if n > 0 {
                        let slice = bytes[pos..pos + n].to_vec();
                        a(1).edit_items(|dst| {
                            for (i, b) in slice.into_iter().enumerate() {
                                if off + i < dst.len() {
                                    dst[off + i] = Value::I4(b as i32);
                                }
                            }
                        });
                        args[0].setf("$pos", Value::I8((pos + n) as i64));
                    }
                    some(n)
                }
                "ReadByte" => {
                    let Some(buf) = args[0].f("$bytes").as_native::<Buf>() else { return some(-1) };
                    let bytes = buf.lock().unwrap();
                    let pos = args[0].f("$pos").as_i64().max(0) as usize;
                    if pos < bytes.len() {
                        let b = bytes[pos] as i32;
                        args[0].setf("$pos", Value::I8((pos + 1) as i64));
                        some(b)
                    } else {
                        some(-1)
                    }
                }
                "Write" => {
                    if let Some(buf) = args[0].f("$bytes").as_native::<Buf>() {
                        let mut bytes = buf.lock().unwrap();
                        let pos = args[0].f("$pos").as_i64().max(0) as usize;
                        let off = a(2).as_i32().max(0) as usize;
                        let count = a(3).as_i32().max(0) as usize;
                        let src = a(1).items();
                        let end = (off + count).min(src.len());
                        if pos + (end - off) > bytes.len() {
                            bytes.resize(pos + (end - off), 0);
                        }
                        for (i, v) in src[off..end].iter().enumerate() {
                            bytes[pos + i] = v.as_i32() as u8;
                        }
                        args[0].setf("$pos", Value::I8((pos + (end - off)) as i64));
                    }
                    VOID
                }
                "get_Length" => {
                    let len = args[0].f("$bytes").as_native::<Buf>().map(|b| b.lock().unwrap().len() as i64).unwrap_or(0);
                    some(Value::I8(len))
                }
                "get_Position" => some(Value::I8(args[0].f("$pos").as_i64())),
                "set_Position" => { args[0].setf("$pos", Value::I8(a(1).as_i64())); VOID }
                "Seek" => {
                    let len = args[0].f("$bytes").as_native::<Buf>().map(|b| b.lock().unwrap().len() as i64).unwrap_or(0);
                    let cur = args[0].f("$pos").as_i64();
                    let off = a(1).as_i64();
                    let next = match a(2).as_i32() { 1 => cur + off, 2 => len + off, _ => off }.max(0);
                    args[0].setf("$pos", Value::I8(next));
                    some(Value::I8(next))
                }
                "ToArray" => {
                    let items = args[0].f("$bytes").as_native::<Buf>().map(|b| b.lock().unwrap().iter().map(|&x| Value::I4(x as i32)).collect()).unwrap_or_default();
                    some(Value::array("System.Byte", items))
                }
                "get_CanRead" | "get_CanSeek" | "get_CanWrite" => some(true),
                "Flush" | "Close" | "Dispose" => VOID,
                _ => None,
            }
        }
        "System.DBNull" => match name {
            "ToString" => some(""),
            "Equals" => some(args.get(1).map(|v| v.ftype() == "System.DBNull").unwrap_or(false)),
            _ => None,
        },
        "System.IO.StreamReader" | "System.IO.TextReader" => {
            use std::sync::Mutex;
            type Buf = Mutex<Vec<u8>>;
            match name {
                ".ctor" => {
                    let text = if args.get(1).map(|v| v.is_str()).unwrap_or(false) {
                        std::fs::read_to_string(s(1)).unwrap_or_default()
                    } else if let Some(buf) = a(1).f("$bytes").as_native::<Buf>() {
                        let b = buf.lock().unwrap();
                        let slice = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { &b[3..] } else { &b[..] };
                        String::from_utf8_lossy(slice).into_owned()
                    } else {
                        String::new()
                    };
                    some(Value::managed(class).with("$text", Value::str(text)).with("$pos", Value::I4(0)))
                }
                "ReadToEnd" => {
                    let t = args[0].f("$text").to_display_string();
                    let pos = args[0].f("$pos").as_i32().max(0) as usize;
                    args[0].setf("$pos", Value::I4(t.len() as i32));
                    some(t[pos.min(t.len())..].to_string())
                }
                "ReadLine" => {
                    let t = args[0].f("$text").to_display_string();
                    let pos = args[0].f("$pos").as_i32().max(0) as usize;
                    if pos >= t.len() {
                        return some(Value::Null);
                    }
                    let rest = &t[pos..];
                    match rest.find('\n') {
                        Some(i) => {
                            let line = rest[..i].trim_end_matches('\r').to_string();
                            args[0].setf("$pos", Value::I4((pos + i + 1) as i32));
                            some(line)
                        }
                        None => {
                            args[0].setf("$pos", Value::I4(t.len() as i32));
                            some(rest.to_string())
                        }
                    }
                }
                "get_EndOfStream" => {
                    let t = args[0].f("$text").to_display_string();
                    let pos = args[0].f("$pos").as_i32().max(0) as usize;
                    some(pos >= t.len())
                }
                "Close" | "Dispose" => VOID,
                _ => None,
            }
        }
        "System.IDisposable" if name == "Dispose" => {
            let ty = vm.type_name(&args[0]);
            if vm.is_user_type(&ty) || ty.starts_with("System.Object") { None } else { VOID }
        }
        "System.IComparable" | "System.IComparable`1" if name == "CompareTo" => some(a(0).compare(&a(1)) as i32),
        "System.IFormattable" if name == "ToString" => some(format::value(&a(0), &s(1)).unwrap_or_default()),
        c if c == "System.ValueTuple" || c.starts_with("System.ValueTuple`") || c == "System.Tuple" || c.starts_with("System.Tuple`") => match name {
            ".ctor" => {
                let t = Value::managed(c);
                if c.starts_with("System.ValueTuple") {
                    t.setf("$struct", Value::Bool(true));
                }
                for (i, v) in args.iter().skip(1).enumerate() {
                    let fname = if i < 7 { format!("Item{}", i + 1) } else { "Rest".into() };
                    t.setf(&fname, v.clone());
                }
                some(t)
            }
            "Create" => {
                let n = args.len();
                let ty = format!("{}`{}", c.split('`').next().unwrap_or(c), n);
                let t = Value::managed(&ty);
                for (i, v) in args.iter().enumerate() {
                    let fname = if i < 7 { format!("Item{}", i + 1) } else { "Rest".into() };
                    t.setf(&fname, v.clone());
                }
                some(t)
            }
            n if n.starts_with("get_") => some(a(0).f(&n[4..])),
            "Equals" => {
                let mut eq = true;
                for i in 1..=7 {
                    let k = format!("Item{}", i);
                    let (x, y) = (a(0).f_opt(&k), a(1).f_opt(&k));
                    if x.is_none() && y.is_none() { break; }
                    if !x.unwrap_or(Value::Null).equals(&y.unwrap_or(Value::Null)) { eq = false; break; }
                }
                some(eq)
            }
            "GetHashCode" => some(a(0).f("Item1").as_i32()),
            "ToString" => {
                let mut parts = Vec::new();
                for i in 1..=7 {
                    if let Some(v) = a(0).f_opt(&format!("Item{}", i)) {
                        parts.push(v.to_display_string());
                    } else {
                        break;
                    }
                }
                some(format!("({})", parts.join(", ")))
            }
            _ => None,
        },
        _ => None,
    }
}

fn nullable_value(vm: &Vm, v: Value) -> Value {
    match vm.web.type_args.first() { Some(t) => vm.coerce(v, t), None => v }
}

fn object(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    match name {
        // Every enum is an Int32 here.
        "GetTypeCode" if matches!(args.first(), Some(Value::Enum(..) | Value::I4(_))) => some(Value::Enum("System.TypeCode".into(), 9)),
        "ToString" => {
            if class == "System.Object" && !vm.strict && matches!(&args[0], Value::Obj(_)) { return None; }
            if args.len() > 1 { if let Value::Enum(t, n) = &args[0] { return some(if a(1).to_display_string().eq_ignore_ascii_case("d") { n.to_string() } else { vm.enum_text(t, *n) }); } }
            // Called from an override through base.ToString(): avoid dispatching to the override again.
            let ty = vm.type_name(&args[0]);
            if vm.is_user_type(&ty) && !matches!(args[0], Value::Enum(..)) { return some(ty.as_str()); }
            Some(vm.to_s(&args[0]).map(|s| Some(Value::str(s))))
        }
        "GetType" => {
            let t = vm.type_name(&args[0]);
            // Lists and dictionaries do not keep their arguments; System.Object stands for "unknown".
            if t == "System.Linq.IOrderedEnumerable`1" { return some("System.Linq.IOrderedEnumerable`1<System.Object>"); }
            if vm.strict && !args[0].is_managed() && t.contains('`') && !t.contains('<') && !t.ends_with(']') {
                if args[0].map(|m| m.is_set).unwrap_or(false) { return some("System.Collections.Generic.HashSet`1<System.Object>"); }
                return some(format!("{}<{}>", t, if t.ends_with("`2") { "System.Object,System.Object" } else { "System.Object" }));
            }
            let targs = args[0].targs();
            some(if targs.is_empty() { t.to_string() } else { format!("{}<{}>", t, crate::metadata::join(&targs)) })
        }
        "Equals" => {
            if args[0].equals(&args[1]) { return some(true); }
            if let (Value::Obj(x), Value::Obj(y)) = (&args[0], &args[1]) {
                let (tx, ty) = (vm.type_name(&args[0]), vm.type_name(&args[1]));
                if tx == ty && vm.base_of(&tx).as_deref() == Some("System.ValueType") {
                    let f = |o: &ObjRef| match &*o.lock().unwrap() { ObjData::Managed { fields, .. } => fields.clone(), _ => Default::default() };
                    let (fx, fy) = (f(x), f(y));
                    return some(fx.len() == fy.len() && fx.iter().all(|(k, v)| fy.get(k).map(|w| v.equals(w)).unwrap_or(false)));
                }
            }
            some(false)
        }
        "ReferenceEquals" => some(args[0].same(&args[1]) || args[0].is_str() && args[0].equals(&args[1]) || args[0].is_null() && args[1].is_null()),
        "GetHashCode" => some(match &args[0] { Value::Obj(o) => ObjRef::as_ptr(o) as usize as i32, Value::Str(s) => s.bytes().fold(5381i32, |h, b| h.wrapping_mul(33) ^ b as i32), v => v.as_i32() }),
        "MemberwiseClone" => {
            let Value::Obj(o) = &args[0] else { return some(a(0)) };
            let copy = match &*o.lock().unwrap() { ObjData::Managed { type_name, targs, fields } => ObjData::Managed { type_name: *type_name, targs: *targs, fields: fields.clone() }, _ => return None };
            some(Value::obj(copy))
        }
        "Finalize" => VOID,
        "Parse" | "ToObject" => { let t = a(0).to_display_string(); let v = a(1); if v.is_str() { let mut r = vm.parse_as(&v.to_display_string(), &t); if r.is_err() && v.to_display_string().contains(',') { let m = vm.enum_members(&t); let n = v.to_display_string().split(',').filter_map(|p| m.iter().find(|x| x.0 == p.trim()).map(|x| x.1)).fold(0, |x, y| x | y); r = Ok(Value::Enum(t.as_str().into(), n)); } Some(r.map(Some)) } else { some(Value::Enum(t.as_str().into(), v.as_i64())) } }
        "TryParse" => { let t = vm.web.type_args.first().cloned().unwrap_or_default(); let r = vm.parse_as(&a(0).to_display_string(), &t); let ok = r.is_ok(); if let Err(e) = vm.write_ref(args.last().unwrap(), r.unwrap_or(Value::I4(0))) { return Some(Err(e)); } some(ok) }
        // Every enum is an Int32 here.
        "GetUnderlyingType" => some("System.Int32"),
        "GetNames" => { let m = vm.enum_members(&a(0).to_display_string()); some(Value::array("System.String", m.into_iter().map(|x| Value::str(x.0)).collect())) }
        "GetValues" => { let t = a(0).to_display_string(); let m = vm.enum_members(&t); some(Value::array(&t, m.into_iter().map(|x| Value::Enum(t.as_str().into(), x.1)).collect())) }
        "GetName" => { let t = a(0).to_display_string(); let m = vm.enum_members(&t); some(m.into_iter().find(|x| x.1 == a(1).as_i64()).map(|x| Value::str(x.0)).unwrap_or(Value::Null)) }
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

pub fn string(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    // (a, start, b, start, length[, how]): the same as comparing the two pieces
    if matches!(name, "Compare" | "CompareOrdinal") && args.len() >= 5 && matches!(args[1], Value::I4(_)) {
        let n = args[4].as_i32().max(0) as usize;
        let piece = |t: &Value, from: &Value| Value::str(text_part(t, from.as_i32().max(0) as usize, n));
        let mut rest = vec![piece(&args[0], &args[1]), piece(&args[2], &args[3])];
        rest.extend_from_slice(&args[5..]);
        return string(vm, name, &rest);
    }
    if matches!(name, "Normalize" | "IsNormalized") {
        // FormC is 1, FormD 2, FormKC 5, FormKD 6
        let (t, form) = (args[0].to_display_string(), args.get(1).map(|f| f.as_i32()).unwrap_or(1));
        let n = crate::netfx::normalize(&t, form);
        return if name == "Normalize" { some(n) } else { some(n == t) };
    }
    if name == "CopyTo" && args.len() == 5 {
        let (from, to, n) = (args[1].as_i32() as usize, args[3].as_i32() as usize, args[4].as_i32() as usize);
        let part: Vec<u16> = text_part(&args[0], from, n).encode_utf16().collect();
        args[2].edit_items(|l| for (slot, u) in l.iter_mut().skip(to).zip(part) { *slot = Value::Char(u); });
        return VOID;
    }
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
            // A provider of the application can format the arguments itself (ICustomFormatter).
            let custom = if k == 1 && vm.is_user_type(&vm.type_name(&args[0])) { tri!(vm.call_method(&args[0], "GetFormat", vec![Value::str("System.ICustomFormatter")])) } else { Value::Null };
            if !custom.is_null() {
                let provider = a(0);
                return Some(format::composite(&s(1), |i, f| { let v = rest.get(i).cloned().unwrap_or(Value::Null); vm.call_method(&custom, "Format", vec![Value::str(f), v, provider.clone()]).map(|t| t.to_display_string()) }).map(|t| Some(Value::str(t))));
            }
            Some(vm.string_format(&s(k), &rest).map(|t| Some(Value::str(t))))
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
            some(Value::array("System.String", parts.into_iter().map(Value::str).collect()))
        }
        "Contains" => some(s(0).contains(&text_of(&args[1]))),
        "IndexOf" | "LastIndexOf" => {
            let (t, n) = (utf(&s(0)), utf(&text_of(&args[1])));
            let mut start: usize = 0;
            let mut end: usize = t.len();
            let mut ic = false;
            if args.len() == 3 {
                if args[1].is_str() && matches!(args[2], Value::Enum(..)) {
                    ic = ignore(a(2));
                } else if let Value::I4(k) = args[2] {
                    // LastIndexOf searches backwards from there.
                    if name == "IndexOf" { start = k.max(0) as usize; } else { end = (k.max(0) as usize + 1).min(t.len()); }
                }
            } else if args.len() >= 4 {
                if let Value::I4(k) = args[2] {
                    if name == "IndexOf" { start = k.max(0) as usize; } else { end = (k.max(0) as usize + 1).min(t.len()); }
                }
                if args.len() == 4 && matches!(args[3], Value::Enum(..)) {
                    ic = ignore(a(3));
                } else if let Value::I4(c) = args[3] {
                    if name == "IndexOf" { end = (start + c.max(0) as usize).min(t.len()); } else { start = end.saturating_sub(c.max(0) as usize); }
                }
                if args.len() >= 5 {
                    ic = ignore(a(4));
                }
            }
            let low = |u: &[u16]| if ic { utf(&back(u).to_lowercase()) } else { u.to_vec() };
            let (t, n) = (low(&t), low(&n));
            if n.is_empty() { return some(if name == "IndexOf" { start.min(t.len()) } else { t.len().saturating_sub(1) }); }
            let limit = end.min(t.len());
            let mut hits = (0..(limit + 1).saturating_sub(n.len())).filter(|&i| t[i..i + n.len()] == n[..]);
            some(if name == "IndexOf" { hits.find(|&i| i >= start) } else { hits.filter(|&i| i >= start).last() }.map(|i| i as i32).unwrap_or(-1))
        }
        "IndexOfAny" => {
            let set = chars_of(&a(1));
            let chars: Vec<char> = s(0).chars().collect();
            let start = if args.len() >= 3 { a(2).as_i32().max(0) as usize } else { 0 };
            let end = if args.len() >= 4 { (start + a(3).as_i32().max(0) as usize).min(chars.len()) } else { chars.len() };
            let pos = if start <= end {
                chars[start..end].iter().position(|c| set.contains(c)).map(|i| (start + i) as i32)
            } else {
                None
            };
            some(pos.unwrap_or(-1))
        }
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

/// `count` characters from `start` of a string or a character array.
pub fn text_part(v: &Value, start: usize, count: usize) -> String {
    let c: Vec<u16> = match v { Value::Str(s) => s.encode_utf16().collect(), Value::Null => vec![], v => v.items().iter().map(|x| x.as_i32() as u16).collect() };
    String::from_utf16_lossy(&c[start.min(c.len())..(start + count).min(c.len())])
}

pub fn builder(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let edit = |f: &mut dyn FnMut(&mut String)| if let Value::Obj(o) = &args[0] { match &mut *o.lock().unwrap() {
        ObjData::StringBuilder(b) => f(b),
        // StringWriter.GetStringBuilder: the live buffer of the writer
        ObjData::Writer(d) => f(&mut d.buf),
        _ => {}
    } };
    let add;
    match name {
        "ToString" if matches!(&args[0], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Writer(_))) && args.len() == 1 => { let mut t = String::new(); edit(&mut |b| t = b.clone()); return some(Value::str(t)); }
        "CopyTo" => {
            let mut c = Vec::new();
            edit(&mut |b| c = b.encode_utf16().collect::<Vec<u16>>());
            let (from, at, n) = (a(1).as_i32() as usize, a(3).as_i32() as usize, a(4).as_i32() as usize);
            if from + n > c.len() || at + n > a(2).items().len() { return Some(throw("System.ArgumentException", "Either offset did not refer to a position in the string, or there is an insufficient length of destination character array.")); }
            a(2).edit_items(|d| for i in 0..n { d[at + i] = Value::Char(c[from + i]); });
            return VOID;
        }
        // Append(text or char[], start, count)
        "Append" if args.len() == 4 => add = text_part(&args[1], a(2).as_i32() as usize, a(3).as_i32() as usize),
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
        "get_Chars" => {
            let i = a(1).as_i32() as u32 as usize;
            let mut c = None;
            edit(&mut |b| c = if b.is_ascii() { b.as_bytes().get(i).map(|x| *x as u16) } else { b.encode_utf16().nth(i) });
            return match c { Some(c) => some(Value::Char(c)), None => Some(throw("System.IndexOutOfRangeException", "Index was outside the bounds of the array.")) };
        }
        "set_Chars" => { edit(&mut |b| { let mut u: Vec<u16> = b.encode_utf16().collect(); if let Some(x) = u.get_mut(a(1).as_i32() as u32 as usize) { *x = a(2).as_i32() as u16; } *b = String::from_utf16_lossy(&u); }); return VOID; }
        "get_Capacity" => { let mut n = 0; edit(&mut |b| n = b.capacity()); return some(n.max(16)); }
        "EnsureCapacity" => return some(a(1).as_i32().max(16)),
        "set_Capacity" => return VOID,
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
        "ToString" => some(format::number(&Value::Dec(x), &match args.get(1) { Some(Value::Str(f)) => f.clone(), _ => String::new().into() })),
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
            "Abs" => some(Value::Dec(if d.mant() < 0 { d.neg() } else { *d })),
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
        // (ticks, kind) and (y, m, d, h, m, s, kind) end with a DateTimeKind; seven numbers can also end with milliseconds.
        let kinded = n.len() == 2 || n.len() == 8 || n.len() == 7 && (matches!(args[7], Value::Enum(..)) || vm.web.last_param == "System.DateTimeKind");
        let kind = if kinded { *n.last().unwrap() as u8 } else { 0 };
        let t = if n.len() <= 2 { n[0] } else {
            if !(1..=12).contains(&n[1]) || n[2] < 1 || n[2] > format::days_in_month(n[0], n[1]) { return Some(throw("System.ArgumentOutOfRangeException", "Year, Month, and Day parameters describe an un-representable DateTime.")); }
            let g = |i: usize| n.get(i).copied().unwrap_or(0);
            format::ymd_to_ticks(n[0], n[1], n[2]) + (g(3) * 3600 + g(4) * 60 + g(5)) * TICKS_PER_SEC + if n.len() - kinded as usize > 6 { g(6) * 10_000 } else { 0 }
        };
        if let Value::Ref(_) = args[0] { tri!(vm.write_ref(&args[0], Value::date_k(t, kind))); return VOID; }
        return some(Value::date_k(t, kind));
    }
    let t = a(0).ticks().unwrap_or(0);
    let (y, m, d, h, mi, s) = ticks_to_ymdhms(t);
    let day = format::TICKS_PER_DAY;
    let months = |n: i64| {
        let total = y * 12 + m as i64 - 1 + n;
        let (y2, m2) = (total.div_euclid(12), total.rem_euclid(12) + 1);
        a(0).date_like(format::ymd_to_ticks(y2, m2, (d as i64).min(format::days_in_month(y2, m2))) + t % day)
    };
    match name {
        "get_Now" => some(Value::date_k(crate::datetime::now_local_ticks(), 2)),
        "get_Today" => some(Value::date_k(crate::datetime::now_local_ticks() / day * day, 2)),
        "get_Kind" => some(Value::Enum("System.DateTimeKind".into(), a(0).date_kind() as i64)),
        "get_Date" => some(a(0).date_like(t / day * day)),
        "get_Hour" => some(h as i32),
        "get_Minute" => some(mi as i32),
        "get_Second" => some(s as i32),
        "get_Millisecond" => some((t / 10_000 % 1000) as i32),
        "get_TimeOfDay" => some(Value::obj(ObjData::TimeSpan(t % day))),
        "get_DayOfWeek" => some(Value::Enum("System.DayOfWeek".into(), format::day_of_week(t) as i64)),
        "get_DayOfYear" => some(((t / day) - format::ymd_to_ticks(y, 1, 1) / day + 1) as i32),
        "AddYears" => some(months(a(1).as_i64() * 12)),
        "AddMonths" => some(months(a(1).as_i64())),
        "AddMilliseconds" => some(a(0).date_like(t + (a(1).as_f64() * 10_000.0) as i64)),
        "AddTicks" => some(a(0).date_like(t + a(1).as_i64())),
        "Subtract" | "op_Subtraction" => {
            let span = matches!(&args[1], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::TimeSpan(_)));
            some(if span { a(0).date_like(t - a(1).ticks()?) } else { Value::obj(ObjData::TimeSpan(t - a(1).ticks()?)) })
        }
        "op_Addition" => some(a(0).date_like(t + a(1).ticks()?)),
        "op_Inequality" => some(!a(0).equals(&a(1))),
        "op_GreaterThanOrEqual" => some(a(0).compare(&a(1)).is_ge()),
        "op_LessThanOrEqual" => some(a(0).compare(&a(1)).is_le()),
        "Equals" => some(a(0).equals(&a(1))),
        "CompareTo" | "Compare" => some(a(0).compare(&a(1)) as i32),
        "DaysInMonth" => some(format::days_in_month(a(0).as_i64(), a(1).as_i64()) as i32),
        "IsLeapYear" => some(format::days_in_month(a(0).as_i64(), 2) == 29),
        "Parse" | "ParseExact" | "TryParse" | "TryParseExact" => {
            let attempt = name.starts_with("Try");
            let given = &args[..args.len() - attempt as usize];
            let styles = if given.len() > 2 { given.last().map(|v| v.as_i32()).unwrap_or(0) } else { 0 };
            let text = a(0).to_display_string();
            let r = if name.ends_with("Exact") {
                let formats: Vec<String> = if a(1).is_str() { vec![a(1).to_display_string()] } else { a(1).items().iter().map(|f| f.to_display_string()).collect() };
                formats.iter().find_map(|f| format::parse_exact(&text, f)).map(|t| if text.trim().ends_with('Z') || styles & 64 != 0 { if styles & (16 | 128) != 0 { (t, 1) } else { (crate::datetime::to_local(t), 2) } } else { (t, 0) }).or_else(|| if formats.iter().any(|f| f.len() == 1) { format::parse_date_styled(&text, styles) } else { None })
            } else {
                format::parse_date_styled(&text, styles)
            };
            let v = Value::date_k(r.map(|r| r.0).unwrap_or(0), r.map(|r| r.1).unwrap_or(0));
            if attempt { tri!(vm.write_ref(args.last().unwrap(), v)); return some(r.is_some()); }
            if args[0].is_null() { return Some(throw("System.ArgumentNullException", "String reference not set to an instance of a String.\r\nParameter name: s")); }
            if r.is_none() { return Some(throw("System.FormatException", "String was not recognized as a valid DateTime.")); }
            some(v)
        }
        "ToString" if vm.strict || args.len() > 1 => some(format::date_kind(t, a(0).date_kind(), &match args.get(1) { Some(Value::Str(f)) => f.clone(), _ => String::new().into() })),
        "ToShortDateString" => some(format::date(t, "d")),
        "ToLongDateString" => some(format::date(t, "D")),
        "ToShortTimeString" => some(format::date(t, "t")),
        "ToLongTimeString" => some(format::date(t, "T")),
        "ToUniversalTime" => some(if a(0).date_kind() == 1 { a(0) } else { Value::date_k(crate::datetime::to_utc(t), 1) }),
        "ToLocalTime" => some(if a(0).date_kind() == 2 { a(0) } else { Value::date_k(crate::datetime::to_local(t), 2) }),
        "SpecifyKind" => some(Value::date_k(t, a(1).as_i32() as u8)),
        "FromBinary" => { let n = a(0).as_i64(); some(Value::date_k(n & 0x3FFF_FFFF_FFFF_FFFF, ((n as u64) >> 62).min(2) as u8)) }
        "ToBinary" => some(Value::I8(t | (a(0).date_kind() as i64) << 62)),
        "ToOADate" => some(Value::R8((t - 599_264_352_000_000_000) as f64 / day as f64)),
        "ToFileTimeUtc" | "ToFileTime" => some(Value::I8(a(0).utc_ticks()? - 504_911_232_000_000_000)),
        "FromFileTimeUtc" => some(Value::date_k(a(0).as_i64() + 504_911_232_000_000_000, 1)),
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
                // Comparer<T>.Default
                Some(f) if f.is_managed() && f.ftype() == "System.Collections.Generic.Comparer`1" && !vm.is_user_type(&vm.type_name(f)) => out[mid].compare(&v),
                Some(f) if f.is_managed() => vm.call_method(f, "Compare", vec![out[mid].clone(), v.clone()])?.as_i32().cmp(&0),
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

/// Sort(list, index, count, comparer)
fn part_sort(vm: &mut Vm, args: &[Value]) -> Option<Ret> {
    let all = args[0].items();
    let (at, n) = (args[1].as_i32().max(0) as usize, args[2].as_i32().max(0) as usize);
    if at + n > all.len() { return Some(throw("System.ArgumentException", "Offset and length were out of bounds for the array or count is greater than the number of elements from index to the end of the source collection.")); }
    let mut part = all[at..at + n].to_vec();
    tri!(sort_values(vm, &mut part, args.get(3).filter(|v| !v.is_null())));
    args[0].edit_items(|i| { i.splice(at..at + n, part); });
    VOID
}

fn array(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    match name {
        "get_Length" | "GetLength" | "get_LongLength" => some(if name == "GetLength" { dims(&args[0]).get(a(1).as_i32() as usize).copied().unwrap_or(a(0).items().len()) } else { a(0).items().len() }),
        "get_Rank" => some(dims(&args[0]).len().max(1)),
        "Sort" if args.len() >= 3 && matches!(args[1], Value::I4(_)) => part_sort(vm, args),
        // Sort(keys, items) would have to move two arrays together.
        "Sort" if args.len() > 1 && args[1].map(|_| ()).is_none() && matches!(&args[1], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { .. })) => None,
        "Sort" => { let mut l = a(0).items(); let by = args.get(1).filter(|v| !v.is_null()).cloned(); tri!(sort_values(vm, &mut l, by.as_ref())); a(0).edit_items(|i| *i = l); VOID }
        "Reverse" => { a(0).edit_items(|i| i.reverse()); VOID }
        "IndexOf" => some(a(0).items().iter().position(|x| x.equals(&a(1)) || !matches!(x, Value::Obj(_)) && x.as_str().is_none() && x.as_i64() == a(1).as_i64()).map(|i| i as i32).unwrap_or(-1)),
        "Copy" | "ConstrainedCopy" => { let (src, si, dst, di, n) = if args.len() == 3 { (a(0), 0, a(1), 0, a(2)) } else { (a(0), a(1).as_i32() as usize, a(2), a(3).as_i32() as usize, a(4)) }; let part: Vec<Value> = src.items().into_iter().skip(si).take(n.as_i32() as usize).collect(); dst.edit_items(|d| for (i, v) in part.into_iter().enumerate() { if di + i < d.len() { d[di + i] = v; } }); VOID }
        "CopyTo" => { let src = a(0).items(); let at = a(2).as_i32() as usize; a(1).edit_items(|d| for (i, v) in src.into_iter().enumerate() { d[at + i] = v; }); VOID }
        "Clear" if args.len() == 3 => { let (at, n) = (a(1).as_i32().max(0) as usize, a(2).as_i32().max(0) as usize); let t = vm.type_name(&args[0]); let d = vm.default_of(t.trim_end_matches("[]")); a(0).edit_items(|i| for x in i.iter_mut().skip(at).take(n) { *x = d.clone(); }); VOID }
        "Resize" => { let cur = tri!(vm.read_maybe_ref(&args[0])); let mut l = cur.items(); let t = vm.web.type_args.first().cloned().unwrap_or_default(); let d = vm.default_of(&t); l.resize(a(1).as_i32() as usize, d); tri!(vm.write_ref(&args[0], Value::array(&t, l))); VOID }
        "Clone" => some(Value::array(vm.type_name(&args[0]).trim_end_matches("[]"), a(0).items())),
        "GetValue" => some(a(0).items().get(a(1).as_i32() as usize).cloned().unwrap_or(Value::Null)),
        "SetValue" => { a(0).edit_items(|i| i[a(2).as_i32() as usize] = a(1)); VOID }
        "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: a(0).items(), index: -1 })),
        "FindAll" | "ConvertAll" => { let el = vm.web.type_args.last().cloned().unwrap_or_else(|| "System.Object".into()); list_query(vm, name, args).map(|r| r.map(|v| v.map(|l| Value::array(&el, l.items())))) }
        "Find" | "Exists" | "FindIndex" | "ForEach" | "TrueForAll" => list_query(vm, name, args),
        "Empty" => some(Value::array("System.Object", vec![])),
        "CreateInstance" => {
            let elem = a(0).to_display_string();
            let len = a(1).as_i32().max(0) as usize;
            let def = vm.default_of(&elem);
            some(Value::array(&elem, vec![def; len]))
        }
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
            ex.setf("_message", Value::str(msg));
            if let Some(inner) = args[1..].iter().find(|v| matches!(v, Value::Obj(_))) { ex.setf("_inner", inner.clone()); }
            if this.is_null() { some(ex) } else { VOID }
        }
        "get_Message" => match this.f_opt("_message") { Some(m) => some(m), None => if this.is_managed() { some(format!("Exception of type '{}' was thrown.", vm.type_name(&this))) } else { None } },
        "get_InnerException" => some(this.f("_inner")),
        "GetBaseException" => { let mut e = this; while !e.f("_inner").is_null() { e = e.f("_inner"); } some(e) }
        // The HRESULT of SqlException and of an ordinary Exception
        "get_ErrorCode" | "get_HResult" => some(Value::I4(if vm.type_name(&this).ends_with(".SqlException") { -2146232060 } else { -2146233088 })),
        "get_Number" if class.ends_with(".SqlException") => some(Value::I4(crate::sqlclient_shim::error_number(&this.f("_message").to_display_string()))),
        "get_Class" if class.ends_with(".SqlException") => some(16),
        "get_State" | "get_LineNumber" if class.ends_with(".SqlException") => some(1),
        "get_Procedure" | "get_Server" if class.ends_with(".SqlException") => some(""),
        "get_StackTrace" | "get_Source" | "get_HelpLink" => some(""),
        "get_Data" => some(Value::new_map(false)),
        "GetType" => some(vm.type_name(&this).as_str()),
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
        // A collection of the application counts as a source too; a comparer does not.
        let source = args[1..].iter().find(|v| matches!(v, Value::Obj(_)) && (!v.is_managed() || v.f_opt("$items").is_some() || v.f_opt("$map").is_some() || v.f_opt("$nodes").is_some() || vm.is_type(&vm.type_name(v), "System.Collections.IEnumerable"))).cloned();
        let ic = args[1..].iter().any(|v| v.is_managed() && v.f("$ignore").as_bool() || matches!(v, Value::I4(1)) && !vm.strict);
        let this = a(0);
        let made = match short {
            "Dictionary`2" | "SortedDictionary`2" | "SortedList`2" | "ConcurrentDictionary`2" | "Hashtable" | "HashSet`1" | "SortedSet`1" | "OrderedDictionary" | "ListDictionary" | "HybridDictionary" | "SortedList" => {
                let mut m = OrdMap { cmp: vm.custom_comparer(&args[1..]), ignore_case: ic, sorted: short.starts_with("Sorted"), is_set: short.contains("Set"), untyped: !short.contains('`'), ..Default::default() };
                if let Some(src) = source {
                    if m.is_set { for v in tri!(vm.iterate(&src)) { m.set(v, Value::Null); } } else if let Some(p) = src.map(|x| x.pairs()) { for (k, v) in p { m.set(k, v); } } else { for p in tri!(vm.iterate(&src)) { m.set(p.get("Key"), p.get("Value")); } }
                }
                Value::obj(ObjData::Map(Box::new(m)))
            }
            "DictionaryBase" => Value::obj(ObjData::Map(Box::new(OrdMap { untyped: true, ..Default::default() }))),
            "List`1" | "ArrayList" | "Queue`1" | "Stack`1" | "Queue" | "Stack" | "Collection`1" | "KeyedCollection`2" | "ConcurrentBag`1" | "ConcurrentQueue`1" | "ConcurrentStack`1" | "ReadOnlyCollection`1" | "ObservableCollection`1" | "CollectionBase" | "ReadOnlyCollectionBase" => {
                let src = args.get(1).filter(|v| matches!(v, Value::Obj(_) | Value::Str(_))).cloned();
                // These two are views: they share the list that they are given.
                if matches!(short, "Collection`1" | "ReadOnlyCollection`1") {
                    let inner = src.as_ref().map(|s| if s.is_managed() { s.f("$items") } else { s.clone() }).filter(|l| matches!(l, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::List(_))));
                    if let Some(l) = inner { if this.is_managed() { this.setf("$items", l); return VOID; } return some(l); }
                }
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
    if name == "get_SyncRoot" { return some(this); }
    if name == "get_IsSynchronized" { return some(false); }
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
        let keyed;
        let args = if matches!(name, "Add" | "set_Item" | "get_Item" | "TryGetValue" | "ContainsKey" | "Contains" | "Remove" | "TryAdd" | "TryRemove" | "GetOrAdd" | "AddOrUpdate") && args.len() > 1 {
            let k = tri!(vm.known_key(&this, &args[1], matches!(name, "Add" | "set_Item" | "TryAdd" | "GetOrAdd" | "AddOrUpdate")));
            keyed = std::iter::once(args[0].clone()).chain(std::iter::once(k)).chain(args[2..].iter().cloned()).collect::<Vec<_>>();
            &keyed[..]
        } else { args };
        let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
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
            "GetOrAdd" => { if let Some(v) = this.map(|m| m.get(&a(1)))? { return some(v); } let v = if matches!(&args[2], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. })) { let mut p = vec![a(1)]; p.extend(args.get(3).cloned()); tri!(vm.call(&args[2], p)) } else { a(2) }; this.map(|m| m.set(a(1), v.clone())); some(v) }
            "AddOrUpdate" => { let old = this.map(|m| m.get(&a(1)))?; let is_del = matches!(&args[2], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. })); let v = match old { Some(v) => tri!(vm.call(&args[3], vec![a(1), v])), None if is_del => tri!(vm.call(&args[2], vec![a(1)])), None => a(2) }; this.map(|m| m.set(a(1), v.clone())); some(v) }
            "Clear" => { this.map(|m| m.clear()); VOID }
            "get_Count" => some(this.map(|m| m.len())?),
            "GetHashCode" => some(0),
            "get_IsEmpty" => some(this.map(|m| m.len() == 0)?),
            // The inner table, not the object itself: a derived class usually declares its own Add.
            "get_Dictionary" | "get_InnerHashtable" => some(this.f("$map")),
            "get_Keys" => some(Value::list(this.map(|m| m.pairs().into_iter().map(|p| p.0).collect())?)),
            "get_Values" => some(Value::list(this.map(|m| m.pairs().into_iter().map(|p| p.1).collect())?)),
            "UnionWith" => { for v in tri!(vm.iterate(&args[1])) { let v = tri!(vm.known_key(&this, &v, true)); this.map(|m| if m.get(&v).is_none() { m.set(v, Value::Null) }); } VOID }
            "ExceptWith" => { for v in tri!(vm.iterate(&args[1])) { let v = tri!(vm.known_key(&this, &v, false)); this.map(|m| m.remove(&v)); } VOID }
            "IntersectWith" | "SetEquals" | "Overlaps" | "IsSubsetOf" | "IsSupersetOf" => {
                let mut other = Vec::new();
                for v in tri!(vm.iterate(&args[1])) { other.push(tri!(vm.known_key(&this, &v, false))); }
                let mine: Vec<Value> = this.map(|m| m.pairs().into_iter().map(|p| p.0).collect())?;
                let texts = |l: &[Value]| -> std::collections::HashSet<String> { this.map(|m| l.iter().map(|v| m.key_text(v)).collect()).unwrap() };
                let (x, y) = (texts(&mine), texts(&other));
                match name {
                    "SetEquals" => some(x == y),
                    "Overlaps" => some(!x.is_disjoint(&y)),
                    "IsSubsetOf" => some(x.is_subset(&y)),
                    "IsSupersetOf" => some(x.is_superset(&y)),
                    _ => { for v in mine { this.map(|m| if !y.contains(&m.key_text(&v)) { m.remove(&v); }); } VOID }
                }
            }
            "RemoveWhere" => { let mut n = 0; for (k, _) in this.map(|m| m.pairs())? { if tri!(vm.call(&args[1], vec![k.clone()])).as_bool() { this.map(|m| m.remove(&k)); n += 1; } } some(n) }
            "get_IsReadOnly" => some(false),
            _ => None,
        };
    }
    // Lists
    let is_list = matches!(&this, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::List(_) | ObjData::Array { .. })) || this.f_opt("$items").is_some() || vm.is_user_type(&vm.type_name(&this));
    if !is_list { return None; }
    if short == "KeyedCollection`2" && this.is_managed() {
        // The key comes from the item; the base class asks for it with GetKeyForItem.
        let key_at = |vm: &mut Vm, k: &Value| -> Result<Option<usize>, String> {
            for (i, x) in this.items().into_iter().enumerate() { let y = vm.call_method(&this, "GetKeyForItem", vec![x])?; if vm.same_value(&y, k, None)? { return Ok(Some(i)); } }
            Ok(None)
        };
        match name {
            "Contains" => return some(tri!(key_at(vm, &a(1))).is_some()),
            "get_Item" => return match tri!(key_at(vm, &a(1))) { Some(i) => some(this.items()[i].clone()), None => { if vm.trace_errors { let mut k = Vec::new(); for x in this.items() { k.push(tri!(vm.call_method(&this, "GetKeyForItem", vec![x])).to_display_string()); } eprintln!("KEY {} not in {:?}", a(1).to_display_string(), k); } Some(throw("System.Collections.Generic.KeyNotFoundException", "The given key was not present in the dictionary.")) } },
            "Remove" => return match tri!(key_at(vm, &a(1))) { Some(i) => { this.edit_items(|l| l.remove(i)); some(true) } None => some(false) },
            "get_Dictionary" => {
                let d = Value::new_map(false);
                for x in this.items() { let k = tri!(vm.call_method(&this, "GetKeyForItem", vec![x.clone()])); d.map(|m| m.set(k, x)); }
                return some(d);
            }
            "ChangeItemKey" => return VOID,
            _ => {}
        }
    }
    if matches!(short, "Collection`1" | "ObservableCollection`1" | "KeyedCollection`2") {
        // The public methods go through four protected ones that a derived class can override.
        let count = this.items().len() as i32;
        let hook = match name {
            "Add" => Some(("InsertItem", vec![Value::I4(count), a(1)])),
            "Insert" => Some(("InsertItem", vec![a(1), a(2)])),
            "set_Item" => Some(("SetItem", vec![a(1), a(2)])),
            "RemoveAt" => Some(("RemoveItem", vec![a(1)])),
            "Remove" => this.items().iter().position(|x| x.equals(&a(1))).map(|i| ("RemoveItem", vec![Value::I4(i as i32)])),
            "Clear" => Some(("ClearItems", vec![])),
            _ => None,
        };
        if let Some((h, v)) = hook {
            let ty = vm.type_name(&this);
            if vm.resolve_virtual(&ty, h, v.len(), None).is_some() { tri!(vm.call_method(&this, h, v)); return if name == "Remove" { some(true) } else { VOID }; }
        }
        match name {
            "InsertItem" => { this.edit_items(|i| { let at = (a(1).as_i32().max(0) as usize).min(i.len()); i.insert(at, a(2)); }); return VOID; }
            "SetItem" => { this.edit_items(|i| if let Some(x) = i.get_mut(a(1).as_i32() as usize) { *x = a(2); }); return VOID; }
            "RemoveItem" => { this.edit_items(|i| { let at = a(1).as_i32() as usize; if at < i.len() { i.remove(at); } }); return VOID; }
            "ClearItems" => { this.edit_items(|i| i.clear()); return VOID; }
            "get_Items" => return some(if this.is_managed() { this.f("$items") } else { this }),
            _ => {}
        }
    }
    let range = || Some(throw("System.ArgumentOutOfRangeException", "Index was out of range. Must be non-negative and less than the size of the collection.\r\nParameter name: index"));
    match name {
        "Add" => { let n = this.edit_items(|i| { i.push(a(1)); i.len() - 1 }); some(n?) }
        "AddRange" => { let more = tri!(vm.iterate(&args[1])); this.edit_items(|i| i.extend(more)); VOID }
        "AddFirst" => { this.edit_items(|i| i.insert(0, a(1))); VOID }
        "RemoveFirst" => { this.edit_items(|i| if !i.is_empty() { i.remove(0); }); VOID }
        "RemoveLast" => { this.edit_items(|i| { i.pop(); }); VOID }
        "Enqueue" | "Push" | "AddLast" => { this.edit_items(|i| i.push(a(1))); VOID }
        "TryDequeue" | "TryTake" | "TryPop" | "TryPeek" => {
            let last = matches!(name, "TryTake" | "TryPop") || short.starts_with("ConcurrentStack");
            let v = this.edit_items(|i| if i.is_empty() { None } else if name == "TryPeek" { if last { i.last().cloned() } else { i.first().cloned() } } else if last { i.pop() } else { Some(i.remove(0)) })?;
            let ok = v.is_some();
            tri!(vm.write_ref(args.last()?, v.unwrap_or(Value::Null)));
            some(ok)
        }
        "get_IsEmpty" => some(this.items().is_empty()),
        "Dequeue" => match this.edit_items(|i| if i.is_empty() { None } else { Some(i.remove(0)) })? { Some(v) => some(v), None => Some(throw("System.InvalidOperationException", "Queue empty.")) },
        "Pop" => match this.edit_items(|i| i.pop())? { Some(v) => some(v), None => Some(throw("System.InvalidOperationException", "Stack empty.")) },
        "Peek" => some(if short.starts_with("Stack") { this.items().last().cloned() } else { this.items().first().cloned() }.unwrap_or(Value::Null)),
        "get_List" | "get_InnerList" => some(this.f("$items")),
        // Without copying the list
        "get_Count" => some(this.edit_items(|i| i.len())?),
        "get_Item" => { let at = a(1).as_i32() as usize; match this.edit_items(|i| i.get(at).cloned())? { Some(v) => some(v), None => range() } }
        "set_Item" => { let at = a(1).as_i32() as usize; if this.edit_items(|i| i.get_mut(at).map(|x| *x = a(2)).is_some())? { VOID } else { range() } }
        "Insert" => { if a(1).as_i32() as usize > this.items().len() { return range(); } this.edit_items(|i| i.insert(a(1).as_i32() as usize, a(2))); VOID }
        "InsertRange" => { let more = tri!(vm.iterate(&args[2])); this.edit_items(|i| { let at = a(1).as_i32() as usize; i.splice(at..at, more); }); VOID }
        "RemoveAt" => { let at = a(1).as_i32() as usize; if this.edit_items(|i| if at < i.len() { i.remove(at); true } else { false })? { VOID } else { range() } }
        "RemoveRange" => { this.edit_items(|i| { let s = a(1).as_i32() as usize; i.drain(s..s + a(2).as_i32() as usize); }); VOID }
        "Remove" => { let v = a(1); some(this.edit_items(|i| match i.iter().position(|x| x.equals(&v)) { Some(p) => { i.remove(p); true } None => false })?) }
        "RemoveAll" => { let (mut keep, mut n) = (Vec::new(), 0); for x in this.items() { if tri!(vm.call(&args[1], vec![x.clone()])).as_bool() { n += 1; } else { keep.push(x); } } this.edit_items(|i| *i = keep); some(n) }
        "Clear" => { this.edit_items(|i| i.clear()); VOID }
        "Contains" => { let v = a(1); some(this.items().iter().any(|x| x.equals(&v))) }
        "IndexOf" => { let v = a(1); some(this.items().iter().position(|x| x.equals(&v)).map(|i| i as i32).unwrap_or(-1)) }
        "ToArray" => { let l = if short.starts_with("Stack") { this.items().into_iter().rev().collect() } else { this.items() }; let t = vm.web.type_args.first().cloned().unwrap_or("System.Object".into()); some(Value::array(&t, l)) }
        "Sort" if args.len() == 4 => part_sort(vm, args),
        "Sort" => { let mut l = this.items(); let by = args.get(1).filter(|v| !v.is_null()).cloned(); tri!(sort_values(vm, &mut l, by.as_ref())); this.edit_items(|i| *i = l); VOID }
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

fn is_delegate(v: &Value) -> bool { matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. } | ObjData::Multicast(_))) }

/// IGrouping objects in the order in which their keys appear.
fn group(vm: &mut Vm, list: Vec<Value>, key: &Value, element: Option<&Value>, cmp: Option<&Value>) -> Result<Vec<Value>, String> {
    let mut groups: Vec<Value> = Vec::new();
    let mut plain: HashMap<String, usize> = HashMap::default();
    for x in list {
        let k = vm.call(key, vec![x.clone()])?;
        let v = match element { Some(f) => vm.call(f, vec![x])?, None => x };
        let quick = (cmp.is_none() && !matches!(k, Value::Obj(_))).then(|| OrdMap::default().key_text(&k));
        let mut at = quick.as_ref().and_then(|t| plain.get(t).copied());
        if quick.is_none() { for (i, g) in groups.iter().enumerate() { if vm.same_value(&g.get("Key"), &k, cmp)? { at = Some(i); break; } } }
        let i = at.unwrap_or_else(|| { groups.push(Value::managed("System.Linq.IGrouping`2").with("Key", k).with_raw("$items", Value::list(vec![]))); if let Some(t) = quick { plain.insert(t, groups.len() - 1); } groups.len() - 1 });
        groups[i].f("$items").edit_items(|l| l.push(v));
    }
    Ok(groups)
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
        "Contains" => { let c = vm.comparer_arg(&args[2..]); some(tri!(vm.find_value(&list, &a(1), c.as_ref())).is_some()) }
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
            let other = if args.len() > 1 && name != "Distinct" { tri!(vm.iterate(&args[1])) } else { vec![] };
            let src: Vec<Value> = if name == "Union" { list.into_iter().chain(other.clone()).collect() } else { list };
            let c = vm.comparer_arg(&args[1..]);
            let mut out: Vec<Value> = Vec::new();
            let mut plain = std::collections::HashSet::new();
            for x in src {
                // Texts and numbers need no calls.
                if c.is_none() && other.is_empty() && !matches!(x, Value::Obj(_)) { if plain.insert(OrdMap::default().key_text(&x)) { out.push(x); } continue; }
                let inside = tri!(vm.find_value(&other, &x, c.as_ref())).is_some();
                if tri!(vm.find_value(&out, &x, c.as_ref())).is_some() || name == "Except" && inside || name == "Intersect" && !inside { continue; }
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
            let c = vm.comparer_arg(&args[2..]);
            let fs: Vec<Value> = args[2..].iter().filter(|f| is_delegate(f)).cloned().collect();
            let element = fs.iter().find(|f| vm.arity(f) == 1).cloned();
            let made = fs.iter().find(|f| vm.arity(f) == 2).cloned();
            let groups = tri!(group(vm, list, &args[1], element.as_ref(), c.as_ref()));
            let Some(f) = made else { return l(groups) };
            let mut out = Vec::new();
            for g in groups { out.push(tri!(vm.call(&f, vec![g.get("Key"), g.f("$items")]))); }
            l(out)
        }
        "ToLookup" => {
            let c = vm.comparer_arg(&args[2..]);
            let element = args[2..].iter().find(|f| is_delegate(f)).cloned();
            let groups = tri!(group(vm, list, &args[1], element.as_ref(), c.as_ref()));
            some(Value::managed("System.Linq.Lookup`2").with_raw("$items", Value::list(groups)).with_raw("$cmp", c.unwrap_or(Value::Null)))
        }
        "ToDictionary" => {
            let c = vm.comparer_arg(&args[2..]);
            let m = Value::obj(ObjData::Map(Box::new(OrdMap { ignore_case: c.as_ref().map(|c| c.ftype() == "System.StringComparer" && c.gb("ignore")).unwrap_or(false), cmp: vm.custom_comparer(&args[2..]), ..Default::default() })));
            let element = args[2..].iter().find(|f| is_delegate(f)).cloned();
            for x in list {
                let k = tri!(vm.call(&args[1], vec![x.clone()]));
                if k.is_null() { return Some(throw("System.ArgumentNullException", "Value cannot be null.\r\nParameter name: key")); }
                let k = tri!(vm.known_key(&m, &k, true));
                if m.map(|d| d.get(&k).is_some()).unwrap_or(false) { return Some(throw("System.ArgumentException", "An item with the same key has already been added.")); }
                let v = match &element { Some(f) => tri!(vm.call(f, vec![x])), None => x };
                m.map(|d| d.set(k, v));
            }
            some(m)
        }
        "ToHashSet" => { let mut m = OrdMap { is_set: true, ..Default::default() }; for x in list { m.set(x, Value::Null); } some(Value::obj(ObjData::Map(Box::new(m)))) }
        "Zip" => { let more = tri!(vm.iterate(&args[1])); let mut out = Vec::new(); for (x, y) in list.into_iter().zip(more) { out.push(tri!(vm.call(&args[2], vec![x, y]))); } l(out) }
        "Join" => {
            let inner = tri!(vm.iterate(&args[1]));
            let mut keys = Vec::new();
            for y in &inner { keys.push(tri!(vm.call(&args[3], vec![y.clone()]))); }
            let mut out = Vec::new();
            for x in list { let k = tri!(vm.call(&args[2], vec![x.clone()])); for (y, q) in inner.iter().zip(&keys) { if tri!(vm.same_value(q, &k, None)) { out.push(tri!(vm.call(&args[4], vec![x.clone(), y.clone()]))); } } }
            l(out)
        }
        "Aggregate" => {
            let (mut acc, rest, f) = if args.len() == 2 { let mut it = list.into_iter(); let Some(first) = it.next() else { return empty() }; (first, it.collect::<Vec<_>>(), a(1)) } else { (a(1), list, a(2)) };
            for x in rest { acc = tri!(vm.call(&f, vec![acc, x])); }
            some(if args.len() == 4 { tri!(vm.call(&args[3], vec![acc])) } else { acc })
        }
        "SequenceEqual" => { let o = tri!(vm.iterate(&args[1])); some(o.len() == list.len() && { let mut ok = true; for (x, y) in o.iter().zip(&list) { if !tri!(vm.same_value(x, y, None)) { ok = false; break; } } ok }) }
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
        "get_Item" | "Get" => { let k = match &args[1] { Value::I4(i) => at(*i)?, _ => s(1) }; some(obj::nv_get(&this, &k).map(Value::str).unwrap_or(Value::Null)) }
        "GetValues" => some(this.map(|m| m.get(&a(1))).flatten().map(|l| Value::array("System.String", l.items())).unwrap_or(Value::Null)),
        "set_Item" | "Set" => { this.map(|m| m.set(a(1), Value::list(vec![Value::str(s(2))]))); VOID }
        "Add" => { obj::nv_add(&this, &s(1), &s(2)); VOID }
        "Remove" => { this.map(|m| m.remove(&a(1))); VOID }
        "Clear" => { this.map(|m| m.clear()); VOID }
        "GetKey" => some(at(a(1).as_i32()).map(Value::str).unwrap_or(Value::Null)),
        "get_Count" => some(this.map(|m| m.len())?),
        "get_AllKeys" => some(Value::array("System.String", this.map(|m| m.pairs().into_iter().map(|p| p.0).collect())?)),
        "get_Keys" | "GetEnumerator" => { let k = this.map(|m| m.pairs().into_iter().map(|p| p.0).collect::<Vec<_>>())?; some(if name == "get_Keys" { Value::list(k) } else { Value::obj(ObjData::Enumerator { items: k, index: -1 }) }) }
        "HasKeys" => some(this.map(|m| m.len() > 0)?),
        "ToString" => some(this.map(|m| m.pairs().into_iter().flat_map(|(k, v)| v.items().into_iter().map(move |x| format!("{}={}", k.to_display_string(), rusthttp::utility::url_encode(&x.to_display_string())))).collect::<Vec<_>>().join("&"))?),
        _ => None,
    }
}

/// An item of XmlDataSource and SiteMapDataSource, which bind to the read-only tree.
pub fn xml_value(x: Arc<Xml>) -> Value {
    let v = Value::managed("System.Xml.Linq.XElement");
    v.setf("$xml", Value::native(x));
    v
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
    t.setf("$cols", Value::list(cols.into_iter().map(|(n, ty)| Value::managed("System.Data.DataColumn").with("ColumnName", Value::str(n)).with("DataType", Value::str(ty))).collect()));
    t.setf("$rows", Value::list(vec![]));
    t
}

pub fn columns_of(v: &Value) -> Vec<(String, String)> {
    let c = if v.f("$cols").is_null() { v.get("Table").f("$cols") } else { v.f("$cols") };
    c.items().iter().map(|c| (c.gs("ColumnName"), c.gs("DataType"))).collect()
}

/// DataSet.ReadXml: a table for every kind of element below the root, a column for every attribute and simple child.
fn xml_tables(set: &Value, root: &Arc<Xml>) {
    let tables = set.f("$tables");
    for e in root.elements().filter(|e| !e.name.contains(':')) {
        let mut cells: Vec<(String, String)> = e.attrs.iter().filter(|a| !a.0.starts_with("xml")).map(|a| (a.0.clone(), a.1.clone())).collect();
        cells.extend(e.elements().map(|c| (c.name.clone(), c.value())));
        if cells.is_empty() { cells.push((format!("{}_Text", e.name), e.value())); }
        let t = tables.items().into_iter().find(|t| t.gs("TableName") == e.name).unwrap_or_else(|| { let t = new_table(&e.name, vec![]); tables.edit_items(|l| l.push(t.clone())); t });
        for (n, _) in &cells {
            if columns_of(&t).iter().any(|c| c.0 == *n) { continue; }
            t.f("$cols").edit_items(|l| l.push(Value::managed("System.Data.DataColumn").with("ColumnName", Value::str(n.as_str())).with("DataType", Value::str("System.String"))));
            for r in t.f("$rows").items() { r.f("$vals").edit_items(|v| v.push(Value::Null)); }
        }
        let row = columns_of(&t).iter().map(|c| cells.iter().find(|x| x.0 == c.0).map(|x| Value::str(x.1.as_str())).unwrap_or(Value::Null)).collect();
        add_row(&t, row);
    }
}

/// The values of a column that has to be unique.
fn unique_values(t: &Value, column: &Value) -> Result<std::collections::HashSet<String>, String> {
    let mut seen = std::collections::HashSet::new();
    for r in t.f("$rows").items() {
        let v = row_get(&r, &column.get("ColumnName")).unwrap_or(Value::Null);
        if !v.is_null() && !seen.insert(v.to_display_string()) { return throw("System.ArgumentException", "These columns don't currently have unique values."); }
    }
    Ok(seen)
}

/// A row knows its table without keeping it alive.
fn row_of(t: &Value) -> Value {
    let row = Value::managed("System.Data.DataRow");
    if let Value::Obj(o) = t { row.setf("$table", Value::native(Arc::new(ObjRef::downgrade(o)))); }
    row
}

pub fn add_row(t: &Value, vals: Vec<Value>) -> Value {
    let row = row_of(t);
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
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| regex::Regex::new(r"'(?:[^']|'')*'|\[[^\]]+\]|<>|<=|>=|[=<>()]|[\w.\-%]+").unwrap());
        re.find_iter(e).map(|m| m.as_str().to_string()).collect()
    }
    fn operand(row: &Value, t: &str) -> Value {
        if let Some(s) = t.strip_prefix('\'') { return Value::str(s[..s.len() - 1].replace("''", "'")); }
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
        let legacy = Value::obj(ObjData::DataTable { columns: vec![], rows: Default::default() });
        tri!(crate::sqlite_shim::dispatch_sqlite(class, name, vec![this.clone(), legacy.clone()])?);
        let Value::Obj(o) = legacy else { return None };
        let filled = std::mem::replace(&mut *o.lock().unwrap(), ObjData::Rng);
        if let ObjData::DataTable { columns, rows } = &filled {
            let t = a(1);
            let target = if t.ftype() == "System.Data.DataSet" { let n = new_table("Table", vec![]); t.f("$tables").edit_items(|x| x.push(n.clone())); n } else { t };
            let types: Vec<String> = (0..columns.len()).map(|i| rows.iter().map(|r| &r[i]).find(|v| !v.is_null()).map(|v| vm.type_name(v).to_string()).unwrap_or("System.String".into())).collect();
            target.setf("$cols", new_table("", columns.iter().cloned().zip(types).collect()).f("$cols"));
            for r in rows.iter() { add_row(&target, r.clone()); }
            return some(rows.len());
        }
    }
    match class {
        "System.Data.DataTable" => match name {
            ".ctor" => { let t = new_table(&s(1), vec![]); some(t) }
            "get_Columns" | "get_Rows" => { let c = Value::managed(if name == "get_Rows" { "System.Data.DataRowCollection" } else { "System.Data.DataColumnCollection" }); c.set("Table", this.clone()); c.setf("$items", this.f(if name == "get_Rows" { "$rows" } else { "$cols" })); some(c) }
            "NewRow" => { let n = columns_of(&this).len(); let r = row_of(&this); r.setf("$cols", this.f("$cols")); r.setf("$vals", Value::list(vec![Value::Null; n])); some(r) }
            "get_DefaultView" => { let v = Value::managed("System.Data.DataView").with("Table", this); refresh_view(&v); some(v) }
            "Select" => { let mut rows: Vec<Value> = this.f("$rows").items().into_iter().filter(|r| args.len() < 2 || s(1).is_empty() || row_filter(r, &s(1))).collect(); sort_rows(&mut rows, &s(2)); some(Value::array("System.Data.DataRow", rows)) }
            "Compute" => {
                let e = s(1);
                let (f, col) = e.split_once('(').map(|(f, c)| (f.trim().to_uppercase(), c.trim_end_matches(')').trim().to_string()))?;
                let vals: Vec<Value> = this.f("$rows").items().iter().filter(|r| s(2).is_empty() || row_filter(r, &s(2))).filter_map(|r| row_get(r, &Value::str(col.clone()))).filter(|v| !v.is_null()).collect();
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
            "AcceptChanges" | "Dispose" | "set_Locale" | "set_CaseSensitive" | "BeginLoadData" | "EndLoadData" => VOID,
            "get_Constraints" => { if this.f("$constraints").is_null() { this.setf("$constraints", Value::list(vec![])); } let c = Value::managed("System.Data.ConstraintCollection").with("Table", this.clone()); c.setf("$items", this.f("$constraints")); some(c) }
            "Load" => {
                let r = a(1);
                let n = tri!(vm.call_method(&r, "get_FieldCount", vec![])).as_i32();
                if columns_of(&this).is_empty() {
                    let mut cols = Vec::new();
                    for i in 0..n { let (c, t) = (tri!(vm.call_method(&r, "GetName", vec![Value::I4(i)])), tri!(vm.call_method(&r, "GetFieldType", vec![Value::I4(i)]))); cols.push((c.to_display_string(), t.to_display_string())); }
                    this.setf("$cols", new_table("", cols).f("$cols"));
                }
                while tri!(vm.call_method(&r, "Read", vec![])).as_bool() {
                    let mut vals = Vec::new();
                    for i in 0..n { vals.push(tri!(vm.call_method(&r, "GetValue", vec![Value::I4(i)]))); }
                    add_row(&this, vals);
                }
                // Callers load one result after the other until the reader is closed.
                if !tri!(vm.call_method(&r, "NextResult", vec![])).as_bool() { tri!(vm.call_method(&r, "Close", vec![])); }
                VOID
            }
            "Copy" | "Clone" => {
                let t = new_table(&this.gs("TableName"), columns_of(&this));
                if name == "Copy" { for r in this.f("$rows").items() { add_row(&t, r.f("$vals").items()); } }
                some(t)
            }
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
            "get_List" | "get_InnerList" => some(this.f("$items")),
        "get_Count" => some(this.items().len()),
            "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: this.items(), index: -1 })),
            _ => None,
        },
        "System.Data.InternalDataCollectionBase" if this.is_managed() => match name { "get_Count" => some(this.items().len()), "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: this.items(), index: -1 })), _ => None },
        "System.Data.DataRow" | "System.Data.DataRowView" if this.is_managed() => {
            let row = if this.has("Row") { this.get("Row") } else { this.clone() };
            let key = if args.get(1).map(|v| v.is_managed()).unwrap_or(false) { Value::str(args[1].gs("ColumnName")) } else { a(1) };
            match name {
                "get_Item" => match row_get(&row, &key) { Some(v) => some(v), None => Some(throw("System.ArgumentException", format!("Column '{}' does not belong to table .", key.to_display_string()))) },
                "set_Item" => { let i = match &key { Value::I4(i) => *i as usize, k => columns_of(&row).iter().position(|c| c.0.eq_ignore_ascii_case(&k.to_display_string()))? }; row.f("$vals").edit_items(|v| v[i] = a(2)); VOID }
                "get_ItemArray" => some(Value::array("System.Object", row.f("$vals").items())),
                "get_Table" => some(row.f("$table").as_native::<ObjWeak>().and_then(|w| w.upgrade()).map(Value::Obj).unwrap_or(Value::Null)),
                "GetChildRows" => {
                    let n = if args[1].is_str() { s(1) } else { args[1].gs("RelationName") };
                    let mut out = Vec::new();
                    for (i, c) in row.f("$cols").items().iter().enumerate() {
                        for r in c.f("$relations").items().into_iter().filter(|r| r.gs("RelationName") == n) {
                            let mine = row.f("$vals").items().get(i).cloned().unwrap_or(Value::Null);
                            // The child rows by value, made again when their number has changed.
                            let rows = r.get("ChildTable").f("$rows");
                            let count = rows.items().len() as i32;
                            if r.f("$index").is_null() || r.f("$count").as_i32() != count {
                                let index = Value::new_map(false);
                                let key = r.get("ChildColumn").get("ColumnName");
                                for x in rows.items() { let v = row_get(&x, &key).unwrap_or(Value::Null); if v.is_null() { continue; } match index.map(|m| m.get(&v)).flatten() { Some(l) => { l.edit_items(|l| l.push(x)); } None => { index.map(|m| m.set(v, Value::list(vec![x]))); } } }
                                r.setf("$index", index);
                                r.setf("$count", Value::I4(count));
                            }
                            if let Some(l) = r.f("$index").map(|m| m.get(&mine)).flatten() { out.extend(l.items()); }
                        }
                    }
                    some(Value::array("System.Data.DataRow", out))
                }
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
        "System.Data.DataSet" => match name { ".ctor" => { let d = Value::managed(class); d.setf("$tables", Value::list(vec![])); some(d) } "get_Tables" => some(this.f("$tables")),
            "ReadXml" => { let root = tri!(crate::dom::root_of(vm, &args[1])); xml_tables(&this, &root); some(Value::Enum("System.Data.XmlReadMode".into(), 0)) }
            "set_Locale" | "Dispose" | "AcceptChanges" | "set_EnforceConstraints" => VOID,
            "get_Relations" => { let c = Value::managed("System.Data.DataRelationCollection"); if this.f("$relations").is_null() { this.setf("$relations", Value::list(vec![])); } c.setf("$items", this.f("$relations")); c.setf("$tables", this.f("$tables")); some(c) }
            _ => None },
        // (name, parent column, child column). The parent column knows its relations, so that a row finds its children.
        "System.Data.DataRelationCollection" => match name {
            "Add" if args.len() >= 4 => {
                let (parent, child) = (a(2), a(3));
                let table_of = |c: &Value| this.f("$tables").items().into_iter().find(|t| t.f("$cols").items().iter().any(|x| x.same(c))).unwrap_or(Value::Null);
                let (pt, ct) = (table_of(&parent), table_of(&child));
                let known = tri!(unique_values(&pt, &parent));
                if ct.f("$rows").items().iter().any(|r| row_get(r, &child.get("ColumnName")).map(|v| !v.is_null() && !known.contains(&v.to_display_string())).unwrap_or(false)) { return Some(throw("System.ArgumentException", "This constraint cannot be enabled as not all values have corresponding parent values.")); }
                let r = Value::managed("System.Data.DataRelation").with("RelationName", a(1)).with("ChildTable", ct).with("ChildColumn", child);
                if parent.f("$relations").is_null() { parent.setf("$relations", Value::list(vec![])); }
                parent.f("$relations").edit_items(|l| l.push(r.clone()));
                this.edit_items(|l| l.push(r.clone()));
                some(r)
            }
            "Remove" => {
                let n = if args[1].is_str() { s(1) } else { args[1].gs("RelationName") };
                for t in this.f("$tables").items() { for c in t.f("$cols").items() { c.f("$relations").edit_items(|l| l.retain(|r| r.gs("RelationName") != n)); } }
                this.edit_items(|l| l.retain(|r| r.gs("RelationName") != n));
                VOID
            }
            "Clear" => { for t in this.f("$tables").items() { for c in t.f("$cols").items() { c.f("$relations").edit_items(|l| l.clear()); } } this.edit_items(|l| l.clear()); VOID }
            "Contains" => some(this.items().iter().any(|r| r.gs("RelationName") == s(1))),
            "get_Item" => some(this.items().into_iter().enumerate().find(|(i, r)| match &args[1] { Value::I4(n) => *n as usize == *i, _ => r.gs("RelationName") == s(1) }).map(|x| x.1).unwrap_or(Value::Null)),
            _ => None,
        },
        "System.Data.UniqueConstraint" if name == ".ctor" => { let named = args[1].is_str(); some(Value::managed(class).with("ConstraintName", if named { a(1) } else { Value::str("Constraint1") }).with("Column", if named { a(2) } else { a(1) })) }
        "System.Data.ConstraintCollection" => match name {
            "Add" => { if args[1].ftype() == "System.Data.UniqueConstraint" { tri!(unique_values(&this.get("Table"), &args[1].get("Column"))); } this.edit_items(|l| l.push(a(1))); VOID }
            "Remove" => { let n = if args[1].is_str() { s(1) } else { args[1].gs("ConstraintName") }; this.edit_items(|l| l.retain(|c| c.gs("ConstraintName") != n)); VOID }
            "Clear" => { this.edit_items(|l| l.clear()); VOID }
            _ => None,
        },
        "System.Data.DataTableCollection" => match name { "get_Item" => some(match &args[1] { Value::I4(i) => this.items().get(*i as usize).cloned(), k => this.items().into_iter().find(|t| t.gs("TableName") == k.to_display_string()) }.unwrap_or(Value::Null)), "Add" => { this.edit_items(|i| i.push(a(1))); VOID } "get_Count" => some(this.items().len()), _ => None },
        "System.Data.DataTableExtensions" | "System.Data.DataRowExtensions" => match name { "AsEnumerable" => some(Value::list(this.f("$rows").items())), "Field" => some(row_get(&this, &args[1]).unwrap_or(Value::Null)), _ => None },
        _ => None,
    }
}