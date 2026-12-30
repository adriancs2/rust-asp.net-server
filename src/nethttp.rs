//! System.Net.Http: messages, content, headers and handlers, as ASP.NET Web API uses them inside the server.
//! A header collection keeps `name -> list of values`; a value is text until a typed property asks for its object,
//! which then stays in the list, so that later changes to the object count.
use crate::bcl::Ret;
use crate::tasks::{finished, wait};
use crate::text::Name;
use crate::value::{ObjData, OrdMap, Value};
use crate::vm::{throw, Vm};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn yes(b: bool) -> Option<Ret> { some(Value::Bool(b)) }
fn task(v: Value) -> Option<Ret> { some(finished(v)) }
const VOID: Option<Ret> = Some(Ok(None));

const NS: &str = "System.Net.Http.";
const HV: &str = "System.Net.Http.Headers.";

// ---- Header values ----

/// Splits at `sep`, but not inside quotes.
fn split(s: &str, sep: char) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for c in s.chars() {
        if c == '"' { quoted = !quoted; }
        if c == sep && !quoted { out.push(cur.trim().to_string()); cur.clear(); } else { cur.push(c); }
    }
    out.push(cur.trim().to_string());
    out.retain(|p| !p.is_empty());
    out
}

fn pair(name: &str, value: Option<&str>) -> Value {
    Value::managed(&format!("{}NameValueHeaderValue", HV)).with("Name", Value::str(name)).with("Value", value.map(Value::str).unwrap_or(Value::Null))
}

fn pairs(parts: &[String]) -> Value {
    Value::list(parts.iter().map(|p| match p.split_once('=') { Some((n, v)) => pair(n.trim(), Some(v.trim())), None => pair(p, None) }).collect())
}

/// Reads one header value of the class `kind` (without the namespace).
fn parse(kind: &str, text: &str) -> Option<Value> {
    let t = text.trim();
    if t.is_empty() { return None; }
    let v = Value::managed(&format!("{}{}", HV, kind));
    Some(match kind {
        "MediaTypeHeaderValue" | "MediaTypeWithQualityHeaderValue" => {
            let p = split(t, ';');
            let (a, b) = p[0].split_once('/')?;
            if a.is_empty() || b.is_empty() || p[0].contains(char::is_whitespace) { return None; }
            v.with("MediaType", Value::str(p[0].as_str())).with("Parameters", pairs(&p[1..]))
        }
        "ContentDispositionHeaderValue" | "TransferCodingHeaderValue" => { let p = split(t, ';'); v.with(if kind.starts_with('C') { "DispositionType" } else { "Value" }, Value::str(p[0].as_str())).with("Parameters", pairs(&p[1..])) }
        "StringWithQualityHeaderValue" => {
            let p = split(t, ';');
            let q = p.iter().skip(1).find_map(|x| x.strip_prefix("q=")).and_then(|q| q.parse::<f64>().ok());
            v.with("Value", Value::str(p[0].as_str())).with("Quality", q.map(Value::R8).unwrap_or(Value::Null))
        }
        "NameValueHeaderValue" => match t.split_once('=') { Some((n, x)) => pair(n.trim(), Some(x.trim())), None => pair(t, None) },
        "AuthenticationHeaderValue" => { let (a, b) = t.split_once(' ').map(|(a, b)| (a, Some(b.trim()))).unwrap_or((t, None)); v.with("Scheme", Value::str(a)).with("Parameter", b.map(Value::str).unwrap_or(Value::Null)) }
        "EntityTagHeaderValue" => { let weak = t.starts_with("W/"); v.with("Tag", Value::str(t.trim_start_matches("W/"))).with("IsWeak", Value::Bool(weak)) }
        "ProductInfoHeaderValue" => {
            if t.starts_with('(') { v.with("Comment", Value::str(t)) } else {
                let (n, ver) = t.split_once('/').map(|(a, b)| (a, Some(b))).unwrap_or((t, None));
                v.with("Product", Value::managed(&format!("{}ProductHeaderValue", HV)).with("Name", Value::str(n)).with("Version", ver.map(Value::str).unwrap_or(Value::Null)))
            }
        }
        "CacheControlHeaderValue" => {
            let secs = |x: &str| x.trim_matches('"').parse::<i64>().map(|n| Value::obj(ObjData::TimeSpan(n * 10_000_000))).unwrap_or(Value::Null);
            for p in split(t, ',') {
                let (n, x) = p.split_once('=').unwrap_or((&p, ""));
                match n.to_ascii_lowercase().as_str() { "no-cache" => v.set("NoCache", Value::Bool(true)), "no-store" => v.set("NoStore", Value::Bool(true)), "private" => v.set("Private", Value::Bool(true)), "public" => v.set("Public", Value::Bool(true)), "must-revalidate" => v.set("MustRevalidate", Value::Bool(true)), "max-age" => v.set("MaxAge", secs(x)), "s-maxage" => v.set("SharedMaxAge", secs(x)), _ => {} }
            }
            v
        }
        "RangeHeaderValue" => {
            let (u, r) = t.split_once('=')?;
            let one = |x: &str| x.trim().parse::<i64>().map(Value::I8).unwrap_or(Value::Null);
            v.with("Unit", Value::str(u)).with("Ranges", Value::list(split(r, ',').iter().filter_map(|x| x.split_once('-')).map(|(a, b)| Value::managed(&format!("{}RangeItemHeaderValue", HV)).with("From", one(a)).with("To", one(b))).collect()))
        }
        "RetryConditionHeaderValue" => match t.parse::<i64>() { Ok(n) => v.with("Delta", Value::obj(ObjData::TimeSpan(n * 10_000_000))), _ => v.with("Date", Value::date_k(crate::format::parse_date_styled(t, 16)?.0, 1)) },
        "ContentRangeHeaderValue" => {
            let (u, r) = t.split_once(' ')?;
            let (range, len) = r.split_once('/')?;
            let (a, b) = range.split_once('-').unwrap_or(("", ""));
            let one = |x: &str| x.trim().parse::<i64>().map(Value::I8).unwrap_or(Value::Null);
            v.with("Unit", Value::str(u)).with("From", one(a)).with("To", one(b)).with("Length", one(len))
        }
        "string" => Value::str(t),
        "date" => Value::date_k(crate::format::parse_date_styled(t, 16)?.0, 1),
        "uri" => Value::str(t),
        _ => return None,
    })
}

