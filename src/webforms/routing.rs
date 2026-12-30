//! System.Web.Routing: the route table, URL patterns, and the step of the pipeline that maps a request to a handler.
use crate::bcl::Ret;
use crate::tasks;
use crate::value::{ObjData, Value};
use crate::vm::{throw, Vm};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
const VOID: Option<Ret> = Some(Ok(None));
const NS: &str = "System.Web.Routing.";

// ---- URL patterns ----

enum Part { Text(String), Param(String), Rest(String) }

/// `a/{b}.{c}/{*d}` -> parts by segment
fn pattern(url: &str) -> Vec<Vec<Part>> {
    url.split('/').filter(|s| !s.is_empty()).map(|seg| {
        let (mut out, mut rest) = (Vec::new(), seg);
        while let Some(i) = rest.find('{') {
            if i > 0 { out.push(Part::Text(rest[..i].into())); }
            let end = rest[i..].find('}').map(|e| e + i).unwrap_or(rest.len() - 1);
            let n = &rest[i + 1..end];
            out.push(match n.strip_prefix('*') { Some(n) => Part::Rest(n.into()), None => Part::Param(n.into()) });
            rest = &rest[end + 1..];
        }
        if !rest.is_empty() { out.push(Part::Text(rest.into())); }
        out
    }).collect()
}

fn unescape(s: &str) -> String { rusthttp::utility::url_decode(&s.replace('+', "%2B")) }

/// Matches one segment with several parts from right to left, as ASP.NET does.
fn segment(parts: &[Part], text: &str, out: &mut Vec<(String, String)>) -> bool {
    if let [Part::Text(t)] = parts { return t.eq_ignore_ascii_case(text); }
    let (mut end, mut open): (usize, Option<&String>) = (text.len(), None);
    let low = text.to_ascii_lowercase();
    for (k, p) in parts.iter().enumerate().rev() {
        match p {
            Part::Text(t) => {
                // A literal between parameters leaves at least one character for the one on its right.
                let limit = if open.is_some() && end > 0 { end - 1 } else { end };
                let Some(at) = low.get(..limit).and_then(|l| l.rfind(&t.to_ascii_lowercase())) else { return false };
                if open.is_none() && at + t.len() != end { return false; }
                if let Some(n) = open.take() { out.push((n.clone(), text[at + t.len()..end].to_string())); }
                end = at;
                if k == 0 && at != 0 { return false; }
            }
            Part::Param(n) | Part::Rest(n) => open = Some(n),
        }
    }
    if let Some(n) = open { if end == 0 { return false; } out.push((n.clone(), text[..end].to_string())); end = 0; }
    end == 0
}

/// The values that `path` gives to the parameters of `url`; missing trailing ones need a default.
fn matches(url: &str, path: &str, default: &dyn Fn(&str) -> bool) -> Option<Vec<(String, String)>> {
    let want = pattern(url);
    let have: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let mut out = Vec::new();
    for (i, seg) in want.iter().enumerate() {
        if let [Part::Rest(n)] = seg.as_slice() {
            if i < have.len() { out.push((n.clone(), have[i..].join("/"))); }
            return Some(out);
        }
        match have.get(i) {
            Some(t) => if !segment(seg, t, &mut out) { return None; },
            None => match seg.as_slice() { [Part::Param(n)] if default(n) => {} _ => return None },
        }
    }
    (have.len() <= want.len()).then_some(out)
}

// ---- Objects ----

fn dict(from: Option<&Value>) -> Value {
    let m = Value::new_map(true);
    for (k, v) in from.and_then(|d| d.map(|x| x.pairs())).unwrap_or_default() { m.map(|d| d.set(k, v)); }
    Value::managed(&format!("{}RouteValueDictionary", NS)).with_raw("$map", m)
}

fn lookup(d: &Value, k: &str) -> Option<Value> { d.map(|m| m.get(&Value::str(k))).flatten() }

/// Path of the request that a context stands for, relative to the application and without a leading slash.
fn path_of(vm: &mut Vm, ctx: &Value) -> Result<String, String> {
    let r = vm.call_method(ctx, "get_Request", vec![])?;
    let a = vm.call_method(&r, "get_AppRelativeCurrentExecutionFilePath", vec![])?.to_display_string();
    let i = vm.call_method(&r, "get_PathInfo", vec![])?.to_display_string();
    Ok(format!("{}{}", a.trim_start_matches("~/"), i))
}

