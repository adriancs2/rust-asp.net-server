#![allow(dead_code)]
use serde_json::{Map as JsonMap, Value as JsonValue};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::datetime::{format_ticks_iso, parse_iso_to_ticks};

#[derive(Debug, Clone, Copy)]
pub enum NameValueKind {
    Headers,
    Form,
    QueryString,
}

#[derive(Debug, Clone)]
pub enum RefTarget {
    Local(usize, usize), // call depth, index
    Arg(usize, usize),
    StaticField(String, String),
    InstanceField(Arc<Mutex<ObjData>>, String),
    ArrayElem(Arc<Mutex<ObjData>>, usize),
}

#[derive(Debug, Clone, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    I4(i32),
    I8(i64),
    R8(f64),
    Str(String),
    Char(u16),
    Dec(crate::decimal::Decimal),
    Enum(Arc<str>, i64), // boxed enum: type name and value
    /// A boxed zero (0, false, '\0'). It is a non-null reference, so it must not look like null to the VM.
    Zero(&'static str),
    Obj(Arc<Mutex<ObjData>>),
    Ref(RefTarget),
}

/// Insertion-ordered dictionary with typed keys (Dictionary, Hashtable, OrderedDictionary, HashSet).
#[derive(Debug, Default, Clone)]
pub struct OrdMap {
    pub index: HashMap<String, usize>,
    pub entries: Vec<Option<(Value, Value)>>,
    pub ignore_case: bool,
    pub sorted: bool,
    pub is_set: bool,
    pub untyped: bool, // Hashtable: enumerates DictionaryEntry
}

impl OrdMap {
    fn key(&self, k: &Value) -> String {
        let s = match k {
            Value::Str(s) if self.ignore_case => format!("s{}", s.to_lowercase()),
            Value::Str(s) => format!("s{}", s),
            Value::Obj(o) => match &*o.lock().unwrap() {
                ObjData::DateTime(t) | ObjData::TimeSpan(t) => format!("t{}", t),
                _ => format!("o{:p}", Arc::as_ptr(o)),
            },
            Value::Dec(d) => format!("n{}", d.to_f64()),
            Value::R8(f) => format!("n{}", f),
            other => format!("n{}", other.as_i64()),
        };
        s
    }
    pub fn get(&self, k: &Value) -> Option<Value> {
        self.index.get(&self.key(k)).and_then(|i| self.entries[*i].as_ref()).map(|e| e.1.clone())
    }
    pub fn set(&mut self, k: Value, v: Value) {
        let key = self.key(&k);
        if let Some(&i) = self.index.get(&key) {
            if let Some(e) = self.entries[i].as_mut() {
                e.1 = v;
            }
        } else {
            self.index.insert(key, self.entries.len());
            self.entries.push(Some((k, v)));
        }
    }
    pub fn remove(&mut self, k: &Value) -> Option<Value> {
        let i = self.index.remove(&self.key(k))?;
        self.entries[i].take().map(|e| e.1)
    }
    pub fn clear(&mut self) {
        self.index.clear();
        self.entries.clear();
    }
    pub fn len(&self) -> usize {
        self.index.len()
    }
    pub fn pairs(&self) -> Vec<(Value, Value)> {
        let mut v: Vec<(Value, Value)> = self.entries.iter().flatten().cloned().collect();
        if self.sorted {
            v.sort_by(|a, b| a.0.compare(&b.0));
        }
        v
    }
}

/// A Rust value carried through managed code (parsed templates, compiled regular expressions).
#[derive(Clone)]
pub struct Native(pub Arc<dyn std::any::Any + Send + Sync>);

impl std::fmt::Debug for Native {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Native")
    }
}

/// State of an HtmlTextWriter or StringWriter.
#[derive(Debug, Default)]
pub struct WriterData {
    pub buf: String,
    pub attrs: Vec<(String, String)>,
    pub styles: Vec<(String, String)>,
    pub stack: Vec<String>,
}

