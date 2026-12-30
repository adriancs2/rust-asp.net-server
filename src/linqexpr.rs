//! System.Linq.Expressions as a small interpreter, and System.Linq.Queryable over sequences in memory.
//! A node is a framework object: `$op` names the operation, `$a` holds the operands. Nothing is compiled to IL.
use crate::bcl::Ret;
use crate::value::Value;
use crate::vm::{host_delegate, throw, Vm};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
const NS: &str = "System.Linq.Expressions.";
type Env = Vec<(Value, Value)>;

fn node(class: &str, op: &str, kind: i32, a: Vec<Value>) -> Value {
    Value::managed(&format!("{}{}", NS, class)).with("NodeType", Value::Enum("System.Linq.Expressions.ExpressionType".into(), kind as i64)).with_raw("$op", Value::str(op)).with_raw("$a", Value::list(a))
}

fn is_node(v: &Value) -> bool { v.is_managed() && v.ftype().starts_with(NS) }
fn is_lambda(v: &Value) -> bool { v.f("$op").to_display_string() == "Lambda" }

/// A lambda as a delegate. Outer parameters keep the values that they have now.
fn compile(l: &Value, env: Env) -> Value {
    let l = l.clone();
    let params = l.get("Parameters").items();
    host_delegate(params.len(), move |vm, args| {
        let mut inner = env.clone();
        inner.extend(params.iter().cloned().zip(args));
        eval(vm, &l.get("Body"), &inner).map(Some)
    })
}

fn member_name(m: &Value) -> String {
    let n = if m.is_str() { m.to_display_string() } else { let n = m.f("$$name").to_display_string(); if n.is_empty() { m.gs("Name") } else { n } };
    n.strip_prefix("get_").map(String::from).unwrap_or(n)
}

fn read_member(vm: &mut Vm, target: &Value, m: &Value) -> Result<Value, String> {
    let name = member_name(m);
    let owner = { let o = m.gs("DeclaringType"); if o.is_empty() { m.f("$$owner").to_display_string() } else { o } };
    if owner.starts_with("System.Nullable`1") {
        if name == "HasValue" { return Ok(Value::Bool(!target.is_null())); }
        if name == "Value" && !target.is_null() { return Ok(target.clone()); }
    }
    if !target.is_null() { return vm.get_member(target, &name); }
    // A static member
    if m.is_managed() && !owner.is_empty() {
        if m.ftype().ends_with("FieldInfo") { return Ok(vm.external("System.Reflection.FieldInfo", "GetValue", vec![m.clone(), Value::Null], None)?.unwrap_or(Value::Null)); }
        let info = if m.ftype().ends_with("PropertyInfo") { vm.external("System.Reflection.PropertyInfo", "GetGetMethod", vec![m.clone()], None)?.unwrap_or(Value::Null) } else { m.clone() };
        let fixed = info.is_managed() && vm.external("System.Reflection.MethodBase", "get_IsStatic", vec![info.clone()], None).ok().flatten().map(|v| v.as_bool()).unwrap_or(!vm.is_user_type(&owner));
        if fixed { return crate::reflect::call(vm, &info, &Value::Null, vec![]); }
    }
    throw("System.NullReferenceException", "Object reference not set to an instance of an object.")
}