/// The text of a header value object.
pub fn text(v: &Value) -> String {
    let kind = v.ftype();
    let Some(kind) = kind.strip_prefix(HV) else { return match v.ticks() { Some(_) => crate::format::date(v.utc_ticks().unwrap_or(0), "R"), None => v.to_display_string() } };
    let join = |head: String| v.get("Parameters").items().iter().fold(head, |s, p| s + "; " + &text(p));
    let secs = |x: Value| x.ticks().map(|t| t / 10_000_000).unwrap_or(0);
    match kind {
        "MediaTypeHeaderValue" | "MediaTypeWithQualityHeaderValue" => join(v.gs("MediaType")),
        "ContentDispositionHeaderValue" => join(v.gs("DispositionType")),
        "TransferCodingHeaderValue" => join(v.gs("Value")),
        "NameValueHeaderValue" => if v.get("Value").is_null() { v.gs("Name") } else { format!("{}={}", v.gs("Name"), v.gs("Value")) },
        "StringWithQualityHeaderValue" => match v.get("Quality") { Value::Null => v.gs("Value"), q => format!("{}; q={}", v.gs("Value"), q.to_display_string()) },
        "AuthenticationHeaderValue" => if v.get("Parameter").is_null() { v.gs("Scheme") } else { format!("{} {}", v.gs("Scheme"), v.gs("Parameter")) },
        "EntityTagHeaderValue" => format!("{}{}", if v.gb("IsWeak") { "W/" } else { "" }, v.gs("Tag")),
        "ProductHeaderValue" => if v.get("Version").is_null() { v.gs("Name") } else { format!("{}/{}", v.gs("Name"), v.gs("Version")) },
        "ProductInfoHeaderValue" => if v.get("Product").is_null() { v.gs("Comment") } else { text(&v.get("Product")) },
        "CacheControlHeaderValue" => {
            let mut o: Vec<String> = [("NoStore", "no-store"), ("NoCache", "no-cache"), ("Public", "public"), ("Private", "private"), ("MustRevalidate", "must-revalidate")].iter().filter(|(p, _)| v.gb(p)).map(|x| x.1.to_string()).collect();
            if !v.get("MaxAge").is_null() { o.push(format!("max-age={}", secs(v.get("MaxAge")))); }
            if !v.get("SharedMaxAge").is_null() { o.push(format!("s-maxage={}", secs(v.get("SharedMaxAge")))); }
            o.join(", ")
        }
        "RangeHeaderValue" => format!("{}={}", v.gs("Unit"), v.get("Ranges").items().iter().map(|r| format!("{}-{}", r.gs("From"), r.gs("To"))).collect::<Vec<_>>().join(", ")),
        "RetryConditionHeaderValue" => if v.get("Date").is_null() { secs(v.get("Delta")).to_string() } else { text(&v.get("Date")) },
        "ContentRangeHeaderValue" => { let n = |k: &str| if v.get(k).is_null() { "*".to_string() } else { v.gs(k) }; format!("{} {}/{}", v.gs("Unit"), if v.get("From").is_null() { "*".into() } else { format!("{}-{}", v.gs("From"), v.gs("To")) }, n("Length")) }
        _ => String::new(),
    }
}

fn param(v: &Value, name: &str) -> Option<Value> { v.get("Parameters").items().into_iter().find(|p| p.gs("Name").eq_ignore_ascii_case(name)) }

fn set_param(v: &Value, name: &str, x: Option<String>) {
    if v.get("Parameters").is_null() { v.set("Parameters", Value::list(vec![])); }
    v.get("Parameters").edit_items(|l| {
        l.retain(|p| !p.gs("Name").eq_ignore_ascii_case(name));
        if let Some(x) = &x { l.push(pair(name, Some(x))); }
    });
}