fn route_data(vm: &mut Vm, route: &Value, ctx: &Value) -> Result<Value, String> {
    let path = path_of(vm, ctx)?;
    let defaults = route.get("Defaults");
    let Some(found) = matches(&route.gs("Url"), &path, &|n| lookup(&defaults, n).is_some()) else { return Ok(Value::Null) };
    let values = dict(None);
    for (k, v) in found { values.map(|m| m.set(Value::str(k), Value::str(unescape(&v)))); }
    for (k, v) in defaults.map(|m| m.pairs()).unwrap_or_default() { values.map(|m| if m.get(&k).is_none() { m.set(k, v); }); }
    for (k, c) in route.get("Constraints").map(|m| m.pairs()).unwrap_or_default() {
        if !vm.call_method(route, "ProcessConstraint", vec![ctx.clone(), c, k, values.clone(), Value::I4(0)])?.as_bool() { return Ok(Value::Null); }
    }
    let tokens = route.get("DataTokens");
    Ok(Value::managed(&format!("{}RouteData", NS)).with("Route", route.clone()).with("RouteHandler", route.get("RouteHandler")).with("Values", values).with("DataTokens", dict(Some(&tokens))))
}

fn constraint(vm: &mut Vm, route: &Value, a: &[Value]) -> Result<bool, String> {
    let (ctx, c, name, values) = (&a[1], &a[2], a[3].to_display_string(), &a[4]);
    if !c.is_str() { return Ok(vm.call_method(c, "Match", vec![ctx.clone(), route.clone(), a[3].clone(), values.clone(), a[5].clone()])?.as_bool()); }
    let v = lookup(values, &name).unwrap_or(Value::Null);
    let text = vm.to_s(&v)?;
    let re = format!("^({})$", c.to_display_string());
    Ok(vm.external("System.Text.RegularExpressions.Regex", "IsMatch", vec![Value::str(text), Value::str(re), Value::I4(1 | 512)], None)?.unwrap_or(Value::Null).as_bool())
}

/// URL for the given values. None when a parameter has no value.
fn build(route: &Value, ambient: &Value, values: &Value) -> Option<String> {
    let defaults = route.get("Defaults");
    let mut used = Vec::new();
    let mut segs: Vec<(String, bool)> = Vec::new(); // text, whether it equals its defaults
    for seg in pattern(&route.gs("Url")) {
        let (mut t, mut plain) = (String::new(), true);
        for p in &seg {
            match p {
                Part::Text(x) => { t.push_str(x); plain = false; }
                Part::Param(n) | Part::Rest(n) => {
                    used.push(n.to_ascii_lowercase());
                    let given = lookup(values, n).or_else(|| lookup(ambient, n)).filter(|v| !v.to_display_string().is_empty());
                    let d = lookup(&defaults, n);
                    let v = given.or_else(|| d.clone())?;
                    if d.map(|d| !d.to_display_string().eq_ignore_ascii_case(&v.to_display_string())).unwrap_or(true) { plain = false; }
                    if v.is_managed() { continue; }
                    let e = |s: &str| s.bytes().map(|b| match b { b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b'$' | b'(' | b')' | b'!' | b'*' | b'@' | b'\'' => (b as char).to_string(), b => format!("%{:02X}", b) }).collect::<String>();
                    t.push_str(&e(&v.to_display_string()));
                }
            }
        }
        segs.push((t, plain));
    }
    for (k, d) in defaults.map(|m| m.pairs()).unwrap_or_default() {
        let k = k.to_display_string();
        if used.contains(&k.to_ascii_lowercase()) { continue; }
        // A default without a place in the URL has to agree with the value.
        if lookup(values, &k).map(|v| !v.to_display_string().eq_ignore_ascii_case(&d.to_display_string())).unwrap_or(false) { return None; }
        used.push(k.to_ascii_lowercase());
    }
    while segs.last().map(|s| s.1).unwrap_or(false) { segs.pop(); }
    let mut url = segs.into_iter().map(|s| s.0).collect::<Vec<_>>().join("/");
    let extra: Vec<String> = values.map(|m| m.pairs()).unwrap_or_default().into_iter().filter(|(k, v)| !v.is_null() && !used.contains(&k.to_display_string().to_ascii_lowercase()))
        .map(|(k, v)| format!("{}={}", super::services::url_encode(&k.to_display_string()), super::services::url_encode(&v.to_display_string()))).collect();
    if !extra.is_empty() { url.push('?'); url.push_str(&extra.join("&")); }
    Some(url)
}

