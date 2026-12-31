//! System.Xml: a mutable document tree with XPath, XmlReader, XmlWriter and XPathNavigator.
//! A node is a managed object, so that managed code can compare, keep and change it. Raw fields: `$name`, `$value`,
//! `$attrs`, `$kids`, `$parent` (weak, to avoid reference cycles) and `$doc` (weak). A node without a parent keeps
//! its document alive in `$keep`; the document does not hold such a node, so that is no cycle.
use std::sync::{Arc, Mutex};

use crate::bcl::Ret;
use crate::value::{ObjData, Value, ObjRef, ObjWeak};
use crate::vm::{throw, Vm};
use crate::xml::{unescape, Xml};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn text(s: impl Into<String>) -> Option<Ret> { some(Value::str(s.into())) }
fn yes(b: bool) -> Option<Ret> { some(Value::Bool(b)) }
fn int(n: i32) -> Option<Ret> { some(Value::I4(n)) }
const VOID: Option<Ret> = Some(Ok(None));

type Link = ObjWeak;

// ---- Tree ----

fn weak(v: &Value) -> Value { match v { Value::Obj(o) => Value::native(Arc::new(ObjRef::downgrade(o))), _ => Value::Null } }
fn linked(v: &Value, field: &str) -> Value { v.f(field).as_native::<Link>().and_then(|w| w.upgrade()).map(Value::Obj).unwrap_or(Value::Null) }
fn parent(n: &Value) -> Value { linked(n, "$parent") }
fn kids(n: &Value) -> Vec<Value> { n.f("$kids").items() }
fn attrs(n: &Value) -> Vec<Value> { n.f("$attrs").items() }
fn name_of(n: &Value) -> String { n.f("$name").to_display_string() }
fn local(n: &str) -> &str { n.rsplit(':').next().unwrap_or(n) }
fn sort(n: &Value) -> &'static str {
    match n.ftype().strip_prefix("System.Xml.Xml").unwrap_or("") { "Document" => "doc", "Element" => "el", "Attribute" => "at", "Text" => "text", "CDataSection" => "cdata", "Comment" => "comment", "Declaration" => "decl", "ProcessingInstruction" => "pi", "Whitespace" | "SignificantWhitespace" => "ws", "DocumentFragment" => "frag", "DocumentType" => "dt", _ => "" }
}
fn is_el(n: &Value) -> bool { sort(n) == "el" }

fn node(class: &str, name: &str, value: &str, doc: &Value) -> Value {
    let v = Value::managed(&format!("System.Xml.Xml{}", class));
    v.setf("$name", Value::str(name));
    v.setf("$value", Value::str(value));
    v.setf("$kids", Value::list(vec![]));
    v.setf("$attrs", Value::list(vec![]));
    v.setf("$doc", weak(doc));
    v
}

/// The document of a node. When nothing holds the document any more, a new one takes its place: nobody can tell.
fn owner(n: &Value) -> Value {
    let d = linked(n, "$doc");
    if !d.is_null() { return d; }
    let mut top = n.clone();
    loop { let p = parent(&top); if p.is_null() { break; } top = p; }
    let d = if sort(&top) == "doc" { top } else { let d = new_doc(); if sort(&top) != "at" { insert(&d, &top, None); } d };
    n.setf("$doc", weak(&d));
    d
}

/// A node that the caller gets before it has a place in the document.
fn loose(n: Value, doc: &Value) -> Value { n.setf("$keep", doc.clone()); n }

fn detach(n: &Value) {
    let p = parent(n);
    if !p.is_null() { p.f(if sort(n) == "at" { "$attrs" } else { "$kids" }).edit_items(|k| k.retain(|x| !x.same(n))); }
    if !p.is_null() { n.setf("$keep", linked(n, "$doc")); }
    n.setf("$parent", Value::Null);
}

fn insert(p: &Value, n: &Value, at: Option<usize>) {
    let list = if sort(n) == "frag" { kids(n) } else { vec![n.clone()] };
    let mut at = at;
    for x in list {
        detach(&x);
        x.setf("$parent", weak(p));
        x.setf("$keep", Value::Null);
        p.f("$kids").edit_items(|k| match at { Some(i) if i <= k.len() => k.insert(i, x.clone()), _ => k.push(x.clone()) });
        at = at.map(|i| i + 1);
    }
}

fn set_attr(e: &Value, name: &str, value: &str) -> Value {
    if let Some(a) = attrs(e).into_iter().find(|a| name_of(a) == name) { a.setf("$value", Value::str(value)); return a; }
    let a = node("Attribute", name, value, &linked(e, "$doc"));
    a.setf("$parent", weak(e));
    e.f("$attrs").edit_items(|l| l.push(a.clone()));
    a
}

fn attr(e: &Value, name: &str) -> Option<String> { attrs(e).iter().find(|a| name_of(a) == name).map(|a| a.f("$value").to_display_string()) }

fn inner_text(n: &Value) -> String {
    match sort(n) { "el" | "doc" | "frag" => kids(n).iter().filter(|k| !matches!(sort(k), "comment" | "pi" | "decl" | "dt")).map(inner_text).collect(), _ => n.f("$value").to_display_string() }
}

fn clear(n: &Value) { for k in kids(n) { detach(&k); } }
fn root(d: &Value) -> Value { kids(d).into_iter().find(is_el).unwrap_or(Value::Null) }

pub fn new_doc() -> Value {
    let d = node("Document", "#document", "", &Value::Null);
    d.setf("$doc", weak(&d));
    d
}

/// Parses markup into the children of `p`.
fn parse_into(doc: &Value, p: &Value, src: &str, keep_ws: bool) -> Result<(), String> {
    let bad = |m: &str| throw::<()>("System.Xml.XmlException", m).unwrap_err();
    // XML readers turn every line end into a line feed.
    let unix = src.replace("\r\n", "\n");
    let src = unix.trim_start_matches('\u{feff}');
    let mut at = 0;
    let mut stack = vec![p.clone()];
    while at < src.len() {
        let rest = &src[at..];
        let top = stack.last().unwrap().clone();
        if let Some(r) = rest.strip_prefix("<!--") {
            let e = r.find("-->").ok_or_else(|| bad("Unexpected end of file while parsing Comment has occurred."))?;
            insert(&top, &node("Comment", "#comment", &r[..e], doc), None);
            at += e + 7;
        } else if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let e = r.find("]]>").ok_or_else(|| bad("Unexpected end of file while parsing CDATA has occurred."))?;
            insert(&top, &node("CDataSection", "#cdata-section", &r[..e], doc), None);
            at += e + 12;
        } else if let Some(r) = rest.strip_prefix("<?") {
            let e = r.find("?>").ok_or_else(|| bad("Unexpected end of file while parsing PI has occurred."))?;
            let (n, v) = r[..e].split_once(char::is_whitespace).unwrap_or((&r[..e], ""));
            insert(&top, &node(if n == "xml" { "Declaration" } else { "ProcessingInstruction" }, n, v.trim(), doc), None);
            at += e + 4;
        } else if rest.starts_with("<!") {
            let sub = rest.find('[').filter(|b| *b < rest.find('>').unwrap_or(0));
            let e = match sub { Some(_) => rest.find("]>").map(|e| e + 1), None => rest.find('>') }.ok_or_else(|| bad("Unexpected DTD declaration."))?;
            if let Some(d) = rest[..e].strip_prefix("<!DOCTYPE") { insert(&top, &node("DocumentType", d.split_whitespace().next().unwrap_or(""), d.trim(), doc), None); }
            at += e + 1;
        } else if let Some(r) = rest.strip_prefix("</") {
            let e = r.find('>').ok_or_else(|| bad("Unexpected end of file has occurred."))?;
            let n = r[..e].trim();
            if stack.len() < 2 { return Err(bad("Unexpected end tag.")); }
            if name_of(&top) != n { return Err(bad(&format!("The '{}' start tag does not match the end tag of '{}'.", name_of(&top), n))); }
            stack.pop();
            at += e + 3;
        } else if rest.starts_with('<') {
            let mut q = None;
            let e = rest.char_indices().find(|(_, c)| { match (q, *c) { (Some(x), c) if c == x => q = None, (None, '"' | '\'') => q = Some(*c), (None, '>') => return true, _ => {} } false }).ok_or_else(|| bad("Unexpected end of file has occurred."))?.0;
            let body = &rest[1..e];
            let closed = body.ends_with('/');
            let body = body.strip_suffix('/').unwrap_or(body);
            let n = body.find(char::is_whitespace).unwrap_or(body.len());
            if n == 0 || !body.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == ':') { return Err(bad("Name cannot begin with this character.")); }
            let el = node("Element", &body[..n], "", doc);
            el.setf("$short", Value::Bool(closed));
            let mut a = body[n..].trim_start();
            while !a.is_empty() {
                let eq = a.find('=').ok_or_else(|| bad("Expected '=' in an attribute."))?;
                let v = a[eq + 1..].trim_start();
                let c = v.chars().next().filter(|c| matches!(c, '"' | '\'')).ok_or_else(|| bad("An attribute value must be quoted."))?;
                let end = v[1..].find(c).ok_or_else(|| bad("Unclosed attribute value."))?;
                // Line breaks and tabs in an attribute value are read as spaces.
                set_attr(&el, a[..eq].trim(), &unescape(&v[1..1 + end].replace("\r\n", " ").replace(['\n', '\r', '\t'], " ")));
                a = v[end + 2..].trim_start();
            }
            insert(&top, &el, None);
            if !closed { stack.push(el); }
            at += e + 1;
        } else {
            let e = rest.find('<').unwrap_or(rest.len());
            let t = &rest[..e];
            if !t.trim().is_empty() {
                if stack.len() == 1 && sort(p) == "doc" { return Err(bad("Data at the root level is invalid. Line 1, position 1.")); }
                insert(&top, &node("Text", "#text", &unescape(t), doc), None);
            } else if keep_ws { insert(&top, &node("Whitespace", "#whitespace", t, doc), None); }
            at += e;
        }
    }
    if stack.len() > 1 { return Err(bad(&format!("Unexpected end of file has occurred. The following elements are not closed: {}.", name_of(stack.last().unwrap())))); }
    if sort(p) == "doc" && root(p).is_null() { return Err(bad("Root element is missing.")); }
    Ok(())
}

pub fn load(src: &str, keep_ws: bool) -> Result<Value, String> {
    let d = new_doc();
    parse_into(&d, &d, src, keep_ws)?;
    Ok(d)
}

/// Converts the runtime's own read-only tree (web.config) into nodes. The document is returned as the second value and
/// must stay alive as long as the node is used.
pub fn from_xml(x: &Arc<Xml>) -> Value {
    let d = new_doc();
    fn go(d: &Value, p: &Value, x: &Arc<Xml>) {
        if x.name.is_empty() { insert(p, &node("Text", "#text", &x.text, d), None); return; }
        let e = node("Element", &x.name, "", d);
        for (k, v) in &x.attrs { set_attr(&e, k, v); }
        insert(p, &e, None);
        for c in &x.children { go(d, &e, c); }
    }
    go(&d, &d, x);
    let r = root(&d);
    r.setf("$owner", d);
    r
}

