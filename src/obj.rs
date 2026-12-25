//! Property access on framework objects. A framework property `Name` lives in the field `$Name`, so it can
//! never collide with a field that the application declares.
use crate::value::{ObjData, OrdMap, Value};
use crate::webforms::types;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Coverage mode records which framework properties the runtime reads and which ones markup sets, so that a
/// property nobody implements is reported instead of being ignored silently.
pub static WATCH: AtomicBool = AtomicBool::new(false);
pub static READS: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());
pub static SETS: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

impl Value {
    pub fn note(&self, name: &str, set: &Mutex<BTreeSet<(String, String)>>) {
        if WATCH.load(Ordering::Relaxed) {
            set.lock().unwrap().insert((self.ftype(), name.to_string()));
        }
    }

    /// Raw field read.
    pub fn f(&self, key: &str) -> Value {
        self.f_opt(key).unwrap_or(Value::Null)
    }

    pub fn f_opt(&self, key: &str) -> Option<Value> {
        match self {
            Value::Obj(o) => match &*o.lock().unwrap() {
                ObjData::Managed { fields, .. } => fields.get(key).cloned(),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn setf(&self, key: &str, v: Value) {
        if let Value::Obj(o) = self {
            if let ObjData::Managed { fields, .. } = &mut *o.lock().unwrap() {
                fields.insert(key.into(), v);
            }
        }
    }

    /// The framework class behind an object, also for classes that the application derives from it.
    pub fn ftype(&self) -> String {
        match self {
            Value::Obj(o) => match &*o.lock().unwrap() {
                ObjData::Managed { type_name, fields } => match fields.get("$type") {
                    Some(Value::Str(s)) => s.clone(),
                    _ => type_name.clone(),
                },
                _ => String::new(),
            },
            _ => String::new(),
        }
    }

    pub fn is_managed(&self) -> bool {
        matches!(self, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Managed { .. }))
    }

    pub fn get(&self, name: &str) -> Value {
        self.note(name, &READS);
        let key = format!("${}", name);
        self.f_opt(&key).unwrap_or_else(|| types::default_value(&self.ftype(), name))
    }

    pub fn has(&self, name: &str) -> bool {
        self.note(name, &READS);
        self.f_opt(&format!("${}", name)).is_some()
    }

    pub fn set(&self, name: &str, v: Value) {
        self.setf(&format!("${}", name), v);
    }

    pub fn with(self, name: &str, v: Value) -> Value {
        self.set(name, v);
        self
    }

    pub fn gs(&self, name: &str) -> String {
        self.get(name).to_display_string()
    }

    pub fn gb(&self, name: &str) -> bool {
        self.get(name).as_bool()
    }

    pub fn gi(&self, name: &str) -> i32 {
        self.get(name).as_i32()
    }

    pub fn is_a(&self, ty: &str) -> bool {
        types::is_a(&self.ftype(), ty)
    }

    pub fn same(&self, other: &Value) -> bool {
        matches!((self, other), (Value::Obj(a), Value::Obj(b)) if std::sync::Arc::ptr_eq(a, b))
    }

    /// Items of a list or array, or of a framework collection (which keeps them in `$items`).
    pub fn items(&self) -> Vec<Value> {
        if let Value::Obj(o) = self {
            let inner = match &*o.lock().unwrap() {
                ObjData::List(i) | ObjData::Array { items: i, .. } | ObjData::Tuple(i) => return i.clone(),
                ObjData::Managed { fields, .. } => fields.get("$items").cloned(),
                _ => None,
            };
            if let Some(v) = inner {
                return v.items();
            }
        }
        Vec::new()
    }

    pub fn edit_items<R>(&self, f: impl FnOnce(&mut Vec<Value>) -> R) -> Option<R> {
        if let Value::Obj(o) = self {
            let inner = match &mut *o.lock().unwrap() {
                ObjData::List(i) | ObjData::Array { items: i, .. } => return Some(f(i)),
                ObjData::Managed { fields, .. } => Some(fields.entry("$items".into()).or_insert_with(|| Value::list(Vec::new())).clone()),
                _ => None,
            };
            return inner?.edit_items(f);
        }
        None
    }

    pub fn map<R>(&self, f: impl FnOnce(&mut OrdMap) -> R) -> Option<R> {
        if let Value::Obj(o) = self {
            let inner = match &mut *o.lock().unwrap() {
                ObjData::Map(m) => return Some(f(m)),
                ObjData::Managed { fields, .. } => fields.get("$map").cloned(),
                _ => None,
            };
            return inner?.map(f);
        }
        None
    }

    pub fn new_map(ignore_case: bool) -> Value {
        Value::obj(ObjData::Map(OrdMap { ignore_case, ..Default::default() }))
    }

    pub fn as_native<T: 'static + Send + Sync>(&self) -> Option<std::sync::Arc<T>> {
        match self {
            Value::Obj(o) => match &*o.lock().unwrap() {
                ObjData::Native(n) => n.0.clone().downcast::<T>().ok(),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn ticks(&self) -> Option<i64> {
        match self {
            Value::Obj(o) => match &*o.lock().unwrap() {
                ObjData::DateTime(t) | ObjData::TimeSpan(t) => Some(*t),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn date(t: i64) -> Value {
        Value::obj(ObjData::DateTime(t))
    }

    pub fn is_str(&self) -> bool {
        matches!(self, Value::Str(_))
    }

    pub fn array(elem: &str, items: Vec<Value>) -> Value {
        Value::obj(ObjData::Array { elem_type: elem.into(), items })
    }
}

/// NameValueCollection as used by QueryString, Form and AppSettings.
pub fn name_values(pairs: impl IntoIterator<Item = (String, String)>) -> Value {
    let map = Value::new_map(true);
    for (k, v) in pairs {
        nv_add(&map, &k, &v);
    }
    let nv = Value::managed("System.Collections.Specialized.NameValueCollection");
    nv.setf("$map", map);
    nv
}

pub fn nv_add(nv: &Value, k: &str, v: &str) {
    nv.map(|m| match m.get(&Value::str(k)) {
        Some(list) => {
            list.edit_items(|i| i.push(Value::str(v)));
        }
        None => m.set(Value::str(k), Value::list(vec![Value::str(v)])),
    });
}

pub fn nv_get(nv: &Value, k: &str) -> Option<String> {
    let list = nv.map(|m| m.get(&Value::str(k)))??;
    Some(list.items().iter().map(|v| v.to_display_string()).collect::<Vec<_>>().join(","))
}