pub fn routes(vm: &mut Vm) -> Value {
    vm.statics.get_or_insert_with(("$routing".into(), "routes".into()), || Value::managed("System.Web.Routing.RouteCollection").with_raw("$items", Value::list(Vec::new()))).clone()
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let short = class.strip_prefix(NS)?;
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    match (short, name) {
        ("RouteTable", "get_Routes") => some(routes(vm)),
        ("RouteCollection", "GetReadLock" | "GetWriteLock") => some(Value::managed("System.Web.Routing.RouteLock")),
        ("RouteCollection", "Add") => { let r = args.last()?.clone(); if args.len() == 3 { r.setf("$name", args[1].clone()); } args[0].edit_items(|i| i.push(r)); VOID }
        ("RouteCollection", "get_Item") => { if let Value::I4(i) = args[1] { return some(args[0].items().get(i as usize).cloned().unwrap_or(Value::Null)); } let k = args[1].clone(); some(args[0].items().into_iter().find(|r| r.f("$name").equals(&k)).unwrap_or(Value::Null)) }
        ("RouteCollection", "Clear") => { args[0].edit_items(|i| i.clear()); VOID }
        ("RouteCollection", "get_Count") => some(Value::I4(args[0].items().len() as i32)),
        ("RouteCollection", "Ignore") => {
            let r = Value::managed(&format!("{}Route", NS)).with("Url", arg(1)).with("RouteHandler", Value::managed(&format!("{}StopRoutingHandler", NS)));
            if !arg(2).is_null() { r.set("Constraints", tri!(vm.new_object(&format!("{}RouteValueDictionary", NS), vec![arg(2)]))); }
            args[0].edit_items(|i| i.push(r));
            VOID
        }
        ("RouteCollection", "GetRouteData") => {
            for r in args[0].items() { let d = tri!(vm.call_method(&r, "GetRouteData", vec![arg(1)])); if !d.is_null() { return some(d); } }
            some(Value::Null)
        }
        // (context, values) or (context, name, values)
        ("RouteCollection", "GetVirtualPath") => {
            let list = args[0].items();
            let named = args.len() > 3 && !arg(2).is_null();
            for r in list.into_iter().filter(|r| !named || r.f("$name").equals(&args[2])) {
                let v = tri!(vm.call_method(&r, "GetVirtualPath", vec![arg(1), args.last()?.clone()]));
                if !v.is_null() { v.set("VirtualPath", Value::str(format!("/{}", v.gs("VirtualPath").trim_start_matches('/')))); return some(v); }
            }
            some(Value::Null)
        }
        ("RouteValueDictionary", ".ctor") => {
            let d = dict(None);
            let m = d.f("$map");
            if let Some(src) = args.get(1).filter(|v| !v.is_null()) {
                if let Some(p) = src.map(|x| x.pairs()) { for (k, v) in p { m.map(|d| d.set(k, v)); } } else if vm.resolve_virtual(&vm.type_name(src), "get_Keys", 0, None).is_some() {
                    for p in tri!(vm.iterate(src)) { let (k, v) = (tri!(vm.get_member(&p, "Key")), tri!(vm.get_member(&p, "Value"))); m.map(|d| d.set(k, v)); }
                } else {
                    let ty = vm.type_name(src);
                    for (n, _) in vm.property_names(&ty) { let v = tri!(vm.get_member(src, &n)); m.map(|d| d.set(Value::str(n), v)); }
                }
            }
            if args[0].is_managed() { args[0].setf("$map", m); return VOID; }
            some(d)
        }
        ("RouteValueDictionary", "get_Item") => some(args[0].map(|m| m.get(&args[1])).flatten().unwrap_or(Value::Null)),
        ("RouteValueDictionary", n) => Some(vm.external("System.Collections.Generic.Dictionary`2", n, args.to_vec(), None)),
        // (url[, defaults[, constraints[, tokens]]], handler)
        ("Route", ".ctor") => {
            let r = if args[0].is_managed() { args[0].clone() } else { Value::managed(class) };
            r.set("Url", args[1].clone());
            for (i, k) in ["Defaults", "Constraints", "DataTokens"].iter().enumerate() { if i + 3 < args.len() { r.set(k, args[i + 2].clone()); } }
            r.set("RouteHandler", args.last()?.clone());
            if args[0].is_managed() { VOID } else { some(r) }
        }
        ("Route" | "RouteBase", "GetRouteData") => some(tri!(route_data(vm, &args[0], &args[1]))),
        ("Route", "ProcessConstraint") => some(Value::Bool(tri!(constraint(vm, &args[0], args)))),
        ("Route" | "RouteBase", "GetVirtualPath") => {
            let ambient = arg(1).get("RouteData").get("Values");
            some(match build(&args[0], &ambient, &arg(2)) {
                Some(u) => Value::managed(&format!("{}VirtualPathData", NS)).with("Route", args[0].clone()).with("VirtualPath", Value::str(u)).with("DataTokens", dict(Some(&args[0].get("DataTokens")))),
                None => Value::Null,
            })
        }
        ("VirtualPathData", ".ctor") => some(Value::managed(class).with("Route", arg(1)).with("VirtualPath", arg(2)).with("DataTokens", dict(None))),
        ("StopRoutingHandler", ".ctor") => some(Value::managed(class)),
        ("RouteData", "GetRequiredString") => match lookup(&args[0].get("Values"), &arg(1).to_display_string()) { Some(v) => some(v), None => Some(throw("System.InvalidOperationException", format!("The RouteData must contain an item named '{}' with a non-empty string value.", arg(1).to_display_string()))) },
        ("RouteData" | "RequestContext" | "RouteBase", ".ctor") => {
            let r = if args[0].is_managed() { args[0].clone() } else { Value::managed(class) };
            if short == "RequestContext" && args.len() == 3 { r.set("HttpContext", args[1].clone()); r.set("RouteData", args[2].clone()); }
            if short == "RouteData" { r.set("Values", dict(None)); r.set("DataTokens", dict(None)); if args.len() == 3 { r.set("Route", arg(1)); r.set("RouteHandler", arg(2)); } }
            if args[0].is_managed() { VOID } else { some(r) }
        }
        ("RouteLock", _) => VOID,
        (_, n) if n.starts_with("get_") && args.len() == 1 && args[0].is_managed() => some(args[0].get(&n[4..])),
        (_, n) if n.starts_with("set_") && args.len() == 2 => { args[0].set(&n[4..], args[1].clone()); VOID }
        _ => None,
    }
}

