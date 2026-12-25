//! A small XML reader plus the XPath and XSLT subset that XmlDataSource, the Xml control and site maps use.
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub struct Xml {
    pub name: String, // empty for text nodes
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Arc<Xml>>,
    pub text: String,
}

pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.into();
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e < 12) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

pub fn parse(src: &str) -> Result<Arc<Xml>, String> {
    let mut p = 0;
    let src = src.trim_start_matches('\u{feff}');
    let mut stack: Vec<Xml> = vec![Xml::default()];
    while p < src.len() {
        let rest = &src[p..];
        if let Some(r) = rest.strip_prefix("<!--") {
            p += 4 + r.find("-->").ok_or("Unclosed XML comment")? + 3;
        } else if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let e = r.find("]]>").ok_or("Unclosed CDATA")?;
            stack.last_mut().unwrap().children.push(Arc::new(Xml { text: r[..e].into(), ..Default::default() }));
            p += 9 + e + 3;
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            p += rest.find('>').ok_or("Unclosed XML declaration")? + 1;
        } else if rest.starts_with("</") {
            p += rest.find('>').ok_or("Unclosed end tag")? + 1;
            if stack.len() < 2 {
                return Err("Unexpected end tag".into());
            }
            let node = stack.pop().unwrap();
            stack.last_mut().unwrap().children.push(Arc::new(node));
        } else if rest.starts_with('<') {
            let mut quote = None;
            let end = rest
                .char_indices()
                .find(|(_, c)| {
                    match (quote, *c) {
                        (Some(q), c) if c == q => quote = None,
                        (None, '"' | '\'') => quote = Some(*c),
                        (None, '>') => return true,
                        _ => {}
                    }
                    false
                })
                .ok_or("Unclosed start tag")?
                .0;
            let inner = &rest[1..end];
            let closed = inner.ends_with('/');
            let inner = inner.trim_end_matches('/');
            let n = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
            let mut node = Xml { name: inner[..n].into(), ..Default::default() };
            let mut a = inner[n..].trim_start();
            while let Some(eq) = a.find('=') {
                let key = a[..eq].trim().to_string();
                let v = a[eq + 1..].trim_start();
                let q = v.chars().next().ok_or("Bad attribute")?;
                let close = v[1..].find(q).ok_or("Bad attribute")?;
                node.attrs.push((key, unescape(&v[1..1 + close])));
                a = v[close + 2..].trim_start();
            }
            p += end + 1;
            if closed {
                stack.last_mut().unwrap().children.push(Arc::new(node));
            } else {
                stack.push(node);
            }
        } else {
            let e = rest.find('<').unwrap_or(rest.len());
            if !rest[..e].trim().is_empty() {
                stack.last_mut().unwrap().children.push(Arc::new(Xml { text: unescape(&rest[..e]), ..Default::default() }));
            }
            p += e;
        }
    }
    if stack.len() != 1 {
        return Err("Unexpected end of XML".into());
    }
    let root = stack.pop().unwrap();
    root.children.iter().find(|c| !c.name.is_empty()).cloned().ok_or("No root element".into())
}