fn header_value(vm: &mut Vm, kind: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let bad = |t: &str| Some(throw("System.FormatException", format!("The format of value '{}' is invalid.", t)));
    match name {
        ".ctor" => {
            let v = if a[0].is_managed() { a[0].clone() } else { Value::managed(&format!("{}{}", HV, kind)) };
            match kind {
                "MediaTypeHeaderValue" | "MediaTypeWithQualityHeaderValue" | "ContentDispositionHeaderValue" | "TransferCodingHeaderValue" => {
                    // A copy, as derived classes and Clone make it
                    if a[1].is_managed() { for k in ["MediaType", "DispositionType", "Value"] { if a[1].has(k) { v.set(k, a[1].get(k)); } } v.set("Parameters", Value::list(a[1].get("Parameters").items().iter().filter_map(|p| parse("NameValueHeaderValue", &text(p))).collect())); }
                    else {
                        if kind.starts_with("MediaType") { let t = s(1); if parse(kind, &t).is_none() || t.contains(';') { return bad(&t); } }
                        v.set(match kind { "ContentDispositionHeaderValue" => "DispositionType", "TransferCodingHeaderValue" => "Value", _ => "MediaType" }, arg(1));
                        v.set("Parameters", Value::list(vec![]));
                        if let Some(q) = a.get(2).filter(|q| !q.is_null()) { set_param(&v, "q", Some(q.to_display_string())); }
                    }
                }
                "NameValueHeaderValue" | "ProductHeaderValue" => { v.set("Name", arg(1)); v.set(if kind.starts_with('N') { "Value" } else { "Version" }, arg(2)); }
                "StringWithQualityHeaderValue" => { v.set("Value", arg(1)); v.set("Quality", arg(2)); }
                "AuthenticationHeaderValue" => { v.set("Scheme", arg(1)); v.set("Parameter", arg(2)); }
                "EntityTagHeaderValue" => { v.set("Tag", arg(1)); v.set("IsWeak", arg(2)); }
                "ProductInfoHeaderValue" => if a.len() == 3 { v.set("Product", Value::managed(&format!("{}ProductHeaderValue", HV)).with("Name", arg(1)).with("Version", arg(2))); } else { v.set(if a[1].is_managed() { "Product" } else { "Comment" }, arg(1)); },
                "RetryConditionHeaderValue" => { let span = matches!(&a[1], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::TimeSpan(_))); v.set(if span { "Delta" } else { "Date" }, arg(1)); }
                "ContentRangeHeaderValue" => { v.set("Unit", Value::str("bytes")); match a.len() { 2 => v.set("Length", arg(1)), n => { v.set("From", arg(1)); v.set("To", arg(2)); if n > 3 { v.set("Length", arg(3)); } } } }
                "RangeHeaderValue" => { v.set("Unit", Value::str("bytes")); v.set("Ranges", Value::list(if a.len() == 3 { vec![Value::managed(&format!("{}RangeItemHeaderValue", HV)).with("From", arg(1)).with("To", arg(2))] } else { vec![] })); }
                "RangeItemHeaderValue" => { v.set("From", arg(1)); v.set("To", arg(2)); }
                _ => {}
            }
            if a[0].is_managed() { VOID } else { some(v) }
        }
        "Parse" => match parse(kind, &s(0)) { Some(v) => some(v), None => bad(&s(0)) },
        "TryParse" => { let v = parse(kind, &s(0)); let ok = v.is_some(); tri!(vm.write_ref(&a[1], v.unwrap_or(Value::Null))); yes(ok) }
        "ToString" => some(Value::str(text(&a[0]))),
        "Equals" => yes(a[0].ftype() == arg(1).ftype() && text(&a[0]).eq_ignore_ascii_case(&text(&arg(1)))),
        "GetHashCode" => Some(vm.external("System.String", "GetHashCode", vec![Value::str(text(&a[0]).to_lowercase())], None)),
        "Clone" | "System.ICloneable.Clone" => some(parse(kind, &text(&a[0])).unwrap_or(Value::Null)),
        "get_CharSet" | "get_FileName" | "get_FileNameStar" | "get_Boundary" => { let k = if name == "get_CharSet" { "charset" } else if name == "get_FileNameStar" { "filename*" } else { "filename" }; some(param(&a[0], k).map(|p| p.get("Value")).unwrap_or(Value::Null)) }
        "get_Name" if kind == "ContentDispositionHeaderValue" => some(param(&a[0], "name").map(|p| p.get("Value")).unwrap_or(Value::Null)),
        "set_CharSet" => { set_param(&a[0], "charset", arg(1).as_str()); VOID }
        "set_FileName" | "set_FileNameStar" => { set_param(&a[0], if name == "set_FileName" { "filename" } else { "filename*" }, arg(1).as_str().map(|t| if t.starts_with('"') || !t.contains([' ', ';', ',']) { t } else { format!("\"{}\"", t) })); VOID }
        "set_Name" if kind == "ContentDispositionHeaderValue" => { set_param(&a[0], "name", arg(1).as_str()); VOID }
        "get_Quality" if kind.starts_with("MediaType") => some(param(&a[0], "q").and_then(|p| p.gs("Value").parse::<f64>().ok()).map(Value::R8).unwrap_or(Value::Null)),
        "set_Quality" if kind.starts_with("MediaType") => { set_param(&a[0], "q", (!arg(1).is_null()).then(|| s(1))); VOID }
        "get_Parameters" | "get_Extensions" | "get_Ranges" => { let k = &name[4..]; if a[0].get(k).is_null() { a[0].set(k, Value::list(vec![])); } some(a[0].get(k)) }
        n if n.starts_with("get_") => { let v = a[0].get(&n[4..]); some(if v.is_null() && kind == "CacheControlHeaderValue" && !n.ends_with("Age") { Value::Bool(false) } else { v }) }
        n if n.starts_with("set_") => { a[0].set(&n[4..], arg(1)); VOID }
        _ => None,
    }
}

// ---- Header collections ----