#[derive(Debug)]
pub enum ObjData {
    Map(OrdMap),
    Multicast(Vec<Value>),
    Native(Native),
    Writer(WriterData),
    Managed {
        type_name: String,
        fields: HashMap<String, Value>,
    },
    Array {
        elem_type: String,
        items: Vec<Value>,
    },
    StringBuilder(String),
    List(Vec<Value>),
    Dict(HashMap<String, Value>),
    DateTime(i64), // .NET ticks
    TimeSpan(i64), // .NET ticks
    Json(JsonValue),
    HttpContextMarker,
    HttpRequestMarker,
    HttpResponseMarker,
    HttpItemsMarker,
    HttpCookieCollectionMarker { is_response: bool },
    HttpApplicationMarker,
    NameValueMarker(NameValueKind),
    HttpCacheMarker,
    FileInfo { path: String, is_dir: bool },
    Tuple(Vec<Value>),
    Delegate {
        asm_id: usize,
        method_token: u32,
        target: Box<Value>,
    },
    HttpCookie {
        name: String,
        value: String,
        path: String,
        http_only: bool,
        secure: bool,
        same_site: i32,
        expires_ticks: Option<i64>,
    },
    Uri(String),
    Encoding(String),
    Rng,
    Sha256,
    Pbkdf2 {
        password: Vec<u8>,
        salt: Vec<u8>,
        iterations: u32,
    },
    Enumerator {
        items: Vec<Value>,
        index: isize,
    },
    Exception {
        type_name: String,
        message: String,
    },
    SqliteConn {
        conn_str: String,
        conn: Option<rusqlite::Connection>,
    },
    SqliteCmd {
        conn: Arc<Mutex<ObjData>>,
        sql: String,
        params: Vec<(String, Value)>,
    },
    SqliteParamList {
        cmd: Arc<Mutex<ObjData>>,
    },
    SqliteReader {
        columns: Vec<String>,
        rows: Vec<Vec<Value>>,
        index: isize,
    },
    SqliteAdapter {
        cmd: Arc<Mutex<ObjData>>,
    },
    DataTable {
        columns: Vec<String>,
        rows: Vec<Vec<Value>>,
    },
    DataRow {
        columns: Vec<String>,
        values: Vec<Value>,
    },
}

impl Value {
    pub fn obj(data: ObjData) -> Self {
        Value::Obj(Arc::new(Mutex::new(data)))
    }

    /// Boxed form: zeros become distinguishable from null.
    pub fn zero(self) -> Self {
        match self {
            Value::I4(0) => Value::Zero("System.Int32"),
            Value::Bool(false) => Value::Zero("System.Boolean"),
            Value::I8(0) => Value::Zero("System.Int64"),
            Value::Char(0) => Value::Zero("System.Char"),
            v => v,
        }
    }

    pub fn unzero(&self) -> Self {
        match self {
            Value::Zero("System.Boolean") => Value::Bool(false),
            Value::Zero("System.Int64") => Value::I8(0),
            Value::Zero("System.Char") => Value::Char(0),
            Value::Zero(_) => Value::I4(0),
            v => v.clone(),
        }
    }

    pub fn str(s: impl Into<String>) -> Self {
        Value::Str(s.into())
    }

    pub fn list(items: Vec<Value>) -> Self {
        Value::obj(ObjData::List(items))
    }

    pub fn managed(type_name: &str) -> Self {
        Value::obj(ObjData::Managed { type_name: type_name.into(), fields: HashMap::new() })
    }

    pub fn native(v: Arc<dyn std::any::Any + Send + Sync>) -> Self {
        Value::obj(ObjData::Native(Native(v)))
    }

