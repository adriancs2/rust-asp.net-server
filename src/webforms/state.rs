//! Serializes object graphs for __VIEWSTATE and signs them with an HMAC.
use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde_json::{json, Value as J};
use sha2::Sha256;
use std::sync::OnceLock;

use crate::decimal::Decimal;
use crate::value::{ObjData, OrdMap, Value};

fn key() -> &'static [u8; 32] {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    KEY.get_or_init(rand::random)
}

pub fn to_json(v: &Value) -> J {
    match v {
        Value::Null | Value::Ref(_) => J::Null,
        Value::Zero(_) => to_json(&v.unzero()),
        Value::Bool(b) => json!(b),
        Value::I4(n) => json!(n),
        Value::Str(s) => json!(s),
        Value::I8(n) => json!({"l": n.to_string()}),
        Value::R8(f) => json!({"d": f.to_bits().to_string()}),
        Value::Char(c) => json!({"c": c}),
        Value::Dec(d) => json!({"m": d.to_string()}),
        Value::Enum(t, n) => json!({"e": t.to_string(), "v": n}),
        Value::Obj(o) => match &*o.lock().unwrap() {
            ObjData::DateTime(t) => json!({"D": t.to_string()}),
            ObjData::TimeSpan(t) => json!({"S": t.to_string()}),
            ObjData::List(i) => json!({"L": i.iter().map(to_json).collect::<Vec<_>>()}),
            ObjData::Array { elem_type, items } => json!({"A": elem_type, "v": items.iter().map(to_json).collect::<Vec<_>>()}),
            ObjData::Map(m) => json!({"M": m.pairs().iter().map(|(k, v)| json!([to_json(k), to_json(v)])).collect::<Vec<_>>(), "f": m.ignore_case as u8 | (m.is_set as u8) << 1 | (m.untyped as u8) << 2 | (m.sorted as u8) << 3}),
            ObjData::Managed { type_name, fields } => {
                let mut f: Vec<(&String, J)> = fields.iter().filter(|(k, _)| !k.starts_with("$$") && !(matches!(k.as_str(), "$Attributes" | "$Selected") && type_name.ends_with(".ListItem"))).map(|(k, v)| (k, to_json(v))).filter(|(_, v)| !v.is_null()).collect();
                f.sort_by(|a, b| a.0.cmp(b.0));
                json!({"O": type_name, "F": f.into_iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()})
            }
            _ => J::Null,
        },
    }
}

pub fn from_json(j: &J) -> Value {
    let list = |a: &J| a.as_array().map(|a| a.iter().map(from_json).collect::<Vec<_>>()).unwrap_or_default();
    let num = |a: &J| a.as_str().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    match j {
        J::Null | J::Array(_) => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => Value::I4(n.as_i64().unwrap_or(0) as i32),
        J::String(s) => Value::str(s.as_str()),
        J::Object(o) => {
            let Some((tag, v)) = o.iter().find(|(k, _)| !matches!(k.as_str(), "v" | "f" | "F")) else { return Value::Null };
            match tag.as_str() {
                "l" => Value::I8(num(v)),
                "d" => Value::R8(f64::from_bits(v.as_str().and_then(|s| s.parse().ok()).unwrap_or(0))),
                "c" => Value::Char(v.as_u64().unwrap_or(0) as u16),
                "m" => Value::Dec(v.as_str().and_then(Decimal::parse).unwrap_or(Decimal::new(0, 0))),
                "e" => Value::Enum(v.as_str().unwrap_or("").into(), o["v"].as_i64().unwrap_or(0)),
                "D" => Value::date(num(v)),
                "S" => Value::obj(ObjData::TimeSpan(num(v))),
                "L" => Value::list(list(v)),
                "A" => Value::array(v.as_str().unwrap_or(""), list(&o["v"])),
                "M" => {
                    let f = o["f"].as_u64().unwrap_or(0);
                    let mut m = OrdMap { ignore_case: f & 1 != 0, is_set: f & 2 != 0, untyped: f & 4 != 0, sorted: f & 8 != 0, ..Default::default() };
                    for p in v.as_array().into_iter().flatten() {
                        m.set(from_json(&p[0]), from_json(&p[1]));
                    }
                    Value::obj(ObjData::Map(m))
                }
                "O" => {
                    let r = Value::managed(v.as_str().unwrap_or(""));
                    for p in o["F"].as_array().into_iter().flatten() {
                        r.setf(p[0].as_str().unwrap_or(""), from_json(&p[1]));
                    }
                    r
                }
                _ => Value::Null,
            }
        }
    }
}

pub fn seal(v: &Value) -> String {
    let body = to_json(v).to_string().into_bytes();
    let mut mac = Hmac::<Sha256>::new_from_slice(key()).unwrap();
    mac.update(&body);
    let mut out = mac.finalize().into_bytes().to_vec();
    out.extend(body);
    base64::engine::general_purpose::STANDARD.encode(out)
}

pub fn open(s: &str) -> Option<Value> {
    let raw = base64::engine::general_purpose::STANDARD.decode(s.trim()).ok()?;
    if raw.len() < 32 {
        return None;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(key()).unwrap();
    mac.update(&raw[32..]);
    mac.verify_slice(&raw[..32]).ok()?;
    serde_json::from_slice(&raw[32..]).ok().map(|j: J| from_json(&j))
}