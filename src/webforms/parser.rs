//! Parses .aspx, .ascx and .master markup into a tree of server tags, literal text and code nuggets.
use std::collections::HashMap;
use std::sync::Arc;

use super::types;
use crate::xml::unescape;

#[derive(Debug, Clone)]
pub enum Node {
    Text(String),
    Expr(String),    // <%= %>
    Encoded(String), // <%: %>
    Bind(String),    // <%# %>
    Code(String),    // <% %>
    Tag(Arc<Tag>),
}

#[derive(Debug, Default)]
pub struct Tag {
    pub prefix: String,
    pub name: String,
    pub class: String, // resolved class name; empty for property tags
    pub src: String,   // user control file
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Debug, Default)]
pub struct Page {
    pub path: String,
    pub directive: HashMap<String, String>, // keys in lower case
    pub registers: HashMap<String, String>, // prefix:name -> user control path
    pub namespaces: Vec<(String, String, String)>,  // prefix, namespace, optional assembly
    pub nodes: Vec<Node>,
    pub script: Arc<Vec<super::expr::Func>>, // methods of <script runat="server">
}

/// What the parser has to know about the classes of the application.
pub trait Classes {
    /// (class, assembly hint) -> framework base class, whether child tags are properties, class name as declared
    fn class(&mut self, name: &str, assembly: &str) -> Option<(String, bool, String)>;
    /// A property of an application class: (declared name, type with its arguments)
    fn property(&mut self, class: &str, name: &str) -> Option<(String, String)>;
}

pub struct Parser<'a> {
    src: &'a str,
    pos: usize,
    page: Page,
    classes: &'a mut dyn Classes,
    stops: Vec<String>,
}

impl Tag {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0.eq_ignore_ascii_case(name)).map(|a| a.1.as_str())
    }
    pub fn text(&self) -> String {
        self.children.iter().map(|c| if let Node::Text(t) = c { t.as_str() } else { "" }).collect()
    }
    pub fn tags(&self) -> impl Iterator<Item = &Arc<Tag>> {
        self.children.iter().filter_map(|c| if let Node::Tag(t) = c { Some(t) } else { None })
    }
}

fn html_class(tag: &str, attrs: &[(String, String)]) -> String {
    let ty = attrs.iter().find(|a| a.0.eq_ignore_ascii_case("type")).map(|a| a.1.to_ascii_lowercase()).unwrap_or_default();
    let name = match tag.to_ascii_lowercase().as_str() {
        "a" => "HtmlAnchor",
        "img" => "HtmlImage",
        "form" => "HtmlForm",
        "select" => "HtmlSelect",
        "textarea" => "HtmlTextArea",
        "table" => "HtmlTable",
        "tr" => "HtmlTableRow",
        "td" | "th" => "HtmlTableCell",
        "button" => "HtmlButton",
        "head" => "HtmlHead",
        "title" => "HtmlTitle",
        "link" => "HtmlLink",
        "meta" => "HtmlMeta",
        "iframe" => "HtmlIframe",
        "audio" => "HtmlAudio",
        "video" => "HtmlVideo",
        "source" => "HtmlSource",
        "track" => "HtmlTrack",
        "embed" => "HtmlEmbed",
        "area" => "HtmlArea",
        "input" => match ty.as_str() {
            "text" | "" => "HtmlInputText",
            "password" => "HtmlInputPassword",
            "checkbox" => "HtmlInputCheckBox",
            "radio" => "HtmlInputRadioButton",
            "hidden" => "HtmlInputHidden",
            "file" => "HtmlInputFile",
            "submit" => "HtmlInputSubmit",
            "button" => "HtmlInputButton",
            "reset" => "HtmlInputReset",
            "image" => "HtmlInputImage",
            _ => "HtmlInputGenericControl",
        },
        _ => "HtmlGenericControl",
    };
    format!("System.Web.UI.HtmlControls.{}", name)
}

const VOID: [&str; 14] = ["input", "img", "br", "hr", "meta", "link", "area", "base", "col", "embed", "source", "track", "wbr", "param"];