    /// Comparer<T>.Default for primitives, strings and dates.
    pub fn compare(&self, other: &Value) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        match (self, other) {
            (Value::Null, Value::Null) => Equal,
            (Value::Null, _) => Less,
            (_, Value::Null) => Greater,
            (Value::Str(a), Value::Str(b)) => compare_text(a, b),
            (Value::Dec(a), Value::Dec(b)) => a.cmp(*b),
            (Value::Obj(a), Value::Obj(b)) if !Arc::ptr_eq(a, b) => {
                let ticks = |o: &Arc<Mutex<ObjData>>| match &*o.lock().unwrap() {
                    ObjData::DateTime(t) | ObjData::TimeSpan(t) => Some(*t),
                    _ => None,
                };
                ticks(a).cmp(&ticks(b))
            }
            (Value::Obj(_), _) | (_, Value::Obj(_)) => Equal,
            (a, b) if matches!(a, Value::R8(_) | Value::Dec(_)) || matches!(b, Value::R8(_) | Value::Dec(_)) => {
                a.as_f64().partial_cmp(&b.as_f64()).unwrap_or(Equal)
            }
            (a, b) => a.as_i64().cmp(&b.as_i64()),
        }
    }

    /// Object.Equals semantics: values by value, references by identity.
    pub fn equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Null, _) | (_, Value::Null) => false,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Str(_), _) | (_, Value::Str(_)) => false,
            (Value::Obj(a), Value::Obj(b)) => Arc::ptr_eq(a, b) || (self.is_ticks() && other.is_ticks() && self.compare(other).is_eq()),
            (Value::Obj(_), _) | (_, Value::Obj(_)) => false,
            _ => self.compare(other).is_eq(),
        }
    }

    fn is_ticks(&self) -> bool {
        matches!(self, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::DateTime(_) | ObjData::TimeSpan(_)))
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    pub fn as_i32(&self) -> i32 {
        match self {
            Value::Bool(b) => if *b { 1 } else { 0 },
            Value::I4(v) => *v,
            Value::I8(v) => *v as i32,
            Value::R8(v) => *v as i32,
            Value::Char(c) => *c as i32,
            Value::Enum(_, v) => *v as i32,
            Value::Dec(d) => d.trunc() as i32,
            Value::Zero(_) => 0,
            Value::Null => 0,
            _ => 1,
        }
    }

    pub fn as_i64(&self) -> i64 {
        match self {
            Value::Bool(b) => if *b { 1 } else { 0 },
            Value::I4(v) => *v as i64,
            Value::I8(v) => *v,
            Value::R8(v) => *v as i64,
            Value::Char(c) => *c as i64,
            Value::Enum(_, v) => *v,
            Value::Dec(d) => d.trunc() as i64,
            Value::Zero(_) => 0,
            Value::Null => 0,
            _ => 1,
        }
    }

    pub fn as_f64(&self) -> f64 {
        match self {
            Value::Bool(b) => if *b { 1.0 } else { 0.0 },
            Value::I4(v) => *v as f64,
            Value::I8(v) => *v as f64,
            Value::R8(v) => *v,
            Value::Dec(d) => d.to_f64(),
            Value::Char(c) => *c as f64,
            _ => 0.0,
        }
    }

    pub fn as_bool(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::I4(0) => false,
            Value::I8(0) => false,
            Value::Char(0) => false,
            Value::Enum(_, 0) | Value::Zero(_) => false,
            _ => true,
        }
    }

    pub fn as_str(&self) -> Option<String> {
        match self {
            Value::Str(s) => Some(s.clone()),
            Value::Null => None,
            Value::Obj(o) => {
                let guard = o.lock().unwrap();
                match &*guard {
                    ObjData::StringBuilder(s) => Some(s.clone()),
                    ObjData::Json(JsonValue::String(s)) => Some(s.clone()),
                    ObjData::Uri(u) => Some(u.clone()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub fn to_display_string(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Bool(b) => if *b { "True".into() } else { "False".into() },
            Value::I4(v) => v.to_string(),
            Value::I8(v) => v.to_string(),
            Value::R8(v) => crate::format::double_to_string(*v),
            Value::Zero(_) => self.unzero().to_display_string(),
            Value::Char(c) => String::from_utf16_lossy(&[*c]),
            Value::Dec(d) => d.to_string(),
            Value::Enum(t, v) => crate::webforms::types::enum_name(t, *v).map(String::from).unwrap_or_else(|| v.to_string()),
            Value::Str(s) => s.clone(),
            Value::Obj(o) => {
                let guard = o.lock().unwrap();
                match &*guard {
                    ObjData::StringBuilder(s) => s.clone(),
                    ObjData::DateTime(ticks) => format_ticks_iso(*ticks),
                    ObjData::TimeSpan(ticks) => ticks.to_string(),
                    ObjData::Json(j) => match j {
                        JsonValue::String(s) => s.clone(),
                        JsonValue::Null => String::new(),
                        other => other.to_string(),
                    },
                    ObjData::Uri(u) => u.clone(),
                    ObjData::Managed { type_name, .. } => type_name.clone(),
                    ObjData::Exception { message, .. } => message.clone(),
                    _ => String::new(),
                }
            }
            Value::Ref(_) => String::new(),
        }
    }

    pub fn to_json(&self) -> JsonValue {
        match self {
            Value::Null => JsonValue::Null,
            Value::Bool(b) => JsonValue::Bool(*b),
            Value::I4(v) => JsonValue::from(*v),
            Value::I8(v) => JsonValue::from(*v),
            Value::R8(v) => JsonValue::from(*v),
            Value::Zero(_) => self.unzero().to_json(),
            Value::Char(_) => JsonValue::from(self.to_display_string()),
            Value::Dec(d) => JsonValue::from(d.to_f64()),
            Value::Enum(_, v) => JsonValue::from(*v),
            Value::Str(s) => JsonValue::from(s.clone()),
            Value::Obj(o) => {
                let guard = o.lock().unwrap();
                match &*guard {
                    ObjData::Json(j) => j.clone(),
                    ObjData::StringBuilder(s) => JsonValue::from(s.clone()),
                    ObjData::DateTime(ticks) => JsonValue::from(format_ticks_iso(*ticks)),
                    ObjData::List(items) | ObjData::Array { items, .. } => {
                        JsonValue::Array(items.iter().map(|v| v.to_json()).collect())
                    }
                    ObjData::Map(map) => {
                        let mut m = JsonMap::new();
                        for (k, v) in map.pairs() {
                            m.insert(k.to_display_string(), v.to_json());
                        }
                        JsonValue::Object(m)
                    }
                    ObjData::Dict(map) => {
                        let mut m = JsonMap::new();
                        for (k, v) in map {
                            m.insert(k.clone(), v.to_json());
                        }
                        JsonValue::Object(m)
                    }
                    ObjData::Managed { fields, .. } => {
                        let mut m = JsonMap::new();
                        // Runtime bookkeeping fields start with '$'.
                        for (k, v) in fields.iter().filter(|(k, _)| !k.starts_with('$')) {
                            let prop = if let Some(stripped) = k
                                .strip_prefix('<')
                                .and_then(|s| s.strip_suffix(">k__BackingField"))
                            {
                                stripped.to_string()
                            } else if let Some(stripped) = k
                                .strip_prefix('<')
                                .and_then(|s| s.strip_suffix(">i__Field"))
                            {
                                stripped.to_string()
                            } else {
                                k.clone()
                            };
                            let jv = if matches!(
                                prop.as_str(),
                                "success" | "CanEdit" | "IsRecycle" | "IsDir" | "IsText" | "IsImage" | "IsZip"
                                | "DevAutoLogin" | "Done" | "Cancelled" | "SiteRootLocked" | "IsLocal"
                                | "CanApi" | "CanWrite" | "HasKey" | "IsSelf" | "CanDelete" | "Expired"
                            ) {
                                JsonValue::Bool(v.as_bool())
                            } else {
                                v.to_json()
                            };
                            m.insert(prop, jv);
                        }
                        JsonValue::Object(m)
                    }
                    _ => JsonValue::Null,
                }
            }
            Value::Ref(_) => JsonValue::Null,
        }
    }
}

pub fn json_to_managed_object(type_name: &str, json: &JsonValue) -> Value {
    match json {
        JsonValue::Null => Value::Null,
        JsonValue::Bool(b) => Value::I4(if *b { 1 } else { 0 }),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::I4(i as i32)
            } else if let Some(f) = n.as_f64() {
                Value::R8(f)
            } else {
                Value::I4(0)
            }
        }
        JsonValue::String(s) => Value::Str(s.clone()),
        JsonValue::Array(arr) => {
            let items: Vec<Value> = arr
                .iter()
                .map(|el| json_to_managed_object("System.Object", el))
                .collect();
            Value::obj(ObjData::List(items))
        }
        JsonValue::Object(map) => {
            let mut fields = HashMap::new();
            for (k, v) in map {
                let val = if k == "CreatedUtc" || k == "ExpiresUtc" {
                    let ticks = v.as_str().and_then(parse_iso_to_ticks).unwrap_or(0);
                    Value::obj(ObjData::DateTime(ticks))
                } else if k == "Users" {
                    if let JsonValue::Array(arr) = v {
                        let items: Vec<Value> = arr
                            .iter()
                            .map(|el| json_to_managed_object("HearthFileManager.engine.obUser", el))
                            .collect();
                        Value::obj(ObjData::List(items))
                    } else {
                        Value::obj(ObjData::List(Vec::new()))
                    }
                } else {
                    json_to_managed_object("System.Object", v)
                };
                fields.insert(format!("<{}>k__BackingField", k), val);
            }
            let inferred = if type_name == "System.Object" && map.contains_key("TokenHash") {
                "HearthFileManager.engine.AppSession+StoredSession"
            } else {
                type_name
            };
            Value::obj(ObjData::Managed {
                type_name: inferred.to_string(),
                fields,
            })
        }
    }
}

/// Culture-sensitive order used by String.CompareTo and Sort: letters first, lower case before upper case.
pub fn compare_text(a: &str, b: &str) -> std::cmp::Ordering {
    let fold = |s: &str| s.chars().filter(|c| *c != '-' && *c != '\'').flat_map(|c| c.to_lowercase()).collect::<String>();
    fold(a).cmp(&fold(b)).then_with(|| {
        a.chars().zip(b.chars()).find(|(x, y)| x != y).map(|(x, _)| if x.is_lowercase() { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater }).unwrap_or(a.len().cmp(&b.len()))
    })
}