fn esc(s: &str, attr: bool) -> String {
    let t = s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    if attr { t.replace('"', "&quot;").replace('\n', "&#xA;").replace('\r', "&#xD;").replace('\t', "&#x9;") } else { t }
}

fn write_node(n: &Value, out: &mut String, indent: Option<usize>) {
    match sort(n) {
        "doc" | "frag" => for (i, k) in kids(n).iter().enumerate() { if i > 0 && indent.is_some() { out.push_str("\r\n"); } write_node(k, out, indent) },
        "el" => {
            let name = name_of(n);
            out.push_str(&format!("<{}", name));
            for a in attrs(n) { out.push(' '); write_node(&a, out, None); }
            let k = kids(n);
            if k.is_empty() { out.push_str(&if n.f("$short").as_bool() || indent.is_some() { " />".to_string() } else { format!("></{}>", name) }); return; }
            out.push('>');
            let inner = indent.filter(|_| !k.iter().any(|k| matches!(sort(k), "text" | "cdata" | "ws")));
            for c in &k { if let Some(d) = inner { out.push_str("\r\n"); out.push_str(&"  ".repeat(d + 1)); } write_node(c, out, inner.map(|d| d + 1)); }
            if let Some(d) = inner { out.push_str("\r\n"); out.push_str(&"  ".repeat(d)); }
            out.push_str(&format!("</{}>", name));
        }
        "at" => out.push_str(&format!("{}=\"{}\"", name_of(n), esc(&n.f("$value").to_display_string(), true))),
        "cdata" => out.push_str(&format!("<![CDATA[{}]]>", n.f("$value").to_display_string())),
        "comment" => out.push_str(&format!("<!--{}-->", n.f("$value").to_display_string())),
        // The framework writes the empty internal subset too.
        "dt" => { let v = n.f("$value").to_display_string(); out.push_str(&if v.ends_with(']') { format!("<!DOCTYPE {}>", v) } else { format!("<!DOCTYPE {}[]>", v) }) }
        "decl" | "pi" => out.push_str(&format!("<?{} {}?>", name_of(n), n.f("$value").to_display_string())),
        _ => out.push_str(&esc(&n.f("$value").to_display_string(), false)),
    }
}

/// The markup of a node for a writer, which may ask for indented lines.
fn markup_for(w: &Value, n: &Value, content: bool) -> String {
    let nice = (w.f("$indent").as_bool() || w.get("Formatting").as_i32() == 1).then_some(0);
    if !content || matches!(sort(n), "doc" | "frag") { let mut o = String::new(); write_node(n, &mut o, nice); return o; }
    let mut o = String::new();
    for (i, k) in kids(n).iter().enumerate() { if i > 0 && nice.is_some() { o.push_str("\r\n"); } write_node(k, &mut o, nice); }
    o
}
fn outer(n: &Value) -> String { let mut o = String::new(); write_node(n, &mut o, None); o }
fn inner(n: &Value) -> String { let mut o = String::new(); for k in kids(n) { write_node(&k, &mut o, None); } o }

// ---- XPath ----