/// Reads one tag at the start of `s`. Returns (name, attributes, self-closed, length).
fn read_tag(s: &str) -> Option<(String, Vec<(String, String)>, bool, usize)> {
    let b = s.as_bytes();
    let mut i = 1;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b':' | b'_' | b'-' | b'.')) {
        i += 1;
    }
    if i == 1 {
        return None;
    }
    let name = s[1..i].to_string();
    let mut attrs = Vec::new();
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        if b[i] == b'>' {
            return Some((name, attrs, false, i + 1));
        }
        if s[i..].starts_with("/>") {
            return Some((name, attrs, true, i + 2));
        }
        if s[i..].starts_with("<%") {
            i += s[i..].find("%>")? + 2;
            continue;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'<') && !s[i..].starts_with("/>") {
            i += 1;
        }
        if i == start {
            return None;
        }
        let key = s[start..i].to_string();
        let mut j = i;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < b.len() && b[j] == b'=' {
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let q = *b.get(j)?;
            if q == b'"' || q == b'\'' {
                let end = if s[j + 1..].trim_start().starts_with("<%") { let p = s[j + 1..].find("%>")? + j + 3; p + s[p..].find(q as char)? } else { j + 1 + s[j + 1..].find(q as char)? };
                attrs.push((key, s[j + 1..end].to_string()));
                i = end + 1;
            } else {
                let e = s[j..].find(|c: char| c.is_whitespace() || c == '>').map(|e| e + j)?;
                attrs.push((key, s[j..e].to_string()));
                i = e;
            }
        } else {
            attrs.push((key, String::new()));
        }
    }
}

pub fn parse(path: &str, src: &str, config_tags: &[(String, String)], classes: &mut dyn Classes) -> Result<Page, String> {
    let namespaces = config_tags.iter().map(|(p, n)| (p.clone(), n.clone(), String::new())).collect();
    let mut p = Parser { src: src.trim_start_matches('\u{feff}'), pos: 0, page: Page { path: path.into(), namespaces, ..Default::default() }, classes, stops: vec![] };
    let nodes = p.content("")?;
    p.page.nodes = nodes;
    Ok(p.page)
}

impl<'a> Parser<'a> {
    fn err<T>(&self, msg: String) -> Result<T, String> {
        let line = self.src[..self.pos].matches('\n').count() + 1;
        crate::vm::throw("System.Web.HttpParseException", format!("{} ({}, line {})", msg, self.page.path, line))
    }

    fn resolve(&mut self, prefix: &str, name: &str) -> Option<(String, String)> {
        let key = format!("{}:{}", prefix, name).to_ascii_lowercase();
        if let Some(src) = self.page.registers.get(&key) {
            return Some(("System.Web.UI.UserControl".into(), src.clone()));
        }
        if prefix.eq_ignore_ascii_case("asp") {
            return types::by_tag(name).map(|t| (t.name.clone(), String::new()));
        }
        let candidates: Vec<(String, String)> = self
            .page
            .namespaces
            .iter()
            .filter(|n| n.0.eq_ignore_ascii_case(prefix))
            .map(|n| (format!("{}.{}", n.1, name), n.2.clone()))
            .collect();
        for (c, asm) in candidates {
            if let Some(k) = self.classes.class(&c, &asm) {
                return Some((k.2, String::new()));
            }
            if types::get(&c).is_some() {
                return Some((c, String::new()));
            }
        }
        None
    }

    fn base(&mut self, class: &str) -> String {
        self.classes.class(class, "").map(|c| c.0).unwrap_or_else(|| class.to_string())
    }

    fn directive(&mut self, body: &str) {
        let Some((name, attrs, _, _)) = read_tag(&format!("<{}>", body.trim().trim_start_matches('@').trim())) else { return };
        let get = |k: &str| attrs.iter().find(|a| a.0.eq_ignore_ascii_case(k)).map(|a| a.1.clone()).unwrap_or_default();
        match name.to_ascii_lowercase().as_str() {
            "page" | "control" | "master" | "webhandler" | "application" => {
                for (k, v) in attrs {
                    self.page.directive.insert(k.to_ascii_lowercase(), v);
                }
            }
            "register" => {
                if get("Src").is_empty() {
                    self.page.namespaces.push((get("TagPrefix"), get("Namespace"), get("Assembly")));
                } else {
                    self.page.registers.insert(format!("{}:{}", get("TagPrefix"), get("TagName")).to_ascii_lowercase(), get("Src"));
                }
            }
            _ => {}
        }
    }

