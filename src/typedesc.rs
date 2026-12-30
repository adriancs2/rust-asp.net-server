//! System.ComponentModel type descriptions: properties and attributes of a type or an object.
use crate::bcl::Ret;
use crate::value::{ObjData, Value};
use crate::vm::Vm;

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
const NS: &str = "System.ComponentModel.";

fn descriptor(ty: &str) -> Value { Value::managed(&format!("{}ICustomTypeDescriptor", NS)).with("Type", Value::str(ty)) }

fn list(kind: &str, items: Vec<Value>) -> Value { Value::managed(&format!("{}{}", NS, kind)).with_raw("$items", Value::list(items)) }

fn properties(vm: &mut Vm, ty: &str) -> Result<Value, String> {
    let l = vm.external("System.Type", "GetProperties", vec![Value::str(ty), Value::I4(4 | 16)], None)?.unwrap_or(Value::Null);
    let mut out = Vec::new();
    for p in l.items() {
        if !vm.external("System.Reflection.PropertyInfo", "GetIndexParameters", vec![p.clone()], None)?.unwrap_or(Value::Null).items().is_empty() || !p.gb("CanRead") { continue; }
        let d = Value::managed(&format!("{}PropertyDescriptor", NS));
        for (k, v) in [("Name", p.get("Name")), ("DisplayName", p.get("Name")), ("PropertyType", p.get("PropertyType")), ("ComponentType", Value::str(ty)), ("IsReadOnly", Value::Bool(!p.gb("CanWrite")))] { d.set(k, v); }
        d.setf("$info", p);
        out.push(d);
    }
    Ok(list("PropertyDescriptorCollection", out))
}

fn attributes(vm: &mut Vm, member: &Value) -> Result<Value, String> { Ok(list("AttributeCollection", crate::attrs::find(vm, member, "", true, true)?)) }

fn type_of(vm: &Vm, v: &Value) -> String { if v.is_str() { v.to_display_string() } else { vm.type_name(v).to_string() } }

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    match class.strip_prefix(NS)? {
        "TypeDescriptor" => match name {
            "GetProperties" => { let t = type_of(vm, &a[0]); some(tri!(properties(vm, &t))) }
            "GetAttributes" => { let t = type_of(vm, &a[0]); some(tri!(attributes(vm, &Value::str(t)))) }
            "GetProvider" => some(Value::managed("System.ComponentModel.TypeDescriptionProvider")),
            "AddAttributes" | "AddProvider" | "RemoveProvider" => some(Value::Null),
            _ => None,
        },
        "DataAnnotations.AssociatedMetadataTypeTypeDescriptionProvider" | "TypeDescriptionProvider" => match name {
            ".ctor" => some(Value::managed(class)),
            "GetTypeDescriptor" => { let t = type_of(vm, &a[1]); some(descriptor(&t)) }
            _ => None,
        },
        "ICustomTypeDescriptor" | "CustomTypeDescriptor" => {
            let t = a[0].gs("Type");
            match name { "GetProperties" => some(tri!(properties(vm, &t))), "GetAttributes" => some(tri!(attributes(vm, &Value::str(t)))), "GetClassName" => some(Value::str(t)), _ => None }
        }
        "PropertyDescriptorCollection" | "AttributeCollection" => {
            let l = a[0].items();
            match name {
                "get_Count" => some(Value::I4(l.len() as i32)),
                "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: l, index: -1 })),
                "Find" => { let n = arg(1).to_display_string(); let ic = arg(2).as_bool(); some(l.into_iter().find(|p| { let x = p.gs("Name"); x == n || ic && x.eq_ignore_ascii_case(&n) }).unwrap_or(Value::Null)) }
                "get_Item" => some(match &a[1] { Value::I4(i) => l.get(*i as usize).cloned(), Value::Str(t) => l.iter().find(|x| if class.ends_with("AttributeCollection") { vm.type_name(x).as_str() == t.as_str() } else { x.gs("Name") == *t }).cloned(), _ => None }.unwrap_or(Value::Null)),
                "Contains" => { let x = arg(1); some(Value::Bool(l.iter().any(|y| y.same(&x)))) }
                _ => None,
            }
        }
        "PropertyDescriptor" | "MemberDescriptor" => {
            let p = a[0].clone();
            let info = p.f("$info");
            match name {
                "get_Attributes" => some(tri!(attributes(vm, &info))),
                "GetValue" => Some(vm.external("System.Reflection.PropertyInfo", "GetValue", vec![info, arg(1)], None)),
                "SetValue" => Some(vm.external("System.Reflection.PropertyInfo", "SetValue", vec![info, arg(1), arg(2)], None)),
                "get_Converter" => some(Value::managed("System.ComponentModel.TypeConverter").with("For", p.get("PropertyType"))),
                "CanResetValue" | "ShouldSerializeValue" => some(Value::Bool(false)),
                n if n.starts_with("get_") => some(p.get(&n[4..])),
                _ => None,
            }
        }
        _ => None,
    }
}