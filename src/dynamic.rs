//! C# `dynamic`: the compiler emits a call site per operation and calls its `Target` delegate. Here the target is a
//! Rust closure that performs the operation described by the binder.
use crate::bcl::Ret;
use crate::value::Value;
use crate::vm::{arith, host_delegate, Vm};

const EXPANDO: &str = "System.Dynamic.ExpandoObject";

pub fn dispatch(_vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let some = |v: Value| Some(Ok(Some(v)));
    match (class, name) {
        (EXPANDO, ".ctor") => { let e = Value::managed(EXPANDO); e.setf("$map", Value::new_map(false)); some(e) }
        ("Microsoft.CSharp.RuntimeBinder.CSharpArgumentInfo", "Create") => some(Value::managed(class)),
        ("Microsoft.CSharp.RuntimeBinder.Binder", kind) => {
            // (flags, name or operation or type, ...). InvokeConstructor, Invoke, GetIndex and SetIndex have no such argument.
            let b = Value::managed("$binder");
            b.setf("Kind", Value::str(kind));
            b.setf("What", args.get(1).cloned().unwrap_or(Value::Null));
            some(b)
        }
        ("System.Runtime.CompilerServices.CallSite`1", "Create") => {
            let site = Value::managed(class);
            let (kind, what) = (args[0].f("Kind").to_display_string(), args[0].f("What"));
            site.setf("Target", host_delegate(0, move |vm, a| run(vm, &kind, &what, &a[1..]).map(Some)));
            some(site)
        }
        _ => None,
    }
}

pub fn get(vm: &mut Vm, o: &Value, name: &str) -> Result<Value, String> {
    if o.is_null() { return crate::vm::throw("Microsoft.CSharp.RuntimeBinder.RuntimeBinderException", "Cannot perform runtime binding on a null reference"); }
    if o.ftype() == EXPANDO {
        return match o.map(|m| m.get(&Value::str(name))).flatten() { Some(v) => Ok(v), None => crate::vm::throw("Microsoft.CSharp.RuntimeBinder.RuntimeBinderException", format!("'System.Dynamic.ExpandoObject' does not contain a definition for '{}'", name)) };
    }
    vm.member_value(o, name)
}

/// Returns false when the object is not an ExpandoObject.
pub fn set(o: &Value, name: &str, v: &Value) -> bool {
    if o.ftype() != EXPANDO { return false; }
    o.map(|m| m.set(Value::str(name), v.clone()));
    true
}

fn run(vm: &mut Vm, kind: &str, what: &Value, a: &[Value]) -> Result<Value, String> {
    let name = what.to_display_string();
    match kind {
        "GetMember" => get(vm, &a[0], &name),
        "SetMember" => { if !set(&a[0], &name, &a[1]) { vm.set_member(&a[0], &name, a[1].clone())?; } Ok(a[1].clone()) }
        "InvokeMember" => {
            let rest = a[1..].to_vec();
            if a[0].ftype() == EXPANDO { let f = get(vm, &a[0], &name)?; return Ok(vm.invoke_delegate(&f, rest)?.unwrap_or(Value::Null)); }
            // A static call passes the type.
            if let Value::Str(t) = &a[0] {
                if vm.is_user_type(t) { if let Some((asm, m)) = vm.resolve_virtual(t, &name, rest.len(), None) { return Ok(vm.exec_method_def(asm, m, rest)?.unwrap_or(Value::Null)); } }
            }
            vm.call_method(&a[0], &name, rest)
        }
        "InvokeConstructor" => vm.new_object(&a[0].to_display_string(), a[1..].to_vec()),
        "Invoke" => Ok(vm.invoke_delegate(&a[0], a[1..].to_vec())?.unwrap_or(Value::Null)),
        "Convert" => if a[0].is_managed() || a[0].is_null() { Ok(a[0].clone()) } else { vm.convert(&a[0], &name) },
        "GetIndex" => vm.call_method(&a[0], "get_Item", a[1..].to_vec()),
        "SetIndex" => { vm.call_method(&a[0], "set_Item", a[1..].to_vec())?; Ok(a.last().cloned().unwrap_or(Value::Null)) }
        "IsEvent" => Ok(Value::Bool(false)),
        // ExpressionType
        "UnaryOperation" => Ok(match what.as_i32() { 34 => Value::Bool(!a[0].as_bool()), 28 => arith(Value::I4(0), a[0].clone(), '-')?, 83 => Value::Bool(a[0].as_bool()), 84 => Value::Bool(!a[0].as_bool()), _ => a[0].clone() }),
        "BinaryOperation" => {
            let (x, y) = (a[0].clone(), a[1].clone());
            Ok(match what.as_i32() {
                0 | 63 if x.is_str() || y.is_str() => Value::str(vm.to_s(&x)? + &vm.to_s(&y)?),
                0 | 63 => arith(x, y, '+')?, 42 | 73 => arith(x, y, '-')?, 26 | 69 => arith(x, y, '*')?, 12 | 65 => arith(x, y, '/')?, 25 => arith(x, y, '%')?,
                13 => Value::Bool(x.equals(&y)), 35 => Value::Bool(!x.equals(&y)),
                15 => Value::Bool(x.compare(&y).is_gt()), 16 => Value::Bool(x.compare(&y).is_ge()), 20 => Value::Bool(x.compare(&y).is_lt()), 21 => Value::Bool(x.compare(&y).is_le()),
                2 | 3 => Value::Bool(x.as_bool() && y.as_bool()), 36 | 37 => Value::Bool(x.as_bool() || y.as_bool()),
                n => return Err(format!("Unimplemented external method: Microsoft.CSharp.RuntimeBinder.Binder::BinaryOperation({})", n)),
            })
        }
        k => Err(format!("Unimplemented external method: Microsoft.CSharp.RuntimeBinder.Binder::{}", k)),
    }
}