    /// Free content: markup in which only server tags matter. Stops at the end tag of `parent`.
    fn content(&mut self, parent: &str) -> Result<Vec<Node>, String> {
        let mut out: Vec<Node> = Vec::new();
        let mut text = String::new();
        let mut depth = 0;
        macro_rules! flush { () => { if !text.is_empty() { out.push(Node::Text(std::mem::take(&mut text))); } }; }
        while self.pos < self.src.len() {
            let rest = &self.src[self.pos..];
            let Some(lt) = rest.find('<') else {
                text.push_str(rest);
                self.pos = self.src.len();
                break;
            };
            text.push_str(&rest[..lt]);
            self.pos += lt;
            let rest = &self.src[self.pos..];
            if rest.starts_with("<%--") {
                match rest.find("--%>") {
                    Some(e) => self.pos += e + 4,
                    None => return self.err("The server comment is not closed.".into()),
                }
            } else if rest.starts_with("<%") {
                let Some(e) = rest.find("%>") else { return self.err("The server block is not well formed.".into()) };
                let body = rest[2..e].to_string();
                self.pos += e + 2;
                let kind = body.chars().next().unwrap_or(' ');
                if kind == '@' {
                    self.directive(&body);
                    continue;
                }
                flush!();
                out.push(match kind {
                    // ASP.NET allows white space in front of the mark.
                    c if c.is_whitespace() && body.trim_start().starts_with('=') => Node::Expr(body.trim_start()[1..].trim().into()),
                    c if c.is_whitespace() && body.trim_start().starts_with(':') => Node::Encoded(body.trim_start()[1..].trim().into()),
                    '=' => Node::Expr(body[1..].trim().into()),
                    ':' => Node::Encoded(body[1..].trim().into()),
                    '#' => Node::Bind(body[1..].trim().into()),
                    _ => Node::Code(body),
                });
            } else if rest.starts_with("<!--") {
                let e = rest.find("-->").map(|e| e + 3).unwrap_or(rest.len());
                text.push_str(&rest[..e]);
                self.pos += e;
            } else if let Some(r) = rest.strip_prefix("</") {
                let end = r.find('>').unwrap_or(r.len());
                let name = r[..end].trim();
                if name.eq_ignore_ascii_case(parent) && !parent.is_empty() {
                    if depth == 0 {
                        self.pos += end + 3;
                        flush!();
                        return Ok(out);
                    }
                    depth -= 1;
                } else if self.stops.iter().any(|s| s.eq_ignore_ascii_case(name)) && name.contains(':') {
                    return self.err(format!("The '{}' tag is not closed.", parent));
                }
                text.push_str(&rest[..end + 3]);
                self.pos += end + 3;
            } else {
                match read_tag(rest) {
                    Some((name, attrs, closed, len)) => {
                        let server = attrs.iter().any(|a| a.0.eq_ignore_ascii_case("runat") && a.1.eq_ignore_ascii_case("server"));
                        let in_head = parent.eq_ignore_ascii_case("head") && matches!(name.to_ascii_lowercase().as_str(), "title" | "link" | "meta");
                        let in_select = parent.eq_ignore_ascii_case("select") && name.eq_ignore_ascii_case("option");
                        if server && name.eq_ignore_ascii_case("script") && !closed {
                            let Some(e) = rest.to_ascii_lowercase().find("</script>") else { return self.err("The script block is not closed.".into()) };
                            let more = match super::expr::parse_script(&rest[len..e]) { Ok(m) => m, Err(m) => return self.err(m) };
                            let mut all = (*self.page.script).clone();
                            all.extend(more);
                            self.page.script = Arc::new(all);
                            self.pos += e + "</script>".len();
                            continue;
                        }
                        if server || in_head || in_select {
                            flush!();
                            self.pos += len;
                            let tag = self.element(name, attrs, closed)?;
                            out.push(Node::Tag(Arc::new(tag)));
                        } else {
                            if name.eq_ignore_ascii_case(parent) && !closed {
                                depth += 1;
                            }
                            // Only the '<' is taken, so nuggets inside plain tags are found too.
                            text.push('<');
                            self.pos += 1;
                        }
                    }
                    None => {
                        text.push('<');
                        self.pos += 1;
                    }
                }
            }
        }
        if !parent.is_empty() {
            return self.err(format!("The '{}' tag is missing its end tag.", parent));
        }
        flush!();
        Ok(out)
    }