/// Header name and value class of a typed property. True: a comma-separated collection.
fn typed(prop: &str) -> Option<(&'static str, &'static str, bool)> {
    Some(match prop {
        "ContentType" => ("Content-Type", "MediaTypeHeaderValue", false),
        "ContentDisposition" => ("Content-Disposition", "ContentDispositionHeaderValue", false),
        "ContentRange" => ("Content-Range", "ContentRangeHeaderValue", false),
        "ContentLocation" => ("Content-Location", "uri", false),
        "Expires" => ("Expires", "date", false),
        "LastModified" => ("Last-Modified", "date", false),
        "Allow" => ("Allow", "string", true),
        "ContentEncoding" => ("Content-Encoding", "string", true),
        "ContentLanguage" => ("Content-Language", "string", true),
        "Accept" => ("Accept", "MediaTypeWithQualityHeaderValue", true),
        "AcceptCharset" => ("Accept-Charset", "StringWithQualityHeaderValue", true),
        "AcceptEncoding" => ("Accept-Encoding", "StringWithQualityHeaderValue", true),
        "AcceptLanguage" => ("Accept-Language", "StringWithQualityHeaderValue", true),
        "Authorization" => ("Authorization", "AuthenticationHeaderValue", false),
        "ProxyAuthorization" => ("Proxy-Authorization", "AuthenticationHeaderValue", false),
        "CacheControl" => ("Cache-Control", "CacheControlHeaderValue", false),
        "Connection" => ("Connection", "string", true),
        "Date" => ("Date", "date", false),
        "From" => ("From", "string", false),
        "Host" => ("Host", "string", false),
        "IfMatch" => ("If-Match", "EntityTagHeaderValue", true),
        "IfNoneMatch" => ("If-None-Match", "EntityTagHeaderValue", true),
        "IfModifiedSince" => ("If-Modified-Since", "date", false),
        "IfUnmodifiedSince" => ("If-Unmodified-Since", "date", false),
        "Range" => ("Range", "RangeHeaderValue", false),
        "Referrer" => ("Referer", "uri", false),
        "UserAgent" => ("User-Agent", "ProductInfoHeaderValue", true),
        "Pragma" => ("Pragma", "NameValueHeaderValue", true),
        "TransferEncoding" => ("Transfer-Encoding", "TransferCodingHeaderValue", true),
        "ETag" => ("ETag", "EntityTagHeaderValue", false),
        "Location" => ("Location", "uri", false),
        "RetryAfter" => ("Retry-After", "RetryConditionHeaderValue", false),
        "Server" => ("Server", "ProductInfoHeaderValue", true),
        "Vary" => ("Vary", "string", true),
        "WwwAuthenticate" => ("WWW-Authenticate", "AuthenticationHeaderValue", true),
        _ => return None,
    })
}

fn new_headers(kind: &str) -> Value { Value::managed(&format!("{}{}", HV, kind)).with_raw("$h", Value::new_map(true)) }

fn store(h: &Value) -> Value {
    if h.f("$h").is_null() { h.setf("$h", Value::new_map(true)); }
    h.f("$h")
}

fn list_of(h: &Value, name: &str, create: bool) -> Value {
    let m = store(h);
    let v = m.map(|m| m.get(&Value::str(name))).flatten().unwrap_or(Value::Null);
    if !v.is_null() || !create { return v; }
    let v = Value::list(vec![]);
    m.map(|m| m.set(Value::str(name), v.clone()));
    v
}

