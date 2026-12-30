//! System.Uri and System.UriBuilder. A Uri keeps its text in `ObjData::Uri`; the parts are parsed on demand.
use crate::bcl::Ret;
use crate::value::{ObjData, Value};
use crate::vm::{throw, Vm};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parts { pub scheme: String, pub user: String, pub host: String, pub port: i32, pub path: String, pub query: String, pub fragment: String }

fn default_port(scheme: &str) -> i32 { match scheme { "http" | "ws" => 80, "https" | "wss" => 443, "ftp" => 21, _ => -1 } }

/// Escapes what may not appear in a URI and keeps existing escapes.
fn escape(s: &str, keep: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || keep.as_bytes().contains(&b) { o.push(b as char) } else { o.push_str(&format!("%{:02X}", b)) }
    }
    o
}
const RESERVED: &str = "-_.!~*'();/?:@&=+$,#[]%";

pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) { (b'%', Some(x)) => { o.push(x); i += 3; } (c, _) => { o.push(c); i += 1; } }
    }
    String::from_utf8_lossy(&o).into_owned()
}

fn normalize(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let parts: Vec<&str> = path.split('/').collect();
    for (i, p) in parts.iter().enumerate() {
        match *p { "." => if i + 1 == parts.len() { out.push("") }, ".." => { if out.len() > 1 { out.pop(); } if i + 1 == parts.len() { out.push("") } } p => out.push(p) }
    }
    out.join("/")
}

/// Parses an absolute URI.
pub fn parse(s: &str) -> Option<Parts> {
    let s = s.trim();
    // Windows and UNC paths are file URIs.
    let b = s.as_bytes();
    if b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') { return Some(Parts { scheme: "file".into(), port: -1, path: format!("/{}", s.replace('\\', "/")), ..Default::default() }); }
    if let Some(r) = s.strip_prefix("\\\\") { let r = r.replace('\\', "/"); let (h, p) = r.split_once('/').unwrap_or((&r, "")); return Some(Parts { scheme: "file".into(), host: h.into(), port: -1, path: format!("/{}", p), ..Default::default() }); }
    let (scheme, rest) = s.split_once(':')?;
    if scheme.len() < 2 || !scheme.starts_with(|c: char| c.is_ascii_alphabetic()) || !scheme.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')) { return None; }
    let scheme = scheme.to_ascii_lowercase();
    let (rest, fragment) = rest.find('#').map(|i| (&rest[..i], rest[i..].to_string())).unwrap_or((rest, String::new()));
    let (rest, query) = rest.find('?').map(|i| (&rest[..i], rest[i..].to_string())).unwrap_or((rest, String::new()));
    let Some(r) = rest.strip_prefix("//") else {
        return if default_port(&scheme) > 0 { None } else { Some(Parts { port: -1, scheme, path: rest.into(), query, fragment, ..Default::default() }) };
    };
    let (auth, path) = r.find(['/', '\\']).map(|i| (&r[..i], r[i..].replace('\\', "/"))).unwrap_or((r, String::new()));
    let (user, hp) = auth.rsplit_once('@').map(|(u, h)| (u.to_string(), h)).unwrap_or((String::new(), auth));
    let (host, port) = match hp.rsplit_once(':') { Some((h, p)) if !p.contains(']') => (h, if p.is_empty() { default_port(&scheme) } else { p.parse::<u16>().ok()? as i32 }), _ => (hp, default_port(&scheme)) };
    if host.is_empty() && scheme != "file" || host.contains(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '%')) { return None; }
    let path = if path.is_empty() && default_port(&scheme) > 0 { "/".into() } else { normalize(&path) };
    Some(Parts { scheme, user, host: host.to_lowercase(), port, path: escape(&path, "-_.!~*'();/:@&=+$,[]%"), query: escape(&query, RESERVED), fragment: escape(&fragment, RESERVED) })
}