fn eval(vm: &mut Vm, e: &Value, env: &Env) -> Result<Value, String> {
    let a = e.f("$a").items();
    let op = e.f("$op").to_display_string();
    Ok(match op.as_str() {
        "Parameter" => env.iter().rev().find(|(p, _)| p.same(e)).map(|(_, v)| v.clone()).unwrap_or(Value::Null),
        "Constant" => e.get("Value").unzero(),
        "Member" => { let t = if a[0].is_null() { Value::Null } else { eval(vm, &a[0], env)? }; read_member(vm, &t, &e.get("Member"))? }
        "Call" => {
            let t = if a[0].is_null() { Value::Null } else { eval(vm, &a[0], env)? };
            let mut args = Vec::new();
            for x in &a[1..] { args.push(eval(vm, x, env)?); }
            let m = e.get("Method");
            if a[0].is_null() { return crate::reflect::call(vm, &m, &Value::Null, args); }
            if t.is_null() { return throw("System.NullReferenceException", "Object reference not set to an instance of an object."); }
            vm.call_method(&t, &m.f("$$name").to_display_string(), args)?
        }
        "New" => { let mut args = Vec::new(); for x in &a { args.push(eval(vm, x, env)?); } vm.new_object(&e.gs("Type"), args)? }
        "NewArray" => { let mut items = Vec::new(); for x in &a { items.push(eval(vm, x, env)?); } Value::array(&e.gs("Type"), items) }
        "Lambda" => compile(e, env.clone()),
        "Quote" => a[0].clone(),
        "AndAlso" => Value::Bool(eval(vm, &a[0], env)?.as_bool() && eval(vm, &a[1], env)?.as_bool()),
        "OrElse" => Value::Bool(eval(vm, &a[0], env)?.as_bool() || eval(vm, &a[1], env)?.as_bool()),
        "Not" => match eval(vm, &a[0], env)? { Value::I4(n) => Value::I4(!n), v => Value::Bool(!v.as_bool()) },
        "Negate" => crate::vm::arith(Value::I4(0), eval(vm, &a[0], env)?, '-')?,
        "Coalesce" => { let v = eval(vm, &a[0], env)?; if v.is_null() { eval(vm, &a[1], env)? } else { v } }
        "Conditional" => { let c = eval(vm, &a[0], env)?.as_bool(); eval(vm, &a[if c { 1 } else { 2 }], env)? }
        "Convert" => { let (v, t) = (eval(vm, &a[0], env)?, e.gs("Type")); if v.is_null() || t.starts_with("System.Nullable`1") || matches!(t.as_str(), "" | "System.Object") { v } else { vm.coerce(v, &t).unzero() } }
        "TypeAs" => { let v = eval(vm, &a[0], env)?; if vm.is_instance(&v, &e.gs("Type")) { v } else { Value::Null } }
        "TypeIs" => { let v = eval(vm, &a[0], env)?; Value::Bool(!v.is_null() && vm.is_instance(&v, &e.gs("Type"))) }
        "Invoke" => { let f = eval(vm, &a[0], env)?; let mut args = Vec::new(); for x in &a[1..] { args.push(eval(vm, x, env)?); } vm.invoke_delegate(&f, args)?.unwrap_or(Value::Null) }
        "Equal" | "NotEqual" => {
            let (x, y) = (eval(vm, &a[0], env)?.unzero(), eval(vm, &a[1], env)?.unzero());
            // An enum equals its number, as after a conversion.
            let number = |v: &Value| match v { Value::Enum(_, n) => Value::I8(*n), v => v.clone() };
            let same = if x.is_null() || y.is_null() { x.is_null() && y.is_null() } else { vm.same_value(&x, &y, None)? || number(&x).compare(&number(&y)).is_eq() && !matches!((&x, &y), (Value::Obj(_), Value::Obj(_)) | (Value::Str(_), _) | (_, Value::Str(_))) };
            Value::Bool(same == (op == "Equal"))
        }
        "LessThan" | "LessThanOrEqual" | "GreaterThan" | "GreaterThanOrEqual" => {
            let (x, y) = (eval(vm, &a[0], env)?.unzero(), eval(vm, &a[1], env)?.unzero());
            if x.is_null() || y.is_null() { return Ok(Value::Bool(false)); }
            let o = x.compare(&y);
            Value::Bool(match op.as_str() { "LessThan" => o.is_lt(), "LessThanOrEqual" => o.is_le(), "GreaterThan" => o.is_gt(), _ => o.is_ge() })
        }
        "Add" | "Subtract" | "Multiply" | "Divide" | "Modulo" => {
            let (x, y) = (eval(vm, &a[0], env)?.unzero(), eval(vm, &a[1], env)?.unzero());
            if x.is_str() || y.is_str() { return Ok(Value::str(format!("{}{}", x.to_display_string(), y.to_display_string()))); }
            crate::vm::arith(x, y, match op.as_str() { "Add" => '+', "Subtract" => '-', "Multiply" => '*', "Divide" => '/', _ => '%' })?
        }
        _ => return Err(format!("Unimplemented external method: {}Expression::{}", NS, op)),
    })
}

