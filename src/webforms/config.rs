//! System.Configuration sections that the application declares as classes: ConfigurationSection,
//! ConfigurationElement and ConfigurationElementCollection. An element keeps its XML and reads values on demand.
use std::sync::Arc;

use super::tree::R;
use crate::value::{ObjData, Value};
use crate::vm::Vm;
use crate::xml::Xml;

pub const ELEMENT: &str = "System.Configuration.ConfigurationElement";
const COLLECTION: &str = "System.Configuration.ConfigurationElementCollection";

pub fn section(vm: &mut Vm, class: &str, node: &Arc<Xml>) -> R<Value> {
    let o = vm.new_object(class, vec![])?;
    fill(vm, &o, node)?;
    Ok(o)
}

fn fill(vm: &mut Vm, o: &Value, node: &Arc<Xml>) -> R<()> {
    o.setf("$xml", Value::native(node.clone()));
    let ty = vm.type_name(o);
    if !vm.is_type(&ty, COLLECTION) { return Ok(()); }
    let list = Value::list(vec![]);
    o.setf("$items", list.clone());
    for e in node.elements() {
        match e.name.as_str() {
            "clear" => { list.edit_items(|l| l.clear()); }
            "remove" => { let key = e.attrs.first().map(|a| a.1.clone()).unwrap_or_default(); let i = position(vm, o, &Value::str(key))?; if let Some(i) = i { list.edit_items(|l| l.remove(i)); } }
            _ => { let item = vm.call_method(o, "CreateNewElement", vec![])?; fill(vm, &item, e)?; list.edit_items(|l| l.push(item)); }
        }
    }
    Ok(())
}

fn position(vm: &mut Vm, c: &Value, key: &Value) -> R<Option<usize>> {
    for (i, x) in c.f("$items").items().into_iter().enumerate() {
        let k = vm.call_method(c, "GetElementKey", vec![x])?;
        if k.equals(key) || k.is_str() && k.to_display_string() == key.to_display_string() { return Ok(Some(i)); }
    }
    Ok(None)
}

fn item(vm: &mut Vm, o: &Value, name: &str) -> R<Value> {
    let kept = o.f(&format!("$cfg:{}", name));
    if !kept.is_null() { return Ok(kept); }
    // The property whose ConfigurationPropertyAttribute has this name gives type and default.
    let class = vm.type_name(o);
    let (mut ty, mut default) = ("System.String".to_string(), Value::Null);
    for (p, t) in vm.property_names(&class) {
        let info = Value::managed("System.Reflection.PropertyInfo").with("Name", Value::str(p.as_str())).with("DeclaringType", Value::str(class.as_str()));
        let Some(a) = crate::attrs::find(vm, &info, "System.Configuration.ConfigurationPropertyAttribute", false, true)?.into_iter().next() else { continue };
        if a.gs("Name") == name { ty = t; default = a.get("DefaultValue"); break; }
    }
    let xml = o.f("$xml").as_native::<Xml>();
    if vm.is_type(&ty, ELEMENT) {
        let e = vm.new_object(&ty, vec![])?;
        let child = xml.as_ref().and_then(|x| x.elements().find(|c| c.name == name).cloned());
        match child { Some(c) => fill(vm, &e, &c)?, None => { if vm.is_type(&ty, COLLECTION) { e.setf("$items", Value::list(vec![])); } } }
        o.setf(&format!("$cfg:{}", name), e.clone());
        return Ok(e);
    }
    match xml.as_ref().and_then(|x| x.attr(name).map(String::from)) {
        Some(t) => vm.parse_as(&t, &ty).or_else(|_| Ok(Value::str(t))),
        None if default.is_null() => Ok(if ty == "System.String" { Value::str("") } else { vm.default_of(&ty).zero() }),
        None => Ok(default),
    }
}

pub fn dispatch(vm: &mut Vm, name: &str, a: &[Value]) -> Option<R<Value>> {
    let o = a.first()?.clone();
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let list = o.f("$items");
    Some((|| Ok(match name {
        ".ctor" | "Init" | "InitializeDefault" | "PostDeserialize" | "Reset" => Value::Null,
        "get_Item" => { let n = arg(1).to_display_string(); item(vm, &o, &n)? }
        "set_Item" => { o.setf(&format!("$cfg:{}", arg(1).to_display_string()), arg(2)); Value::Null }
        "IsReadOnly" => Value::Bool(true),
        "get_Count" => Value::I4(list.items().len() as i32),
        "GetEnumerator" => Value::obj(ObjData::Enumerator { items: list.items(), index: -1 }),
        "BaseGet" => { let i = if let Value::I4(i) = arg(1) { Some(i as usize) } else { position(vm, &o, &arg(1))? }; i.and_then(|i| list.items().get(i).cloned()).unwrap_or(Value::Null) }
        "BaseAdd" => { if list.is_null() { o.setf("$items", Value::list(vec![])); } let v = a.last().cloned().unwrap_or(Value::Null); o.f("$items").edit_items(|l| l.push(v)); Value::Null }
        "BaseRemove" => { if let Some(i) = position(vm, &o, &arg(1))? { list.edit_items(|l| l.remove(i)); } Value::Null }
        "BaseRemoveAt" => { list.edit_items(|l| l.remove(arg(1).as_i32() as usize)); Value::Null }
        "BaseClear" => { list.edit_items(|l| l.clear()); Value::Null }
        "BaseIndexOf" => { let x = arg(1); Value::I4(list.items().iter().position(|i| i.same(&x)).map(|i| i as i32).unwrap_or(-1)) }
        "CopyTo" => { let at = arg(2).as_i32() as usize; let src = list.items(); arg(1).edit_items(|d| for (i, v) in src.into_iter().enumerate() { if at + i < d.len() { d[at + i] = v; } }); Value::Null }
        "CreateNewElement" => return Err(format!("Unimplemented external method: {}::CreateNewElement", COLLECTION)),
        _ => return super::unimplemented(ELEMENT, name),
    }))())
}