impl Parts {
    pub fn authority(&self) -> String { if self.port > 0 && self.port != default_port(&self.scheme) { format!("{}:{}", self.host, self.port) } else { self.host.clone() } }
    fn slashes(&self) -> &str { if !self.host.is_empty() || self.scheme == "file" || default_port(&self.scheme) > 0 { "://" } else { ":" } }
    fn left(&self) -> String { format!("{}{}{}{}", self.scheme, self.slashes(), if self.user.is_empty() { String::new() } else { format!("{}@", self.user) }, self.authority()) }
    pub fn full(&self) -> String { format!("{}{}{}{}", self.left(), self.path, self.query, self.fragment) }
    fn local(&self) -> String {
        let p = unescape(&self.path);
        if self.scheme != "file" { return p; }
        if !self.host.is_empty() { return format!("\\\\{}{}", self.host, p.replace('/', "\\")); }
        if p.as_bytes().get(2) == Some(&b':') { p[1..].replace('/', "\\") } else { p }
    }
}

/// Resolves a reference against a base URI.
pub fn combine(base: &str, rel: &str) -> Option<String> {
    if let Some(p) = parse(rel).filter(|_| rel.contains(':')) { return Some(p.full()); }
    let mut b = parse(base)?;
    if let Some(r) = rel.strip_prefix("//") { return parse(&format!("{}://{}", b.scheme, r)).map(|p| p.full()); }
    let (rest, frag) = rel.find('#').map(|i| (&rel[..i], &rel[i..])).unwrap_or((rel, ""));
    let (path, query) = rest.find('?').map(|i| (&rest[..i], &rest[i..])).unwrap_or((rest, ""));
    if !path.is_empty() || !query.is_empty() { b.query = escape(query, RESERVED); }
    if path.starts_with('/') { b.path = path.into(); } else if !path.is_empty() { b.path = format!("{}/{}", b.path.rsplit_once('/').map(|x| x.0).unwrap_or(""), path); }
    b.path = escape(&normalize(&b.path), "-_.!~*'();/:@&=+$,[]%");
    b.fragment = escape(frag, RESERVED);
    Some(b.full())
}

fn text_of(v: &Value) -> Option<String> { match v { Value::Str(s) => Some(s.clone().to_string()), Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Uri(u) => Some(u.clone()), _ => None }, _ => None } }
fn make(s: String) -> Value { Value::obj(ObjData::Uri(s)) }