/// The method of a token on the evaluation stack: assembly number and token.
fn from_handle(vm: &mut Vm, h: &Value, field: bool) -> Result<Value, String> {
    let h = h.as_i64() as u64;
    let (asm, tok) = ((h >> 32) as usize, h as u32);
    if field {
        let f = vm.field_site(asm, tok);
        let found = vm.external("System.Type", "GetField", vec![Value::str(f.class.as_str()), Value::str(f.name.as_str()), Value::I4(60)], None).ok().flatten().unwrap_or(Value::Null);
        return Ok(if found.is_null() { Value::managed("System.Reflection.FieldInfo").with("Name", Value::str(f.name.as_str())).with("DeclaringType", Value::str(f.class.as_str())).with("FieldType", Value::str(f.ty.as_str())) } else { found });
    }
    let site = vm.call_site(asm, tok)?;
    let target = site.def.or_else(|| vm.direct_target(site));
    let open = vm.close(&site.spec_args).values();
    if let Some((a, m)) = target {
        let owner = vm.assemblies[a].method_defs[m].owner_type.closed(vm.close(&site.class_args));
        let info = crate::reflect::method_info(vm, a, m, &owner, &owner);
        if open.is_empty() { return Ok(info); }
        return Ok(vm.external("System.Reflection.MethodInfo", "MakeGenericMethod", vec![info, Value::array("System.Type", open)], None)?.unwrap_or(Value::Null));
    }
    let m = Value::managed("System.Reflection.MethodInfo").with("$name", Value::str(site.name)).with("$owner", Value::str(site.class)).with("Name", Value::str(site.name)).with("DeclaringType", Value::str(site.class));
    m.setf("$fx", Value::Bool(true));
    if !open.is_empty() { m.set("TypeArgs", Value::list(open)); }
    Ok(m)
}

fn binary(name: &str) -> Option<i32> {
    Some(match name { "Add" => 0, "AndAlso" => 3, "Coalesce" => 7, "Divide" => 12, "Equal" => 13, "GreaterThan" => 15, "GreaterThanOrEqual" => 16, "LessThan" => 20, "LessThanOrEqual" => 21, "Modulo" => 25, "Multiply" => 26, "NotEqual" => 35, "OrElse" => 37, "Subtract" => 42, _ => return None })
}

