use base64::Engine as _;
use hmac::Hmac;
use rand::RngCore;
use rusthttp::{ambient, utility, HttpCookie, SameSite};
use sha2::{Digest, Sha256};
use rustc_hash::FxHashMap as HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::text::Name;
use crate::datetime::{
    format_ticks_compact, format_ticks_iso, now_utc_ticks, system_time_to_ticks,
    ticks_to_system_time, TICKS_PER_SEC,
};
use crate::value::{json_to_managed_object, NameValueKind, ObjData, Value};
use crate::vm::Vm;

pub fn dispatch_external(
    vm: &mut Vm,
    class_name: &str,
    method_name: &str,
    mut args: Vec<Value>,
) -> Result<Option<Value>, String> {
    if let Some(res) = crate::sqlclient_shim::dispatch_sqlclient(class_name, method_name, &args) {
        return res;
    }
    if let Some(res) = crate::sqlite_shim::dispatch_sqlite(class_name, method_name, args.clone()) {
        return res;
    }
    match (class_name, method_name) {
        // ---- Delegates (Predicate, Func, Action, MatchEvaluator) ----
        (c, ".ctor")
            if c.starts_with("System.Predicate`")
                || c.starts_with("System.Func`")
                || c.starts_with("System.Action`")
                || c == "System.Action"
                || c == "System.Text.RegularExpressions.MatchEvaluator" =>
        {
            let target = args.get(1).cloned().unwrap_or(Value::Null);
            let packed = args.get(2).map(|v| v.as_i64() as u64).unwrap_or(0);
            let asm_id = (packed >> 32) as usize;
            let method_token = (packed & 0xFFFF_FFFF) as u32;
            let (type_args, method_args) = vm.delegate_args(asm_id, method_token);
            Ok(Some(Value::obj(ObjData::Delegate {
                asm_id: asm_id as u32,
                method_token,
                target: Box::new(target),
                type_args,
                method_args,
                declared: Name::default(),
            })))
        }
        (c, "Invoke")
            if c.starts_with("System.Predicate`")
                || c.starts_with("System.Func`")
                || c.starts_with("System.Action`")
                || c == "System.Action" =>
        {
            let del = args.remove(0);
            vm.invoke_delegate(&del, args)
        }

        // ---- Exceptions ----
        ("System.Exception", ".ctor") => {
            let msg = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Managed { ref mut fields, .. } = *o.lock().unwrap() {
                    fields.insert("_message", Value::str(msg));
                }
            }
            Ok(None)
        }
        ("System.Exception", "get_Message") => {
            let msg = if let Some(Value::Obj(o)) = args.first() {
                match &*o.lock().unwrap() {
                    ObjData::Exception { message, .. } => message.clone(),
                    ObjData::Managed { fields, .. } => fields
                        .get("_message")
                        .map(|v| v.to_display_string())
                        .unwrap_or_default(),
                    _ => String::new(),
                }
            } else {
                String::new()
            };
            Ok(Some(Value::str(msg)))
        }

        // ---- Tuple ----
        (c, ".ctor") if c.starts_with("System.Tuple`") => {
            let items = if args.len() > 1 { args[1..].to_vec() } else { Vec::new() };
            Ok(Some(Value::obj(ObjData::Tuple(items))))
        }
        (c, "get_Item1") if c.starts_with("System.Tuple`") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Tuple(ref items) = *o.lock().unwrap() {
                    return Ok(Some(items.first().cloned().unwrap_or(Value::Null)));
                }
            }
            Ok(Some(Value::Null))
        }
        (c, "get_Item2") if c.starts_with("System.Tuple`") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Tuple(ref items) = *o.lock().unwrap() {
                    return Ok(Some(items.get(1).cloned().unwrap_or(Value::Null)));
                }
            }
            Ok(Some(Value::Null))
        }

        // ---- System.Object / IDisposable / Monitor ----
        ("System.Object", ".ctor") | ("System.IDisposable", "Dispose") => Ok(None),
        ("System.Object", "ToString") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            Ok(Some(Value::str(s)))
        }
        ("System.Type", "GetTypeFromHandle") => {
            let packed = args.first().map(|v| v.as_i64() as u64).unwrap_or(0);
            let asm_id = (packed >> 32) as usize;
            let tok = (packed & 0xFFFF_FFFF) as u32;
            let (raw_name, dep) = vm
                .assemblies
                .get(asm_id)
                .map(|a| a.resolve_type_token_with_asm(tok))
                .unwrap_or_default();
            // typeof(X<A>) keeps its arguments; typeof(X<>) has none.
            let targs = if tok >> 24 == 0x1B { vm.assemblies.get(asm_id).and_then(|a| a.type_spec_args.get((tok & 0x00FF_FFFF) as usize - 1)).cloned().unwrap_or_default() } else { Vec::new() };
            let raw_name = if targs.is_empty() { raw_name } else { Name::from(format!("{}<{}>", raw_name, crate::metadata::join(&targs))) };
            let name = vm.subst_type(&raw_name);
            if !dep.is_empty() {
                let _ = vm.ensure_assembly(&dep);
            }
            Ok(Some(Value::str(name)))
        }
        ("System.Type", "op_Equality") => {
            let a = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let b = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            Ok(Some(Value::I4(if a == b { 1 } else { 0 })))
        }
        ("System.Type", "op_Inequality") => {
            let a = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let b = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            Ok(Some(Value::I4(if a != b { 1 } else { 0 })))
        }
        ("System.Type", "GetFields") => {
            let tname = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let mut items = Vec::new();
            if let Some(&asm_id) = vm.type_to_asm.get(&tname) {
                let asm = &vm.assemblies[asm_id];
                if let Some(&ti) = asm.type_by_name.get(&tname) {
                    let td = &asm.type_defs[ti];
                    for f in td.field_list..td.field_end {
                        if let Some(fd) = asm.field_defs.get(f - 1) {
                            // Skip compiler-generated backing fields when reflecting public fields
                            if !fd.name.starts_with('<') {
                                items.push(Value::obj(ObjData::Tuple(vec![
                                    Value::str(tname.clone()),
                                    Value::str(fd.name.clone()),
                                ])));
                            }
                        }
                    }
                }
            }
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.Reflection.FieldInfo".into(), items })))
        }
        ("System.Type", "GetProperties") => {
            let tname = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let mut items = Vec::new();
            if let Some(&asm_id) = vm.type_to_asm.get(&tname) {
                let asm = &vm.assemblies[asm_id];
                if let Some(&ti) = asm.type_by_name.get(&tname) {
                    let td = &asm.type_defs[ti];
                    for f in td.field_list..td.field_end {
                        if let Some(fd) = asm.field_defs.get(f - 1) {
                            if let Some(prop) = fd.name.strip_prefix('<').and_then(|s| s.strip_suffix(">k__BackingField")) {
                                items.push(Value::obj(ObjData::Tuple(vec![
                                    Value::str(tname.clone()),
                                    Value::str(prop.to_string()),
                                    Value::str(fd.name.clone()),
                                ])));
                            }
                        }
                    }
                }
            }
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.Reflection.PropertyInfo".into(), items })))
        }
        ("System.Reflection.MemberInfo", "get_Name")
        | ("System.Reflection.FieldInfo", "get_Name")
        | ("System.Reflection.PropertyInfo", "get_Name") => {
            let name = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Tuple(ref items) = *o.lock().unwrap() {
                    items.get(1).map(|v| v.to_display_string()).unwrap_or_default()
                } else { String::new() }
            } else { String::new() };
            Ok(Some(Value::str(name)))
        }
        ("System.Reflection.FieldInfo", "get_FieldType")
        | ("System.Reflection.PropertyInfo", "get_PropertyType") => {
            Ok(Some(Value::Str("System.Object".into())))
        }
        ("System.Reflection.PropertyInfo", "get_CanWrite") => Ok(Some(Value::I4(1))),
        ("System.Reflection.FieldInfo", "SetValue")
        | ("System.Reflection.PropertyInfo", "SetValue") => {
            let field_key = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Tuple(ref items) = *o.lock().unwrap() {
                    items.get(2).or_else(|| items.get(1)).map(|v| v.to_display_string()).unwrap_or_default()
                } else { String::new() }
            } else { String::new() };
            let val = args.get(2).cloned().unwrap_or(Value::Null);
            if let Some(Value::Obj(target)) = args.get(1) {
                if let ObjData::Managed { ref mut fields, .. } = *target.lock().unwrap() {
                    fields.insert(field_key, val);
                }
            }
            Ok(None)
        }
        ("System.Reflection.FieldInfo", "GetValue")
        | ("System.Reflection.PropertyInfo", "GetValue") => {
            let field_key = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Tuple(ref items) = *o.lock().unwrap() {
                    items.get(2).or_else(|| items.get(1)).map(|v| v.to_display_string()).unwrap_or_default()
                } else { String::new() }
            } else { String::new() };
            if let Some(Value::Obj(target)) = args.get(1) {
                if let ObjData::Managed { ref fields, .. } = *target.lock().unwrap() {
                    return Ok(Some(fields.get(&field_key).cloned().unwrap_or(Value::Null)));
                }
            }
            Ok(Some(Value::Null))
        }
        ("System.Activator", "CreateInstance") => {
            let raw_tname = if args.is_empty() {
                vm.web.type_args.first().cloned().unwrap_or_default()
            } else {
                args.first().map(|v| v.to_display_string()).unwrap_or_default().into()
            };
            let tname = vm.subst_type(&raw_tname);
            if !tname.is_empty() && !vm.is_user_type(&tname) {
                let _ = vm.ensure_type(&tname);
            }
            // (Type), (Type, bool nonPublic), (Type, params object[] args)
            let ctor_args = match args.get(1) {
                None | Some(Value::Bool(_)) | Some(Value::Null) => Vec::new(),
                Some(v @ Value::Obj(o)) if matches!(&*o.lock().unwrap(), ObjData::Array { .. }) => v.items(),
                Some(_) => args[1..].to_vec(),
            };
            let base = crate::metadata::strip_args(&tname).to_string();
            if vm.is_user_type(&base) && !ctor_args.is_empty() && vm.resolve_virtual(&base, ".ctor", ctor_args.len(), None).is_none() {
                return crate::vm::throw("System.MissingMethodException", format!("Constructor on type '{}' not found.", tname));
            }
            let obj = vm.new_object(&tname, ctor_args)?;
            Ok(Some(obj))
        }
        ("System.Nullable", "GetUnderlyingType") => {
            let tname = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            if let Some(inner) = tname.strip_prefix("System.Nullable`1<").and_then(|s| s.strip_suffix('>')) {
                Ok(Some(Value::str(inner.to_string())))
            } else {
                Ok(Some(Value::Null))
            }
        }
        ("System.Convert", "ChangeType") => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            let target = args.get(1).map(|t| t.to_display_string()).unwrap_or_default();
            let out = match target.as_str() {
                "System.Int32" => Value::I4(v.to_display_string().trim().parse::<i32>().unwrap_or(v.as_i32())),
                "System.Int64" => Value::I8(v.to_display_string().trim().parse::<i64>().unwrap_or(v.as_i64())),
                "System.Double" => Value::R8(v.to_display_string().trim().parse::<f64>().unwrap_or(v.as_f64())),
                "System.Boolean" => Value::Bool(v.as_bool()),
                "System.String" => Value::str(v.to_display_string()),
                _ => v,
            };
            Ok(Some(out))
        }
        ("System.Convert", "ToInt32") => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            Ok(Some(Value::I4(v.to_display_string().trim().parse::<i32>().unwrap_or(v.as_i32()))))
        }
        ("System.Convert", "ToInt64") => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            Ok(Some(Value::I8(v.to_display_string().trim().parse::<i64>().unwrap_or(v.as_i64()))))
        }
        ("System.Convert", "ToDouble") => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            Ok(Some(Value::R8(v.to_display_string().trim().parse::<f64>().unwrap_or(v.as_f64()))))
        }
        ("System.Convert", "ToBoolean") => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            Ok(Some(Value::Bool(v.as_bool())))
        }
        ("System.Convert", "ToString") => {
            let v = args.first().cloned().unwrap_or(Value::Null);
            Ok(Some(Value::str(v.to_display_string())))
        }
        ("System.Threading.Monitor", "Enter") => {
            if args.len() == 2 {
                vm.write_ref(&args[1], Value::I4(1))?;
            }
            Ok(None)
        }
        ("System.Threading.Monitor", "Exit") => Ok(None),

        // ---- System.String ----
        ("System.String", "Concat") => {
            let mut out = String::new();
            if args.len() == 1 {
                if let Value::Obj(o) = &args[0] {
                    let g = o.lock().unwrap();
                    if let ObjData::Array { items, .. } = &*g {
                        for it in items {
                            out.push_str(&it.to_display_string());
                        }
                        return Ok(Some(Value::str(out)));
                    }
                }
            }
            for a in &args {
                out.push_str(&a.to_display_string());
            }
            Ok(Some(Value::str(out)))
        }
        ("System.String", "Format") => {
            if args.is_empty() {
                return Ok(Some(Value::str(String::new())));
            }
            let fmt = args[0].to_display_string();
            let mut fmt_args: Vec<String> = Vec::new();
            if args.len() == 2 {
                if let Value::Obj(o) = &args[1] {
                    let g = o.lock().unwrap();
                    if let ObjData::Array { items, .. } = &*g {
                        for it in items {
                            fmt_args.push(it.to_display_string());
                        }
                    } else {
                        fmt_args.push(args[1].to_display_string());
                    }
                } else {
                    fmt_args.push(args[1].to_display_string());
                }
            } else {
                for a in &args[1..] {
                    fmt_args.push(a.to_display_string());
                }
            }
            let mut res = fmt;
            for (i, val) in fmt_args.iter().enumerate() {
                res = res.replace(&format!("{{{}}}", i), val);
            }
            res = res.replace("{{", "{").replace("}}", "}");
            Ok(Some(Value::str(res)))
        }
        ("System.String", "IsNullOrEmpty") => {
            let empty = match args.first() {
                None | Some(Value::Null) => true,
                Some(v) => v.to_display_string().is_empty(),
            };
            Ok(Some(Value::I4(if empty { 1 } else { 0 })))
        }
        ("System.String", "IsNullOrWhiteSpace") => {
            let empty = match args.first() {
                None | Some(Value::Null) => true,
                Some(v) => v.to_display_string().trim().is_empty(),
            };
            Ok(Some(Value::I4(if empty { 1 } else { 0 })))
        }
        ("System.String", "op_Equality") => {
            let a = args.first().and_then(|v| v.as_str());
            let b = args.get(1).and_then(|v| v.as_str());
            Ok(Some(Value::I4(if a == b { 1 } else { 0 })))
        }
        ("System.String", "op_Inequality") => {
            let a = args.first().and_then(|v| v.as_str());
            let b = args.get(1).and_then(|v| v.as_str());
            Ok(Some(Value::I4(if a != b { 1 } else { 0 })))
        }
        ("System.String", "Equals") => {
            let (a, b, ignore_case) = if args.len() == 3 {
                let cmp = args[2].as_i32();
                (args[0].as_str(), args[1].as_str(), cmp == 1 || cmp == 3 || cmp == 5)
            } else {
                (args.first().and_then(|v| v.as_str()), args.get(1).and_then(|v| v.as_str()), false)
            };
            let eq = match (a, b) {
                (None, None) => true,
                (Some(x), Some(y)) => if ignore_case { x.eq_ignore_ascii_case(&y) } else { x == y },
                _ => false,
            };
            Ok(Some(Value::I4(if eq { 1 } else { 0 })))
        }
        ("System.String", "ToLower") | ("System.String", "ToLowerInvariant") => {
            Ok(Some(Value::str(args.first().map(|v| v.to_display_string()).unwrap_or_default().to_lowercase())))
        }
        ("System.String", "ToUpper") | ("System.String", "ToUpperInvariant") => {
            Ok(Some(Value::str(args.first().map(|v| v.to_display_string()).unwrap_or_default().to_uppercase())))
        }
        ("System.String", "Trim") => {
            Ok(Some(Value::str(args.first().map(|v| v.to_display_string()).unwrap_or_default().trim().to_string())))
        }
        ("System.String", "TrimEnd") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let chars = extract_char_array(args.get(1));
            let out = if chars.is_empty() { s.trim_end().to_string() } else { s.trim_end_matches(|c| chars.contains(&c)).to_string() };
            Ok(Some(Value::str(out)))
        }
        ("System.String", "TrimStart") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let chars = extract_char_array(args.get(1));
            let out = if chars.is_empty() { s.trim_start().to_string() } else { s.trim_start_matches(|c| chars.contains(&c)).to_string() };
            Ok(Some(Value::str(out)))
        }
        ("System.String", "StartsWith") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let p = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let ic = args.get(2).map(|v| { let c = v.as_i32(); c == 1 || c == 3 || c == 5 }).unwrap_or(false);
            let ok = if ic { s.to_lowercase().starts_with(&p.to_lowercase()) } else { s.starts_with(&p) };
            Ok(Some(Value::I4(if ok { 1 } else { 0 })))
        }
        ("System.String", "EndsWith") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let p = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let ic = args.get(2).map(|v| { let c = v.as_i32(); c == 1 || c == 3 || c == 5 }).unwrap_or(false);
            let ok = if ic { s.to_lowercase().ends_with(&p.to_lowercase()) } else { s.ends_with(&p) };
            Ok(Some(Value::I4(if ok { 1 } else { 0 })))
        }
        ("System.String", "Contains") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let p = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            Ok(Some(Value::I4(if s.contains(&p) { 1 } else { 0 })))
        }
        ("System.String", "IndexOf") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let needle = match args.get(1) {
                Some(Value::I4(c)) => char::from_u32(*c as u32).map(|ch| ch.to_string()).unwrap_or_default(),
                Some(v) => v.to_display_string(),
                None => String::new(),
            };
            let idx = s.find(&needle).map(|i| s[..i].encode_utf16().count() as i32).unwrap_or(-1);
            Ok(Some(Value::I4(idx)))
        }
        ("System.String", "LastIndexOf") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let needle = match args.get(1) {
                Some(Value::I4(c)) => char::from_u32(*c as u32).map(|ch| ch.to_string()).unwrap_or_default(),
                Some(v) => v.to_display_string(),
                None => String::new(),
            };
            let idx = s.rfind(&needle).map(|i| s[..i].encode_utf16().count() as i32).unwrap_or(-1);
            Ok(Some(Value::I4(idx)))
        }
        ("System.String", "Join") => {
            let sep = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let mut parts = Vec::new();
            if let Some(Value::Obj(o)) = args.get(1) {
                match &*o.lock().unwrap() {
                    ObjData::Array { items, .. } | ObjData::List(items) => {
                        for it in items { parts.push(it.to_display_string()); }
                    }
                    _ => {}
                }
            }
            Ok(Some(Value::str(parts.join(&sep))))
        }
        ("System.String", "Compare") => {
            let a = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let b = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let ic = args.get(2).map(|v| { let c = v.as_i32(); c == 1 || c == 3 || c == 5 }).unwrap_or(false);
            let ord = if ic { a.to_lowercase().cmp(&b.to_lowercase()) } else { a.cmp(&b) };
            Ok(Some(Value::I4(match ord { std::cmp::Ordering::Less => -1, std::cmp::Ordering::Equal => 0, std::cmp::Ordering::Greater => 1 })))
        }
        ("System.String", "Replace") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let out = match (args.get(1), args.get(2)) {
                (Some(Value::I4(a)), Some(Value::I4(b))) => {
                    let ca = char::from_u32(*a as u32).unwrap_or('\0');
                    let cb = char::from_u32(*b as u32).unwrap_or('\0');
                    s.replace(ca, &cb.to_string())
                }
                _ => {
                    let old = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
                    let new = args.get(2).map(|v| v.to_display_string()).unwrap_or_default();
                    s.replace(&old, &new)
                }
            };
            Ok(Some(Value::str(out)))
        }
        ("System.String", "Substring") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let chars: Vec<char> = s.chars().collect();
            let start = args.get(1).map(|v| v.as_i32().max(0) as usize).unwrap_or(0).min(chars.len());
            let out: String = if args.len() >= 3 {
                let len = args[2].as_i32().max(0) as usize;
                chars[start..(start + len).min(chars.len())].iter().collect()
            } else {
                chars[start..].iter().collect()
            };
            Ok(Some(Value::str(out)))
        }
        ("System.String", "get_Length") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            Ok(Some(Value::I4(s.encode_utf16().count() as i32)))
        }
        ("System.String", "get_Chars") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let idx = args.get(1).map(|v| v.as_i32().max(0) as usize).unwrap_or(0);
            Ok(Some(Value::I4(s.encode_utf16().nth(idx).unwrap_or(0) as i32)))
        }
        ("System.String", "Split") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let chars = extract_char_array(args.get(1));
            let parts: Vec<Value> = if chars.is_empty() {
                s.split_whitespace().map(|p| Value::str(p.to_string())).collect()
            } else {
                s.split(|c| chars.contains(&c)).map(|p| Value::str(p.to_string())).collect()
            };
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.String".into(), items: parts })))
        }

        // ---- StringBuilder / Encoding ----
        ("System.Text.StringBuilder", ".ctor") => {
            let init = match args.get(1) {
                Some(Value::Str(s)) => s.clone(),
                _ => String::new().into(),
            };
            Ok(Some(Value::obj(ObjData::StringBuilder(init.to_string()))))
        }
        ("System.Text.StringBuilder", "Append") => {
            let text = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::StringBuilder(ref mut s) = *o.lock().unwrap() {
                    s.push_str(&text);
                }
                return Ok(Some(args.remove(0)));
            }
            Ok(Some(Value::Null))
        }
        ("System.Text.StringBuilder", "ToString") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::StringBuilder(ref s) = *o.lock().unwrap() {
                    return Ok(Some(Value::str(s.clone())));
                }
            }
            Ok(Some(Value::str(String::new())))
        }
        ("System.Text.Encoding", "get_UTF8") | ("System.Text.UTF8Encoding", ".ctor") => {
            Ok(Some(Value::obj(ObjData::Encoding("utf-8".into()))))
        }
        ("System.Text.Encoding", "GetBytes") => {
            let s = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let items: Vec<Value> = s.into_bytes().into_iter().map(|b| Value::I4(b as i32)).collect();
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.Byte".into(), items })))
        }

        // ---- Primitives / Math ----
        ("System.Byte", "ToString") => {
            let b = vm.read_maybe_ref(&args[0])?.as_i32() as u8;
            let fmt = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let out = match fmt.as_str() {
                "x2" => format!("{:02x}", b),
                "X2" => format!("{:02X}", b),
                _ => b.to_string(),
            };
            Ok(Some(Value::str(out)))
        }
        ("System.Int32", "ToString") => {
            let n = vm.read_maybe_ref(&args[0])?.as_i32();
            let fmt = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let out = if fmt == "x" { format!("{:x}", n) } else if fmt == "X" { format!("{:X}", n) } else { n.to_string() };
            Ok(Some(Value::str(out)))
        }
        ("System.Double", "ToString") => {
            let f = vm.read_maybe_ref(&args[0])?.as_f64();
            Ok(Some(Value::str(f.to_string())))
        }
        ("System.Boolean", "ToString") => {
            let b = vm.read_maybe_ref(&args[0])?.as_bool();
            Ok(Some(Value::Str(if b { "True".into() } else { "False".into() })))
        }
        ("System.Int32", "TryParse") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            if let Ok(n) = s.trim().parse::<i32>() {
                if let Some(r) = args.get(1) { vm.write_ref(r, Value::I4(n))?; }
                Ok(Some(Value::I4(1)))
            } else {
                if let Some(r) = args.get(1) { vm.write_ref(r, Value::I4(0))?; }
                Ok(Some(Value::I4(0)))
            }
        }
        ("System.Math", "Max") => Ok(Some(Value::I4(args[0].as_i32().max(args[1].as_i32())))),
        ("System.Math", "Min") => Ok(Some(Value::I4(args[0].as_i32().min(args[1].as_i32())))),

        // ---- DateTime / TimeSpan ----
        ("System.DateTime", "get_UtcNow") => Ok(Some(Value::date_k(now_utc_ticks(), crate::datetime::UTC))),
        ("System.DateTime", "get_MinValue") => Ok(Some(Value::obj(ObjData::DateTime(0, 0)))),
        ("System.DateTime", "AddSeconds") => {
            let val = vm.read_maybe_ref(&args[0])?;
            let add = (args[1].as_f64() * (TICKS_PER_SEC as f64)) as i64;
            Ok(Some(val.date_like(extract_ticks(&val) + add)))
        }
        ("System.DateTime", "AddMinutes") => {
            let val = vm.read_maybe_ref(&args[0])?;
            let add = (args[1].as_f64() * 60.0 * (TICKS_PER_SEC as f64)) as i64;
            Ok(Some(val.date_like(extract_ticks(&val) + add)))
        }
        ("System.DateTime", "AddHours") => {
            let val = vm.read_maybe_ref(&args[0])?;
            let add = (args[1].as_f64() * 3600.0 * (TICKS_PER_SEC as f64)) as i64;
            Ok(Some(val.date_like(extract_ticks(&val) + add)))
        }
        ("System.DateTime", "ToString") => {
            let val = vm.read_maybe_ref(&args[0])?;
            let fmt = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let ticks = extract_ticks(&val);
            let out = if fmt == "yyyyMMddHHmmss" { format_ticks_compact(ticks) } else { format_ticks_iso(ticks) };
            Ok(Some(Value::str(out)))
        }
        ("System.DateTime", "op_Equality") => Ok(Some(Value::I4(if extract_ticks(&args[0]) == extract_ticks(&args[1]) { 1 } else { 0 }))),
        ("System.DateTime", "op_GreaterThan") => Ok(Some(Value::I4(if extract_ticks(&args[0]) > extract_ticks(&args[1]) { 1 } else { 0 }))),
        ("System.DateTime", "op_LessThan") => Ok(Some(Value::I4(if extract_ticks(&args[0]) < extract_ticks(&args[1]) { 1 } else { 0 }))),
        ("System.DateTime", "op_Subtraction") => Ok(Some(Value::obj(ObjData::TimeSpan(extract_ticks(&args[0]) - extract_ticks(&args[1]))))),
        ("System.DateTime", "Add") => {
            let val = vm.read_maybe_ref(&args[0])?;
            Ok(Some(val.date_like(extract_ticks(&val) + extract_ticks(&args[1]))))
        }
        ("System.DateTime", "AddDays") => {
            let val = vm.read_maybe_ref(&args[0])?;
            let add = (args[1].as_f64() * 86_400.0 * (TICKS_PER_SEC as f64)) as i64;
            Ok(Some(val.date_like(extract_ticks(&val) + add)))
        }
        ("System.TimeSpan", "FromDays") => {
            let ticks = (args[0].as_f64() * 86_400.0 * (TICKS_PER_SEC as f64)) as i64;
            Ok(Some(Value::obj(ObjData::TimeSpan(ticks))))
        }
        ("System.TimeSpan", "FromMinutes") => {
            let ticks = (args[0].as_f64() * 60.0 * (TICKS_PER_SEC as f64)) as i64;
            Ok(Some(Value::obj(ObjData::TimeSpan(ticks))))
        }
        ("System.TimeSpan", "FromSeconds") => {
            let ticks = (args[0].as_f64() * (TICKS_PER_SEC as f64)) as i64;
            Ok(Some(Value::obj(ObjData::TimeSpan(ticks))))
        }
        ("System.DateTime", "get_Ticks") => {
            let val = vm.read_maybe_ref(&args[0])?;
            Ok(Some(Value::I8(extract_ticks(&val))))
        }
        ("System.DateTime", "get_Year") => {
            let val = vm.read_maybe_ref(&args[0])?;
            let (y, _, _, _, _, _) = crate::datetime::ticks_to_ymdhms(extract_ticks(&val));
            Ok(Some(Value::I4(y as i32)))
        }
        ("System.DateTime", "get_Month") => {
            let val = vm.read_maybe_ref(&args[0])?;
            let (_, m, _, _, _, _) = crate::datetime::ticks_to_ymdhms(extract_ticks(&val));
            Ok(Some(Value::I4(m as i32)))
        }
        ("System.DateTime", "get_Day") => {
            let val = vm.read_maybe_ref(&args[0])?;
            let (_, _, d, _, _, _) = crate::datetime::ticks_to_ymdhms(extract_ticks(&val));
            Ok(Some(Value::I4(d as i32)))
        }
        ("System.Int64", "ToString") => {
            let n = vm.read_maybe_ref(&args[0])?.as_i64();
            let fmt = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let out = if fmt == "x" { format!("{:x}", n) } else if fmt == "X" { format!("{:X}", n) } else { n.to_string() };
            Ok(Some(Value::str(out)))
        }
        ("System.Int32", "Parse") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            Ok(Some(Value::I4(s.trim().parse::<i32>().unwrap_or(0))))
        }
        ("System.Guid", "NewGuid") => {
            let mut b = [0u8; 16];
            rand::thread_rng().fill_bytes(&mut b);
            let hex: String = b.iter().map(|x| format!("{:02x}", x)).collect();
            Ok(Some(Value::str(hex)))
        }
        ("System.Guid", "ToString") => {
            let val = vm.read_maybe_ref(&args[0])?;
            Ok(Some(Value::str(val.to_display_string())))
        }
        ("System.TimeSpan", "FromTicks") => Ok(Some(Value::obj(ObjData::TimeSpan(args[0].as_i64())))),
        ("System.TimeSpan", "get_Ticks") => {
            let val = vm.read_maybe_ref(&args[0])?;
            Ok(Some(Value::I8(extract_ticks(&val))))
        }
        ("System.TimeSpan", "get_TotalMilliseconds") => {
            let val = vm.read_maybe_ref(&args[0])?;
            Ok(Some(Value::R8((extract_ticks(&val) as f64) / 10_000.0)))
        }
        ("System.TimeSpan", "get_TotalSeconds") => {
            let val = vm.read_maybe_ref(&args[0])?;
            Ok(Some(Value::R8((extract_ticks(&val) as f64) / (TICKS_PER_SEC as f64))))
        }
        ("System.TimeSpan", "get_TotalMinutes") => {
            let val = vm.read_maybe_ref(&args[0])?;
            Ok(Some(Value::R8((extract_ticks(&val) as f64) / (60.0 * TICKS_PER_SEC as f64))))
        }
        ("System.TimeSpan", "get_TotalHours") => {
            let val = vm.read_maybe_ref(&args[0])?;
            Ok(Some(Value::R8((extract_ticks(&val) as f64) / (3600.0 * TICKS_PER_SEC as f64))))
        }
        ("System.TimeSpan", "get_TotalDays") => {
            let val = vm.read_maybe_ref(&args[0])?;
            Ok(Some(Value::R8((extract_ticks(&val) as f64) / (86_400.0 * TICKS_PER_SEC as f64))))
        }
        ("System.TimeSpan", "op_LessThan") => Ok(Some(Value::I4(if extract_ticks(&args[0]) < extract_ticks(&args[1]) { 1 } else { 0 }))),
        ("System.TimeSpan", "op_GreaterThan") => Ok(Some(Value::I4(if extract_ticks(&args[0]) > extract_ticks(&args[1]) { 1 } else { 0 }))),
        ("System.TimeSpan", "op_GreaterThanOrEqual") => Ok(Some(Value::I4(if extract_ticks(&args[0]) >= extract_ticks(&args[1]) { 1 } else { 0 }))),
        ("System.TimeSpan", "op_LessThanOrEqual") => Ok(Some(Value::I4(if extract_ticks(&args[0]) <= extract_ticks(&args[1]) { 1 } else { 0 }))),

        // ---- System.IO ----
        ("System.IO.Path", "Combine") => {
            let mut p = PathBuf::new();
            #[cfg(not(windows))]
            let mut win_sep = false;
            for a in &args {
                let raw = a.to_display_string();
                #[cfg(not(windows))]
                if raw.starts_with('\\') || (raw.contains('\\') && !raw.contains('/')) { win_sep = true; }
                let s = crate::netfx::norm_path(&raw);
                if !s.is_empty() { p.push(s); }
            }
            let out = p.to_string_lossy().into_owned();
            #[cfg(not(windows))]
            let out = if win_sep { out.replace('/', "\\") } else { out };
            Ok(Some(Value::str(out)))
        }
        ("System.IO.Path", "GetFullPath") => {
            let raw = args[0].to_display_string();
            let s = crate::netfx::norm_path(&raw);
            let p = Path::new(&s);
            let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
            let out = abs.to_string_lossy().into_owned();
            #[cfg(not(windows))]
            let out = if raw.starts_with('\\') || (raw.contains('\\') && !raw.contains('/')) { out.replace('/', "\\") } else { out };
            Ok(Some(Value::str(out)))
        }
        ("System.IO.Path", "GetDirectoryName") => {
            let s = crate::netfx::norm_path(&args[0].to_display_string());
            Ok(Some(Value::str(Path::new(&s).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())))
        }
        ("System.IO.Path", "GetFileName") => {
            let s = crate::netfx::norm_path(&args[0].to_display_string());
            Ok(Some(Value::str(Path::new(&s).file_name().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())))
        }
        ("System.IO.Path", "GetFileNameWithoutExtension") => {
            let s = crate::netfx::norm_path(&args[0].to_display_string());
            Ok(Some(Value::str(Path::new(&s).file_stem().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())))
        }
        ("System.IO.Path", "IsPathRooted") => {
            let s = args[0].to_display_string();
            let rooted = s.starts_with('/') || s.starts_with('\\') || (s.len() >= 2 && s.as_bytes()[1] == b':');
            Ok(Some(Value::Bool(rooted)))
        }
        ("System.IO.Path", "GetPathRoot") => {
            let s = args[0].to_display_string();
            let root = if s.len() >= 3 && s.as_bytes()[1] == b':' && (s.as_bytes()[2] == b'\\' || s.as_bytes()[2] == b'/') {
                s[..3].to_string()
            } else if s.len() >= 2 && s.as_bytes()[1] == b':' {
                s[..2].to_string()
            } else if s.starts_with('\\') || s.starts_with('/') {
                s[..1].to_string()
            } else {
                String::new()
            };
            Ok(Some(Value::str(root)))
        }
        ("System.IO.Path", "GetTempPath") => {
            Ok(Some(Value::str(std::env::temp_dir().to_string_lossy().into_owned())))
        }
        ("System.IO.Path", "GetInvalidFileNameChars") => {
            let chars = ['"', '<', '>', '|', '\0', ':', '*', '?', '\\', '/'];
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.Char".into(), items: chars.iter().map(|&c| Value::Char(c as u16)).collect() })))
        }
        ("System.IO.Path", "GetInvalidPathChars") => {
            let chars = ['"', '<', '>', '|', '\0'];
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.Char".into(), items: chars.iter().map(|&c| Value::Char(c as u16)).collect() })))
        }
        ("System.IO.File", "Exists") => {
            let s = crate::netfx::host_path(&args[0].to_display_string());
            Ok(Some(Value::I4(if Path::new(&s).is_file() { 1 } else { 0 })))
        }
        ("System.IO.File", "GetLastWriteTimeUtc") => {
            let s = crate::netfx::host_path(&args[0].to_display_string());
            let ticks = fs::metadata(&s).and_then(|m| m.modified()).map(system_time_to_ticks).unwrap_or(0);
            Ok(Some(Value::date_k(ticks, crate::datetime::UTC)))
        }
        ("System.IO.File", "ReadAllText") => {
            let s = crate::netfx::host_path(&args[0].to_display_string());
            let content = fs::read_to_string(&s).map_err(|e| format!("File.ReadAllText({}): {}", s, e))?;
            Ok(Some(Value::str(content)))
        }
        ("System.IO.File", "ReadAllLines") => {
            let s = crate::netfx::host_path(&args[0].to_display_string());
            let content = fs::read_to_string(&s).map_err(|e| format!("File.ReadAllLines({}): {}", s, e))?;
            let items: Vec<Value> = content.lines().map(|l| Value::str(l.to_string())).collect();
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.String".into(), items })))
        }
        ("System.IO.File", "WriteAllText") => {
            let p = crate::netfx::host_path(&args[0].to_display_string());
            fs::write(&p, args[1].to_display_string()).map_err(|e| format!("File.WriteAllText({}): {}", p, e))?;
            Ok(None)
        }
        ("System.IO.File", "Replace") => {
            let src = crate::netfx::host_path(&args[0].to_display_string());
            let dst = crate::netfx::host_path(&args[1].to_display_string());
            let _ = fs::remove_file(&dst);
            fs::rename(&src, &dst).map_err(|e| format!("File.Replace: {}", e))?;
            Ok(None)
        }
        ("System.IO.File", "Move") => {
            fs::rename(crate::netfx::host_path(&args[0].to_display_string()), crate::netfx::host_path(&args[1].to_display_string())).map_err(|e| format!("File.Move: {}", e))?;
            Ok(None)
        }
        ("System.IO.File", "Delete") => {
            let _ = fs::remove_file(crate::netfx::host_path(&args[0].to_display_string()));
            Ok(None)
        }
        ("System.IO.Directory", "Exists") => {
            let p = crate::netfx::host_path(&args[0].to_display_string());
            Ok(Some(Value::I4(if Path::new(&p).is_dir() { 1 } else { 0 })))
        }
        ("System.IO.Directory", "CreateDirectory") => {
            let _ = fs::create_dir_all(crate::netfx::host_path(&args[0].to_display_string()));
            Ok(Some(Value::Null))
        }
        ("System.IO.Directory", "GetFiles") => {
            let pat = args.get(1).map(|v| v.to_display_string().to_ascii_lowercase()).unwrap_or_default();
            let mut items = Vec::new();
            if let Ok(rd) = fs::read_dir(crate::netfx::host_path(&args[0].to_display_string())) {
                for e in rd.flatten() {
                    if e.path().is_file() {
                        let fname = e.path().file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                        let ok = if pat.is_empty() || pat == "*" || pat == "*.*" {
                            true
                        } else if let Some(ext) = pat.strip_prefix('*') {
                            fname.ends_with(ext)
                        } else if let Some(pre) = pat.strip_suffix('*') {
                            fname.starts_with(pre)
                        } else {
                            fname == pat
                        };
                        if ok {
                            items.push(Value::str(e.path().to_string_lossy().into_owned()));
                        }
                    }
                }
            }
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.String".into(), items })))
        }
        ("System.IO.Directory", "GetDirectories") => {
            let mut items = Vec::new();
            if let Ok(rd) = fs::read_dir(crate::netfx::host_path(&args[0].to_display_string())) {
                for e in rd.flatten() {
                    if e.path().is_dir() { items.push(Value::str(e.path().to_string_lossy().into_owned())); }
                }
            }
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.String".into(), items })))
        }

        // ---- Collections ----
        ("System.Collections.Generic.List`1", ".ctor") => {
            let mut items = Vec::new();
            if let Some(Value::Obj(o)) = args.get(1) {
                if let ObjData::Array { items: arr, .. } | ObjData::List(arr) = &*o.lock().unwrap() {
                    items = arr.clone();
                }
            }
            Ok(Some(Value::obj(ObjData::List(items))))
        }
        ("System.Collections.Generic.List`1", "Add") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref mut items) = *o.lock().unwrap() {
                    items.push(args.get(1).cloned().unwrap_or(Value::Null));
                }
            }
            Ok(None)
        }
        ("System.Collections.Generic.List`1", "get_Count") => {
            let n = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref items) = *o.lock().unwrap() { items.len() as i32 } else { 0 }
            } else { 0 };
            Ok(Some(Value::I4(n)))
        }
        ("System.Collections.Generic.List`1", "get_Item") => {
            let idx = args.get(1).map(|v| v.as_i32() as usize).unwrap_or(0);
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref items) = *o.lock().unwrap() {
                    return Ok(Some(items.get(idx).cloned().unwrap_or(Value::Null)));
                }
            }
            Ok(Some(Value::Null))
        }
        ("System.Collections.Generic.List`1", "Contains") => {
            let needle = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let mut found = false;
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref items) = *o.lock().unwrap() {
                    found = items.iter().any(|x| x.to_display_string() == needle);
                }
            }
            Ok(Some(Value::I4(if found { 1 } else { 0 })))
        }
        ("System.Collections.Generic.List`1", "Find") => {
            let pred = args.get(1).cloned().unwrap_or(Value::Null);
            let snapshot = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref v) = *o.lock().unwrap() { v.clone() } else { Vec::new() }
            } else { Vec::new() };
            for item in snapshot {
                if vm.invoke_delegate(&pred, vec![item.clone()])?.map(|v| v.as_bool()).unwrap_or(false) {
                    return Ok(Some(item));
                }
            }
            Ok(Some(Value::Null))
        }
        ("System.Collections.Generic.List`1", "RemoveAll") => {
            let pred = args.get(1).cloned().unwrap_or(Value::Null);
            let snapshot = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref v) = *o.lock().unwrap() { v.clone() } else { Vec::new() }
            } else { Vec::new() };
            let mut kept = Vec::new();
            let mut removed = 0i32;
            for item in snapshot {
                if vm.invoke_delegate(&pred, vec![item.clone()])?.map(|v| v.as_bool()).unwrap_or(false) {
                    removed += 1;
                } else {
                    kept.push(item);
                }
            }
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref mut v) = *o.lock().unwrap() { *v = kept; }
            }
            Ok(Some(Value::I4(removed)))
        }
        ("System.Collections.Generic.List`1", "GetEnumerator")
        | ("System.Collections.Generic.IEnumerable`1", "GetEnumerator")
        | ("System.Collections.IEnumerable", "GetEnumerator") => {
            let items = if let Some(Value::Obj(o)) = args.first() {
                match &*o.lock().unwrap() {
                    ObjData::List(v) | ObjData::Array { items: v, .. } => v.clone(),
                    ObjData::Dict(m) => m
                        .iter()
                        .map(|(k, v)| Value::obj(ObjData::Tuple(vec![Value::str(k.clone()), v.clone()])))
                        .collect(),
                    _ => Vec::new(),
                }
            } else { Vec::new() };
            Ok(Some(Value::obj(ObjData::Enumerator { items, index: -1 })))
        }
        (c, "MoveNext") if c.contains("Enumerator") => {
            let val = vm.read_maybe_ref(&args[0])?;
            let ok = if let Value::Obj(o) = val {
                if let ObjData::Enumerator { ref items, ref mut index } = *o.lock().unwrap() {
                    *index += 1;
                    (*index as usize) < items.len()
                } else { false }
            } else { false };
            Ok(Some(Value::I4(if ok { 1 } else { 0 })))
        }
        (c, "get_Current") if c.contains("Enumerator") => {
            let val = vm.read_maybe_ref(&args[0])?;
            if let Value::Obj(o) = val {
                if let ObjData::Enumerator { ref items, index } = *o.lock().unwrap() {
                    if index >= 0 && (index as usize) < items.len() {
                        return Ok(Some(items[index as usize].clone()));
                    }
                }
            }
            Ok(Some(Value::Null))
        }
        (c, "Dispose") if c.contains("Enumerator") => Ok(None),

        ("System.Collections.Generic.Dictionary`2", ".ctor")
        | ("System.Collections.Generic.SortedDictionary`2", ".ctor")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", ".ctor") => {
            Ok(Some(Value::obj(ObjData::Dict(HashMap::default()))))
        }
        ("System.Collections.Generic.Dictionary`2", "Add")
        | ("System.Collections.Generic.Dictionary`2", "set_Item")
        | ("System.Collections.Generic.SortedDictionary`2", "Add")
        | ("System.Collections.Generic.SortedDictionary`2", "set_Item")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", "set_Item") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let val = args.get(2).cloned().unwrap_or(Value::Null);
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref mut m) = *o.lock().unwrap() { m.insert(key, val); }
            }
            Ok(None)
        }
        ("System.Collections.Generic.Dictionary`2", "get_Item")
        | ("System.Collections.Generic.SortedDictionary`2", "get_Item")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", "get_Item") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref m) = *o.lock().unwrap() {
                    return Ok(Some(m.get(&key).cloned().unwrap_or(Value::Null)));
                }
            }
            Ok(Some(Value::Null))
        }
        ("System.Collections.Generic.Dictionary`2", "ContainsKey")
        | ("System.Collections.Generic.SortedDictionary`2", "ContainsKey")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", "ContainsKey") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let has = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref m) = *o.lock().unwrap() { m.contains_key(&key) } else { false }
            } else { false };
            Ok(Some(Value::I4(if has { 1 } else { 0 })))
        }
        ("System.Collections.Generic.Dictionary`2", "Clear")
        | ("System.Collections.Generic.SortedDictionary`2", "Clear")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", "Clear") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref mut m) = *o.lock().unwrap() { m.clear(); }
            }
            Ok(None)
        }
        ("System.Collections.Generic.List`1", "Clear") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref mut v) = *o.lock().unwrap() { v.clear(); }
            }
            Ok(None)
        }
        ("System.Collections.Generic.List`1", "ToArray") => {
            let items = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref v) = *o.lock().unwrap() { v.clone() } else { Vec::new() }
            } else { Vec::new() };
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.Object".into(), items })))
        }
        ("System.Collections.Generic.Dictionary`2", "Remove")
        | ("System.Collections.Generic.SortedDictionary`2", "Remove") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let removed = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref mut m) = *o.lock().unwrap() { m.remove(&key).is_some() } else { false }
            } else { false };
            Ok(Some(Value::I4(if removed { 1 } else { 0 })))
        }
        ("System.Collections.Generic.Dictionary`2", "get_Count")
        | ("System.Collections.Generic.SortedDictionary`2", "get_Count")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", "get_Count")
        | ("System.Collections.Generic.ICollection`1", "get_Count")
        | ("System.Collections.ICollection", "get_Count") => {
            let n = if let Some(Value::Obj(o)) = args.first() {
                match &*o.lock().unwrap() {
                    ObjData::Dict(m) => m.len() as i32,
                    ObjData::List(v) | ObjData::Array { items: v, .. } => v.len() as i32,
                    _ => 0,
                }
            } else { 0 };
            Ok(Some(Value::I4(n)))
        }
        ("System.Collections.Generic.Dictionary`2", "TryGetValue")
        | ("System.Collections.Generic.SortedDictionary`2", "TryGetValue")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", "TryGetValue") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let found = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref m) = *o.lock().unwrap() { m.get(&key).cloned() } else { None }
            } else { None };
            if let Some(v) = found {
                if let Some(r) = args.get(2) { vm.write_ref(r, v)?; }
                Ok(Some(Value::I4(1)))
            } else {
                if let Some(r) = args.get(2) { vm.write_ref(r, Value::Null)?; }
                Ok(Some(Value::I4(0)))
            }
        }
        ("System.Collections.Generic.Dictionary`2", "GetEnumerator")
        | ("System.Collections.Generic.SortedDictionary`2", "GetEnumerator")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", "GetEnumerator") => {
            let mut pairs: Vec<(String, Value)> = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref m) = *o.lock().unwrap() {
                    m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
                } else { Vec::new() }
            } else { Vec::new() };
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            let items: Vec<Value> = pairs
                .into_iter()
                .map(|(k, v)| Value::obj(ObjData::Tuple(vec![Value::str(k), v])))
                .collect();
            Ok(Some(Value::obj(ObjData::Enumerator { items, index: -1 })))
        }
        ("System.Collections.Generic.Dictionary`2", "get_Keys")
        | ("System.Collections.Generic.SortedDictionary`2", "get_Keys")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", "get_Keys") => {
            let mut keys: Vec<String> = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref m) = *o.lock().unwrap() { m.keys().cloned().collect() } else { Vec::new() }
            } else { Vec::new() };
            keys.sort();
            Ok(Some(Value::obj(ObjData::List(keys.into_iter().map(Value::str).collect()))))
        }
        ("System.Collections.Concurrent.ConcurrentDictionary`2", "TryRemove") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let removed = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref mut m) = *o.lock().unwrap() { m.remove(&key) } else { None }
            } else { None };
            if let Some(v) = removed {
                if let Some(r) = args.get(2) { vm.write_ref(r, v)?; }
                Ok(Some(Value::I4(1)))
            } else {
                if let Some(r) = args.get(2) { vm.write_ref(r, Value::Null)?; }
                Ok(Some(Value::I4(0)))
            }
        }
        ("System.Collections.Concurrent.ConcurrentDictionary`2", "AddOrUpdate") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let add_val = args.get(2).cloned().unwrap_or(Value::Null);
            let update_fn = args.get(3).cloned().unwrap_or(Value::Null);
            let existing = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref m) = *o.lock().unwrap() { m.get(&key).cloned() } else { None }
            } else { None };
            let final_val = if let Some(old) = existing {
                vm.invoke_delegate(&update_fn, vec![Value::str(key.clone()), old])?.unwrap_or(add_val)
            } else {
                add_val
            };
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref mut m) = *o.lock().unwrap() { m.insert(key, final_val.clone()); }
            }
            Ok(Some(final_val))
        }
        ("System.Collections.Generic.Dictionary`2", "get_Values")
        | ("System.Collections.Generic.SortedDictionary`2", "get_Values")
        | ("System.Collections.Concurrent.ConcurrentDictionary`2", "get_Values") => {
            let vals = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Dict(ref m) = *o.lock().unwrap() { m.values().cloned().collect() } else { Vec::new() }
            } else { Vec::new() };
            Ok(Some(Value::obj(ObjData::List(vals))))
        }
        ("System.Collections.Generic.KeyValuePair`2", "get_Key") => {
            let val = vm.read_maybe_ref(&args[0])?;
            if let Value::Obj(o) = val {
                if let ObjData::Tuple(ref items) = *o.lock().unwrap() {
                    return Ok(Some(items.first().cloned().unwrap_or(Value::Null)));
                }
            }
            Ok(Some(Value::Null))
        }
        ("System.Collections.Generic.KeyValuePair`2", "get_Value") => {
            let val = vm.read_maybe_ref(&args[0])?;
            if let Value::Obj(o) = val {
                if let ObjData::Tuple(ref items) = *o.lock().unwrap() {
                    return Ok(Some(items.get(1).cloned().unwrap_or(Value::Null)));
                }
            }
            Ok(Some(Value::Null))
        }
        ("System.Collections.Generic.List`1", "Sort") => {
            if let Some(cmp) = args.get(1).cloned() {
                let mut snapshot = if let Some(Value::Obj(o)) = args.first() {
                    if let ObjData::List(ref v) = *o.lock().unwrap() { v.clone() } else { Vec::new() }
                } else { Vec::new() };
                // Simple insertion sort using the managed Comparison<T> delegate
                for i in 1..snapshot.len() {
                    let mut j = i;
                    while j > 0 {
                        let c = vm.invoke_delegate(&cmp, vec![snapshot[j - 1].clone(), snapshot[j].clone()])?.map(|v| v.as_i32()).unwrap_or(0);
                        if c > 0 {
                            snapshot.swap(j - 1, j);
                            j -= 1;
                        } else {
                            break;
                        }
                    }
                }
                if let Some(Value::Obj(o)) = args.first() {
                    if let ObjData::List(ref mut v) = *o.lock().unwrap() { *v = snapshot; }
                }
            }
            Ok(None)
        }
        ("System.Comparison`1", ".ctor") => {
            let target = args.get(1).cloned().unwrap_or(Value::Null);
            let packed = args.get(2).map(|v| v.as_i64() as u64).unwrap_or(0);
            let asm_id = (packed >> 32) as usize;
            let method_token = (packed & 0xFFFF_FFFF) as u32;
            let (type_args, method_args) = vm.delegate_args(asm_id, method_token);
            Ok(Some(Value::obj(ObjData::Delegate { asm_id: asm_id as u32, method_token, target: Box::new(target), type_args, method_args, declared: Name::default() })))
        }
        ("System.IO.Path", "GetExtension") => {
            let s = crate::netfx::norm_path(&args[0].to_display_string());
            let ext = Path::new(&s).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            Ok(Some(Value::str(ext)))
        }
        ("System.IO.DirectoryInfo", ".ctor") => {
            let p = crate::netfx::host_path(&args.get(1).map(|v| v.to_display_string()).unwrap_or_default());
            Ok(Some(Value::obj(ObjData::FileInfo { path: p, is_dir: true })))
        }
        ("System.IO.FileInfo", ".ctor") => {
            let p = crate::netfx::host_path(&args.get(1).map(|v| v.to_display_string()).unwrap_or_default());
            Ok(Some(Value::obj(ObjData::FileInfo { path: p, is_dir: false })))
        }
        ("System.IO.FileSystemInfo", "get_Exists")
        | ("System.IO.FileInfo", "get_Exists")
        | ("System.IO.DirectoryInfo", "get_Exists") => {
            let exists = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::FileInfo { path: ref p, is_dir } = *o.lock().unwrap() {
                    if is_dir { Path::new(p).is_dir() } else { Path::new(p).is_file() }
                } else { false }
            } else { false };
            Ok(Some(Value::Bool(exists)))
        }
        ("System.IO.FileSystemInfo", "get_Attributes")
        | ("System.IO.FileInfo", "get_Attributes")
        | ("System.IO.DirectoryInfo", "get_Attributes") => {
            let attr = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::FileInfo { path: ref p, is_dir } = *o.lock().unwrap() {
                    if is_dir || Path::new(p).is_dir() { 0x10 } else { 0x80 } // Directory=0x10, Normal=0x80
                } else { 0x80 }
            } else { 0x80 };
            Ok(Some(Value::I4(attr)))
        }
        ("System.IO.FileSystemInfo", "get_LastWriteTimeUtc")
        | ("System.IO.FileInfo", "get_LastWriteTimeUtc")
        | ("System.IO.DirectoryInfo", "get_LastWriteTimeUtc") => {
            let ticks = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::FileInfo { path: ref p, .. } = *o.lock().unwrap() {
                    fs::metadata(p).and_then(|m| m.modified()).map(system_time_to_ticks).unwrap_or(0)
                } else { 0 }
            } else { 0 };
            Ok(Some(Value::date_k(ticks, crate::datetime::UTC)))
        }
        ("System.IO.FileInfo", "get_Length") => {
            let len = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::FileInfo { path: ref p, .. } = *o.lock().unwrap() {
                    fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0)
                } else { 0 }
            } else { 0 };
            Ok(Some(Value::I8(len)))
        }
        ("System.IO.FileSystemInfo", "get_Name")
        | ("System.IO.FileInfo", "get_Name")
        | ("System.IO.DirectoryInfo", "get_Name") => {
            let name = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::FileInfo { path: ref p, .. } = *o.lock().unwrap() {
                    Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                } else { String::new() }
            } else { String::new() };
            Ok(Some(Value::str(name)))
        }
        ("System.StringComparer", "get_OrdinalIgnoreCase")
        | ("System.StringComparer", "get_Ordinal")
        | ("System.StringComparer", "get_InvariantCultureIgnoreCase") => Ok(Some(Value::I4(1))),
        ("System.Collections.Generic.HashSet`1", ".ctor") => {
            let mut items = Vec::new();
            if let Some(Value::Obj(o)) = args.get(1) {
                if let ObjData::Array { items: arr, .. } | ObjData::List(arr) = &*o.lock().unwrap() {
                    items = arr.clone();
                }
            }
            Ok(Some(Value::obj(ObjData::List(items))))
        }
        ("System.Collections.Generic.HashSet`1", "Add") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref mut items) = *o.lock().unwrap() {
                    items.push(args.get(1).cloned().unwrap_or(Value::Null));
                }
            }
            Ok(Some(Value::I4(1)))
        }
        ("System.Collections.Generic.HashSet`1", "Contains") => {
            let needle = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let mut found = false;
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref items) = *o.lock().unwrap() {
                    found = items.iter().any(|x| x.to_display_string().eq_ignore_ascii_case(&needle));
                }
            }
            Ok(Some(Value::I4(if found { 1 } else { 0 })))
        }
        ("System.IO.DirectoryInfo", "GetDirectories") => {
            let mut items = Vec::new();
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::FileInfo { path: ref p, .. } = *o.lock().unwrap() {
                    if let Ok(rd) = fs::read_dir(p) {
                        for e in rd.flatten() {
                            if e.path().is_dir() {
                                items.push(Value::obj(ObjData::FileInfo {
                                    path: e.path().to_string_lossy().into_owned(),
                                    is_dir: true,
                                }));
                            }
                        }
                    }
                }
            }
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.IO.DirectoryInfo".into(), items })))
        }
        ("System.IO.DirectoryInfo", "GetFiles") => {
            let mut items = Vec::new();
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::FileInfo { path: ref p, .. } = *o.lock().unwrap() {
                    if let Ok(rd) = fs::read_dir(p) {
                        for e in rd.flatten() {
                            if e.path().is_file() {
                                items.push(Value::obj(ObjData::FileInfo {
                                    path: e.path().to_string_lossy().into_owned(),
                                    is_dir: false,
                                }));
                            }
                        }
                    }
                }
            }
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.IO.FileInfo".into(), items })))
        }
        ("System.IO.FileSystemInfo", "get_FullName")
        | ("System.IO.FileInfo", "get_FullName")
        | ("System.IO.DirectoryInfo", "get_FullName") => {
            let p = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::FileInfo { path: ref p, .. } = *o.lock().unwrap() { p.clone() } else { String::new() }
            } else { String::new() };
            Ok(Some(Value::str(p)))
        }
        ("System.Array", "IndexOf") => {
            let needle = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let mut idx = -1i32;
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Array { ref items, .. } = *o.lock().unwrap() {
                    for (i, it) in items.iter().enumerate() {
                        if it.to_display_string() == needle { idx = i as i32; break; }
                    }
                }
            }
            Ok(Some(Value::I4(idx)))
        }

        // ---- Crypto / Convert / BitConverter ----
        ("System.Security.Cryptography.SHA256", "Create")
        | ("System.Security.Cryptography.SHA1", "Create") => Ok(Some(Value::obj(ObjData::Sha256))),
        ("System.Security.Cryptography.HashAlgorithm", "ComputeHash")
        | ("System.Security.Cryptography.SHA256", "ComputeHash")
        | ("System.Security.Cryptography.SHA1", "ComputeHash") => {
            let hash = Sha256::digest(&extract_byte_array(args.get(1)));
            let items: Vec<Value> = hash.iter().map(|&b| Value::I4(b as i32)).collect();
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.Byte".into(), items })))
        }
        ("System.Security.Cryptography.RandomNumberGenerator", "Create") => Ok(Some(Value::obj(ObjData::Rng))),
        ("System.Security.Cryptography.RandomNumberGenerator", "GetBytes") => {
            if let Some(Value::Obj(o)) = args.get(1) {
                if let ObjData::Array { ref mut items, .. } = *o.lock().unwrap() {
                    let mut buf = vec![0u8; items.len()];
                    rand::thread_rng().fill_bytes(&mut buf);
                    for (slot, b) in items.iter_mut().zip(buf.into_iter()) { *slot = Value::I4(b as i32); }
                }
            }
            Ok(None)
        }
        ("System.Security.Cryptography.HashAlgorithmName", "get_SHA256") => Ok(Some(Value::Str("SHA256".into()))),
        ("System.Security.Cryptography.Rfc2898DeriveBytes", ".ctor") => {
            // (password as text or bytes, salt or its size[, iterations[, hash]]). The hash is SHA1 unless given.
            let password = match args.get(1) { Some(v) if !v.is_str() => extract_byte_array(Some(v)), v => v.map(|v| v.to_display_string().into_bytes()).unwrap_or_default() };
            let salt = match args.get(2) { Some(Value::I4(n)) => (0..*n).map(|_| rand::random::<u8>()).collect(), v => extract_byte_array(v) };
            let iterations = args.get(3).map(|v| v.as_i32().max(1) as u32).unwrap_or(1000);
            let hash = args.get(4).map(|h| if h.is_managed() { h.gs("Name") } else { h.to_display_string() }).unwrap_or_else(|| "SHA1".into());
            Ok(Some(Value::obj(ObjData::Pbkdf2 { password: Box::new(password), salt: Box::new(salt), iterations, hash: Box::new(hash), used: 0 })))
        }
        ("System.Security.Cryptography.Rfc2898DeriveBytes", "get_Salt") => {
            let salt = match args.first() { Some(Value::Obj(o)) => match &*o.lock().unwrap() { ObjData::Pbkdf2 { salt, .. } => salt.to_vec(), _ => vec![] }, _ => vec![] };
            Ok(Some(crate::io::array(&salt)))
        }
        ("System.Security.Cryptography.Rfc2898DeriveBytes", "Dispose" | "Reset") => {
            if let Some(Value::Obj(o)) = args.first() { if let ObjData::Pbkdf2 { used, .. } = &mut *o.lock().unwrap() { *used = 0; } }
            Ok(None)
        }
        ("System.Security.Cryptography.Rfc2898DeriveBytes", "GetBytes")
        | ("System.Security.Cryptography.DeriveBytes", "GetBytes") => {
            let len = args.get(1).map(|v| v.as_i32().max(0) as usize).unwrap_or(32);
            let mut out = vec![0u8; len];
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Pbkdf2 { password, salt, iterations, hash, used } = &mut *o.lock().unwrap() {
                    // Every call continues where the last one ended.
                    let mut all = vec![0u8; *used + len];
                    match hash.to_ascii_uppercase().as_str() {
                        "SHA256" => pbkdf2::pbkdf2::<Hmac<Sha256>>(password, salt, *iterations, &mut all),
                        "SHA384" => pbkdf2::pbkdf2::<Hmac<sha2::Sha384>>(password, salt, *iterations, &mut all),
                        "SHA512" => pbkdf2::pbkdf2::<Hmac<sha2::Sha512>>(password, salt, *iterations, &mut all),
                        _ => pbkdf2::pbkdf2::<Hmac<sha1::Sha1>>(password, salt, *iterations, &mut all),
                    }.map_err(|e| format!("PBKDF2 error: {}", e))?;
                    out = all.split_off(*used);
                    *used += len;
                }
            }
            let items: Vec<Value> = out.into_iter().map(|b| Value::I4(b as i32)).collect();
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.Byte".into(), items })))
        }
        ("System.Convert", "ToBase64String") => {
            Ok(Some(Value::str(base64::engine::general_purpose::STANDARD.encode(extract_byte_array(args.first())))))
        }
        ("System.Convert", "FromBase64String") => {
            let bytes = base64::engine::general_purpose::STANDARD.decode(args[0].to_display_string().trim()).unwrap_or_default();
            let items: Vec<Value> = bytes.into_iter().map(|b| Value::I4(b as i32)).collect();
            Ok(Some(Value::obj(ObjData::Array { elem_type: "System.Byte".into(), items })))
        }
        ("System.BitConverter", "ToString") => {
            let parts: Vec<String> = extract_byte_array(args.first()).iter().map(|b| format!("{:02X}", b)).collect();
            Ok(Some(Value::str(parts.join("-"))))
        }

        // ---- Newtonsoft.Json ----
        ("Newtonsoft.Json.JsonConvert", "SerializeObject") => {
            let j = args.first().cloned().unwrap_or(Value::Null).to_json();
            let pretty = args.get(1).map(|v| v.as_i32() == 1).unwrap_or(false);
            let s = if pretty { serde_json::to_string_pretty(&j) } else { serde_json::to_string(&j) }
                .unwrap_or_else(|_| "null".into());
            Ok(Some(Value::str(s)))
        }
        ("Newtonsoft.Json.JsonConvert", "DeserializeObject") => {
            let parsed: serde_json::Value = serde_json::from_str(&args.first().map(|v| v.to_display_string()).unwrap_or_default())
                .unwrap_or(serde_json::Value::Null);
            Ok(Some(json_to_managed_object("System.Object", &parsed)))
        }
        ("Newtonsoft.Json.JsonSerializerSettings", ".ctor") => {
            Ok(Some(Value::obj(ObjData::Managed { type_name: "Newtonsoft.Json.JsonSerializerSettings".into(), targs: Default::default(), fields: Default::default() })))
        }
        ("Newtonsoft.Json.JsonSerializerSettings", "set_StringEscapeHandling") => Ok(None),
        ("Newtonsoft.Json.Linq.JObject", "Parse") => {
            let parsed: serde_json::Value = serde_json::from_str(&args.first().map(|v| v.to_display_string()).unwrap_or_default())
                .unwrap_or(serde_json::Value::Object(Default::default()));
            Ok(Some(Value::obj(ObjData::Json(parsed))))
        }
        ("Newtonsoft.Json.Linq.JObject", "get_Item") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Json(ref j) = *o.lock().unwrap() {
                    if let Some(child) = j.get(&key) {
                        return Ok(Some(Value::obj(ObjData::Json(child.clone()))));
                    }
                }
            }
            Ok(Some(Value::Null))
        }
        ("Newtonsoft.Json.Linq.JToken", "ToObject") | ("Newtonsoft.Json.Linq.JObject", "ToObject") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Json(ref j) = *o.lock().unwrap() {
                    return Ok(Some(json_to_managed_object("HearthFileManager.engine.obConfig", j)));
                }
            }
            Ok(Some(Value::Null))
        }
        ("Newtonsoft.Json.Linq.JToken", "op_Explicit") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Json(ref j) = *o.lock().unwrap() {
                    return Ok(Some(match j {
                        serde_json::Value::String(s) => Value::str(s.clone()),
                        serde_json::Value::Null => Value::Null,
                        other => Value::str(other.to_string()),
                    }));
                }
            }
            Ok(Some(Value::Null))
        }

        // ---- System.Web.UI (Classic Web Forms PoC) ----
        ("System.Web.UI.Page", ".ctor") => Ok(None),
        ("System.Web.UI.Page", "get_IsPostBack") => {
            let is_pb = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Managed { ref fields, .. } = *o.lock().unwrap() {
                    fields.get("__is_postback").map(|v| v.as_bool()).unwrap_or(false)
                } else { false }
            } else { false };
            Ok(Some(Value::I4(if is_pb { 1 } else { 0 })))
        }
        ("System.Web.UI.WebControls.TextBox", "get_Text")
        | ("System.Web.UI.WebControls.Label", "get_Text")
        | ("System.Web.UI.WebControls.Button", "get_Text") => {
            let txt = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Managed { ref fields, .. } = *o.lock().unwrap() {
                    fields.get("Text").map(|v| v.to_display_string()).unwrap_or_default()
                } else { String::new() }
            } else { String::new() };
            Ok(Some(Value::str(txt)))
        }
        ("System.Web.UI.WebControls.TextBox", "set_Text")
        | ("System.Web.UI.WebControls.Label", "set_Text")
        | ("System.Web.UI.WebControls.Button", "set_Text") => {
            let txt = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::Managed { ref mut fields, .. } = *o.lock().unwrap() {
                    fields.insert("Text", Value::str(txt));
                }
            }
            Ok(None)
        }

        // ---- System.Web backed directly by rusthttp::ambient! ----
        ("System.Web.Hosting.HostingEnvironment", "MapPath") => {
            let vp = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let rel = vp.trim().trim_start_matches('~').trim_start_matches('/').trim_start_matches('\\');
            let mut p = vm.app_root.clone();
            for seg in rel.split(|c| c == '/' || c == '\\') {
                if !seg.is_empty() && seg != "." { p.push(seg); }
            }
            Ok(Some(Value::str(p.to_string_lossy().into_owned())))
        }
        ("System.Web.HttpUtility", "HtmlEncode") | ("System.Web.HttpUtility", "HtmlAttributeEncode") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            Ok(Some(Value::str(utility::html_encode(&s))))
        }
        ("System.Web.HttpUtility", "HtmlDecode") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let decoded = s
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&apos;", "'")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&nbsp;", "\u{00A0}")
                .replace("&amp;", "&");
            Ok(Some(Value::str(decoded)))
        }
        ("System.Web.HttpUtility", "UrlEncode") | ("System.Uri", "EscapeDataString") => {
            let s = args.first().map(|v| v.to_display_string()).unwrap_or_default();
            let mut out = String::with_capacity(s.len());
            for b in s.bytes() {
                if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                    out.push(b as char);
                } else {
                    out.push_str(&format!("%{:02X}", b));
                }
            }
            Ok(Some(Value::str(out)))
        }
        ("System.Web.HttpContext", "get_Current") => Ok(Some(Value::obj(ObjData::HttpContextMarker))),
        ("System.Web.HttpContext", "get_Request") | ("System.Web.HttpApplication", "get_Request") => {
            Ok(Some(Value::obj(ObjData::HttpRequestMarker)))
        }
        ("System.Web.HttpContext", "get_Response") | ("System.Web.HttpApplication", "get_Response") => {
            Ok(Some(Value::obj(ObjData::HttpResponseMarker)))
        }
        ("System.Web.HttpContext", "get_Items") => Ok(Some(Value::obj(ObjData::HttpItemsMarker))),
        ("System.Web.HttpContext", "get_ApplicationInstance") => Ok(Some(Value::obj(ObjData::HttpApplicationMarker))),
        ("System.Web.HttpApplication", ".ctor") => Ok(None),
        ("System.Web.HttpApplication", "CompleteRequest") => {
            vm.request_completed = true;
            Ok(None)
        }

        // HttpContext.Items (stores managed Value objects like obUser)
        ("System.Collections.IDictionary", "get_Item") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            Ok(Some(vm.http_items.get(&key).cloned().unwrap_or(Value::Null)))
        }
        ("System.Collections.IDictionary", "set_Item") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let val = args.get(2).cloned().unwrap_or(Value::Null);
            vm.http_items.insert(key, val);
            Ok(None)
        }
        ("System.Collections.IDictionary", "Remove") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            vm.http_items.remove(&key);
            Ok(None)
        }

        // HttpRequest -> rusthttp::ambient
        ("System.Web.HttpRequest", "get_Path") => {
            let p = ambient::with(|ctx| ctx.request.path());
            Ok(Some(Value::str(p)))
        }
        ("System.Web.HttpRequest", "get_HttpMethod") => {
            let m = ambient::with(|ctx| ctx.request.http_method().to_string());
            Ok(Some(Value::str(m)))
        }
        ("System.Web.HttpRequest", "get_UserHostAddress") => {
            let ip = ambient::with(|ctx| ctx.request.user_host_address());
            Ok(Some(Value::str(ip)))
        }
        ("System.Web.HttpRequest", "get_Headers") => {
            Ok(Some(Value::obj(ObjData::NameValueMarker(NameValueKind::Headers))))
        }
        ("System.Web.HttpRequest", "get_Form") => {
            Ok(Some(Value::obj(ObjData::NameValueMarker(NameValueKind::Form))))
        }
        ("System.Web.HttpRequest", "get_QueryString") => {
            Ok(Some(Value::obj(ObjData::NameValueMarker(NameValueKind::QueryString))))
        }
        ("System.Web.HttpRequest", "get_Unvalidated") => {
            Ok(Some(Value::obj(ObjData::HttpRequestMarker)))
        }
        ("System.Web.UnvalidatedRequestValues", "get_Form") => {
            Ok(Some(Value::obj(ObjData::NameValueMarker(NameValueKind::Form))))
        }
        ("System.Collections.Specialized.NameValueCollection", "get_Item") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let kind = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::NameValueMarker(k) = *o.lock().unwrap() { Some(k) } else { None }
            } else { None };
            let val = match kind {
                Some(NameValueKind::Headers) => ambient::with(|ctx| ctx.request.header(&key).map(|s| s.to_string())),
                Some(NameValueKind::Form) => ambient::with(|ctx| ctx.request.form().get(&key).map(|s| s.to_string())),
                Some(NameValueKind::QueryString) => ambient::with(|ctx| ctx.request.query_string().get(&key).map(|s| s.to_string())),
                None => None,
            };
            Ok(Some(val.map(Value::str).unwrap_or(Value::Null)))
        }
        ("System.Web.HttpRequest", "get_Url") => {
            let u = ambient::with(|ctx| {
                let host = ctx.request.host();
                let host = if host.is_empty() { "localhost" } else { host };
                format!("http://{}{}", host, ctx.request.raw_url())
            });
            Ok(Some(Value::obj(ObjData::Uri(u))))
        }
        ("System.Web.HttpRequest", "get_IsLocal") => {
            let is_local = ambient::with(|ctx| {
                ctx.request.remote_addr().map(|a| a.ip().is_loopback()).unwrap_or(true)
            });
            Ok(Some(Value::I4(if is_local { 1 } else { 0 })))
        }
        ("System.Web.HttpRequest", "get_IsSecureConnection") => Ok(Some(Value::I4(0))),
        ("System.Web.HttpRequest", "get_Cookies") => {
            Ok(Some(Value::obj(ObjData::HttpCookieCollectionMarker { is_response: false })))
        }
        ("System.Web.HttpRequest", "get_Item") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let val = ambient::with(|ctx| ctx.request.item(&key).map(|s| s.to_string()));
            Ok(Some(val.map(Value::str).unwrap_or(Value::Null)))
        }

        // Cookies -> rusthttp
        ("System.Web.HttpCookieCollection", "get_Item") => {
            let key = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let val = ambient::with(|ctx| ctx.request.cookies().get(&key).map(|s| s.to_string()));
            if let Some(v) = val {
                Ok(Some(Value::cookie(key, v, false, false, 0, None)))
            } else {
                Ok(Some(Value::Null))
            }
        }
        ("System.Web.HttpCookieCollection", "Add")
        | ("System.Web.HttpCookieCollection", "Set") => {
            if let Some(Value::Obj(ck)) = args.get(1) {
                if let ObjData::HttpCookie { ref name, ref value, ref path, http_only, secure, same_site, ref expires_ticks } = *ck.lock().unwrap() {
                    let mut c = HttpCookie::new(name.to_string(), value.to_string())
                        .with_path(path.to_string())
                        .with_http_only(http_only)
                        .with_secure(secure);
                    if let Some(t) = expires_ticks {
                        c = c.with_expires(ticks_to_system_time(**t));
                    }
                    c = match same_site {
                        1 => c.with_same_site(SameSite::Lax),
                        2 => c.with_same_site(SameSite::Strict),
                        _ => c,
                    };
                    ambient::with(|ctx| ctx.response.set_cookie(c));
                }
            }
            Ok(None)
        }
        ("System.Web.HttpCookie", ".ctor") => {
            let name = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let value = args.get(2).map(|v| v.to_display_string()).unwrap_or_default();
            let http_only = crate::webforms::services::flag(vm, "system.web/httpCookies", "httpOnlyCookies");
            let secure = crate::webforms::services::flag(vm, "system.web/httpCookies", "requireSSL");
            Ok(Some(Value::cookie(name, value, http_only, secure, 0, None)))
        }
        ("System.Web.HttpCookie", "get_Value") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::HttpCookie { ref value, .. } = *o.lock().unwrap() {
                    return Ok(Some(Value::str(value.as_str())));
                }
            }
            Ok(Some(Value::Null))
        }
        ("System.Web.HttpCookie", "set_HttpOnly") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::HttpCookie { ref mut http_only, .. } = *o.lock().unwrap() {
                    *http_only = args.get(1).map(|v| v.as_bool()).unwrap_or(false);
                }
            }
            Ok(None)
        }
        ("System.Web.HttpCookie", "set_Path") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::HttpCookie { ref mut path, .. } = *o.lock().unwrap() {
                    **path = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
                }
            }
            Ok(None)
        }
        ("System.Web.HttpCookie", "set_Secure") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::HttpCookie { ref mut secure, .. } = *o.lock().unwrap() {
                    *secure = args.get(1).map(|v| v.as_bool()).unwrap_or(false);
                }
            }
            Ok(None)
        }
        ("System.Web.HttpCookie", "set_SameSite") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::HttpCookie { ref mut same_site, .. } = *o.lock().unwrap() {
                    *same_site = args.get(1).map(|v| v.as_i32()).unwrap_or(0);
                }
            }
            Ok(None)
        }
        ("System.Web.HttpCookie", "set_Expires") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::HttpCookie { ref mut expires_ticks, .. } = *o.lock().unwrap() {
                    *expires_ticks = args.get(1).and_then(|v| v.utc_ticks()).map(Box::new);
                }
            }
            Ok(None)
        }

        // HttpResponse -> rusthttp::ambient
        ("System.Web.HttpRuntime", "get_UsingIntegratedPipeline") => {
            Ok(Some(Value::Bool(true)))
        }
        ("System.Web.HttpApplication", "get_Context") => {
            Ok(Some(Value::obj(ObjData::HttpContextMarker)))
        }
        ("System.Web.HttpApplication", "get_Server") => {
            Ok(Some(Value::managed("System.Web.HttpServerUtility")))
        }
        ("System.Web.HttpServerUtility", "MapPath") => {
            let p = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            Ok(Some(Value::str(crate::webforms::services::map_path(vm, &p))))
        }
        ("System.Web.HttpResponse", "Clear") | ("System.Web.HttpResponse", "ClearContent") => {
            ambient::with(|ctx| ctx.response.clear());
            Ok(None)
        }
        ("System.Web.HttpResponse", "set_ContentType") => {
            let ct = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            ambient::with(|ctx| ctx.response.content_type = ct);
            Ok(None)
        }
        ("System.Web.HttpResponse", "set_StatusCode") => {
            let code = args.get(1).map(|v| v.as_i32() as u16).unwrap_or(200);
            ambient::with(|ctx| ctx.response.status_code = code);
            Ok(None)
        }
        ("System.Web.HttpResponse", "get_StatusCode") => {
            let code = ambient::with(|ctx| ctx.response.status_code as i32);
            Ok(Some(Value::I4(code)))
        }
        ("System.Web.HttpResponse", "get_Headers") => {
            Ok(Some(Value::obj(ObjData::NameValueMarker(NameValueKind::Headers))))
        }
        ("System.Collections.Specialized.NameValueCollection", "Remove") => Ok(None),
        ("System.Collections.Specialized.NameValueCollection", "set_Item") => {
            let k = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let v = args.get(2).map(|v| v.to_display_string()).unwrap_or_default();
            ambient::with(|ctx| ctx.response.set_header(&k, v));
            Ok(None)
        }
        ("System.Web.HttpResponse", "Write") => {
            let text = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            ambient::with(|ctx| ctx.response.write(text));
            Ok(None)
        }
        ("System.Web.HttpResponse", "Redirect") => {
            let loc = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            ambient::with(|ctx| ctx.response.redirect(&loc));
            Ok(None)
        }
        ("System.Web.HttpResponse", "get_Cookies") => {
            Ok(Some(Value::obj(ObjData::HttpCookieCollectionMarker { is_response: true })))
        }
        ("System.Web.HttpResponse", "set_TrySkipIisCustomErrors")
        | ("System.Web.HttpResponse", "Flush")
        | ("System.Web.HttpResponse", "set_SuppressContent")
        | ("System.Web.HttpResponse", "set_BufferOutput") => Ok(None),
        ("System.Web.HttpResponse", "AddHeader") | ("System.Web.HttpResponse", "AppendHeader") => {
            let name = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let val = args.get(2).map(|v| v.to_display_string()).unwrap_or_default();
            ambient::with(|ctx| ctx.response.set_header(&name, val));
            Ok(None)
        }
        ("System.Web.HttpResponse", "TransmitFile") | ("System.Web.HttpResponse", "WriteFile") => {
            let path = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let _ = ambient::with(|ctx| ctx.response.transmit_file(Path::new(&path)));
            Ok(None)
        }
        ("System.Web.HttpResponse", "get_Cache") => Ok(Some(Value::obj(ObjData::HttpCacheMarker))),
        ("System.Web.HttpCachePolicy", "SetCacheability") | ("System.Web.HttpCachePolicy", "SetMaxAge") => Ok(None),

        _ => Err(format!("Unimplemented external method: {}::{}", class_name, method_name)),
    }
}

fn extract_char_array(v: Option<&Value>) -> Vec<char> {
    let mut out = Vec::new();
    match v {
        Some(Value::I4(c)) => { if let Some(ch) = char::from_u32(*c as u32) { out.push(ch); } }
        Some(Value::Obj(o)) => {
            if let ObjData::Array { ref items, .. } = *o.lock().unwrap() {
                for it in items { if let Some(ch) = char::from_u32(it.as_i32() as u32) { out.push(ch); } }
            }
        }
        _ => {}
    }
    out
}

fn extract_byte_array(v: Option<&Value>) -> Vec<u8> {
    if let Some(Value::Obj(o)) = v {
        if let ObjData::Array { ref items, .. } = *o.lock().unwrap() {
            return items.iter().map(|x| x.as_i32() as u8).collect();
        }
    }
    Vec::new()
}

fn extract_ticks(v: &Value) -> i64 {
    if let Value::Obj(o) = v {
        match *o.lock().unwrap() {
            ObjData::DateTime(t, _) | ObjData::TimeSpan(t) => return t,
            _ => {}
        }
    }
    0
}