/// UriKind: RelativeOrAbsolute 0, Absolute 1, Relative 2.
fn create(s: &str, kind: i32) -> Result<Value, &'static str> {
    match parse(s) {
        Some(_) if kind == 2 => Err("A relative URI cannot be created because the 'uriString' parameter represents an absolute URI."),
        Some(p) => Ok(make(p.full())),
        None if kind == 1 => Err(if s.trim().is_empty() { "Invalid URI: The URI is empty." } else { "Invalid URI: The format of the URI could not be determined." }),
        None if s.contains("://") => Err("Invalid URI: The hostname could not be parsed."),
        None => Ok(make(s.to_string())),
    }
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let some = |v: Value| Some(Ok(Some(v)));
    let st = |s: String| Some(Ok(Some(Value::str(s))));
    let yes = |b: bool| Some(Ok(Some(Value::Bool(b))));
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    if class == "System.UriBuilder" { return builder(name, args); }
    match name {
        ".ctor" => {
            if args.get(1)?.is_null() { return Some(throw("System.ArgumentNullException", "Value cannot be null.\r\nParameter name: uriString")); }
            let first = text_of(&args[1])?;
            let two = args.get(2).filter(|v| !matches!(v, Value::I4(_) | Value::Enum(..) | Value::Bool(_)));
            let r = match two { Some(rel) => combine(&first, &text_of(rel)?).map(make).ok_or("Invalid URI: The format of the URI could not be determined."), None => create(&first, match args.get(2) { Some(Value::Bool(_)) | None => 1, Some(k) => k.as_i32() }) };
            return match r { Ok(v) => some(v), Err(m) => Some(throw("System.UriFormatException", m)) };
        }
        "TryCreate" => {
            let r = match (&args[0], &args[1]) { (a, _) if a.is_null() => None, (a, k @ (Value::I4(_) | Value::Enum(..))) => create(&text_of(a)?, k.as_i32()).ok(), (b, r) => text_of(r).and_then(|r| combine(&text_of(b)?, &r)).map(make) };
            let ok = r.is_some();
            if let Err(e) = vm.write_ref(args.last()?, r.unwrap_or(Value::Null)) { return Some(Err(e)); }
            return yes(ok);
        }
        "IsWellFormedUriString" => { let k = args[1].as_i32(); let t = s(0); return yes(!t.contains([' ', '<', '>', '"', '\\']) && match parse(&t) { Some(_) => k != 2, None => k != 1 && !t.contains("://") }); }
        "EscapeDataString" => return st(escape(&s(0), "-_.~")),
        "EscapeUriString" => return st(escape(&s(0), RESERVED)),
        "UnescapeDataString" => return st(unescape(&s(0))),
        "CheckSchemeName" => return yes(!s(0).is_empty() && s(0).bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))),
        "CheckHostName" => { let h = s(0); return some(Value::I4(if h.is_empty() { 0 } else if h.parse::<std::net::Ipv4Addr>().is_ok() { 3 } else if h.parse::<std::net::Ipv6Addr>().is_ok() { 4 } else { 2 })); }
        "op_Equality" | "op_Inequality" | "Equals" => { let same = args[0].is_null() && args[1].is_null() || text_of(&args[0]).is_some() && text_of(&args[0]) == text_of(&args[1]); return yes(same == (name != "op_Inequality")); }
        _ => {}
    }
    let this = text_of(args.first()?)?;
    let parsed = parse(&this);
    match name { "get_IsAbsoluteUri" => return yes(parsed.is_some()), "get_OriginalString" | "ToString" if parsed.is_none() => return st(this), _ => {} }
    let Some(p) = parsed else { return Some(throw("System.InvalidOperationException", "This operation is not supported for a relative URI.")) };
    match name {
        "ToString" => st(format!("{}{}{}{}", p.left(), unescape(&p.path), p.query, p.fragment)),
        "get_AbsoluteUri" | "get_OriginalString" => st(p.full()),
        "get_Scheme" => st(p.scheme), "get_Host" | "get_DnsSafeHost" | "get_IdnHost" => st(p.host.trim_matches(['[', ']']).to_string()),
        "get_Port" => some(Value::I4(p.port)), "get_IsDefaultPort" => yes(p.port == default_port(&p.scheme)), "get_Authority" => st(p.authority()),
        "get_AbsolutePath" => st(p.path), "get_LocalPath" => st(p.local()), "get_Query" => st(p.query), "get_Fragment" => st(p.fragment), "get_UserInfo" => st(p.user),
        "get_PathAndQuery" => st(p.path + &p.query),
        "get_IsFile" => yes(p.scheme == "file"), "get_IsUnc" => yes(p.scheme == "file" && !p.host.is_empty()),
        "get_IsLoopback" => yes(matches!(p.host.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "")),
        "get_HostNameType" => some(Value::I4(if p.host.is_empty() { 1 } else if p.host.starts_with('[') { 4 } else if p.host.parse::<std::net::Ipv4Addr>().is_ok() { 3 } else { 2 })),
        "get_Segments" => some(Value::array("System.String", p.path.split_inclusive('/').map(Value::str).collect())),
        "GetLeftPart" => st(match args[1].as_i32() { 0 => format!("{}{}", p.scheme, p.slashes()), 1 => p.left(), 2 => p.left() + &p.path, _ => p.left() + &p.path + &p.query }),
        "GetComponents" => {
            let c = args[1].as_i32();
            let has = |b: i32| c & b != 0;
            let alone = |b: i32| c & 0x3FFF_FFFF == b;
            let mut o = String::new();
            if has(1) { o.push_str(&p.scheme); if !alone(1) { o.push_str(p.slashes()); } }
            if has(2) && !p.user.is_empty() { o.push_str(&p.user); if !alone(2) { o.push('@'); } }
            if has(4) { o.push_str(&p.host); }
            if has(128) && p.port > 0 || has(8) && p.port > 0 && (alone(8) || p.port != default_port(&p.scheme)) { if o.is_empty() { o.push_str(&p.port.to_string()) } else { o.push_str(&format!(":{}", p.port)) } }
            if has(16) { o.push_str(if alone(16) || o.is_empty() && !has(32) { p.path.trim_start_matches('/') } else { &p.path }); }
            if has(32) { o.push_str(if alone(32) { p.query.trim_start_matches('?') } else { &p.query }); }
            if has(64) { o.push_str(if alone(64) { p.fragment.trim_start_matches('#') } else { &p.fragment }); }
            st(if args.get(2).map(|f| f.as_i32() == 2 || f.as_i32() == 3).unwrap_or(false) { unescape(&o) } else { o })
        }
        "MakeRelativeUri" => {
            let Some(t) = text_of(&args[1]).and_then(|t| parse(&t)) else { return some(args[1].clone()) };
            if t.scheme != p.scheme || t.authority() != p.authority() { return some(args[1].clone()); }
            let (a, b): (Vec<&str>, Vec<&str>) = (p.path.split('/').collect(), t.path.split('/').collect());
            let n = a[..a.len() - 1].iter().zip(&b[..b.len() - 1]).take_while(|(x, y)| x == y).count();
            some(make(format!("{}{}{}{}", "../".repeat(a.len() - 1 - n), b[n..].join("/"), t.query, t.fragment)))
        }
        "IsBaseOf" => { let t = text_of(&args[1])?; let t = parse(&t).map(|x| x.full()).unwrap_or_default(); yes(t.to_lowercase().starts_with(&(p.left() + p.path.rsplit_once('/').map(|x| x.0).unwrap_or("") + "/").to_lowercase())) }
        "GetHashCode" => some(Value::I4(p.full().bytes().fold(5381i32, |h, b| h.wrapping_mul(33) ^ b as i32))),
        _ => None,
    }
}