fn split_product(t: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0);
    for c in t.chars() {
        match c { '(' => depth += 1, ')' => depth -= 1, _ => {} }
        if c == ' ' && depth == 0 { if !cur.is_empty() { out.push(std::mem::take(&mut cur)); } } else { cur.push(c); }
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

fn collection(h: &Value, name: &str, kind: &str) -> Value {
    let list = list_of(h, name, true);
    if kind != "string" && list.items().iter().any(|v| v.is_str()) {
        let parsed = list.items().iter().flat_map(|v| if v.is_str() { let t = v.to_display_string(); (if kind == "ProductInfoHeaderValue" { split_product(&t) } else { split(&t, ',') }).iter().filter_map(|p| parse(kind, p)).collect() } else { vec![v.clone()] }).collect();
        list.edit_items(|l| *l = parsed);
    }
    let c = Value::managed(&format!("{}HttpHeaderValueCollection`1", HV));
    c.setf("$items", list);
    c.setf("$kind", Value::str(kind));
    c
}

fn property(h: &Value, name: &str, kind: &str) -> Value {
    let list = list_of(h, name, false);
    let Some(v) = list.items().first().cloned() else { return Value::Null };
    if !v.is_str() || kind == "string" { return v; }
    if kind == "uri" { return Value::obj(ObjData::Uri(v.to_display_string())); }
    let Some(p) = parse(kind, &v.to_display_string()) else { return Value::Null };
    list.edit_items(|l| *l = vec![p.clone()]);
    p
}

/// All headers as (name, joined text), for the server that writes them.
fn entries(h: &Value) -> Vec<(Value, Value)> {
    store(h).map(|m| m.pairs()).unwrap_or_default().into_iter().map(|(k, l)| (k, l.items().iter().map(|v| Value::str(text(v))).collect::<Vec<_>>())).filter(|(_, l)| !l.is_empty()).map(|(k, l)| (k, Value::array("System.String", l))).collect()
}

fn headers(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    if name == ".ctor" { return if a[0].is_managed() { VOID } else { some(new_headers(class)) }; }
    let h = a.first()?.clone();
    let owner = h.f("$owner");
    match name {
        // Headers of the content do not belong to the message. The caller then offers them to the content.
        "TryAddWithoutValidation" if !h.ftype().ends_with("HttpContentHeaders") && { let n = s(1).to_ascii_lowercase(); n.starts_with("content-") || matches!(n.as_str(), "allow" | "expires" | "last-modified") } => yes(false),
        "Add" | "TryAddWithoutValidation" => {
            let l = list_of(&h, &s(1), true);
            let add = if a[2].is_str() || a[2].is_null() { vec![a[2].clone()] } else { tri!(vm.iterate(&a[2])) };
            l.edit_items(|l| l.extend(add.into_iter().map(|v| if v.is_null() { Value::str("") } else { v })));
            if name == "Add" { VOID } else { yes(true) }
        }
        "Contains" => yes(!list_of(&h, &s(1), false).items().is_empty()),
        "GetValues" | "TryGetValues" => {
            let l: Vec<Value> = list_of(&h, &s(1), false).items().iter().map(|v| Value::str(text(v))).collect();
            let found = !l.is_empty();
            let v = Value::array("System.String", l);
            if name == "TryGetValues" { tri!(vm.write_ref(&a[2], if found { v } else { Value::Null })); return yes(found); }
            if found { some(v) } else { Some(throw("System.InvalidOperationException", "The given header was not found.")) }
        }
        "Remove" => { let n = Value::str(s(1)); yes(store(&h).map(|m| m.remove(&n)).flatten().is_some()) }
        "Clear" => { store(&h).map(|m| m.clear()); VOID }
        "GetEnumerator" => { let items = entries(&h).into_iter().map(|(k, v)| Value::managed("System.Collections.Generic.KeyValuePair`2").with("Key", k).with("Value", v)).collect(); some(Value::obj(ObjData::Enumerator { items, index: -1 })) }
        "ToString" => some(Value::str(entries(&h).iter().map(|(k, v)| format!("{}: {}\r\n", k.to_display_string(), v.items().iter().map(|x| x.to_display_string()).collect::<Vec<_>>().join(", "))).collect::<String>())),
        "get_ContentLength" => {
            if let Some(v) = list_of(&h, "Content-Length", false).items().first() { return some(Value::I8(v.to_display_string().parse().unwrap_or(0))); }
            some(if owner.is_null() { Value::Null } else { match tri!(length(vm, &owner)) { Some(n) => Value::I8(n as i64), None => Value::Null } })
        }
        "set_ContentLength" => { put(&h, "Content-Length", a[1].clone()); VOID }
        "get_TransferEncodingChunked" => { let on = list_of(&h, "Transfer-Encoding", false).items().iter().any(|v| text(v).eq_ignore_ascii_case("chunked")); some(if on { Value::Bool(true) } else { Value::Null }) }
        "set_TransferEncodingChunked" => { put(&h, "Transfer-Encoding", if a[1].as_bool() { Value::str("chunked") } else { Value::Null }); VOID }
        "get_ExpectContinue" => some(Value::Null),
        "set_ExpectContinue" => VOID,
        n if n.starts_with("get_") => { let (n, k, many) = typed(&n[4..])?; some(if many { collection(&h, n, k) } else { property(&h, n, k) }) }
        n if n.starts_with("set_") => { let (n, _, _) = typed(&n[4..])?; put(&h, n, a[1].clone()); VOID }
        _ => None,
    }
}

fn put(h: &Value, name: &str, v: Value) {
    if v.is_null() { store(h).map(|m| m.remove(&Value::str(name))); return; }
    list_of(h, name, true).edit_items(|l| *l = vec![v]);
}

// ---- Content ----

fn bytes_value(b: &[u8]) -> Value { Value::array("System.Byte", b.iter().map(|x| Value::I4(*x as i32)).collect()) }
fn memory(vm: &mut Vm, bytes: Option<Value>) -> Result<Value, String> {
    let mut a = vec![Value::Null];
    a.extend(bytes);
    Ok(vm.external("System.IO.MemoryStream", ".ctor", a, None)?.unwrap_or(Value::Null))
}

/// The framework's kind of a content. A class of the application that writes itself has none; one that only derives
/// from a framework content behaves like that.
fn own_kind(vm: &mut Vm, c: &Value) -> Option<String> {
    let t = vm.type_name(c);
    if !vm.is_user_type(&t) { return t.strip_prefix(NS).map(String::from); }
    let base = vm.framework_base(&t);
    if base.ends_with(".HttpContent") || vm.resolve_virtual(&t, "SerializeToStreamAsync", 2, None).is_some() { return None; }
    base.strip_prefix(NS).map(String::from)
}

/// Everything the content writes, read once.
fn content_bytes(vm: &mut Vm, c: &Value) -> Result<Value, String> {
    let known = c.f("$bytes");
    if !known.is_null() { return Ok(known); }
    let out = match own_kind(vm, c).as_deref() {
        Some("StreamContent") => {
            let m = memory(vm, None)?;
            vm.call_method(&c.f("$stream"), "CopyTo", vec![m.clone()])?;
            vm.call_method(&m, "ToArray", vec![])?
        }
        Some("MultipartContent" | "MultipartFormDataContent") => {
            let mut all = Vec::new();
            let mark = c.gs("Boundary");
            for p in c.f("$parts").items() {
                all.extend(format!("--{}\r\n{}\r\n", mark, entries(&headers_of(&p)).iter().map(|(k, v)| format!("{}: {}\r\n", k.to_display_string(), v.items().iter().map(|x| x.to_display_string()).collect::<Vec<_>>().join(", "))).collect::<String>()).bytes());
                all.extend(content_bytes(vm, &p)?.items().iter().map(|b| b.as_i32() as u8));
                all.extend(b"\r\n");
            }
            all.extend(format!("--{}--\r\n", mark).bytes());
            bytes_value(&all)
        }
        Some(_) => bytes_value(b""),
        None => {
            let m = memory(vm, None)?;
            let t = vm.call_method(c, "SerializeToStreamAsync", vec![m.clone(), Value::Null])?;
            if !t.is_null() { wait(vm, &t)?; }
            vm.call_method(&m, "ToArray", vec![])?
        }
    };
    c.setf("$bytes", out.clone());
    Ok(out)
}

/// Content-Length as TryComputeLength knows it.
fn length(vm: &mut Vm, c: &Value) -> Result<Option<usize>, String> {
    if !c.f("$bytes").is_null() || own_kind(vm, c).map(|k| k != "StreamContent").unwrap_or(false) { return Ok(Some(content_bytes(vm, c)?.items().len())); }
    if own_kind(vm, c).is_some() { return Ok(None); }
    let slot = (Name::new("$http"), Name::new("length"));
    vm.statics.insert(slot, Value::I8(0));
    let ty = vm.type_name(c);
    if vm.resolve_virtual(&ty, "TryComputeLength", 1, None).is_none() { return Ok(None); }
    let ok = vm.call_method(c, "TryComputeLength", vec![Value::Ref(crate::value::RefTarget::StaticField(slot.0, slot.1))])?.as_bool();
    Ok(ok.then(|| vm.statics.get(&slot).map(|v| v.as_i64() as usize)).flatten())
}

fn headers_of(c: &Value) -> Value {
    let h = c.f("$headers");
    if !h.is_null() { return h; }
    let h = new_headers("HttpContentHeaders");
    // The length comes from the content, which must not keep itself alive through its headers.
    c.setf("$headers", h.clone());
    h
}

fn decode(vm: &mut Vm, c: &Value) -> Result<String, String> {
    let raw: Vec<u8> = content_bytes(vm, c)?.items().iter().map(|b| b.as_i32() as u8).collect();
    let charset = param(&property(&headers_of(c), "Content-Type", "MediaTypeHeaderValue"), "charset").map(|p| p.gs("Value").trim_matches('"').to_ascii_lowercase()).unwrap_or_default();
    Ok(match (raw.as_slice(), charset.as_str()) {
        ([0xEF, 0xBB, 0xBF, r @ ..], _) => String::from_utf8_lossy(r).into_owned(),
        ([0xFF, 0xFE, r @ ..], _) => String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        (r, "utf-16" | "unicode") => String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        (r, "iso-8859-1" | "latin1") => r.iter().map(|b| *b as char).collect(),
        (r, _) => String::from_utf8_lossy(r).into_owned(),
    })
}

fn content(vm: &mut Vm, kind: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    if name == ".ctor" {
        let c = if a[0].is_managed() { a[0].clone() } else { Value::managed(&format!("{}{}", NS, kind)) };
        let ty = |c: &Value, t: String| { let h = headers_of(c); if list_of(&h, "Content-Type", false).is_null() { put(&h, "Content-Type", Value::str(t)); } };
        match kind {
            // (text[, encoding[, media type]])
            "StringContent" => {
                let enc = if arg(2).is_null() { "utf-8".to_string() } else { tri!(vm.call_method(&a[2], "get_WebName", vec![])).to_display_string() };
                let b = if arg(2).is_null() { bytes_value(arg(1).to_display_string().as_bytes()) } else { tri!(vm.call_method(&a[2], "GetBytes", vec![arg(1)])) };
                c.setf("$bytes", b);
                if a.get(3).map(|m| m.is_managed()).unwrap_or(false) { put(&headers_of(&c), "Content-Type", arg(3)); } else { ty(&c, format!("{}; charset={}", if arg(3).is_null() { "text/plain".into() } else { arg(3).to_display_string() }, enc)); }
            }
            "ByteArrayContent" => c.setf("$bytes", if a.len() > 3 { Value::array("System.Byte", a[1].items().into_iter().skip(a[2].as_i32() as usize).take(a[3].as_i32() as usize).collect()) } else { arg(1) }),
            "StreamContent" => c.setf("$stream", arg(1)),
            "FormUrlEncodedContent" => {
                let mut t = Vec::new();
                for p in tri!(vm.iterate(&a[1])) { t.push(format!("{}={}", crate::webforms::services::url_encode(&p.gs("Key")), crate::webforms::services::url_encode(&p.gs("Value")))); }
                c.setf("$bytes", bytes_value(t.join("&").as_bytes()));
                ty(&c, "application/x-www-form-urlencoded".into());
            }
            "MultipartContent" | "MultipartFormDataContent" => {
                let words: Vec<String> = a[1..].iter().map(|v| v.to_display_string()).collect();
                let mark = words.last().filter(|_| kind.ends_with("DataContent") || words.len() > 1).cloned().unwrap_or_else(|| format!("{:032x}", rand::random::<u128>()));
                let sub = if kind.ends_with("DataContent") { "form-data".into() } else { words.first().cloned().unwrap_or_else(|| "mixed".into()) };
                c.set("Boundary", Value::str(mark.as_str()));
                c.setf("$parts", Value::list(vec![]));
                ty(&c, format!("multipart/{}; boundary=\"{}\"", sub, mark));
            }
            _ => {}
        }
        return if a[0].is_managed() { VOID } else { some(c) };
    }
    let c = a.first()?.clone();
    match name {
        "get_Headers" => {
            let h = headers_of(&c);
            // Content-Length is set as soon as it is known, so the headers need no link back to the content.
            if list_of(&h, "Content-Length", false).is_null() && h.f("$asked").is_null() {
                h.setf("$asked", Value::Bool(true));
                if !c.f("$bytes").is_null() { put(&h, "Content-Length", Value::I8(c.f("$bytes").items().len() as i64)); }
            }
            some(h)
        }
        "ReadAsByteArrayAsync" => task(tri!(content_bytes(vm, &c))),
        "ReadAsStringAsync" => task(Value::str(tri!(decode(vm, &c)))),
        "LoadIntoBufferAsync" => {
            tri!(content_bytes(vm, &c));
            task(Value::Null)
        }
        "ReadAsStreamAsync" | "CreateContentReadStreamAsync" => {
            let known = c.f("$read");
            if !known.is_null() { return task(known); }
            let ty = vm.type_name(&c);
            if name == "ReadAsStreamAsync" && c.f("$bytes").is_null() && vm.resolve_virtual(&ty, "CreateContentReadStreamAsync", 0, None).is_some() {
                let t = tri!(vm.call_method(&c, "CreateContentReadStreamAsync", vec![]));
                let v = tri!(wait(vm, &t));
                c.setf("$read", v);
                return some(t);
            }
            if own_kind(vm, &c).as_deref() == Some("StreamContent") && c.f("$bytes").is_null() { return task(c.f("$stream")); }
            let b = tri!(content_bytes(vm, &c));
            let m = tri!(memory(vm, Some(b)));
            c.setf("$read", m.clone());
            task(m)
        }
        "CopyToAsync" | "SerializeToStreamAsync" => {
            let b = tri!(content_bytes(vm, &c));
            let n = Value::I4(b.items().len() as i32);
            tri!(vm.call_method(&a[1], "Write", vec![b, Value::I4(0), n]));
            task(Value::Null)
        }
        "TryComputeLength" => { let n = tri!(length(vm, &c)); tri!(vm.write_ref(&a[1], Value::I8(n.unwrap_or(0) as i64))); yes(n.is_some()) }
        "Add" => {
            let p = arg(1);
            if kind.ends_with("DataContent") && a.len() > 2 {
                let mut d = format!("form-data; name={}", arg(2).to_display_string());
                if a.len() > 3 { d.push_str(&format!("; filename={}", arg(3).to_display_string())); }
                put(&headers_of(&p), "Content-Disposition", Value::str(d));
            }
            c.f("$parts").edit_items(|l| l.push(p));
            c.setf("$bytes", Value::Null);
            VOID
        }
        "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: c.f("$parts").items(), index: -1 })),
        "Dispose" => VOID,
        _ => None,
    }
}

// ---- Messages and handlers ----

/// One object per method name, so that comparing references is enough everywhere.
fn method(vm: &mut Vm, name: &str) -> Value {
    vm.statics.get_or_insert_with(("$http".into(), format!("method {}", name.to_ascii_uppercase()).into()), || Value::managed(&format!("{}HttpMethod", NS)).with("Method", Value::str(name))).clone()
}

pub fn reason(code: i32) -> &'static str {
    match code {
        100 => "Continue", 101 => "Switching Protocols", 200 => "OK", 201 => "Created", 202 => "Accepted", 203 => "Non-Authoritative Information", 204 => "No Content", 205 => "Reset Content", 206 => "Partial Content",
        300 => "Multiple Choices", 301 => "Moved Permanently", 302 => "Found", 303 => "See Other", 304 => "Not Modified", 305 => "Use Proxy", 307 => "Temporary Redirect",
        400 => "Bad Request", 401 => "Unauthorized", 402 => "Payment Required", 403 => "Forbidden", 404 => "Not Found", 405 => "Method Not Allowed", 406 => "Not Acceptable", 407 => "Proxy Authentication Required", 408 => "Request Timeout",
        409 => "Conflict", 410 => "Gone", 411 => "Length Required", 412 => "Precondition Failed", 413 => "Request Entity Too Large", 414 => "Request-Uri Too Long", 415 => "Unsupported Media Type", 416 => "Requested Range Not Satisfiable", 417 => "Expectation Failed", 426 => "Upgrade Required",
        500 => "Internal Server Error", 501 => "Not Implemented", 502 => "Bad Gateway", 503 => "Service Unavailable", 504 => "Gateway Timeout", 505 => "Http Version Not Supported",
        _ => "",
    }
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let kind = class.strip_prefix(NS)?;
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let version = || Value::managed("System.Version").with("Major", Value::I4(1)).with("Minor", Value::I4(1));
    if let Some(k) = kind.strip_prefix("Headers.") {
        if k == "HttpHeaders" || k == "HttpContentHeaders" || k == "HttpRequestHeaders" || k == "HttpResponseHeaders" { return headers(vm, k, name, a); }
        if k.starts_with("HttpHeaderValueCollection") {
            let (list, vk) = (a[0].f("$items"), a[0].f("$kind").to_display_string());
            return match name {
                "Add" => { let v = arg(1); list.edit_items(|l| l.push(v)); VOID }
                "ParseAdd" | "TryParseAdd" => { let v: Vec<Value> = split(&arg(1).to_display_string(), ',').iter().filter_map(|p| parse(&vk, p)).collect(); let ok = !v.is_empty(); list.edit_items(|l| l.extend(v)); if name == "ParseAdd" { VOID } else { yes(ok) } }
                "Clear" => { list.edit_items(|l| l.clear()); VOID }
                "get_Count" => some(Value::I4(list.items().len() as i32)),
                "get_IsReadOnly" => yes(false),
                "Contains" => { let t = text(&arg(1)); yes(list.items().iter().any(|v| text(v).eq_ignore_ascii_case(&t))) }
                "Remove" => { let t = text(&arg(1)); let n = list.items().len(); list.edit_items(|l| l.retain(|v| !text(v).eq_ignore_ascii_case(&t))); yes(list.items().len() != n) }
                "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: list.items(), index: -1 })),
                "ToString" => some(Value::str(list.items().iter().map(text).collect::<Vec<_>>().join(", "))),
                _ => None,
            };
        }
        return header_value(vm, k, name, a);
    }
    match kind {
        "HttpContent" | "StringContent" | "ByteArrayContent" | "StreamContent" | "FormUrlEncodedContent" | "MultipartContent" | "MultipartFormDataContent" => content(vm, kind, name, a),
        "HttpMethod" => match name {
            ".ctor" => some(method(vm, &arg(1).to_display_string())),
            "get_Method" | "ToString" => some(a[0].get("Method")),
            "op_Equality" | "Equals" => yes(arg(0).same(&arg(1)) || arg(0).is_null() && arg(1).is_null()),
            "op_Inequality" => yes(!(arg(0).same(&arg(1)) || arg(0).is_null() && arg(1).is_null())),
            "GetHashCode" => Some(vm.external("System.String", "GetHashCode", vec![Value::str(a[0].gs("Method").to_uppercase())], None)),
            n => { let n = n.strip_prefix("get_")?.to_ascii_uppercase(); some(method(vm, &n)) }
        },
        "HttpRequestMessage" => match name {
            ".ctor" => {
                let r = if a[0].is_managed() { a[0].clone() } else { Value::managed(class) };
                r.set("Method", if a.len() > 1 { arg(1) } else { method(vm, "GET") });
                r.set("RequestUri", if arg(2).is_str() { Value::obj(ObjData::Uri(arg(2).to_display_string())) } else { arg(2) });
                r.set("Headers", new_headers("HttpRequestHeaders"));
                r.set("Properties", Value::obj(ObjData::Map(Box::new(OrdMap::default()))));
                r.set("Version", version());
                if a[0].is_managed() { VOID } else { some(r) }
            }
            "set_RequestUri" if arg(1).is_str() => { a[0].set("RequestUri", Value::obj(ObjData::Uri(arg(1).to_display_string()))); VOID }
            "Dispose" => VOID,
            "ToString" => some(Value::str(format!("Method: {}, RequestUri: '{}'", a[0].get("Method").gs("Method"), a[0].gs("RequestUri")))),
            n if n.starts_with("get_") => some(a[0].get(&n[4..])),
            n if n.starts_with("set_") => { a[0].set(&n[4..], arg(1)); VOID }
            _ => None,
        },
        "HttpResponseMessage" => match name {
            ".ctor" => {
                let r = if a[0].is_managed() { a[0].clone() } else { Value::managed(class) };
                r.set("StatusCode", Value::I4(if a.len() > 1 { arg(1).as_i32() } else { 200 }));
                r.set("Headers", new_headers("HttpResponseHeaders"));
                r.set("Version", version());
                if a[0].is_managed() { VOID } else { some(r) }
            }
            "get_StatusCode" => some(Value::Enum("System.Net.HttpStatusCode".into(), a[0].gi("StatusCode") as i64)),
            "set_StatusCode" => { a[0].set("StatusCode", Value::I4(arg(1).as_i32())); VOID }
            "get_ReasonPhrase" => some(if a[0].has("ReasonPhrase") { a[0].get("ReasonPhrase") } else { match reason(a[0].gi("StatusCode")) { "" => Value::Null, r => Value::str(r) } }),
            "get_IsSuccessStatusCode" => yes((200..300).contains(&a[0].gi("StatusCode"))),
            "EnsureSuccessStatusCode" => { let c = a[0].gi("StatusCode"); if (200..300).contains(&c) { some(a[0].clone()) } else { Some(throw("System.Net.Http.HttpRequestException", format!("Response status code does not indicate success: {} ({}).", c, reason(c)))) } }
            "Dispose" => VOID,
            n if n.starts_with("get_") => some(a[0].get(&n[4..])),
            n if n.starts_with("set_") => { a[0].set(&n[4..], arg(1)); VOID }
            _ => None,
        },
        "HttpMessageHandler" | "DelegatingHandler" | "MessageProcessingHandler" | "HttpMessageInvoker" => match name {
            ".ctor" => {
                let h = if a[0].is_managed() { a[0].clone() } else { Value::managed(class) };
                if a.len() > 1 && arg(1).is_managed() { h.set("InnerHandler", arg(1)); }
                if a[0].is_managed() { VOID } else { some(h) }
            }
            "get_InnerHandler" => some(a[0].get("InnerHandler")),
            "set_InnerHandler" => { a[0].set("InnerHandler", arg(1)); VOID }
            "SendAsync" => {
                let inner = a[0].get("InnerHandler");
                if inner.is_null() { return Some(throw("System.InvalidOperationException", "The inner handler has not been assigned.")); }
                if kind != "MessageProcessingHandler" { return Some(vm.call_method(&inner, "SendAsync", a[1..].to_vec()).map(Some)); }
                let req = tri!(vm.call_method(&a[0], "ProcessRequest", vec![arg(1), arg(2)]));
                let t = tri!(vm.call_method(&inner, "SendAsync", vec![req, arg(2)]));
                let resp = tri!(wait(vm, &t));
                task(tri!(vm.call_method(&a[0], "ProcessResponse", vec![resp, arg(2)])))
            }
            "Dispose" => VOID,
            _ => None,
        },
        // Calls to other servers are not implemented: they fail as an unreachable host does.
        "HttpClient" => match name {
            ".ctor" => { let c = if a[0].is_managed() { a[0].clone() } else { Value::managed(class) }; c.set("DefaultRequestHeaders", new_headers("HttpRequestHeaders")); if a[0].is_managed() { VOID } else { some(c) } }
            "get_DefaultRequestHeaders" => some(a[0].get("DefaultRequestHeaders")),
            "Dispose" | "CancelPendingRequests" => VOID,
            n if n.ends_with("Async") => {
                let e = throw::<()>("System.Net.Http.HttpRequestException", "An error occurred while sending the request.").unwrap_err();
                let ex = vm.exception_value(&e);
                Some(vm.external("System.Threading.Tasks.Task", "FromException", vec![ex], None))
            }
            n if n.starts_with("get_") => some(a[0].get(&n[4..])),
            n if n.starts_with("set_") => { a[0].set(&n[4..], arg(1)); VOID }
            _ => None,
        },
        "HttpClientHandler" | "WebRequestHandler" => match name {
            ".ctor" => if a[0].is_managed() { VOID } else { some(Value::managed(class)) },
            "get_SupportsAutomaticDecompression" | "get_SupportsRedirectConfiguration" | "get_SupportsProxy" => yes(true),
            "get_ClientCertificates" => some(Value::list(vec![])),
            "Dispose" => VOID,
            n if n.starts_with("get_") => some(a[0].get(&n[4..])),
            n if n.starts_with("set_") => { a[0].set(&n[4..], arg(1)); VOID }
            _ => None,
        },
        _ => None,
    }
}