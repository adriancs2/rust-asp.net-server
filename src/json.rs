//! System.Web.Script.Serialization.JavaScriptSerializer, also when it is called through reflection.
use serde_json::Value as Json;

use crate::bcl::Ret;
use crate::metadata::{generic_args, strip_args};
use crate::value::{ObjData, OrdMap, Value};
use crate::vm::{throw, Vm};

const NAME: &str = "System.Web.Script.Serialization.JavaScriptSerializer";

/// Methods of framework classes that code finds with Type.GetMethods: name, parameter types, generic.
pub fn methods(class: &str) -> &'static [(&'static str, &'static [&'static str], bool)] {
    match class {
        NAME => &[("Serialize", &["System.Object"], false), ("DeserializeObject", &["System.String"], false), ("Deserialize", &["System.String"], true)],
        // (source, key selector), found by name to sort by a property that is known at run time
        "System.Linq.Queryable" => &[("OrderBy", ORDER, true), ("OrderByDescending", ORDER, true), ("ThenBy", ORDER, true), ("ThenByDescending", ORDER, true)],
        _ => &[],
    }
}

const ORDER: &[&str] = &["System.Linq.IQueryable`1", "System.Linq.Expressions.Expression`1"];

pub fn dispatch(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let parse = |t: &str| serde_json::from_str::<Json>(t).or_else(|e| throw("System.ArgumentException", format!("Invalid JSON primitive: {}.", e)));
    match name {
        "DeserializeObject" | "Deserialize" => {
            if args[1].is_null() { return Some(throw("System.ArgumentNullException", "Value cannot be null.\r\nParameter name: input")); }
            let text = args[1].to_display_string();
            let ty = if name == "Deserialize" { args.get(2).map(|t| t.to_display_string()).or_else(|| vm.web.type_args.first().map(|t| t.to_string())).unwrap_or_default() } else { String::new() };
            if text.is_empty() { return Some(Ok(Some(Value::Null))); }
            let j = match parse(&text) { Ok(j) => j, Err(e) => return Some(Err(e)) };
            Some(read(vm, &j, &ty).map(Some))
        }
        "set_MaxJsonLength" | "set_RecursionLimit" => Some(Ok(None)),
        _ => None,
    }
}

/// Builds an object of type `ty` from JSON. An empty type or System.Object gives dictionaries and arrays.
pub fn read(vm: &mut Vm, j: &Json, ty: &str) -> Result<Value, String> {
    let base = strip_args(ty).to_string();
    let targs = generic_args(ty);
    let free = ty.is_empty() || ty == "System.Object";
    if base == "System.Nullable`1" { return if j.is_null() { Ok(Value::Null) } else { read(vm, j, &targs[0]) }; }
    match j {
        Json::Null => Ok(if free { Value::Null } else { vm.default_of(ty) }),
        Json::Array(l) => {
            let el = ty.strip_suffix("[]").map(String::from).or_else(|| targs.first().cloned()).unwrap_or_default();
            let items = l.iter().map(|x| read(vm, x, &el)).collect::<Result<Vec<_>, _>>()?;
            Ok(if free || ty.ends_with("[]") { Value::array(if el.is_empty() { "System.Object" } else { &el }, items) } else { Value::list(items) })
        }
        Json::Object(o) => {
            if free || base.contains("Dictionary") {
                let el = targs.get(1).cloned().unwrap_or_default();
                let mut m = OrdMap::default();
                for (k, v) in o { let v = read(vm, v, &el)?; m.set(Value::str(k.as_str()), v); }
                return Ok(Value::obj(ObjData::Map(Box::new(m))));
            }
            let made = vm.new_object(ty, vec![])?;
            let props = vm.property_names(&base);
            for (k, v) in o {
                if let Some((n, t)) = props.iter().find(|p| p.0.eq_ignore_ascii_case(k)) {
                    let v = read(vm, v, &crate::vm::subst_params(t, &targs, &[]))?;
                    // A property without a setter is skipped, as the serializer does.
                    if vm.resolve_virtual(&base, &format!("set_{}", n), 1, None).is_some() { vm.set_member(&made, n, v)?; }
                }
            }
            Ok(made)
        }
        _ => {
            let v = match j { Json::Bool(b) => Value::Bool(*b), Json::String(s) => Value::str(s.as_str()), Json::Number(n) => n.as_i64().map(|n| if n as i32 as i64 == n { Value::I4(n as i32) } else { Value::I8(n) }).unwrap_or(Value::R8(n.as_f64().unwrap_or(0.0))), _ => Value::Null };
            if free { Ok(v) } else { vm.convert(&v, ty) }
        }
    }
}