fn builder(name: &str, args: &[Value]) -> Option<Ret> {
    let some = |v: Value| Some(Ok(Some(v)));
    if name == ".ctor" {
        let p = match args.get(1) { None => Parts { scheme: "http".into(), host: "localhost".into(), port: -1, path: "/".into(), ..Default::default() }, Some(v) if args.len() == 2 => { let t = text_of(v)?; match parse(&t).or_else(|| parse(&format!("http://{}", t))) { Some(p) => p, None => return Some(throw("System.UriFormatException", "Invalid URI: The format of the URI could not be determined.")) } }, Some(v) => Parts { scheme: v.to_display_string(), host: args[2].to_display_string(), port: args.get(3).map(|v| v.as_i32()).unwrap_or(-1), path: args.get(4).map(|v| v.to_display_string()).unwrap_or("/".into()), ..Default::default() } };
        let b = Value::managed("System.UriBuilder");
        for (k, v) in [("Scheme", p.scheme), ("Host", p.host), ("Path", p.path), ("Query", p.query), ("Fragment", p.fragment), ("UserName", p.user)] { b.set(k, Value::str(v)); }
        b.set("Port", Value::I4(p.port));
        return some(b);
    }
    let this = args.first()?;
    let build = || { let mark = |t: String, m: char| if t.is_empty() || t.starts_with(m) { t } else { format!("{}{}", m, t) }; let path = this.gs("Path"); Parts { scheme: this.gs("Scheme").trim_end_matches("://").trim_end_matches(':').to_string(), user: this.gs("UserName"), host: this.gs("Host"), port: this.gi("Port"), path: if path.starts_with('/') { path } else { format!("/{}", path) }, query: mark(this.gs("Query"), '?'), fragment: mark(this.gs("Fragment"), '#') }.full() };
    match name {
        "get_Uri" => some(make(build())),
        "ToString" => some(Value::str(build())),
        // The setter adds the question mark.
        "set_Query" => { let q = args[1].to_display_string(); this.set("Query", Value::Str(if q.is_empty() { q.into() } else { format!("?{}", q).into() })); Some(Ok(None)) }
        n if n.starts_with("get_") => some(this.get(&n[4..])),
        n if n.starts_with("set_") => { this.set(&n[4..], args[1].clone()); Some(Ok(None)) }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_and_references() {
        let p = parse("HTTP://Me@Example.com:8095/a/./b/../c d?x=1#f").unwrap();
        assert_eq!((p.host.as_str(), p.port, p.path.as_str(), p.query.as_str()), ("example.com", 8095, "/a/c%20d", "?x=1"));
        assert_eq!(parse("https://h").unwrap().full(), "https://h/");
        assert_eq!(parse("/only/path"), None);
        assert_eq!(combine("http://h/a/b?q=1", "c?d").as_deref(), Some("http://h/a/c?d"));
        assert_eq!(combine("http://h/a/b", "/x").as_deref(), Some("http://h/x"));
        assert_eq!(combine("http://h/a/b", "https://o/").as_deref(), Some("https://o/"));
        assert_eq!(parse(r"C:\x\y.txt").unwrap().local(), r"C:\x\y.txt");
    }
}