    fn element(&mut self, name: String, attrs: Vec<(String, String)>, closed: bool) -> Result<Tag, String> {
        let attrs: Vec<(String, String)> = attrs.into_iter().filter(|a| !a.0.eq_ignore_ascii_case("runat")).map(|(k, v)| { let v = if v.contains("<%") { v } else { unescape(&v) }; (k, v) }).collect();
        let (prefix, short) = name.split_once(':').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((String::new(), name.clone()));
        let (class, src) = if prefix.is_empty() {
            if name.eq_ignore_ascii_case("option") { ("System.Web.UI.WebControls.ListItem".into(), String::new()) } else { (html_class(&name, &attrs), String::new()) }
        } else {
            match self.resolve(&prefix, &short) {
                Some(x) => x,
                None => return self.err(format!("Unknown server tag '{}'.", name)),
            }
        };
        let mut tag = Tag { prefix, name: short, class: class.clone(), src, attrs, ..Default::default() };
        if closed || tag.prefix.is_empty() && VOID.contains(&name.to_ascii_lowercase().as_str()) {
            return Ok(tag);
        }
        let base = self.base(&class);
        let flags = types::get(&base).map(|t| t.flags.clone()).unwrap_or_default();
        self.stops.push(name.clone());
        // Child tags of objects that are not controls are always properties.
        let as_props = self.classes.class(&class, "").map(|c| c.1).unwrap_or(flags.contains('p')) || !types::is_a(&base, "System.Web.UI.Control");
        tag.children = if as_props { self.properties(&name, &base, &class)? } else { self.content(&name)? };
        self.stops.pop();
        Ok(tag)
    }

    /// Inner content of a control whose children are properties.
    fn properties(&mut self, parent: &str, base: &str, class: &str) -> Result<Vec<Node>, String> {
        let default = types::get(base).and_then(|t| t.flags.split_once("p=").map(|x| x.1.to_string())).unwrap_or_default();
        let default_type = types::prop(base, &default).map(|p| p.ty.clone()).unwrap_or_default();
        if default_type == "System.String" {
            return self.content(parent);
        }
        let mut out = Vec::new();
        loop {
            let rest = &self.src[self.pos..];
            let Some(lt) = rest.find('<') else { return self.err(format!("The '{}' tag is missing its end tag.", parent)) };
            if !rest[..lt].trim().is_empty() {
                out.push(Node::Text(rest[..lt].into()));
            }
            self.pos += lt;
            let rest = &self.src[self.pos..];
            if rest.starts_with("<%--") || rest.starts_with("<!--") {
                self.pos += rest.find("-->").or(rest.find("--%>")).map(|e| e + if rest.starts_with("<%") { rest.find("--%>").unwrap() + 4 - e } else { 3 }).unwrap_or(rest.len());
                continue;
            }
            if let Some(r) = rest.strip_prefix("</") {
                let e = r.find('>').unwrap_or(0);
                if r[..e].trim().eq_ignore_ascii_case(parent) {
                    self.pos += e + 3;
                    return Ok(out);
                }
                return self.err(format!("Unexpected end tag '{}' inside '{}'.", &r[..e], parent));
            }
            let Some((name, attrs, closed, len)) = read_tag(rest) else { return self.err(format!("Unexpected content inside '{}'.", parent)) };
            self.pos += len;
            if name.contains(':') || matches!(name.to_ascii_lowercase().as_str(), "tr" | "td" | "th") {
                out.push(Node::Tag(Arc::new(self.element(name, attrs, closed)?)));
                continue;
            }
            // A property of the parent control
            let prop = types::prop(base, &name);
            let own = if prop.is_none() && !class.is_empty() && class != base { self.classes.property(class, &name) } else { None };
            let Some(ty) = prop.map(|p| p.ty.clone()).or(own.map(|p| p.1)) else {
                return self.err(format!("Type '{}' does not have a public property named '{}'.", class, name));
            };
            let mut tag = Tag { name: name.clone(), attrs, ..Default::default() };
            if !closed {
                tag.children = if ty == "System.Web.UI.ITemplate" || ty == "System.String" { self.content(&name)? } else { let base = self.base(crate::metadata::strip_args(&ty)); self.properties(&name, &base, crate::metadata::strip_args(&ty))? };
            }
            out.push(Node::Tag(Arc::new(tag)));
        }
    }
}