// ---- Pipeline ----

/// UrlRoutingModule: the handler of the first route that matches a path without a file.
pub fn handler(vm: &mut Vm) -> Result<Value, String> {
    let list = routes(vm);
    let all = list.items();
    if all.is_empty() { return Ok(Value::Null); }
    let path = vm.web.path.clone();
    if !list.gb("RouteExistingFiles") && path != "/" && super::services::map(vm, &path).exists() { return Ok(Value::Null); }
    let rel = path.trim_start_matches('/').to_string();
    let marker = Value::obj(ObjData::HttpContextMarker);
    let ctx = Value::managed("System.Web.HttpContextWrapper").with("Context", marker);
    for r in all {
        // Only routes whose pattern fits run managed code.
        let d = r.get("Defaults");
        if r.has("Url") && matches(&r.gs("Url"), &rel, &|n| lookup(&d, n).is_some()).is_none() { continue; }
        let data = vm.call_method(&r, "GetRouteData", vec![ctx.clone()])?;
        if data.is_null() { continue; }
        let h = data.get("RouteHandler");
        if h.is_null() || h.ftype().ends_with("StopRoutingHandler") { return Ok(Value::Null); }
        let rc = Value::managed(&format!("{}RequestContext", NS)).with("HttpContext", ctx).with("RouteData", data);
        vm.web.request_context = rc.clone();
        return vm.call_method(&h, "GetHttpHandler", vec![rc]);
    }
    Ok(Value::Null)
}

/// Runs an IHttpHandler, also when it is asynchronous.
pub fn process(vm: &mut Vm, h: &Value) -> Result<(), String> {
    let ty = vm.type_name(h);
    let ctx = Value::obj(ObjData::HttpContextMarker);
    if vm.is_type(&ty, "System.Web.HttpTaskAsyncHandler") {
        // The public overload takes HttpContext and wraps it; the class overrides either one.
        let wide = [crate::text::Name::new("System.Web.HttpContextBase")];
        let arg = match vm.resolve_virtual(&ty, "ProcessRequestAsync", 1, Some(&wide)) {
            Some((a, m)) if vm.assemblies[a].method_defs[m].sig.param_types == wide => Value::managed("System.Web.HttpContextWrapper").with("Context", ctx),
            _ => ctx,
        };
        let t = vm.call_method(h, "ProcessRequestAsync", vec![arg])?;
        return tasks::wait(vm, &t).map(|_| ());
    }
    if vm.is_type(&ty, "System.Web.IHttpAsyncHandler") && vm.resolve_virtual(&ty, "BeginProcessRequest", 3, None).is_some() {
        let r = vm.call_method(h, "BeginProcessRequest", vec![ctx, Value::Null, Value::Null])?;
        return vm.call_method(h, "EndProcessRequest", vec![r]).map(|_| ());
    }
    vm.call_method(h, "ProcessRequest", vec![ctx]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn url_patterns() {
        let none = |_: &str| false;
        let m = |u: &str, p: &str| matches(u, p, &none).map(|v| v.into_iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("&"));
        assert_eq!(m("API/{controller}/{action}", "api/Tabs/Get").as_deref(), Some("controller=Tabs&action=Get"));
        assert_eq!(m("API/{controller}/{action}", "api/Tabs"), None);
        assert_eq!(m("{r}.axd/{*p}", "a.axd/b/c").as_deref(), Some("r=a&p=b/c"));
        assert_eq!(m("x/{a}-{b}", "x/1-2").as_deref(), Some("b=2&a=1"));
        assert_eq!(m("x/{a}", "x/1/2"), None);
        assert!(matches("x/{a}", "x", &|n| n == "a").is_some());
    }
}