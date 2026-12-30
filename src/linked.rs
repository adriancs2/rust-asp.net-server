//! System.Collections.Generic.LinkedList<T>. The list keeps its nodes in order in `$nodes`; a node knows its list
//! through a weak link, so that the two do not keep each other alive.
use std::sync::Arc;

use crate::bcl::Ret;
use crate::value::{ObjData, Value, ObjRef, ObjWeak};
use crate::vm::{throw, Vm};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn invalid(m: &str) -> Option<Ret> { Some(throw("System.InvalidOperationException", m)) }
const VOID: Option<Ret> = Some(Ok(None));

fn owner(n: &Value) -> Value { n.f("$list").as_native::<ObjWeak>().and_then(|w| w.upgrade()).map(Value::Obj).unwrap_or(Value::Null) }
fn new_node(v: Value) -> Value { Value::managed("System.Collections.Generic.LinkedListNode`1").with_raw("$value", v) }
fn nodes(l: &Value) -> Vec<Value> { l.f("$nodes").items() }

pub fn values(l: &Value) -> Option<Vec<Value>> { Some(l.f_opt("$nodes")?.items().iter().map(|n| n.f("$value")).collect()) }

fn put(l: &Value, at: usize, n: &Value) {
    if let Value::Obj(o) = l { n.setf("$list", Value::native(Arc::new(ObjRef::downgrade(o)))); }
    l.f("$nodes").edit_items(|i| i.insert(at.min(i.len()), n.clone()));
}

fn take(l: &Value, at: usize) {
    if let Some(n) = l.f("$nodes").edit_items(|i| i.remove(at)) { n.setf("$list", Value::Null); }
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let this = args.first().cloned().unwrap_or(Value::Null);
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let place = |l: &Value, n: &Value| nodes(l).iter().position(|x| x.same(n));
    if class.ends_with("LinkedListNode`1") {
        let near = |step: i64| { let l = owner(&this); if l.is_null() { return Value::Null; } let all = nodes(&l); all.iter().position(|x| x.same(&this)).and_then(|i| all.get(usize::try_from(i as i64 + step).ok()?).cloned()).unwrap_or(Value::Null) };
        return match name {
            ".ctor" => some(new_node(arg(1))),
            "get_Value" => some(this.f("$value")),
            "set_Value" => { this.setf("$value", arg(1)); VOID }
            "get_List" => some(owner(&this)),
            "get_Next" => some(near(1)),
            "get_Previous" => some(near(-1)),
            _ => None,
        };
    }
    if name == ".ctor" {
        let l = if this.is_managed() { this.clone() } else { Value::managed(class) };
        l.setf("$nodes", Value::list(vec![]));
        if args.len() > 1 { for (i, v) in tri!(vm.iterate(&args[1])).into_iter().enumerate() { put(&l, i, &new_node(v)); } }
        return if this.is_managed() { VOID } else { some(l) };
    }
    this.f_opt("$nodes")?;
    let count = nodes(&this).len();
    // Every Add takes a value and returns the new node, or takes a node.
    let add = |at: usize, v: Value| {
        if v.ftype() == "System.Collections.Generic.LinkedListNode`1" {
            if !owner(&v).is_null() { return invalid("The LinkedList node already belongs to a LinkedList."); }
            put(&this, at, &v);
            return VOID;
        }
        let n = new_node(v);
        put(&this, at, &n);
        some(n)
    };
    let foreign = || invalid("The LinkedList node does not belong to current LinkedList.");
    let find = |v: &Value, last: bool| { let all = nodes(&this); let hit = |n: &&Value| n.f("$value").equals(v); if last { all.iter().rev().find(hit).cloned() } else { all.iter().find(hit).cloned() }.unwrap_or(Value::Null) };
    match name {
        "AddFirst" => add(0, arg(1)),
        "AddLast" => add(count, arg(1)),
        "Add" => { add(count, arg(1)); VOID }
        "AddBefore" => match place(&this, &args[1]) { Some(i) => add(i, arg(2)), None => foreign() },
        "AddAfter" => match place(&this, &args[1]) { Some(i) => add(i + 1, arg(2)), None => foreign() },
        "Remove" if arg(1).ftype() == "System.Collections.Generic.LinkedListNode`1" => match place(&this, &args[1]) { Some(i) => { take(&this, i); VOID } None => foreign() },
        "Remove" => { let n = find(&args[1], false); let at = place(&this, &n); if let Some(i) = at { take(&this, i); } some(Value::Bool(at.is_some())) }
        "RemoveFirst" | "RemoveLast" => { if count == 0 { return invalid("The LinkedList is empty."); } take(&this, if name == "RemoveFirst" { 0 } else { count - 1 }); VOID }
        "Clear" => { for _ in 0..count { take(&this, 0); } VOID }
        "Find" => some(find(&args[1], false)),
        "FindLast" => some(find(&args[1], true)),
        "Contains" => some(Value::Bool(!find(&args[1], false).is_null())),
        "get_First" => some(nodes(&this).first().cloned().unwrap_or(Value::Null)),
        "get_Last" => some(nodes(&this).last().cloned().unwrap_or(Value::Null)),
        "get_Count" => some(Value::I4(count as i32)),
        "get_IsReadOnly" => some(Value::Bool(false)),
        "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: values(&this)?, index: -1 })),
        "CopyTo" => { let at = arg(2).as_i32().max(0) as usize; let v = values(&this)?; args[1].edit_items(|d| for (i, x) in v.into_iter().enumerate() { if let Some(s) = d.get_mut(at + i) { *s = x; } }); VOID }
        _ => None,
    }
}
