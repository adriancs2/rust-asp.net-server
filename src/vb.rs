//! Microsoft.VisualBasic: the helpers that the VB compiler and VB code call.
use crate::bcl::Ret;
use crate::value::{ObjData, Value, ObjRef};
use crate::vm::{throw, Vm};

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
    let some = |v: Value| Some(Ok(Some(v)));
    let st = |s: String| Some(Ok(Some(Value::str(s))));
    let yes = |b: bool| Some(Ok(Some(Value::Bool(b))));
    let int = |n: i32| Some(Ok(Some(Value::I4(n))));
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let n = |i: usize| args.get(i).map(|v| v.as_i32()).unwrap_or(0);
    let left = |t: &str, k: i32| t.chars().take(k.max(0) as usize).collect::<String>();
    let is_num = |t: &str| !t.trim().is_empty() && t.trim().replace(',', "").parse::<f64>().is_ok();
    match (class.strip_prefix("Microsoft.VisualBasic.")?, name) {
        ("Strings", "Len") => int(s(0).encode_utf16().count() as i32),
        ("Strings", "Left") => st(left(&s(0), n(1))),
        ("Strings", "Right") => { let t: Vec<char> = s(0).chars().collect(); st(t[t.len().saturating_sub(n(1).max(0) as usize)..].iter().collect()) }
        ("Strings", "Mid") => st(s(0).chars().skip((n(1) - 1).max(0) as usize).take(if args.len() > 2 { n(2).max(0) as usize } else { usize::MAX }).collect()),
        ("Strings", "Trim") => st(s(0).trim_matches(' ').into()), ("Strings", "LTrim") => st(s(0).trim_start_matches(' ').into()), ("Strings", "RTrim") => st(s(0).trim_end_matches(' ').into()),
        ("Strings", "LCase") => st(s(0).to_lowercase()), ("Strings", "UCase") => st(s(0).to_uppercase()),
        ("Strings", "Asc" | "AscW") => int(match &args[0] { Value::Str(t) => t.encode_utf16().next().unwrap_or(0) as i32, v => v.as_i32() }),
        ("Strings", "Chr" | "ChrW") => some(Value::Char(n(0) as u16)),
        ("Strings", "Space") => st(" ".repeat(n(0).max(0) as usize)),
        ("Strings", "InStr") => { let k = !args[0].is_str() as usize; let (t, f) = (s(k), s(k + 1)); let from = if k == 1 { (n(0) - 1).max(0) as usize } else { 0 }; let (t, f) = if n(k + 2) == 1 { (t.to_lowercase(), f.to_lowercase()) } else { (t, f) }; let skip: String = t.chars().take(from).collect(); int(t[skip.len()..].find(&f).map(|i| (skip.chars().count() + t[skip.len()..skip.len() + i].chars().count() + 1) as i32).unwrap_or(0)) }
        ("Strings", "Replace") => {
            // (expression, find, replacement, start, count, compare)
            let (t, f, r) = (s(0), s(1), s(2));
            let t: String = t.chars().skip((args.get(3).map(|v| v.as_i32()).unwrap_or(1) - 1).max(0) as usize).collect();
            let count = args.get(4).map(|v| v.as_i32()).unwrap_or(-1);
            if f.is_empty() { return st(t); }
            let re = tri!(crate::netregex::Re::cached(&regex::escape(&f), (n(5) == 1) as i32).map_err(|e| e.to_string()));
            let u: Vec<u16> = t.encode_utf16().collect();
            let (mut out, mut at) = (String::new(), 0);
            for m in re.all(&u).into_iter().take(if count < 0 { usize::MAX } else { count as usize }) { out.push_str(&String::from_utf16_lossy(&u[at..m[0][0].0])); out.push_str(&r); at = m[0][0].1; }
            st(out + &String::from_utf16_lossy(&u[at..]))
        }
        ("Strings", "Split") => { let d = if args.len() > 1 { s(1) } else { " ".into() }; let limit = args.get(2).map(|v| v.as_i32()).unwrap_or(-1); let t = s(0); let l: Vec<Value> = if d.is_empty() { vec![Value::str(t)] } else if limit > 0 { t.splitn(limit as usize, &d).map(Value::str).collect() } else { t.split(&d).map(Value::str).collect() }; some(Value::array("System.String", l)) }
        ("Strings", "Join") => st(args[0].items().iter().map(|v| v.to_display_string()).collect::<Vec<_>>().join(&if args.len() > 1 { s(1) } else { " ".into() })),
        ("Strings", "StrReverse") => st(s(0).chars().rev().collect()),
        ("Strings", "Format") => Some(vm.string_format(&format!("{{0:{}}}", s(1)), &args[..1]).map(|t| Some(Value::str(t)))),
        ("Information" | "CompilerServices.Versioned", "IsNumeric") => yes(match &args[0] { Value::Str(t) => is_num(t), Value::Null | Value::Obj(_) => false, _ => true }),
        ("Information", "IsNothing") => yes(args[0].is_null()),
        ("Information", "IsDBNull") => yes(args[0].ftype() == "System.DBNull"),
        ("Information", "IsArray") => yes(matches!(&args[0], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { .. }))),
        ("Information", "IsDate") => yes(args[0].ticks().is_some() || crate::format::parse_date(&s(0)).is_some()),
        ("Information", "UBound") => int(args[0].items().len() as i32 - 1), ("Information", "LBound") => int(0),
        ("Interaction", "IIf") => some(if args[0].as_bool() { args[1].clone() } else { args[2].clone() }),
        ("DateAndTime", "get_Now" | "get_Today") => Some(vm.external("System.DateTime", name, vec![], None)),
        ("CompilerServices.Operators", "CompareString") => { let (a, b) = (s(0), s(1)); int(if args[2].as_bool() { a.to_lowercase().cmp(&b.to_lowercase()) } else { a.cmp(&b) } as i32) }
        ("CompilerServices.Operators", "ConcatenateObject") => st(s(0) + &s(1)),
        ("CompilerServices.Operators", "ConditionalCompareObjectEqual" | "CompareObjectEqual") => yes(args[0].equals(&args[1]) || s(0) == s(1)),
        ("CompilerServices.Operators", "ConditionalCompareObjectNotEqual" | "CompareObjectNotEqual") => yes(!(args[0].equals(&args[1]) || s(0) == s(1))),
        ("CompilerServices.Conversions", "ToGenericParameter") => some(args[0].clone()),
        ("CompilerServices.Conversions", "ToChar") => some(match &args[0] { Value::Str(t) => Value::Char(t.encode_utf16().next().unwrap_or(0)), v => Value::Char(v.as_i32() as u16) }),
        ("CompilerServices.Conversions", "ToString") => { let v = tri!(vm.read_maybe_ref(&args[0])); if v.is_null() { some(v) } else { Some(vm.to_s(&v).map(|t| Some(Value::str(t)))) } }
        ("CompilerServices.Conversions", _) => {
            let ty = match name.strip_prefix("To")? { "Integer" => "System.Int32", "Long" => "System.Int64", "Short" => "System.Int16", "Byte" => "System.Byte", "Single" => "System.Single", "Double" => "System.Double", "Decimal" => "System.Decimal", "Boolean" => "System.Boolean", "Date" => "System.DateTime", _ => return None };
            // VB reads numbers out of text for every numeric type, and "0" or "-1" as a Boolean.
            let v = match &args[0] { Value::Str(t) if ty != "System.DateTime" && is_num(t) => Value::R8(t.trim().replace(',', "").parse().unwrap()), v => v.clone() };
            match vm.convert(&v, ty) { Ok(v) => some(v), Err(_) => Some(throw("System.InvalidCastException", format!("Conversion from string \"{}\" to type '{}' is not valid.", s(0), name.trim_start_matches("To")))) }
        }
        ("CompilerServices.ProjectData", _) => Some(Ok(None)),
        ("CompilerServices.Utils", "CopyArray") => { if !args[0].is_null() { let src = args[0].items(); args[1].edit_items(|d| for (i, v) in src.into_iter().enumerate() { if i < d.len() { d[i] = v; } }); } some(args[1].clone()) }
        ("MyServices.Internal.ContextValue`1", ".ctor") => some(Value::managed(class)),
        // Per request, as in a web application
        ("MyServices.Internal.ContextValue`1", _) => {
            let key = if let Value::Obj(o) = &args[0] { Value::str(format!("$my{:p}", ObjRef::as_ptr(o))) } else { return None };
            if name == "set_Value" { vm.web.request_items.map(|m| m.set(key, args[1].clone())); return Some(Ok(None)); }
            some(vm.web.request_items.map(|m| m.get(&key)).flatten().unwrap_or(Value::Null))
        }
        ("Devices.Computer" | "ApplicationServices.ApplicationBase" | "ApplicationServices.WebUser", ".ctor") => if args[0].is_managed() { Some(Ok(None)) } else { some(Value::managed(class)) },
        // One-based, with optional text keys
        ("Collection", _) => {
            let this = &args[0];
            let find = |k: &Value| match k { Value::Str(t) => this.f("$names").items().iter().position(|x| x.to_display_string().eq_ignore_ascii_case(t)), k => Some(k.as_i32() as usize).filter(|i| *i >= 1).map(|i| i - 1) };
            match name {
                ".ctor" => { let c = if this.is_managed() { this.clone() } else { Value::managed(class) }; c.setf("$items", Value::list(vec![])); c.setf("$names", Value::list(vec![])); if this.is_managed() { Some(Ok(None)) } else { some(c) } }
                "Add" => { let at = args.get(3).filter(|v| !v.is_null()).and_then(&find).or_else(|| args.get(4).filter(|v| !v.is_null()).and_then(&find).map(|i| i + 1)).unwrap_or(this.items().len()); this.f("$items").edit_items(|l| l.insert(at, args[1].clone())); let k = args.get(2).cloned().unwrap_or(Value::Null); this.f("$names").edit_items(|l| l.insert(at, k)); Some(Ok(None)) }
                "get_Count" => int(this.items().len() as i32),
                "get_Item" => match find(&args[1]).and_then(|i| this.items().get(i).cloned()) { Some(v) => some(v), None => Some(throw(if args[1].is_str() { "System.ArgumentException" } else { "System.IndexOutOfRangeException" }, "Collection index must be in the range 1 to the size of the collection.")) },
                "Contains" => yes(find(&args[1]).map(|i| i < this.items().len()).unwrap_or(false)),
                "Remove" => { if let Some(i) = find(&args[1]).filter(|i| *i < this.items().len()) { this.f("$items").edit_items(|l| l.remove(i)); this.f("$names").edit_items(|l| l.remove(i)); } Some(Ok(None)) }
                "Clear" => { for f in ["$items", "$names"] { this.f(f).edit_items(|l| l.clear()); } Some(Ok(None)) }
                "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: this.items(), index: -1 })),
                _ => None,
            }
        }
        _ => None,
    }
}