#[derive(Debug, Clone, PartialEq)]
enum T { Name(String), Str(String), Num(f64), Op(&'static str) }

#[derive(Debug, Clone)]
enum E { Path(bool, Option<Box<E>>, Vec<Step>), Str(String), Num(f64), Bin(&'static str, Box<E>, Box<E>), Call(String, Vec<E>), Neg(Box<E>) }

#[derive(Debug, Clone)]
struct Step { axis: String, test: String, preds: Vec<E> }

enum X { Nodes(Vec<Value>), S(String), N(f64), B(bool) }

fn lex(s: &str) -> Result<Vec<T>, String> {
    let c: Vec<char> = s.chars().collect();
    let (mut i, mut out) = (0, Vec::new());
    'next: while i < c.len() {
        if c[i].is_whitespace() { i += 1; continue; }
        if matches!(c[i], '"' | '\'') { let q = c[i]; let e = c[i + 1..].iter().position(|x| *x == q).ok_or("Unclosed string")?; out.push(T::Str(c[i + 1..i + 1 + e].iter().collect())); i += e + 2; continue; }
        if c[i].is_ascii_digit() { let e = c[i..].iter().take_while(|x| x.is_ascii_digit() || **x == '.').count(); out.push(T::Num(c[i..i + e].iter().collect::<String>().parse().unwrap_or(0.0))); i += e; continue; }
        for op in ["//", "::", "!=", "<=", ">=", "..", "/", "[", "]", "(", ")", "@", ",", "|", "+", "-", "=", "<", ">", "*", "."] {
            if c[i..].iter().take(op.len()).collect::<String>() == op { out.push(T::Op(op)); i += op.len(); continue 'next; }
        }
        let e = c[i..].iter().enumerate().take_while(|(k, x)| x.is_alphanumeric() || matches!(x, '_' | '-' | '.') || **x == ':' && c.get(i + k + 1) != Some(&':') && (*k == 0 || c[i + k - 1] != ':')).count();
        if e == 0 { return Err(format!("'{}' has an invalid token.", s)); }
        out.push(T::Name(c[i..i + e].iter().collect()));
        i += e;
    }
    Ok(out)
}

struct P { t: Vec<T>, i: usize }

impl P {
    fn op(&mut self, o: &str) -> bool { let ok = matches!(self.t.get(self.i), Some(T::Op(x)) if *x == o); if ok { self.i += 1; } ok }
    fn word(&mut self, w: &str) -> bool { let ok = matches!(self.t.get(self.i), Some(T::Name(x)) if x == w); if ok { self.i += 1; } ok }
    fn need(&mut self, o: &str) -> Result<(), String> { if self.op(o) { Ok(()) } else { Err(format!("Expected '{}' in the XPath expression.", o)) } }
    fn level(&mut self, l: usize) -> Result<E, String> {
        const OPS: [&[&str]; 6] = [&["or"], &["and"], &["=", "!="], &["<=", ">=", "<", ">"], &["+", "-"], &["*", "div", "mod"]];
        if l == OPS.len() { if self.op("-") { return Ok(E::Neg(Box::new(self.level(l)?))); } let mut a = self.path()?; while self.op("|") { a = E::Bin("|", Box::new(a), Box::new(self.path()?)); } return Ok(a); }
        let mut a = self.level(l + 1)?;
        'again: loop { for o in OPS[l] { if self.op(o) || self.word(o) { a = E::Bin(o, Box::new(a), Box::new(self.level(l + 1)?)); continue 'again; } } return Ok(a); }
    }
    fn path(&mut self) -> Result<E, String> {
        let mut start = None;
        match self.t.get(self.i).cloned() {
            Some(T::Str(s)) => { self.i += 1; return Ok(E::Str(s)); }
            Some(T::Num(n)) => { self.i += 1; return Ok(E::Num(n)); }
            Some(T::Op("(")) => { self.i += 1; let e = self.level(0)?; self.need(")")?; start = Some(e); }
            Some(T::Name(f)) if matches!(self.t.get(self.i + 1), Some(T::Op("("))) && !matches!(f.as_str(), "text" | "node" | "comment" | "processing-instruction") => {
                self.i += 2;
                let mut a = Vec::new();
                while !self.op(")") { a.push(self.level(0)?); if !self.op(",") { self.need(")")?; break; } }
                start = Some(E::Call(f, a));
            }
            _ => {}
        }
        let mut steps = Vec::new();
        if let Some(s) = start {
            let mut preds = Vec::new();
            while self.op("[") { preds.push(self.level(0)?); self.need("]")?; }
            if !preds.is_empty() { steps.push(Step { axis: "self".into(), test: "node()".into(), preds }); }
            if !matches!(self.t.get(self.i), Some(T::Op("/" | "//"))) { return Ok(if steps.is_empty() { s } else { E::Path(false, Some(Box::new(s)), steps) }); }
            if self.op("//") { steps.push(any()); } else { self.op("/"); }
            self.steps(&mut steps)?;
            return Ok(E::Path(false, Some(Box::new(s)), steps));
        }
        let abs = if self.op("//") { steps.push(any()); true } else { self.op("/") };
        if abs && steps.is_empty() && !matches!(self.t.get(self.i), Some(T::Name(_) | T::Op("*" | "@" | "." | ".."))) { return Ok(E::Path(true, None, steps)); }
        self.steps(&mut steps)?;
        Ok(E::Path(abs, None, steps))
    }
    fn steps(&mut self, out: &mut Vec<Step>) -> Result<(), String> {
        loop {
            let mut s = Step { axis: "child".into(), test: String::new(), preds: vec![] };
            if self.op(".") { s.axis = "self".into(); s.test = "node()".into(); }
            else if self.op("..") { s.axis = "parent".into(); s.test = "node()".into(); }
            else {
                if self.op("@") { s.axis = "attribute".into(); }
                if self.op("*") { s.test = "*".into(); } else {
                    let Some(T::Name(n)) = self.t.get(self.i).cloned() else { return Err("Expression must evaluate to a node-set.".into()) };
                    self.i += 1;
                    if self.op("::") { s.axis = n; if self.op("*") { s.test = "*".into(); } else if let Some(T::Name(n)) = self.t.get(self.i).cloned() { self.i += 1; s.test = n; } } else { s.test = n; }
                    if self.op("(") { self.need(")")?; s.test.push_str("()"); }
                }
            }
            while self.op("[") { s.preds.push(self.level(0)?); self.need("]")?; }
            out.push(s);
            if self.op("//") { out.push(any()); } else if !self.op("/") { return Ok(()); }
        }
    }
}

fn any() -> Step { Step { axis: "descendant-or-self".into(), test: "node()".into(), preds: vec![] } }

fn descend(n: &Value, out: &mut Vec<Value>) { for k in kids(n) { out.push(k.clone()); descend(&k, out); } }

fn axis(n: &Value, a: &str) -> Vec<Value> {
    let siblings = |after: bool| { let all = kids(&parent(n)); let i = all.iter().position(|x| x.same(n)).unwrap_or(0); if after { all[(i + 1).min(all.len())..].to_vec() } else { all[..i].iter().rev().cloned().collect() } };
    match a {
        "child" => kids(n), "attribute" => attrs(n), "self" => vec![n.clone()],
        "parent" => Some(parent(n)).filter(|p| !p.is_null()).into_iter().collect(),
        "descendant" | "descendant-or-self" => { let mut o = if a.ends_with("self") { vec![n.clone()] } else { vec![] }; descend(n, &mut o); o }
        "ancestor" | "ancestor-or-self" => { let mut o = if a.ends_with("self") { vec![n.clone()] } else { vec![] }; let mut p = parent(n); while !p.is_null() { o.push(p.clone()); p = parent(&p); } o }
        "following-sibling" => siblings(true), "preceding-sibling" => siblings(false),
        _ => vec![],
    }
}

fn fits(n: &Value, a: &str, t: &str) -> bool {
    match t {
        "node()" => true,
        "text()" => matches!(sort(n), "text" | "cdata"),
        "comment()" => sort(n) == "comment",
        "*" => if a == "attribute" { true } else { is_el(n) },
        // Prefixes are compared as written, or ignored when only one side has one.
        t => (a == "attribute" || is_el(n)) && { let m = name_of(n); m == t || t.contains(':') != m.contains(':') && t.contains(':') && local(t) == m || t.contains(':') && m.contains(':') && local(t) == local(&m) },
    }
}

impl X {
    fn s(&self) -> String { match self { X::Nodes(n) => n.first().map(inner_text).unwrap_or_default(), X::S(s) => s.clone(), X::N(n) => crate::format::double_to_string(*n), X::B(b) => b.to_string() } }
    fn n(&self) -> f64 { match self { X::N(n) => *n, X::B(b) => *b as i32 as f64, _ => self.s().trim().parse().unwrap_or(f64::NAN) } }
    fn b(&self) -> bool { match self { X::Nodes(n) => !n.is_empty(), X::S(s) => !s.is_empty(), X::N(n) => *n != 0.0 && !n.is_nan(), X::B(b) => *b } }
}

fn compare(o: &str, a: &X, b: &X) -> bool {
    match (a, b) {
        (X::Nodes(l), X::Nodes(r)) => l.iter().any(|x| r.iter().any(|y| compare(o, &X::S(inner_text(x)), &X::S(inner_text(y))))),
        (X::Nodes(l), r) if !matches!(r, X::B(_)) => l.iter().any(|x| compare(o, &X::S(inner_text(x)), r)),
        (l, X::Nodes(r)) if !matches!(l, X::B(_)) => r.iter().any(|x| compare(o, l, &X::S(inner_text(x)))),
        _ => match o {
            "=" | "!=" => { let eq = if matches!(a, X::B(_)) || matches!(b, X::B(_)) { a.b() == b.b() } else if matches!(a, X::N(_)) || matches!(b, X::N(_)) { a.n() == b.n() } else { a.s() == b.s() }; eq == (o == "=") }
            "<" => a.n() < b.n(), "<=" => a.n() <= b.n(), ">" => a.n() > b.n(), _ => a.n() >= b.n(),
        },
    }
}

fn eval(e: &E, n: &Value, pos: usize, last: usize) -> Result<X, String> {
    Ok(match e {
        E::Str(s) => X::S(s.clone()),
        E::Num(x) => X::N(*x),
        E::Neg(x) => X::N(-eval(x, n, pos, last)?.n()),
        E::Bin("or", a, b) => X::B(eval(a, n, pos, last)?.b() || eval(b, n, pos, last)?.b()),
        E::Bin("and", a, b) => X::B(eval(a, n, pos, last)?.b() && eval(b, n, pos, last)?.b()),
        E::Bin(o, a, b) => {
            let (a, b) = (eval(a, n, pos, last)?, eval(b, n, pos, last)?);
            match *o {
                "|" => { let (X::Nodes(mut l), X::Nodes(r)) = (a, b) else { return Err("Expression must evaluate to a node-set.".into()) }; for x in r { if !l.iter().any(|y| y.same(&x)) { l.push(x); } } X::Nodes(l) }
                "+" => X::N(a.n() + b.n()), "-" => X::N(a.n() - b.n()), "*" => X::N(a.n() * b.n()), "div" => X::N(a.n() / b.n()), "mod" => X::N(a.n() % b.n()),
                o => X::B(compare(o, &a, &b)),
            }
        }
        E::Path(abs, start, steps) => {
            let mut cur = match start { Some(s) => match eval(s, n, pos, last)? { X::Nodes(l) => l, _ => return Err("Expression must evaluate to a node-set.".into()) }, None if *abs => { let mut t = n.clone(); loop { let p = parent(&t); if p.is_null() { break; } t = p; } vec![t] } None => vec![n.clone()] };
            for s in steps {
                let mut next: Vec<Value> = Vec::new();
                let whole = s.axis == "self" && start.is_some();
                let groups: Vec<Vec<Value>> = if whole { vec![cur.clone()] } else { cur.iter().map(|c| axis(c, &s.axis).into_iter().filter(|x| fits(x, &s.axis, &s.test)).collect()).collect() };
                for mut l in groups {
                    for p in &s.preds {
                        let count = l.len();
                        let mut keep = Vec::new();
                        for (i, x) in l.into_iter().enumerate() { let r = eval(p, &x, i + 1, count)?; if match r { X::N(k) => k == (i + 1) as f64, r => r.b() } { keep.push(x); } }
                        l = keep;
                    }
                    // Steps downwards from distinct nodes can only meet again after `//`.
                    let check = cur.len() > 1 && s.axis != "child" && s.axis != "attribute";
                    for x in l { if !check || !next.iter().any(|y| y.same(&x)) { next.push(x); } }
                }
                cur = next;
            }
            X::Nodes(cur)
        }
        E::Call(f, a) => {
            let mut v = Vec::new();
            for x in a { v.push(eval(x, n, pos, last)?); }
            let s = |i: usize| v.get(i).map(|x| x.s()).unwrap_or_else(|| inner_text(n));
            let subject = || match v.first() { Some(X::Nodes(l)) => l.first().cloned().unwrap_or(Value::Null), _ => n.clone() };
            match f.as_str() {
                "position" => X::N(pos as f64), "last" => X::N(last as f64),
                "count" => X::N(if let Some(X::Nodes(l)) = v.first() { l.len() as f64 } else { 0.0 }),
                "not" => X::B(!v.first().map(|x| x.b()).unwrap_or(false)), "true" => X::B(true), "false" => X::B(false), "boolean" => X::B(v[0].b()),
                "string" => X::S(s(0)), "number" => X::N(v.first().map(|x| x.n()).unwrap_or(f64::NAN)), "concat" => X::S(v.iter().map(|x| x.s()).collect()),
                "contains" => X::B(s(0).contains(&s(1))), "starts-with" => X::B(s(0).starts_with(&s(1))), "string-length" => X::N(s(0).chars().count() as f64),
                "normalize-space" => X::S(s(0).split_whitespace().collect::<Vec<_>>().join(" ")),
                "substring-before" => X::S(s(0).split_once(&s(1)).map(|x| x.0.to_string()).unwrap_or_default()), "substring-after" => X::S(s(0).split_once(&s(1)).map(|x| x.1.to_string()).unwrap_or_default()),
                "substring" => { let a = v[1].n().round() as i64; let len = v.get(2).map(|x| x.n().round() as i64).unwrap_or(i64::MAX / 2); X::S(s(0).chars().enumerate().filter(|(i, _)| { let p = *i as i64 + 1; p >= a && p < a + len }).map(|x| x.1).collect()) }
                "translate" => { let (from, to): (Vec<char>, Vec<char>) = (s(1).chars().collect(), s(2).chars().collect()); X::S(s(0).chars().filter_map(|c| match from.iter().position(|x| *x == c) { Some(i) => to.get(i).copied(), None => Some(c) }).collect()) }
                "name" => X::S(name_of(&subject())), "local-name" => X::S(local(&name_of(&subject())).to_string()), "namespace-uri" => X::S(String::new()),
                "sum" => X::N(if let Some(X::Nodes(l)) = v.first() { l.iter().map(|x| X::S(inner_text(x)).n()).sum() } else { 0.0 }),
                "floor" => X::N(v[0].n().floor()), "ceiling" => X::N(v[0].n().ceil()), "round" => X::N(v[0].n().round()),
                f => return Err(format!("Namespace Manager or XsltContext needed for the function '{}'.", f)),
            }
        }
    })
}

fn xpath(n: &Value, expr: &str) -> Result<X, String> {
    let fail = |m: String| throw::<X>("System.Xml.XPath.XPathException", m).err().unwrap();
    let mut p = P { t: lex(expr).map_err(fail)?, i: 0 };
    let e = p.level(0).map_err(fail)?;
    if p.i < p.t.len() { return Err(fail(format!("'{}' has an invalid token.", expr))); }
    eval(&e, n, 1, 1).map_err(fail)
}

pub fn select(n: &Value, expr: &str) -> Result<Vec<Value>, String> {
    match xpath(n, expr)? { X::Nodes(l) => Ok(l), _ => throw("System.Xml.XPath.XPathException", "Expression must evaluate to a node-set.") }
}

// ---- Shims ----

fn list(class: &str, items: Vec<Value>) -> Value { let l = Value::managed(class); l.setf("$items", Value::list(items)); l }

/// Text behind a path, stream, reader or writer argument.
fn source(vm: &mut Vm, v: &Value) -> Result<String, String> {
    if v.is_str() {
        let p = v.to_display_string();
        let file = if cfg!(windows) { p.strip_prefix("file:///").unwrap_or(&p) } else { p.strip_prefix("file://").unwrap_or(&p) };
        return match vm.external("System.IO.File", "ReadAllText", vec![Value::str(file)], None)? { Some(t) => Ok(t.to_display_string()), None => Ok(String::new()) };
    }
    if v.f("$node").is_managed() { return Ok(outer(&v.f("$node"))); }
    if let Some(b) = v.f("$bytes").as_native::<Mutex<Vec<u8>>>() {
        let b = b.lock().unwrap();
        let from = (v.f("$pos").as_i64().max(0) as usize).min(b.len());
        return Ok(String::from_utf8_lossy(&b[from..]).into_owned());
    }
    if v.f("$text").is_str() {
        let t = v.f("$text").to_display_string();
        let from = v.f("$pos").as_i32().max(0) as usize;
        return Ok(t.get(from..).unwrap_or("").to_string());
    }
    Ok(vm.call_method(v, "ReadToEnd", vec![])?.to_display_string())
}

/// The root element of what an XML source holds: a reader, a stream, a TextReader or a file name.
pub fn root_of(vm: &mut Vm, v: &Value) -> Result<Arc<Xml>, String> {
    let text = if v.f("$ev").as_native::<Vec<Ev>>().is_some() { outer(&v.f("$node")) } else { source(vm, v)? };
    crate::xml::parse(&text).map_err(|e| format!("{}System.Xml.XmlException|{}", crate::vm::EX, e))
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let short = class.strip_prefix("System.Xml.")?;
    match short {
        "XmlReader" | "XmlTextReader" | "XmlNodeReader" => reader(vm, short, name, args),
        "XmlWriter" | "XmlTextWriter" => writer(vm, short, name, args),
        "XmlWriterSettings" | "XmlReaderSettings" => match name {
            ".ctor" => some(Value::managed(class)),
            n if n.starts_with("set_") => { args[0].set(&n[4..], args[1].clone()); VOID }
            n if n.starts_with("get_") => some(args[0].get(&n[4..])),
            _ => None,
        },
        "XmlNamespaceManager" | "NameTable" | "XmlNameTable" => match name { ".ctor" => some(Value::managed(class)), "AddNamespace" => { args[0].set(&args[1].to_display_string(), args[2].clone()); VOID } "LookupNamespace" => some(args[0].get(&args[1].to_display_string())), "HasNamespace" => yes(args[0].has(&args[1].to_display_string())), "get_NameTable" => some(Value::managed("System.Xml.NameTable")), "Add" | "Get" => some(args[1].clone()), "PushScope" => VOID, "PopScope" => yes(true), _ => None },
        "XmlConvert" => { let s = args[0].to_display_string(); match name { "ToString" => match &args[0] { Value::Bool(b) => text(if *b { "true" } else { "false" }), v => Some(vm.to_s(v).map(|t| Some(Value::str(t)))) }, "ToBoolean" => yes(matches!(s.trim(), "true" | "1")), "ToInt32" => Some(vm.parse_as(&s, "System.Int32").map(Some)), "EncodeName" | "EncodeLocalName" | "DecodeName" => text(s), _ => None } }
        "XPath.XPathDocument" => match name {
            ".ctor" => { let t = tri!(source(vm, args.get(1)?)); let d = tri!(load(&t, false)); let v = Value::managed(class); v.setf("$node", d); some(v) }
            "CreateNavigator" => some(navigator(&args[0].f("$node"))),
            _ => None,
        },
        "XPath.XPathNavigator" | "XPath.XPathItem" | "XPath.IXPathNavigable" => navigate(vm, name, args),
        "XPath.XPathNodeIterator" => {
            let (this, i) = (args[0].clone(), args[0].f("$i").as_i32());
            match name { "MoveNext" => { this.setf("$i", Value::I4(i + 1)); yes(((i + 1) as usize) < this.items().len()) } "get_Current" => some(this.items().get(i.max(0) as usize).cloned().unwrap_or(Value::Null)), "get_Count" => int(this.items().len() as i32), "get_CurrentPosition" => int(i + 1), "Clone" => { let c = list(class, this.items()); c.setf("$i", Value::I4(i)); some(c) } "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: this.items(), index: -1 })), _ => None }
        }
        "XPath.XPathExpression" => match name { "Compile" => { let e = Value::managed(class); e.setf("$expr", args[0].clone()); some(e) } "SetContext" | "AddSort" => VOID, "get_Expression" => some(args[0].f("$expr")), _ => None },
        "XmlNodeList" => match name { "get_Count" => int(args[0].items().len() as i32), "get_ItemOf" | "Item" | "get_Item" => some(args[0].items().get(args[1].as_i32().max(0) as usize).cloned().unwrap_or(Value::Null)), "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: args[0].items(), index: -1 })), "Dispose" => VOID, _ => None },
        "XmlAttributeCollection" | "XmlNamedNodeMap" => {
            let owner = args[0].f("$of");
            let find = |v: &Value| match v { Value::Str(s) => attrs(&owner).into_iter().find(|a| name_of(a) == *s), i => attrs(&owner).into_iter().nth(i.as_i32().max(0) as usize) };
            match name {
                "get_Count" => int(attrs(&owner).len() as i32),
                "get_ItemOf" | "get_Item" | "GetNamedItem" | "Item" => some(find(&args[1]).unwrap_or(Value::Null)),
                "Append" | "Prepend" | "SetNamedItem" => { let a = &args[1]; if let Some(old) = find(&Value::str(name_of(a))) { detach(&old); } detach(a); a.setf("$parent", weak(&owner)); a.setf("$keep", Value::Null); owner.f("$attrs").edit_items(|l| if name == "Prepend" { l.insert(0, a.clone()) } else { l.push(a.clone()) }); some(a.clone()) }
                "Remove" | "RemoveNamedItem" => { let a = if args[1].is_str() { find(&args[1])? } else { args[1].clone() }; detach(&a); some(a) }
                "RemoveAt" => { let a = find(&args[1])?; detach(&a); some(a) }
                "RemoveAll" => { for a in attrs(&owner) { detach(&a); } VOID }
                "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: attrs(&owner), index: -1 })),
                _ => None,
            }
        }
        s if s.starts_with("Xml") && !s.contains("Exception") && !s.contains('.') => tree(vm, short, name, args),
        _ => None,
    }
}

fn tree(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let this = args.first()?.clone();
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    if name == ".ctor" {
        if class != "XmlDocument" { return None; }
        let d = new_doc();
        // An application class derived from XmlDocument
        if this.is_managed() { for k in ["$name", "$value", "$kids", "$attrs"] { this.setf(k, d.f(k)); } this.setf("$doc", weak(&this)); return VOID; }
        return some(d);
    }
    let kind = if class == "XmlDocument" && sort(&this).is_empty() && this.is_managed() { "doc" } else { sort(&this) };
    if kind.is_empty() { return None; }
    let doc = if kind == "doc" { this.clone() } else { linked(&this, "$doc") };
    let near = |step: i32| { let all = kids(&parent(&this)); let i = all.iter().position(|x| x.same(&this)).map(|i| i as i32 + step).unwrap_or(-1); if i < 0 { Value::Null } else { all.get(i as usize).cloned().unwrap_or(Value::Null) } };
    let at = |r: &Value| kids(&this).iter().position(|x| x.same(r));
    match name {
        // Document
        "Load" | "LoadXml" => {
            let a = args.get(1)?.clone();
            let t = if name == "LoadXml" { s(1) } else if let Some(r) = a.f("$node").is_managed().then(|| a.f("$node")) { outer(&r) } else { tri!(source(vm, &a)) };
            clear(&this);
            tri!(parse_into(&this, &this, &t, this.f("$keep").as_bool()));
            VOID
        }
        "get_DocumentElement" => some(root(&this)),
        "set_PreserveWhitespace" => { this.setf("$keep", args[1].clone()); VOID }
        "get_PreserveWhitespace" => some(this.f("$keep")),
        "set_XmlResolver" | "Normalize" => VOID,
        "get_XmlResolver" | "get_DocumentType" | "get_SchemaInfo" => some(Value::Null),
        "get_NameTable" => some(Value::managed("System.Xml.NameTable")),
        "CreateElement" => {
            let e = node("Element", &match args.len() { 4 if !s(1).is_empty() => format!("{}:{}", s(1), s(2)), 4 => s(2), _ => s(1) }, "", &this);
            e.setf("$short", Value::Bool(true));
            some(loose(e, &this))
        }
        "CreateAttribute" => some(loose(node("Attribute", &if args.len() == 4 && !s(1).is_empty() { format!("{}:{}", s(1), s(2)) } else if args.len() == 4 { s(2) } else { s(1) }, "", &this), &this)),
        "CreateTextNode" => some(node("Text", "#text", &s(1), &this)),
        "CreateCDataSection" => some(node("CDataSection", "#cdata-section", &s(1), &this)),
        "CreateComment" => some(node("Comment", "#comment", &s(1), &this)),
        "CreateDocumentFragment" => some(node("DocumentFragment", "#document-fragment", "", &this)),
        "CreateXmlDeclaration" => some(node("Declaration", "xml", &format!("version=\"{}\"{}{}", s(1), if s(2).is_empty() { String::new() } else { format!(" encoding=\"{}\"", s(2)) }, if s(3).is_empty() { String::new() } else { format!(" standalone=\"{}\"", s(3)) }), &this)),
        "CreateNode" => {
            let k = if args[1].is_str() { match s(1).as_str() { "element" => 1, "attribute" => 2, "text" => 3, "cdatasection" => 4, "comment" => 8, _ => return None } } else { args[1].as_i32() };
            some(loose(match k { 1 => node("Element", &s(2), "", &this), 2 => node("Attribute", &s(2), "", &this), 3 => node("Text", "#text", "", &this), 4 => node("CDataSection", "#cdata-section", "", &this), 8 => node("Comment", "#comment", "", &this), _ => return None }, &this))
        }
        "ImportNode" => { let c = copy(&args[1], args[2].as_bool(), &this); some(loose(c, &this)) }
        "GetElementById" => { let id = s(1); let mut all = vec![]; descend(&this, &mut all); some(all.into_iter().find(|e| is_el(e) && attr(e, "id").as_deref() == Some(&id)).unwrap_or(Value::Null)) }
        "Save" => {
            let ws = { let mut all = vec![]; descend(&this, &mut all); all.iter().any(|n| sort(n) == "ws") };
            let mut o = String::new();
            write_node(&this, &mut o, if ws { None } else { Some(0) });
            let to = args.get(1)?.clone();
            // An XmlWriter decides about the declaration and the layout.
            if !to.f("$b").is_null() {
                tri!(vm.call_method(&to, "WriteStartDocument", vec![]));
                let indent = if to.f("$indent").as_bool() && !ws { Some(0) } else { None };
                o.clear();
                for (i, k) in kids(&this).iter().filter(|k| k.ftype() != "System.Xml.XmlDeclaration").enumerate() { if i > 0 && indent.is_some() { o.push_str("\r\n"); } write_node(k, &mut o, indent); }
            }
            if to.f("$b").is_null() { tri!(put(vm, &to, &o)); } else { tri!(emit(vm, &to, &o)); tri!(vm.call_method(&to, "Flush", vec![])); }
            VOID
        }
        // Reading
        "get_Name" => some(this.f("$name")),
        "get_LocalName" => text(local(&name_of(&this))),
        "get_Prefix" => text(name_of(&this).split_once(':').map(|x| x.0.to_string()).unwrap_or_default()),
        "get_NamespaceURI" => {
            let n = name_of(&this);
            let key = match n.split_once(':') { Some((p, _)) => format!("xmlns:{}", p), None if kind == "at" => return text(""), None => "xmlns".into() };
            let mut cur = if kind == "at" { parent(&this) } else { this.clone() };
            while !cur.is_null() { if let Some(u) = attr(&cur, &key) { return text(u); } cur = parent(&cur); }
            text("")
        }
        "get_NodeType" => some(Value::Enum("System.Xml.XmlNodeType".into(), match kind { "el" => 1, "at" => 2, "text" => 3, "cdata" => 4, "pi" => 7, "comment" => 8, "doc" => 9, "dt" => 10, "frag" => 11, "decl" => 17, _ => 13 })),
        "get_Value" => some(if matches!(kind, "el" | "doc" | "frag") { Value::Null } else { this.f("$value") }),
        "get_Data" => some(this.f("$value")),
        "get_InnerText" => text(inner_text(&this)),
        "get_InnerXml" => text(if kind == "at" { esc(&s(0), true) } else { inner(&this) }),
        "get_OuterXml" => text(outer(&this)),
        "get_OwnerDocument" => some(if kind == "doc" { Value::Null } else { owner(&this) }),
        "get_ParentNode" => some(if kind == "at" { Value::Null } else { parent(&this) }),
        "get_OwnerElement" => some(parent(&this)),
        "get_NextSibling" => some(near(1)),
        "get_PreviousSibling" => some(near(-1)),
        "get_FirstChild" => some(kids(&this).first().cloned().unwrap_or(Value::Null)),
        "get_LastChild" => some(kids(&this).last().cloned().unwrap_or(Value::Null)),
        "get_HasChildNodes" => yes(!kids(&this).is_empty()),
        "get_ChildNodes" => some(list("System.Xml.XmlNodeList", kids(&this))),
        "get_Attributes" => { if kind != "el" { return some(Value::Null); } let c = Value::managed("System.Xml.XmlAttributeCollection"); c.setf("$of", this.clone()); c.setf("$items", this.f("$attrs")); some(c) }
        "get_HasAttributes" => yes(!attrs(&this).is_empty()),
        "get_IsEmpty" => yes(this.f("$short").as_bool() && kids(&this).is_empty()),
        "get_Specified" => yes(true),
        "get_BaseURI" => text(""),
        "get_Item" => { let n = s(1); some(kids(&this).into_iter().find(|k| is_el(k) && name_of(k) == n).unwrap_or(Value::Null)) }
        "SelectNodes" => some(list("System.Xml.XmlNodeList", tri!(select(&this, &s(1))))),
        "SelectSingleNode" => some(tri!(select(&this, &s(1))).into_iter().next().unwrap_or(Value::Null)),
        "GetElementsByTagName" => { let n = s(1); let mut all = vec![]; descend(&this, &mut all); some(list("System.Xml.XmlNodeList", all.into_iter().filter(|e| is_el(e) && (n == "*" || name_of(e) == n)).collect())) }
        "GetAttribute" => text(attr(&this, &s(1)).unwrap_or_default()),
        "GetAttributeNode" => { let n = s(1); some(attrs(&this).into_iter().find(|a| name_of(a) == n).unwrap_or(Value::Null)) }
        "HasAttribute" => yes(attr(&this, &s(1)).is_some()),
        "GetEnumerator" => some(Value::obj(ObjData::Enumerator { items: kids(&this), index: -1 })),
        "CreateNavigator" => some(navigator(&this)),
        "Clone" => some(copy(&this, true, &doc)),
        "CloneNode" => some(copy(&this, args[1].as_bool(), &doc)),
        // Changing
        "set_Value" | "set_Data" => { this.setf("$value", args[1].clone()); VOID }
        "set_InnerText" => { if kind == "el" { clear(&this); if !s(1).is_empty() { insert(&this, &node("Text", "#text", &s(1), &doc), None); } } else { this.setf("$value", args[1].clone()); } VOID }
        "set_InnerXml" => { if kind == "at" { this.setf("$value", args[1].clone()); return VOID; } clear(&this); tri!(parse_into(&doc, &this, &s(1), this.f("$keep").as_bool())); VOID }
        "SetAttribute" => { let (n, v) = if args.len() > 3 { (s(1), s(3)) } else { (s(1), s(2)) }; set_attr(&this, &n, &v); if args.len() > 3 { text(v) } else { VOID } }
        "SetAttributeNode" => { let a = args[1].clone(); if let Some(old) = attrs(&this).into_iter().find(|x| name_of(x) == name_of(&a)) { detach(&old); } detach(&a); a.setf("$parent", weak(&this)); this.f("$attrs").edit_items(|l| l.push(a)); some(Value::Null) }
        "RemoveAttribute" => { if let Some(a) = attrs(&this).into_iter().find(|a| name_of(a) == s(1)) { detach(&a); } VOID }
        "AppendChild" => { insert(&this, &args[1], None); some(args[1].clone()) }
        "PrependChild" => { insert(&this, &args[1], Some(0)); some(args[1].clone()) }
        "InsertBefore" | "InsertAfter" => { detach(&args[1]); let i = if args[2].is_null() { if name == "InsertAfter" { Some(0) } else { None } } else { at(&args[2]).map(|i| i + (name == "InsertAfter") as usize) }; insert(&this, &args[1], i); some(args[1].clone()) }
        "RemoveChild" => { if !parent(&args[1]).same(&this) { return Some(throw("System.ArgumentException", "The node to be removed is not a child of this node.")); } detach(&args[1]); some(args[1].clone()) }
        "ReplaceChild" => { let i = at(&args[2]); detach(&args[2]); insert(&this, &args[1], i); some(args[2].clone()) }
        "RemoveAll" => { clear(&this); for a in attrs(&this) { detach(&a); } VOID }
        "WriteTo" => { tri!(emit(vm, &args[1], &markup_for(&args[1], &this, false))); VOID }
        "WriteContentTo" => { tri!(emit(vm, &args[1], &markup_for(&args[1], &this, true))); VOID }
        "get_Encoding" | "get_Version" | "get_Standalone" if kind == "decl" => { let v = s(0); let _ = v; let key = name[4..].to_lowercase(); let t = this.f("$value").to_display_string(); text(t.split_once(&format!("{}=", key)).and_then(|x| x.1.get(1..)).and_then(|x| x.split(['"', '\'']).next()).unwrap_or("").to_string()) }
        _ => None,
    }
}

fn copy(n: &Value, deep: bool, doc: &Value) -> Value {
    let c = if sort(n) == "doc" { new_doc() } else { node(n.ftype().trim_start_matches("System.Xml.Xml"), &name_of(n), &n.f("$value").to_display_string(), doc) };
    c.setf("$short", n.f("$short"));
    for a in attrs(n) { set_attr(&c, &name_of(&a), &a.f("$value").to_display_string()); }
    if deep { let d = if sort(n) == "doc" { c.clone() } else { doc.clone() }; for k in kids(n) { insert(&c, &copy(&k, true, &d), None); } }
    c
}

// ---- LINQ to XML. Objects wrap a node; an XName is the text `{namespace}local`. ----

fn wrap(n: &Value) -> Value {
    if n.is_null() { return Value::Null; }
    let v = Value::managed(&format!("System.Xml.Linq.{}", match sort(n) { "el" => "XElement", "doc" => "XDocument", "at" => "XAttribute", "comment" => "XComment", _ => "XText" }));
    v.setf("$node", n.clone());
    // Keeps the document alive while only an element is held.
    let d = linked(n, "$doc");
    if !d.same(n) { v.setf("$keep", d); }
    v
}

fn namespace_of(n: &Value) -> String {
    let own = n.f("$ns");
    if !own.is_null() { return own.to_display_string(); }
    let name = name_of(n);
    let key = match name.split_once(':') { Some(("xml", _)) => return "http://www.w3.org/XML/1998/namespace".into(), Some((p, _)) => format!("xmlns:{}", p), None if sort(n) == "at" => return String::new(), None => "xmlns".into() };
    let mut cur = if sort(n) == "at" { parent(n) } else { n.clone() };
    while !cur.is_null() { if let Some(u) = attr(&cur, &key) { return u; } cur = parent(&cur); }
    String::new()
}

fn xname(n: &Value) -> String { let (ns, l) = (namespace_of(n), local(&name_of(n)).to_string()); if ns.is_empty() { l } else { format!("{{{}}}{}", ns, l) } }
fn split_name(n: &str) -> (String, String) { n.strip_prefix('{').and_then(|r| r.split_once('}')).map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((String::new(), n.to_string())) }

fn new_named(class: &str, n: &str, value: &str) -> Value {
    let (ns, l) = split_name(n);
    let v = node(class, &l, value, &Value::Null);
    if class == "Element" { v.setf("$ns", Value::str(ns)); v.setf("$short", Value::Bool(true)); }
    v
}

fn add_content(vm: &mut Vm, p: &Value, c: &Value, first: bool) -> Result<(), String> {
    let inner = c.f("$node");
    if c.is_null() { return Ok(()); }
    if inner.is_managed() {
        // A node that already has a parent is copied.
        let n = if parent(&inner).is_null() { inner } else { copy(&inner, true, p) };
        if sort(&n) == "doc" { let r = root(&n); insert(p, &r, None); return Ok(()); }
        if sort(&n) == "at" { n.setf("$parent", weak(p)); p.f("$attrs").edit_items(|l| l.push(n)); } else { insert(p, &n, if first { Some(0) } else { None }); }
    } else if matches!(c, Value::Obj(_)) && c.ticks().is_none() {
        for x in vm.iterate(c)? { add_content(vm, p, &x, false)?; }
    } else { let t = scalar(vm, c)?; insert(p, &node("Text", "#text", &t, &Value::Null), if first { Some(0) } else { None }); }
    Ok(())
}

fn scalar(vm: &mut Vm, v: &Value) -> Result<String, String> { match v { Value::Bool(b) => Ok(b.to_string()), v => match v.ticks() { Some(t) => Ok(crate::format::date(t, "yyyy-MM-ddTHH:mm:ss")), None => vm.to_s(v) } } }

pub fn xlinq(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let short = class.strip_prefix("System.Xml.Linq.")?;
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let this = args.first().cloned().unwrap_or(Value::Null);
    let wrapped = |l: Vec<Value>| some(Value::list(l.iter().map(wrap).collect()));
    match (short, name) {
        ("XName" | "XNamespace", "op_Implicit" | "Get") if args.len() == 1 => return some(this),
        ("XName", "Get") => return text(if s(1).is_empty() { s(0) } else { format!("{{{}}}{}", s(1), s(0)) }),
        ("XNamespace", "op_Addition" | "GetName") => return text(if s(0).is_empty() { s(1) } else { format!("{{{}}}{}", s(0), s(1)) }),
        ("XName", "get_LocalName") => return text(split_name(&s(0)).1),
        ("XName", "get_NamespaceName" | "get_Namespace") => return text(split_name(&s(0)).0),
        ("XNamespace", "get_NamespaceName" | "ToString") | ("XName", "ToString") => return some(this),
        ("XNamespace", "get_None") => return text(""),
        ("XNamespace", "get_Xml") => return text("http://www.w3.org/XML/1998/namespace"),
        ("XNamespace", "get_Xmlns") => return text("http://www.w3.org/2000/xmlns/"),
        ("XName" | "XNamespace", "op_Equality" | "Equals") => return yes(s(0) == s(1)),
        ("XName" | "XNamespace", "op_Inequality") => return yes(s(0) != s(1)),
        ("XName" | "XNamespace", "GetHashCode") => return int(s(0).bytes().fold(5381i32, |h, b| h.wrapping_mul(33) ^ b as i32)),
        ("XDocument" | "XElement", "Load" | "Parse") => { let t = if name == "Parse" { s(0) } else { tri!(source(vm, &this)) }; let d = tri!(load(&t, args.get(1).map(|o| o.as_i32() & 1 != 0).unwrap_or(false))); return some(wrap(&if short == "XElement" { root(&d) } else { d })); }
        ("Extensions", "Remove") => { for x in tri!(vm.iterate(&this)) { detach(&x.f("$node")); } return VOID; }
        ("Extensions", _) => { let mut out = Vec::new(); for x in tri!(vm.iterate(&this)) { let mut a = vec![x]; a.extend(args[1..].iter().cloned()); match xlinq(vm, "System.Xml.Linq.XElement", name, &a)? { Ok(Some(l)) => out.extend(l.items()), Ok(None) => {} Err(e) => return Some(Err(e)) } } return some(Value::list(out)); }
        ("XAttribute", ".ctor") => { let v = tri!(scalar(vm, &args[2])); let n = new_named("Attribute", &s(1), &v); return some(wrap(&n)); }
        ("XText", ".ctor") => return some(wrap(&node("Text", "#text", &s(1), &Value::Null))),
        ("XComment", ".ctor") => return some(wrap(&node("Comment", "#comment", &s(1), &Value::Null))),
        ("XCData", ".ctor") => return some(wrap(&node("CDataSection", "#cdata-section", &s(1), &Value::Null))),
        ("XDeclaration", ".ctor") => return some(Value::managed(class)),
        ("XElement" | "XDocument", ".ctor") => {
            if args.get(1).map(|v| v.f("$node").is_managed() && args.len() == 2 && short == "XElement").unwrap_or(false) { return some(wrap(&copy(&args[1].f("$node"), true, &Value::Null))); }
            let n = if short == "XDocument" { new_doc() } else { new_named("Element", &s(1), "") };
            for c in &args[if short == "XDocument" { 1 } else { 2 }.min(args.len())..] { tri!(add_content(vm, &n, c, false)); }
            let w = wrap(&n);
            if short == "XDocument" { w.setf("$keep", n); }
            return some(w);
        }
        ("XAttribute" | "XElement", "op_Explicit") => {
            if this.is_null() { return some(Value::Null); }
            let t = inner_text(&this.f("$node"));
            let ty = vm.web.ret_hint.clone();
            let ty = ty.strip_prefix("System.Nullable`1<").and_then(|x| x.strip_suffix('>')).unwrap_or(&ty).to_string();
            return if ty == "System.Boolean" { yes(matches!(t.trim(), "true" | "1")) } else { Some(vm.parse_as(&t, &ty).map(Some)) };
        }
        ("XNode", "DeepEquals") => return yes(this.is_null() && args[1].is_null() || !this.is_null() && !args[1].is_null() && outer(&this.f("$node")) == outer(&args[1].f("$node"))),
        _ => {}
    }
    let n = this.f("$node");
    if n.is_null() { return None; }
    let matching = |l: Vec<Value>| { let want = args.get(1).map(|v| v.to_display_string()); l.into_iter().filter(|e| is_el(e) && want.as_ref().map(|w| xname(e) == *w).unwrap_or(true)).collect::<Vec<_>>() };
    match name {
        "get_Root" => some(wrap(&root(&n))),
        "get_Document" => some(wrap(&linked(&n, "$doc"))),
        "get_Name" => text(xname(&n)),
        "set_Name" => { let (ns, l) = split_name(&s(1)); n.setf("$name", Value::str(l)); n.setf("$ns", Value::str(ns)); VOID }
        "get_Value" => text(inner_text(&n)),
        "set_Value" | "SetValue" => { let t = tri!(scalar(vm, &args[1])); if is_el(&n) { clear(&n); if !t.is_empty() { insert(&n, &node("Text", "#text", &t, &Value::Null), None); } } else { n.setf("$value", Value::str(t)); } VOID }
        "Elements" => wrapped(matching(kids(&n))),
        "Element" => some(matching(kids(&n)).first().map(wrap).unwrap_or(Value::Null)),
        "Descendants" | "DescendantsAndSelf" => { let mut l = if name == "Descendants" { vec![] } else { vec![n.clone()] }; descend(&n, &mut l); wrapped(matching(l)) }
        "Nodes" => wrapped(kids(&n)),
        "DescendantNodes" => { let mut l = vec![]; descend(&n, &mut l); wrapped(l) }
        "Ancestors" => wrapped(matching(axis(&n, "ancestor"))),
        "Attribute" => { let want = s(1); some(attrs(&n).iter().find(|a| xname(a) == want).map(wrap).unwrap_or(Value::Null)) }
        "Attributes" => { let want = args.get(1).map(|v| v.to_display_string()); wrapped(attrs(&n).into_iter().filter(|a| want.as_ref().map(|w| xname(a) == *w).unwrap_or(true)).collect()) }
        "SetAttributeValue" => { let want = s(1); let old = attrs(&n).into_iter().find(|a| xname(a) == want); if args[2].is_null() { if let Some(a) = old { detach(&a); } } else { let v = tri!(scalar(vm, &args[2])); match old { Some(a) => a.setf("$value", Value::str(v)), None => { set_attr(&n, &split_name(&want).1, &v); } } } VOID }
        "SetElementValue" => { let want = s(1); let old = kids(&n).into_iter().find(|e| is_el(e) && xname(e) == want); if args[2].is_null() { if let Some(e) = old { detach(&e); } return VOID; } let e = old.unwrap_or_else(|| { let e = new_named("Element", &want, ""); insert(&n, &e, None); e }); clear(&e); tri!(add_content(vm, &e, &args[2], false)); VOID }
        "Add" | "AddFirst" => { for c in &args[1..] { tri!(add_content(vm, &n, c, name == "AddFirst")); } VOID }
        "Remove" => { detach(&n); VOID }
        "RemoveAll" | "RemoveNodes" => { clear(&n); if name == "RemoveAll" { for a in attrs(&n) { detach(&a); } } VOID }
        "RemoveAttributes" => { for a in attrs(&n) { detach(&a); } VOID }
        "ReplaceWith" => { let p = parent(&n); let i = kids(&p).iter().position(|x| x.same(&n)); let c = args[1].f("$node"); detach(&n); insert(&p, &c, i); VOID }
        "get_Parent" => { let p = parent(&n); some(if is_el(&p) { wrap(&p) } else { Value::Null }) }
        "get_FirstNode" => some(kids(&n).first().map(wrap).unwrap_or(Value::Null)),
        "get_LastNode" => some(kids(&n).last().map(wrap).unwrap_or(Value::Null)),
        "get_NextNode" | "get_PreviousNode" => some(axis(&n, if name == "get_NextNode" { "following-sibling" } else { "preceding-sibling" }).first().map(wrap).unwrap_or(Value::Null)),
        "get_HasElements" => yes(kids(&n).iter().any(is_el)),
        "get_HasAttributes" => yes(!attrs(&n).is_empty()),
        "get_IsEmpty" => yes(kids(&n).is_empty()),
        "get_NodeType" => tree(vm, "XmlNode", name, &[n]),
        "GetDefaultNamespace" => { let mut c = n; loop { if let Some(u) = attr(&c, "xmlns") { return text(u); } c = parent(&c); if c.is_null() { return text(""); } } }
        "CreateReader" => some(new_reader(&n)),
        "CreateNavigator" => some(navigator(&n)),
        // Without the XML declaration
        "ToString" if sort(&n) == "doc" => { let mut o = Vec::new(); for k in kids(&n).iter().filter(|k| sort(k) != "decl") { let mut t = String::new(); write_node(k, &mut t, if args.get(1).map(|v| v.as_i32() & 1 != 0).unwrap_or(false) { None } else { Some(0) }); o.push(t); } text(o.join("\r\n")) }
        "ToString" => { let mut o = String::new(); write_node(&n, &mut o, if args.get(1).map(|v| v.as_i32() & 1 != 0).unwrap_or(false) { None } else { Some(0) }); text(o) }
        "Save" => { let mut o = String::new(); if !kids(&n).iter().any(|k| sort(k) == "decl") { o.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n"); } write_node(&n, &mut o, Some(0)); let to = args[1].clone(); if to.f("$b").is_null() { tri!(put(vm, &to, &o)); } else { tri!(emit(vm, &to, &outer(&n))); tri!(vm.call_method(&to, "Flush", vec![])); } VOID }
        "WriteTo" => { tri!(emit(vm, &args[1], &outer(&n))); VOID }
        _ => None,
    }
}

// ---- XPathNavigator ----

fn navigator(n: &Value) -> Value { let v = Value::managed("System.Xml.XPath.XPathNavigator"); v.setf("$node", n.clone()); v }

fn navigate(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let this = args[0].clone();
    let n = this.f("$node");
    if n.is_null() { return if name == "CreateNavigator" { some(navigator(&this)) } else { None }; }
    let expr = |v: &Value| if v.is_str() { v.to_display_string() } else { v.f("$expr").to_display_string() };
    let go = |t: Value| { let ok = !t.is_null(); if ok { this.setf("$node", t); } yes(ok) };
    let iter = |l: Vec<Value>| { let i = list("System.Xml.XPath.XPathNodeIterator", l.iter().map(navigator).collect()); i.setf("$i", Value::I4(-1)); some(i) };
    match name {
        "Select" => iter(tri!(select(&n, &expr(&args[1])))),
        "SelectChildren" => { let t = args[1].to_display_string(); iter(kids(&n).into_iter().filter(|k| is_el(k) && (!args[1].is_str() || t.is_empty() || local(&name_of(k)) == t)).collect()) }
        "SelectSingleNode" => some(tri!(select(&n, &expr(&args[1]))).first().map(navigator).unwrap_or(Value::Null)),
        "Evaluate" => match tri!(xpath(&n, &expr(&args[1]))) { X::Nodes(l) => iter(l), X::S(s) => text(s), X::N(x) => some(Value::R8(x)), X::B(b) => yes(b) },
        "GetAttribute" => text(attr(&n, &args[1].to_display_string()).unwrap_or_default()),
        "get_Value" | "ToString" => text(inner_text(&n)),
        "get_ValueAsInt" => Some(vm.parse_as(&inner_text(&n), "System.Int32").map(Some)),
        "get_ValueAsBoolean" => yes(matches!(inner_text(&n).trim(), "true" | "1")),
        "get_NodeType" => int(match sort(&n) { "doc" => 0, "el" => 1, "at" => 2, "comment" => 8, "pi" => 7, _ => 4 }),
        "get_HasChildren" => yes(!kids(&n).is_empty()),
        "get_HasAttributes" => yes(!attrs(&n).is_empty()),
        "get_IsEmptyElement" => yes(kids(&n).is_empty()),
        "get_UnderlyingObject" => some(n),
        "Clone" | "CreateNavigator" => some(navigator(&n)),
        "MoveToFirstChild" => go(kids(&n).first().cloned().unwrap_or(Value::Null)),
        "MoveToChild" => { let t = args[1].to_display_string(); go(kids(&n).into_iter().find(|k| is_el(k) && local(&name_of(k)) == t).unwrap_or(Value::Null)) }
        "MoveToNext" | "MoveToPrevious" => match tree(vm, "XmlNode", if name == "MoveToNext" { "get_NextSibling" } else { "get_PreviousSibling" }, &[n]) { Some(Ok(Some(t))) => go(t), r => r },
        "MoveToParent" => go(parent(&n)),
        "MoveToRoot" => { let mut t = n; loop { let p = parent(&t); if p.is_null() { break; } t = p; } this.setf("$node", t); VOID }
        "MoveToFirstAttribute" => go(attrs(&n).first().cloned().unwrap_or(Value::Null)),
        "MoveToNextAttribute" => { let l = attrs(&parent(&n)); let i = l.iter().position(|a| a.same(&n))?; go(l.get(i + 1).cloned().unwrap_or(Value::Null)) }
        "MoveToAttribute" => { let t = args[1].to_display_string(); go(attrs(&n).into_iter().find(|a| name_of(a) == t).unwrap_or(Value::Null)) }
        "MoveTo" => go(args[1].f("$node")),
        "SetValue" => tree(vm, "XmlNode", "set_InnerText", &[n, args[1].clone()]),
        "ReadSubtree" => some(new_reader(&n)),
        "get_InnerXml" | "get_OuterXml" | "get_Name" | "get_LocalName" | "get_Prefix" | "get_NamespaceURI" | "get_NameTable" | "set_InnerXml" => { let mut a = vec![n]; a.extend(args[1..].iter().cloned()); tree(vm, "XmlNode", name, &a) }
        "DeleteSelf" => { let p = parent(&n); detach(&n); this.setf("$node", p); VOID }
        _ => None,
    }
}

// ---- XmlReader: the document flattened into events ----

struct Ev { kind: i32, node: Value, depth: i32 }

fn events(n: &Value, depth: i32, out: &mut Vec<Ev>) {
    let kind = match sort(n) { "doc" | "frag" => { for k in kids(n) { events(&k, depth, out); } return; } "el" => 1, "text" => 3, "cdata" => 4, "pi" => 7, "comment" => 8, "decl" => 17, _ => 13 };
    out.push(Ev { kind, node: n.clone(), depth });
    if kind == 1 && !(kids(n).is_empty() && n.f("$short").as_bool()) {
        for k in kids(n) { events(&k, depth + 1, out); }
        out.push(Ev { kind: 15, node: n.clone(), depth });
    }
}

fn new_reader(n: &Value) -> Value {
    let mut ev = Vec::new();
    events(n, 0, &mut ev);
    let r = Value::managed("System.Xml.XmlReader");
    r.setf("$ev", Value::native(Arc::new(ev)));
    r.setf("$node", n.clone());
    r.setf("$i", Value::I4(-1));
    r.setf("$a", Value::I4(-1));
    r
}

fn reader(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    if name == "Create" || name == ".ctor" {
        let src = args.get(if name == "Create" { 0 } else { 1 })?.clone();
        if src.f("$ev").as_native::<Vec<Ev>>().is_some() { return some(src); }
        if class == "XmlNodeReader" { return some(new_reader(&src)); }
        let t = tri!(source(vm, &src));
        let ws = name == ".ctor" || !args.get(1).map(|s| s.get("IgnoreWhitespace").as_bool()).unwrap_or(false);
        // Fragments may have several roots.
        let d = if args.get(1).map(|s| s.get("ConformanceLevel").as_i32() == 1).unwrap_or(false) { let d = new_doc(); let f = node("DocumentFragment", "#document-fragment", "", &d); f.setf("$owner", d.clone()); tri!(parse_into(&d, &f, &t, ws)); f } else { tri!(load(&t, ws)) };
        return some(new_reader(&d));
    }
    let this = args.first()?.clone();
    let ev = this.f("$ev").as_native::<Vec<Ev>>()?;
    let (i, a) = (this.f("$i").as_i32(), this.f("$a").as_i32());
    let cur = if i >= 0 { ev.get(i as usize) } else { None };
    let kind = cur.map(|c| c.kind).unwrap_or(0);
    let at = |i: i32| { this.setf("$i", Value::I4(i)); this.setf("$a", Value::I4(-1)); };
    let element = cur.map(|c| c.node.clone()).unwrap_or(Value::Null);
    let n = if a >= 0 { attrs(&element).get(a as usize).cloned().unwrap_or(Value::Null) } else { element.clone() };
    let content = |from: i32| { let mut j = from; while let Some(e) = ev.get(j.max(0) as usize) { if matches!(e.kind, 1 | 3 | 4 | 15) { break; } j += 1; } j.max(0) };
    let end_of = |j: i32| { let d = ev[j as usize].depth; if ev.get(j as usize + 1).map(|e| e.depth <= d && e.kind != 15).unwrap_or(true) { return j; } let mut k = j + 1; while let Some(e) = ev.get(k as usize) { if e.kind == 15 && e.depth == d { return k; } if e.depth < d { return j; } k += 1; } j };
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let named = |e: &Ev, want: &str| e.kind == 1 && (want.is_empty() || name_of(&e.node) == want || local(&name_of(&e.node)) == want);
    let wrong = |j: i32| Some(throw("System.Xml.XmlException", format!("'{}' is an invalid XmlNodeType.", ev.get(j as usize).map(|e| match e.kind { 1 => "Element", 15 => "EndElement", 3 => "Text", _ => "None" }).unwrap_or("None"))));
    match name {
        "Read" => { at((i + 1).min(ev.len() as i32)); yes(((i + 1) as usize) < ev.len()) }
        "MoveToContent" => { let j = if a >= 0 { i } else { content(i) }; at(j); int(ev.get(j as usize).map(|e| e.kind).unwrap_or(0)) }
        "get_NodeType" => int(if a >= 0 { 2 } else { kind }),
        "get_Name" => some(if n.is_null() || matches!(kind, 3 | 4 | 8 | 13) && a < 0 { Value::str("") } else { n.f("$name") }),
        "get_LocalName" => text(if n.is_null() || matches!(kind, 3 | 4 | 8 | 13) && a < 0 { String::new() } else { local(&name_of(&n)).to_string() }),
        "get_Prefix" | "get_NamespaceURI" => if n.is_null() { text("") } else { tree(vm, "XmlNode", name, &[n]) },
        "get_Value" => some(if a < 0 && matches!(kind, 0 | 1 | 15) { Value::str("") } else { n.f("$value") }),
        "get_HasValue" => yes(a >= 0 || matches!(kind, 3 | 4 | 7 | 8 | 13)),
        "get_Depth" => int(cur.map(|c| c.depth + (a >= 0) as i32).unwrap_or(0)),
        "get_EOF" => yes(i >= ev.len() as i32),
        "get_ReadState" => int(if this.f("$closed").as_bool() { 4 } else if i < 0 { 0 } else if i >= ev.len() as i32 { 3 } else { 1 }),
        "get_IsEmptyElement" => yes(kind == 1 && end_of(i) == i),
        "get_HasAttributes" => yes(kind == 1 && !attrs(&element).is_empty()),
        "get_AttributeCount" => int(if kind == 1 { attrs(&element).len() as i32 } else { 0 }),
        "get_NameTable" => some(Value::managed("System.Xml.NameTable")),
        "get_Settings" => some(Value::Null),
        "get_BaseURI" => text(""),
        "GetAttribute" | "get_Item" => some(match &args[1] { Value::Str(k) => attr(&element, k), k => attrs(&element).get(k.as_i32() as usize).map(|a| a.f("$value").to_display_string()) }.map(Value::str).unwrap_or(Value::Null)),
        "MoveToAttribute" => { let l = attrs(&element); let k = match &args[1] { Value::Str(k) => l.iter().position(|a| name_of(a) == *k), k => Some(k.as_i32() as usize).filter(|k| *k < l.len()) }; if let Some(k) = k { this.setf("$a", Value::I4(k as i32)); } if args[1].is_str() { yes(k.is_some()) } else { VOID } }
        "MoveToFirstAttribute" | "MoveToNextAttribute" => { let next = if name == "MoveToFirstAttribute" { 0 } else { a + 1 }; let ok = kind == 1 && (next as usize) < attrs(&element).len(); if ok { this.setf("$a", Value::I4(next)); } yes(ok) }
        "MoveToElement" => { this.setf("$a", Value::I4(-1)); yes(a >= 0) }
        "ReadAttributeValue" => yes(false),
        "IsStartElement" => { let j = content(i); at(j); let w = s(1); yes(ev.get(j as usize).map(|e| named(e, &w)).unwrap_or(false)) }
        "ReadStartElement" => { let j = content(i); let w = s(1); if !ev.get(j as usize).map(|e| named(e, &w)).unwrap_or(false) { return wrong(j); } at(j + 1); VOID }
        "ReadEndElement" => { let j = content(i); if ev.get(j as usize).map(|e| e.kind) != Some(15) { return wrong(j); } at(j + 1); VOID }
        "ReadElementString" | "ReadElementContentAsString" | "ReadElementContentAsInt" | "ReadElementContentAsLong" | "ReadElementContentAsBoolean" | "ReadElementContentAsDateTime" | "ReadElementContentAs" => {
            let j = content(i);
            let w = if name == "ReadElementContentAs" { String::new() } else { s(1) };
            if !ev.get(j as usize).map(|e| named(e, &w)).unwrap_or(false) { return wrong(j); }
            let t = inner_text(&ev[j as usize].node);
            at(end_of(j) + 1);
            typed(vm, name, t)
        }
        "ReadContentAsString" | "ReadString" | "ReadContentAsInt" | "ReadContentAsLong" | "ReadContentAsBoolean" | "ReadContentAsDateTime" => {
            if a >= 0 { return typed(vm, name, n.f("$value").to_display_string()); }
            let mut j = if kind == 1 { i + 1 } else { i };
            let mut t = String::new();
            while let Some(e) = ev.get(j as usize) { match e.kind { 3 | 4 | 13 => t.push_str(&e.node.f("$value").to_display_string()), 7 | 8 => {} _ => break } j += 1; }
            at(j);
            typed(vm, name, t)
        }
        "ReadToFollowing" | "ReadToDescendant" | "ReadToNextSibling" => {
            let w = s(1);
            let d = cur.map(|c| c.depth).unwrap_or(-1);
            let stop = if name == "ReadToDescendant" && kind == 1 { end_of(i) } else { ev.len() as i32 };
            let mut j = if name == "ReadToNextSibling" && kind == 1 { end_of(i) + 1 } else { i + 1 };
            while j < stop { let e = &ev[j as usize]; if name == "ReadToNextSibling" && e.depth < d { break; } if named(e, &w) && (name != "ReadToNextSibling" || e.depth == d) { at(j); return yes(true); } j += 1; }
            at(if name == "ReadToFollowing" { ev.len() as i32 } else { j.min(stop) });
            yes(false)
        }
        "Skip" => { let j = if kind == 1 { end_of(i) + 1 } else { i + 1 }; at(j); VOID }
        "ReadInnerXml" => { if kind != 1 { return text(""); } let t = inner(&element); at(end_of(i) + 1); text(t) }
        "ReadOuterXml" => { let j = content(i.max(0)); let j = if i < 0 { j } else { i }; let e = ev.get(j as usize)?; let t = outer(&e.node); at(if e.kind == 1 { end_of(j) + 1 } else { j + 1 }); text(t) }
        "ReadSubtree" => { if kind == 1 { at(end_of(i)); } some(new_reader(&element)) }
        "Close" | "Dispose" => { this.setf("$closed", Value::Bool(true)); VOID }
        n if n.starts_with("set_") => VOID,
        _ => None,
    }
}

fn typed(vm: &mut Vm, name: &str, t: String) -> Option<Ret> {
    if name.ends_with("Int") { Some(vm.parse_as(&t, "System.Int32").map(Some)) } else if name.ends_with("Long") { Some(vm.parse_as(&t, "System.Int64").map(Some)) } else if name.ends_with("Boolean") { yes(matches!(t.trim(), "true" | "1")) } else if name.ends_with("DateTime") { Some(vm.parse_as(&t, "System.DateTime").map(Some)) } else { text(t) }
}

// ---- XmlWriter ----

/// Sends text to a file, StringBuilder, stream or TextWriter.
fn put(vm: &mut Vm, to: &Value, t: &str) -> Result<(), String> {
    if to.is_str() { vm.external("System.IO.File", "WriteAllText", vec![to.clone(), Value::str(t)], None)?; return Ok(()); }
    if let Value::Obj(o) = to { if let ObjData::StringBuilder(b) = &mut *o.lock().unwrap() { b.push_str(t); return Ok(()); } }
    if to.f("$bytes").is_null() && !to.f("$response").as_bool() || to.ftype().ends_with("Writer") { vm.call_method(to, "Write", vec![Value::str(t)])?; return Ok(()); }
    let bytes = Value::array("System.Byte", t.bytes().map(|b| Value::I4(b as i32)).collect());
    vm.call_method(to, "Write", vec![bytes, Value::I4(0), Value::I4(t.len() as i32)])?;
    Ok(())
}

fn declaration(w: &Value) -> String {
    let e = w.f("$enc").to_display_string();
    if e.is_empty() { "<?xml version=\"1.0\"?>".into() } else { format!("<?xml version=\"1.0\" encoding=\"{}\"?>", e) }
}

fn raw(w: &Value, t: &str) { if let Value::Obj(o) = w.f("$b") { if let ObjData::StringBuilder(b) = &mut *o.lock().unwrap() { b.push_str(t); } } }
fn close_tag(w: &Value) { if w.f("$open").as_bool() { raw(w, ">"); w.setf("$open", Value::Bool(false)); } }
/// Ready-made markup, written where the writer stands.
fn emit(vm: &mut Vm, w: &Value, t: &str) -> Result<(), String> { close_tag(w); raw(w, t); w.setf("$any", Value::Bool(true)); if w.f("$through").as_bool() { if let Some(Err(e)) = write_op(vm, "XmlTextWriter", "Flush", &[w.clone()]) { return Err(e); } } Ok(()) }

fn writer(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let r = write_op(vm, class, name, args);
    // An XmlTextWriter keeps nothing back from its TextWriter.
    if name.starts_with("Write") && matches!(r, Some(Ok(_))) && args[0].f("$through").as_bool() { if let Some(Err(e)) = write_op(vm, class, "Flush", &args[..1]) { return Some(Err(e)); } }
    r
}

fn write_op(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    if name == "Create" || name == ".ctor" {
        let k = (name == ".ctor") as usize;
        let to = args.get(k)?.clone();
        let set = args.get(k + 1).filter(|v| v.ftype() == "System.Xml.XmlWriterSettings").cloned().unwrap_or(Value::Null);
        if !to.f("$b").is_null() { return some(to); }
        let w = Value::managed(&format!("System.Xml.{}", class));
        w.setf("$b", Value::obj(ObjData::StringBuilder(String::new())));
        w.setf("$to", to.clone());
        w.setf("$tags", Value::list(vec![]));
        w.setf("$indent", Value::Bool(set.get("Indent").as_bool()));
        w.setf("$omit", Value::Bool(name == ".ctor" || set.get("OmitXmlDeclaration").as_bool() || set.get("ConformanceLevel").as_i32() == 1));
        let to_text = matches!(&to, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::StringBuilder(_) | ObjData::Writer(_)));
        w.setf("$through", Value::Bool(name == ".ctor" && class == "XmlTextWriter" && to_text));
        let no_encoding = name == ".ctor" && class == "XmlTextWriter" && (to_text || args.get(2).map(|e| e.is_null()).unwrap_or(false));
        w.setf("$enc", Value::str(if no_encoding { "" } else if to_text { "utf-16" } else { "utf-8" }));
        return some(w);
    }
    let w = args.first()?.clone();
    if w.f("$b").is_null() { return None; }
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let tags = w.f("$tags");
    // The declaration precedes the first output.
    if name.starts_with("Write") && !w.f("$any").as_bool() {
        w.setf("$any", Value::Bool(true));
        if name != "WriteStartDocument" && name != "WriteRaw" && name != "WriteProcessingInstruction" && !w.f("$omit").as_bool() { raw(&w, &declaration(&w)); }
    }
    let line = |depth: usize| if w.f("$indent").as_bool() || w.get("Formatting").as_i32() == 1 { let empty = matches!(w.f("$b"), Value::Obj(ref o) if matches!(&*o.lock().unwrap(), ObjData::StringBuilder(b) if b.is_empty())) && !w.f("$wrote").as_bool(); if !empty { raw(&w, "\r\n"); } raw(&w, &"  ".repeat(depth)); };
    let start = |n: &str, ns: &str| {
        close_tag(&w);
        if !w.f("$mixed").as_bool() { line(tags.items().len()); }
        raw(&w, &format!("<{}", n));
        if !ns.is_empty() { let key = match n.split_once(':') { Some((p, _)) => format!("xmlns:{}", p), None => "xmlns".into() }; raw(&w, &format!(" {}=\"{}\"", key, esc(ns, true))); }
        let t = Value::managed("$tag"); t.setf("$name", Value::str(n)); t.setf("$kids", Value::Bool(false));
        if let Some(p) = tags.items().last() { p.setf("$kids", Value::Bool(true)); }
        tags.edit_items(|l| l.push(t));
        w.setf("$open", Value::Bool(true));
        w.setf("$mixed", Value::Bool(false));
    };
    let end = |full: bool| {
        let Some(Some(t)) = tags.edit_items(|l| l.pop()) else { return };
        if w.f("$open").as_bool() && !full { raw(&w, " />"); w.setf("$open", Value::Bool(false)); } else {
            close_tag(&w);
            if t.f("$kids").as_bool() && !w.f("$mixed").as_bool() { line(tags.items().len()); }
            raw(&w, &format!("</{}>", t.f("$name").to_display_string()));
        }
        w.setf("$mixed", Value::Bool(false));
    };
    let words = |t: &str| { close_tag(&w); raw(&w, t); if !t.is_empty() { w.setf("$mixed", Value::Bool(true)); } };
    let attribute = |n: &str, v: &str| raw(&w, &format!(" {}=\"{}\"", n, esc(v, true)));
    let val = |vm: &mut Vm, v: &Value| -> Result<String, String> { match v { Value::Bool(b) => Ok(b.to_string()), v => match v.ticks() { Some(t) => Ok(crate::format::date(t, "yyyy-MM-ddTHH:mm:ss")), None => vm.to_s(v) } } };
    match name {
        "WriteStartDocument" => { if !w.f("$omit").as_bool() || class == "XmlTextWriter" { raw(&w, &declaration(&w)); } VOID }
        "WriteEndDocument" => { while !tags.items().is_empty() { end(false); } VOID }
        "WriteStartElement" => { match args.len() { 4 if !s(1).is_empty() => start(&format!("{}:{}", s(1), s(2)), &s(3)), 4 => start(&s(2), &s(3)), 3 => start(&s(1), &s(2)), _ => start(&s(1), "") } VOID }
        "WriteEndElement" => { end(false); VOID }
        "WriteFullEndElement" => { end(true); VOID }
        "WriteElementString" => { let (n, v) = if args.len() > 3 { (s(1), s(3)) } else { (s(1), s(2)) }; start(&n, ""); if !v.is_empty() { words(&esc(&v, false)); } end(false); VOID }
        "WriteAttributeString" => { match args.len() { 5 if !s(1).is_empty() => attribute(&format!("{}:{}", s(1), s(2)), &s(4)), 5 => attribute(&s(2), &s(4)), 4 => attribute(&s(1), &s(3)), _ => attribute(&s(1), &s(2)) } VOID }
        "WriteStartAttribute" => { raw(&w, &format!(" {}=\"", if args.len() == 4 && !s(1).is_empty() { format!("{}:{}", s(1), s(2)) } else if args.len() == 4 { s(2) } else { s(1) })); w.setf("$inattr", Value::Bool(true)); VOID }
        "WriteEndAttribute" => { raw(&w, "\""); w.setf("$inattr", Value::Bool(false)); VOID }
        "WriteString" | "WriteValue" => { let t = tri!(val(vm, &args[1])); if w.f("$inattr").as_bool() { raw(&w, &esc(&t, true)); } else { words(&esc(&t, false)); } VOID }
        "WriteRaw" => { if w.f("$inattr").as_bool() { raw(&w, &s(1)); } else { words(&s(1)); } VOID }
        "WriteCData" => { words(&format!("<![CDATA[{}]]>", s(1))); VOID }
        "WriteComment" => { close_tag(&w); line(tags.items().len()); raw(&w, &format!("<!--{}-->", s(1))); VOID }
        "WriteProcessingInstruction" => { close_tag(&w); raw(&w, &format!("<?{} {}?>", s(1), s(2))); VOID }
        "WriteWhitespace" => { close_tag(&w); raw(&w, &s(1)); VOID }
        "WriteNode" => { let r = args[1].clone(); let n = r.f("$node"); let i = r.f("$i").as_i32(); let t = if i <= 0 && !n.is_null() { outer(&n) } else { match reader(vm, "XmlReader", "ReadOuterXml", &[r])? { Ok(Some(v)) => v.to_display_string(), Ok(None) => String::new(), Err(e) => return Some(Err(e)) } }; words(&t); w.setf("$mixed", Value::Bool(false)); VOID }
        "Flush" | "Close" | "Dispose" => {
            if name != "Flush" { while !tags.items().is_empty() { end(false); } }
            let t = if let Value::Obj(o) = w.f("$b") { if let ObjData::StringBuilder(b) = &mut *o.lock().unwrap() { std::mem::take(b) } else { String::new() } } else { String::new() };
            if !t.is_empty() { tri!(put(vm, &w.f("$to"), &t)); w.setf("$wrote", Value::Bool(true)); }
            VOID
        }
        n if n.starts_with("set_") => { w.set(&n[4..], args[1].clone()); VOID }
        "get_Settings" => some(Value::Null),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_edits() {
        let d = load("<?xml version=\"1.0\"?><c><!-- note --><s n='a'><i v='1'/><i v='2'>x</i></s><s n='b'/></c>", false).unwrap();
        let names = |p: &str| select(&d, p).unwrap().iter().map(name_of).collect::<Vec<_>>().join(",");
        assert_eq!(names("/c/s"), "s,s");
        assert_eq!(names("//i[@v='2' and text()='x']"), "i");
        assert_eq!(select(&d, "/c/s[2]/@n").unwrap()[0].f("$value").to_display_string(), "b");
        assert_eq!(select(&d, "//s[not(i)]").unwrap().len(), 1);
        assert_eq!(select(&d, "c/s[last()]/@n").unwrap().len(), 1);
        assert_eq!(select(&d, "//i[1]/..").unwrap().len(), 1);
        set_attr(&select(&d, "//s").unwrap()[0], "n", "q\"");
        assert_eq!(outer(&root(&d)), "<c><!-- note --><s n=\"q&quot;\"><i v=\"1\" /><i v=\"2\">x</i></s><s n=\"b\" /></c>");
    }
}
