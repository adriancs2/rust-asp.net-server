//! PetaPoco builds a row-to-object function with `DynamicMethod`, which needs a real JIT. This is the same function
//! written by hand. Everything else in PetaPoco runs from its own DLL.
use crate::metadata::generic_args;
use crate::value::Value;
use crate::vm::{host_delegate, Vm};

fn unwrap_nullable(t: &str) -> String {
    if t.starts_with("System.Nullable`1<") { generic_args(t).remove(0) } else { t.to_string() }
}

/// `PocoData.GetFactory(sql, connectionString, firstColumn, columnCount, reader, defaultMapper)`: returns a
/// `Func<IDataReader, T>`.
pub fn factory(vm: &mut Vm, args: &[Value]) -> Result<Value, String> {
    let poco = args[0].clone();
    let (first, count, mapper) = (args[3].as_i32(), args[4].as_i32(), args[6].clone());
    let ty = poco.f("<Type>k__BackingField").to_display_string();
    let mapper = match vm.find_method("PetaPoco.Mappers", "GetMapper") { Some((a, m)) => vm.exec_method_def(a, m, vec![Value::str(ty.as_str()), mapper])?.unwrap_or(Value::Null), None => mapper };
    let bare = crate::metadata::strip_args(&ty).to_string();
    Ok(host_delegate(1, move |vm, a| {
        let r = &a[0];
        let cell = |vm: &mut Vm, i: i32| -> Result<Value, String> { let v = vm.call_method(r, "GetValue", vec![Value::I4(i)])?; Ok(if v.ftype() == "System.DBNull" { Value::Null } else { v }) };
        if ty == "System.Object" || ty == "System.Dynamic.ExpandoObject" {
            let o = vm.new_object("System.Dynamic.ExpandoObject", vec![])?;
            for i in first..first + count { let n = vm.call_method(r, "GetName", vec![Value::I4(i)])?.to_display_string(); let v = cell(vm, i)?; crate::dynamic::set(&o, &n, &v); }
            return Ok(Some(o));
        }
        if !vm.is_user_type(&bare) || vm.is_enum(&bare) {
            // A single value: the first column
            let v = cell(vm, first)?;
            return Ok(Some(if v.is_null() { vm.default_of(&ty) } else { vm.convert(&v, &unwrap_nullable(&ty))? }));
        }
        let o = vm.new_object(&ty, vec![])?;
        let columns = poco.f("<Columns>k__BackingField");
        for i in first..first + count {
            let n = vm.call_method(r, "GetName", vec![Value::I4(i)])?;
            let Some(Some(column)) = columns.map(|m| m.get(&n)) else { continue };
            let v = cell(vm, i)?;
            if v.is_null() { continue; }
            let prop = column.f("<PropertyInfo>k__BackingField");
            let target = unwrap_nullable(&prop.gs("PropertyType"));
            let convert = match vm.find_method("PetaPoco.Core.PocoData", "GetConverter") {
                Some((asm, m)) => { let src = vm.type_name(&v); vm.exec_method_def(asm, m, vec![mapper.clone(), column.clone(), Value::str(src), Value::str(prop.gs("PropertyType"))])?.unwrap_or(Value::Null) }
                None => Value::Null,
            };
            let v = if convert.is_null() { vm.convert(&v, &target)? } else { vm.invoke_delegate(&convert, vec![v])?.unwrap_or(Value::Null) };
            vm.set_member(&o, &prop.gs("Name"), v)?;
        }
        Ok(Some(o))
    }))
}