impl Xml {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == name).map(|a| a.1.as_str())
    }
    pub fn elements(&self) -> impl Iterator<Item = &Arc<Xml>> {
        self.children.iter().filter(|c| !c.name.is_empty())
    }
    pub fn local(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or("")
    }
    pub fn value(&self) -> String {
        if self.name.is_empty() { self.text.clone() } else { self.children.iter().map(|c| c.value()).collect() }
    }

    /// Selects nodes with a path such as `catalog/section/item`, `//item` or `section[@code='HW']`.
    pub fn select(self: &Arc<Xml>, path: &str) -> Vec<Arc<Xml>> {
        let mut path = path.trim();
        let mut cur = vec![self.clone()];
        if path.starts_with('/') && !path.starts_with("//") {
            path = &path[1..];
        }
        let mut deep = false;
        for part in path.split('/') {
            if part.is_empty() {
                deep = true;
                continue;
            }
            if part == "." {
                continue;
            }
            let (name, filter) = part.split_once('[').map(|(n, f)| (n, f.trim_end_matches(']'))).unwrap_or((part, ""));
            let mut next = Vec::new();
            for node in &cur {
                let mut pool = Vec::new();
                if deep { node.walk(&mut pool) } else { pool.extend(node.elements().cloned()) }
                next.extend(pool.into_iter().filter(|n| name == "*" || n.name == name).filter(|n| {
                    filter.is_empty()
                        || filter.strip_prefix('@').and_then(|f| f.split_once('=')).map(|(a, v)| n.attr(a.trim()) == Some(v.trim().trim_matches(['\'', '"']))).unwrap_or(false)
                }));
            }
            cur = next;
            deep = false;
        }
        cur
    }

    fn walk(self: &Arc<Xml>, out: &mut Vec<Arc<Xml>>) {
        for c in self.elements() {
            out.push(c.clone());
            c.walk(out);
        }
    }

    pub fn eval_text(self: &Arc<Xml>, expr: &str) -> String {
        let e = expr.trim();
        if let Some(inner) = e.strip_prefix("count(").and_then(|x| x.strip_suffix(')')) {
            return self.select(inner).len().to_string();
        }
        if e == "." || e == "text()" {
            return self.value();
        }
        let (path, attr) = match e.rfind('@') {
            Some(i) => (e[..i].trim_end_matches('/'), Some(&e[i + 1..])),
            None => (e, None),
        };
        let node = if path.is_empty() { Some(self.clone()) } else { self.select(path).into_iter().next() };
        match (node, attr) {
            (Some(n), Some(a)) => n.attr(a).unwrap_or("").to_string(),
            (Some(n), None) => n.value(),
            _ => String::new(),
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Applies a stylesheet that uses template match, for-each, value-of, if, choose, apply-templates and text.
pub fn transform(doc: &Arc<Xml>, sheet: &Arc<Xml>) -> Result<String, String> {
    let root = Arc::new(Xml { name: "#document".into(), children: vec![doc.clone()], ..Default::default() });
    let mut out = String::new();
    apply(sheet, &root, &mut out)?;
    Ok(out)
}

fn apply(sheet: &Arc<Xml>, node: &Arc<Xml>, out: &mut String) -> Result<(), String> {
    let hit = sheet.elements().find(|t| {
        t.local() == "template" && t.attr("match").map(|m| if node.name == "#document" { m == "/" } else { m.rsplit('/').next() == Some(&node.name) || m == "*" }).unwrap_or(false)
    });
    match hit {
        Some(t) => body(sheet, t, node, out),
        None => {
            for c in &node.children {
                if c.name.is_empty() { out.push_str(&esc(&c.text)) } else { apply(sheet, c, out)? }
            }
            Ok(())
        }
    }
}

fn test(node: &Arc<Xml>, expr: &str) -> bool {
    match expr.split_once("!=").map(|x| (x, false)).or_else(|| expr.split_once('=').map(|x| (x, true))) {
        Some(((a, b), eq)) => {
            let b = b.trim();
            let rhs = if b.starts_with(['\'', '"']) || b.parse::<f64>().is_ok() { b.trim_matches(['\'', '"']).to_string() } else { node.eval_text(b) };
            (node.eval_text(a) == rhs) == eq
        }
        None => !node.eval_text(expr).is_empty(),
    }
}

fn body(sheet: &Arc<Xml>, tpl: &Arc<Xml>, node: &Arc<Xml>, out: &mut String) -> Result<(), String> {
    for c in &tpl.children {
        if c.name.is_empty() {
            out.push_str(&esc(&c.text));
        } else if let Some(op) = c.name.strip_prefix("xsl:") {
            let select = c.attr("select").unwrap_or(".");
            match op {
                "value-of" => out.push_str(&esc(&node.eval_text(select))),
                "for-each" => {
                    for n in node.select(select) {
                        body(sheet, c, &n, out)?;
                    }
                }
                "apply-templates" => {
                    let nodes = if select == "." { node.elements().cloned().collect() } else { node.select(select) };
                    for n in nodes {
                        apply(sheet, &n, out)?;
                    }
                }
                "text" => out.push_str(&esc(&c.value())),
                "if" => {
                    if test(node, c.attr("test").unwrap_or("")) {
                        body(sheet, c, node, out)?;
                    }
                }
                "choose" => {
                    if let Some(w) = c.elements().find(|w| w.local() == "otherwise" || test(node, w.attr("test").unwrap_or(""))) {
                        body(sheet, w, node, out)?;
                    }
                }
                other => return Err(format!("Unimplemented external method: System.Xml.Xsl::{}", other)),
            }
        } else {
            out.push_str(&format!("<{}", c.name));
            for (k, v) in &c.attrs {
                let v = match v.strip_prefix('{').and_then(|x| x.strip_suffix('}')) {
                    Some(e) => node.eval_text(e),
                    None => v.clone(),
                };
                out.push_str(&format!(" {}=\"{}\"", k, esc(&v)));
            }
            out.push('>');
            body(sheet, c, node, out)?;
            out.push_str(&format!("</{}>", c.name));
        }
    }
    Ok(())
}