fn factory(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let text = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    // Operands come one by one or as an array.
    let operands = |from: usize| -> Vec<Value> { args[from.min(args.len())..].iter().flat_map(|v| if is_node(v) { vec![v.clone()] } else { v.items() }).collect() };
    if let Some(kind) = binary(name) { return some(node("BinaryExpression", name, kind, vec![arg(0), arg(1)]).with("Left", arg(0)).with("Right", arg(1))); }
    some(match name {
        "Parameter" | "Variable" => node("ParameterExpression", "Parameter", 38, vec![]).with("Type", arg(0)).with("Name", arg(1)),
        "Constant" => { let t = if args.len() > 1 { arg(1) } else { Value::str(vm.type_name(&arg(0))) }; node("ConstantExpression", name, 9, vec![]).with("Value", arg(0).zero()).with("Type", t) }
        "Property" | "Field" | "PropertyOrField" | "MakeMemberAccess" => {
            let mut m = args.last()?.clone();
            // The compiler names a property by its getter.
            if m.is_managed() && m.ftype().ends_with("MethodInfo") {
                let owner = m.f("$$owner").to_display_string();
                let p = vm.external("System.Type", "GetProperty", vec![Value::str(owner.as_str()), Value::str(member_name(&m)), Value::I4(60)], None).ok().flatten().unwrap_or(Value::Null);
                if p.is_managed() { m = p; }
            }
            node("MemberExpression", "Member", 23, vec![arg(0)]).with("Expression", arg(0)).with("Member", m)
        }
        "Convert" | "ConvertChecked" | "Unbox" => node("UnaryExpression", "Convert", 10, vec![arg(0)]).with("Operand", arg(0)).with("Type", arg(1)),
        "TypeAs" => node("UnaryExpression", name, 44, vec![arg(0)]).with("Operand", arg(0)).with("Type", arg(1)),
        "TypeIs" => node("TypeBinaryExpression", name, 45, vec![arg(0)]).with("Expression", arg(0)).with("Type", arg(1)),
        "Not" => node("UnaryExpression", name, 34, vec![arg(0)]).with("Operand", arg(0)),
        "Negate" => node("UnaryExpression", name, 28, vec![arg(0)]).with("Operand", arg(0)),
        "Quote" => node("UnaryExpression", name, 40, vec![arg(0)]).with("Operand", arg(0)),
        "Condition" => node("ConditionalExpression", "Conditional", 8, vec![arg(0), arg(1), arg(2)]),
        "Invoke" => node("InvocationExpression", name, 17, operands(0)),
        "Call" => {
            // ([instance,] method, operands)
            let at = args.iter().position(|v| v.is_managed() && v.ftype().starts_with("System.Reflection."))?;
            let target = if at == 0 { Value::Null } else { arg(0) };
            let list = operands(at + 1);
            let mut a = vec![target.clone()];
            a.extend(list.iter().cloned());
            node("MethodCallExpression", name, 6, a).with("Object", target).with("Method", arg(at)).with("Arguments", Value::list(list))
        }
        "New" => {
            let t = if arg(0).is_managed() { arg(0).f("$$owner") } else { arg(0) };
            let list = args.get(1).map(|v| if is_node(v) { vec![v.clone()] } else { vm.iterate(v).unwrap_or_default() }).unwrap_or_default();
            node("NewExpression", name, 31, list).with("Type", t)
        }
        "NewArrayInit" => node("NewArrayExpression", "NewArray", 32, operands(1)).with("Type", Value::str(text(0))),
        "Lambda" => {
            let from = args.iter().position(is_node)?;
            let mut params = operands(from + 1);
            if params.is_empty() { if let Some(v) = args.get(from + 1) { params = tri!(vm.iterate(v)); } }
            node("Expression`1", name, 18, vec![]).with("Body", arg(from)).with("Parameters", Value::list(params))
        }
        _ => return None,
    })
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    match (class, name) {
        ("System.Reflection.MethodBase" | "System.Reflection.MethodInfo", "GetMethodFromHandle") => return Some(from_handle(vm, &args[0], false).map(Some)),
        ("System.Reflection.FieldInfo", "GetFieldFromHandle") => return Some(from_handle(vm, &args[0], true).map(Some)),
        ("System.Linq.Queryable", _) => {
            if name == "AsQueryable" { return some(Value::list(tri!(vm.iterate(&args[0])))); }
            let args: Vec<Value> = args.iter().map(|a| if !is_node(a) { a.clone() } else if is_lambda(a) { compile(a, vec![]) } else { compile(&a.get("Operand"), vec![]) }).collect();
            return crate::bcl::dispatch(vm, "System.Linq.Enumerable", name, &args);
        }
        _ => {}
    }
    class.strip_prefix(NS)?;
    if let Some(this) = args.first().filter(|a| is_node(a)) {
        if name == "Compile" { return some(compile(this, vec![])); }
        if name == "ToString" { return some(Value::str(format!("{} {}", this.f("$op").to_display_string(), this.gs("Name")))); }
        if let Some(p) = name.strip_prefix("get_") {
            // The type of a member is the type of its value.
            if p == "Type" && this.f("$op").to_display_string() == "Member" { let m = this.get("Member"); return some(if m.has("PropertyType") { m.get("PropertyType") } else { m.get("FieldType") }); }
            return some(this.get(p));
        }
    }
    factory(vm, name, args)
}
