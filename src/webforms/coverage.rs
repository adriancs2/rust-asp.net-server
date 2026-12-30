//! `--coverage`: runs every scripted scenario against this server, compares each response with real ASP.NET,
//! and reports whatever is missing. One missing shim never stops the run.
//!
//! The reference is a live ASP.NET host when `--reference http://host:port` answers. Its normalized responses
//! are saved, so later runs work without .NET.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::{Read, Write as _};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use regex::Regex;
use rusthttp::HttpContext;
use serde_json::Value as J;

use super::parser::{Node, Tag};
use super::types;
use crate::vm::Vm;
use crate::xml::unescape;

/// Read only by the designer or in edit mode, or implied by another setting.
const HARMLESS: [&str; 2] = ["System.Web.UI.AsyncPostBackTrigger.EventName", "System.Web.UI.WebControls.WebParts.WebPartZone.HeaderText"];

const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

fn parse_reply(raw: &[u8]) -> Result<Reply, String> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("The response has no header")?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let status = lines.next().and_then(|l| l.split(' ').nth(1)).and_then(|s| s.parse().ok()).ok_or("Bad status line")?;
    let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    let mut body = raw[split + 4..].to_vec();
    if headers.iter().any(|h| h.0 == "transfer-encoding" && h.1.contains("chunked")) {
        let (mut out, mut p) = (Vec::new(), 0);
        while let Some(e) = body[p..].windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&body[p..p + e]).split(';').next().unwrap_or("0").trim(), 16).unwrap_or(0);
            if n == 0 { break; }
            out.extend_from_slice(&body[p + e + 2..(p + e + 2 + n).min(body.len())]);
            p += e + 4 + n;
        }
        body = out;
    }
    Ok(Reply { status, headers, body: String::from_utf8_lossy(&body).into_owned() })
}

enum Host {
    Local(Arc<Mutex<Vm>>, PathBuf),
    Remote(String),
}

impl Host {
    fn send(&self, raw: &[u8]) -> Result<Reply, String> {
        match self {
            Host::Local(vm, root) => {
                let (mut ctx, out) = HttpContext::from_raw(raw).map_err(|e| format!("{:?}", e))?;
                super::page::handle_request(&mut ctx, vm, root);
                let _ = ctx.response.complete();
                parse_reply(&out.contents())
            }
            Host::Remote(addr) => {
                let mut s = TcpStream::connect(addr).map_err(|e| e.to_string())?;
                s.set_read_timeout(Some(Duration::from_secs(60))).ok();
                s.write_all(raw).map_err(|e| e.to_string())?;
                let mut buf = Vec::new();
                s.read_to_end(&mut buf).map_err(|e| e.to_string())?;
                parse_reply(&buf)
            }
        }
    }
}

/// A browser session: cookies plus the current page.
struct Session<'a> {
    host: &'a Host,
    cookies: BTreeMap<String, String>,
    url: String,
    page: String,
}

#[derive(Debug, Clone)]
struct Element {
    tag: String,
    attrs: HashMap<String, String>,
    text: String,
}

fn elements(html: &str) -> Vec<Element> {
    let re = Regex::new(r#"(?is)<(input|select|textarea|button|a|area|option)\b((?:\s+[\w:-]+(?:\s*=\s*(?:"[^"]*"|'[^']*'))?)*)\s*/?>"#).unwrap();
    let at = Regex::new(r#"(?s)([\w:-]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'))?"#).unwrap();
    re.captures_iter(html)
        .map(|c| {
            let tag = c[1].to_lowercase();
            let attrs = at.captures_iter(&c[2]).map(|a| (a[1].to_lowercase(), unescape(a.get(2).or(a.get(3)).map(|m| m.as_str()).unwrap_or("")))).collect();
            let rest = &html[c.get(0).unwrap().end()..];
            let text = if matches!(tag.as_str(), "input" | "area") { String::new() } else { rest.split(&format!("</{}>", tag)).next().unwrap_or("").to_string() };
            Element { tag, attrs, text }
        })
        .collect()
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

impl<'a> Session<'a> {
    fn new(host: &'a Host) -> Self {
        Session { host, cookies: BTreeMap::new(), url: "/".into(), page: String::new() }
    }

    fn request(&mut self, method: &str, url: &str, body: Option<(String, Vec<u8>)>, delta: bool) -> Result<Reply, String> {
        let (mut method, mut url, mut body) = (method.to_string(), url.to_string(), body);
        for _ in 0..6 {
            let mut raw = format!("{} {} HTTP/1.1\r\nHost: localhost:8091\r\nUser-Agent: {}\r\nAccept: text/html\r\nConnection: close\r\n", method, url, AGENT);
            if !self.cookies.is_empty() { let _ = write!(raw, "Cookie: {}\r\n", self.cookies.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("; ")); }
            if delta { raw.push_str("X-MicrosoftAjax: Delta=true\r\n"); }
            let data = body.take();
            if let Some((ct, d)) = &data { let _ = write!(raw, "Content-Type: {}\r\nContent-Length: {}\r\n", ct, d.len()); }
            raw.push_str("\r\n");
            let mut bytes = raw.into_bytes();
            if let Some((_, d)) = data { bytes.extend(d); }
            let r = self.host.send(&bytes)?;
            for (k, v) in &r.headers {
                if k == "set-cookie" {
                    let pair = v.split(';').next().unwrap_or("");
                    if let Some((n, val)) = pair.split_once('=') { if val.is_empty() { self.cookies.remove(n); } else { self.cookies.insert(n.trim().into(), val.into()); } }
                }
            }
            if matches!(r.status, 301 | 302 | 303) {
                let to = r.headers.iter().find(|h| h.0 == "location").map(|h| h.1.clone()).unwrap_or_default();
                url = self.absolute(&url, &to);
                method = "GET".into();
                continue;
            }
            self.url = url;
            // After an error page the user goes back, so the last good page stays current.
            if !delta && r.status < 500 { self.page = r.body.clone(); }
            return Ok(r);
        }
        Err("Too many redirects".into())
    }

    fn absolute(&self, base: &str, to: &str) -> String {
        let to = to.strip_prefix("http://").map(|t| t.find('/').map(|i| t[i..].to_string()).unwrap_or("/".into())).unwrap_or(to.to_string());
        if to.starts_with('/') { return to; }
        let mut dir: Vec<&str> = base.split('?').next().unwrap_or("/").trim_start_matches('/').split('/').collect();
        dir.pop();
        for p in to.split('/') { match p { "." => {} ".." => { dir.pop(); } p => dir.push(p) } }
        format!("/{}", dir.join("/"))
    }

    fn matches(e: &Element, key: &str) -> bool {
        let a = |k: &str| e.attrs.get(k).map(|s| s.as_str()).unwrap_or("");
        let plain = Regex::new(r"<[^>]+>").unwrap().replace_all(&e.text, "").trim().to_string();
        a("id") == key || a("id").ends_with(&format!("_{}", key)) || a("name").ends_with(&format!("${}", key)) || a("name") == key || a("value") == key && e.tag == "input" || unescape(&plain) == key || a("alt") == key || a("title") == key || e.text.contains(&format!("alt=\"{}\"", key))
    }

    /// Submits the page's form, as a browser does.
    fn submit(&mut self, step: &J) -> Result<Reply, String> {
        let page = self.page.clone();
        let form = &page[page.find("<form").ok_or("The page has no form")?..];
        let form = &form[..form.rfind("</form>").unwrap_or(form.len())];
        let set = step["set"].as_object().cloned().unwrap_or_default();
        let all = elements(form);
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut used = BTreeSet::new();
        let assigned = |e: &Element, used: &mut BTreeSet<String>| set.iter().find(|(k, _)| { let a = |x: &str| e.attrs.get(x).cloned().unwrap_or_default(); a("name").ends_with(&format!("${}", k)) || a("name") == **k || a("id") == **k || a("id").ends_with(&format!("_{}", k)) || a("title") == **k }).map(|(k, v)| { used.insert(k.clone()); v.clone() });
        let mut i = 0;
        while i < all.len() {
            let e = &all[i];
            i += 1;
            let name = e.attrs.get("name").cloned().unwrap_or_default();
            if name.is_empty() || e.attrs.contains_key("disabled") { continue; }
            let kind = e.attrs.get("type").map(|t| t.to_lowercase()).unwrap_or_default();
            let val = e.attrs.get("value").cloned().unwrap_or_default();
            match (e.tag.as_str(), kind.as_str()) {
                ("input", "submit" | "button" | "image" | "reset" | "file") | ("button" | "a" | "area" | "option", _) => {}
                ("input", "checkbox") => { let on = assigned(e, &mut used).map(|v| v.as_bool().unwrap_or(false)).unwrap_or(e.attrs.contains_key("checked")); if on { fields.push((name, if e.attrs.contains_key("value") { val } else { "on".into() })); } }
                ("input", "radio") => {
                    let _ = &assigned;
                    let group = set.iter().find(|(k, _)| name.ends_with(&format!("${}", k)) || name == **k);
                    let on = match group { Some((k, v)) => { used.insert(k.clone()); v.as_str() == Some(val.as_str()) } None => e.attrs.contains_key("checked") };
                    if on { fields.push((name, val)); }
                }
                ("select", _) => {
                    let mut opts = Vec::new();
                    while i < all.len() && all[i].tag == "option" { opts.push(&all[i]); i += 1; }
                    let of = |o: &Element| o.attrs.get("value").cloned().unwrap_or_else(|| unescape(o.text.trim()));
                    match assigned(e, &mut used) {
                        Some(J::Array(l)) => for v in l { fields.push((name.clone(), v.as_str().unwrap_or("").into())); },
                        Some(v) => fields.push((name, v.as_str().unwrap_or("").into())),
                        None => {
                            let sel: Vec<_> = opts.iter().filter(|o| o.attrs.contains_key("selected")).collect();
                            if sel.is_empty() && !e.attrs.contains_key("multiple") { if let Some(o) = opts.first() { fields.push((name, of(o))); } } else { for o in sel { fields.push((name.clone(), of(o))); } }
                        }
                    }
                }
                ("textarea", _) => { let t = unescape(&e.text); let t = t.strip_prefix("\r\n").or(t.strip_prefix('\n')).unwrap_or(&t).replace("\r\n", "\n").replace('\n', "\r\n"); fields.push((name, assigned(e, &mut used).and_then(|v| v.as_str().map(String::from)).unwrap_or(t))); }
                _ => fields.push((name, assigned(e, &mut used).and_then(|v| v.as_str().map(String::from)).unwrap_or(val))),
            }
        }
        if let Some(k) = set.keys().find(|k| !used.contains(*k)) { return Err(format!("The page has no field '{}'", k)); }
        let action = Regex::new(r#"action="([^"]*)""#).unwrap().captures(form).map(|c| unescape(&c[1])).unwrap_or_default();
        let mut target = self.absolute(&self.url.clone(), if action.is_empty() { &self.url } else { &action });
        let mut put = |k: &str, v: &str| match fields.iter_mut().find(|f| f.0 == k) { Some(f) => f.1 = v.into(), None => fields.push((k.into(), v.into())) };
        if let Some(ev) = step["event"].as_array() {
            let id = ev[0].as_str().unwrap_or("");
            let full = Regex::new(&format!(r#"['\"]([^'\"\\]*\$)?{}(?:\\?['\"])"#, regex::escape(id))).unwrap().captures(&unescape(form)).map(|c| format!("{}{}", c.get(1).map(|m| m.as_str()).unwrap_or(""), id)).unwrap_or(id.to_string());
            put("__EVENTTARGET", &full);
            put("__EVENTARGUMENT", ev.get(1).and_then(|v| v.as_str()).unwrap_or(""));
        } else if let Some(key) = step["click"].as_str() {
            let (key, nth) = key.rsplit_once('@').and_then(|(k, n)| n.parse::<usize>().ok().map(|n| (k, n))).unwrap_or((key, 1));
            let hit = all.iter().filter(|e| matches!(e.tag.as_str(), "a" | "area" | "button") || e.tag == "input" && matches!(e.attrs.get("type").map(|s| s.as_str()), Some("submit" | "button" | "image"))).filter(|e| Self::matches(e, key)).nth(nth - 1).ok_or(format!("The page has no button or link '{}'", key))?;
            let script = format!("{} {}", hit.attrs.get("onclick").cloned().unwrap_or_default(), hit.attrs.get("href").cloned().unwrap_or_default());
            let kind = hit.attrs.get("type").cloned().unwrap_or_default();
            if let Some(c) = Regex::new(r#"WebForm_PostBackOptions\("([^"]*)", "([^"]*)", \w+, "[^"]*", "([^"]*)""#).unwrap().captures(&script) {
                if !c[3].is_empty() { target = self.absolute(&self.url.clone(), &c[3]); }
                if kind != "submit" && kind != "image" { put("__EVENTTARGET", &c[1]); put("__EVENTARGUMENT", &c[2]); }
            } else if let Some(c) = Regex::new(r"__doPostBack\(\\?'([^'\\]*)\\?',\\?'((?:[^'\\]|\\\\)*)\\?'\)").unwrap().captures(&script) {
                put("__EVENTTARGET", &c[1]);
                put("__EVENTARGUMENT", &c[2].replace("\\\\", "\\"));
            } else if let Some(h) = hit.attrs.get("href") { let u = self.absolute(&self.url.clone(), h); return self.request("GET", &u, None, false); }
            let name = hit.attrs.get("name").cloned().unwrap_or_default();
            if kind == "submit" { fields.push((name, hit.attrs.get("value").cloned().unwrap_or_default())); }
            else if kind == "image" { fields.push((format!("{}.x", name), "7".into())); fields.push((format!("{}.y", name), "9".into())); }
        }
        let delta = step["async"].as_bool().unwrap_or(false);
        if delta {
            // The client library names the panel and the source in the ScriptManager's field.
            let find = |re: &str| Regex::new(re).unwrap().captures(&page).map(|c| c[1].to_string()).unwrap_or_default();
            let manager = find(r"_initialize\('([^']+)'");
            let panel = step["panel"].as_str().map(|p| find(&format!(r"'[tf]([^']*\{}{})'", '$', regex::escape(p)))).unwrap_or(manager.clone());
            let source = fields.iter().find(|f| f.0 == "__EVENTTARGET" && !f.1.is_empty()).map(|f| f.1.clone()).or_else(|| fields.last().map(|f| f.0.clone())).unwrap_or_default();
            fields.insert(0, (manager, format!("{}|{}", panel, source)));
            fields.push(("__ASYNCPOST".into(), "true".into()));
        }
        let body = if form[..form.find('>').unwrap_or(0)].contains("multipart/form-data") {
            let b = "----rustcoverage";
            let mut out = String::new();
            for (k, v) in &fields { let _ = write!(out, "--{}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n", b, k, v); }
            for e in all.iter().filter(|e| e.attrs.get("type").map(|t| t == "file").unwrap_or(false)) {
                let n = e.attrs.get("name").cloned().unwrap_or_default();
                let f = step["files"].as_object().and_then(|m| m.iter().find(|(k, _)| n.ends_with(&format!("${}", k)))).map(|x| x.1.clone());
                let (file, text) = f.map(|f| (f[0].as_str().unwrap_or("").to_string(), f[1].as_str().unwrap_or("").to_string())).unwrap_or_default();
                let _ = write!(out, "--{}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n{}\r\n", b, n, file, if file.is_empty() { "application/octet-stream" } else { "text/plain" }, text);
            }
            let _ = write!(out, "--{}--\r\n", b);
            (format!("multipart/form-data; boundary={}", b), out.into_bytes())
        } else {
            ("application/x-www-form-urlencoded".into(), fields.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&").into_bytes())
        };
        self.request("POST", &target, Some(body), delta)
    }

    fn run(&mut self, step: &J) -> Result<Reply, String> {
        if let Some(u) = step["get"].as_str() { return self.request("GET", u, None, false); }
        self.submit(step)
    }
}

// ---- Normalization ----

/// One line per tag or text run, with sorted attributes. Opaque values (view state, resource URLs) are masked.
pub fn normalize(html: &str) -> Vec<String> {
    // Error pages: only the message matters.
    if html.contains("Server Error in '/' Application") {
        let t = html.split("<title>").nth(1).and_then(|t| t.split("</title>").next()).unwrap_or("");
        return vec![format!("Error: {}", unescape(t).trim().split(". ").next().unwrap_or("").trim_end_matches('.'))];
    }
    if html.starts_with(|c: char| c.is_ascii_digit()) && html.contains("|hiddenField|") { return normalize_delta(html); }
    let mut out = Vec::new();
    let at = Regex::new(r#"(?s)([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'))?"#).unwrap();
    let ws = Regex::new(r"\s+").unwrap();
    let data = Regex::new(r"(?:var |window\.)?\w+_(?:Data|ImageArray)\b[^;]*;?|\{ treeViewID[^}]*\};?").unwrap();
    let res = Regex::new(r#"/?(?:WebResource|ScriptResource)\.axd[^"')\s]*"#).unwrap();
    let mut p = 0;
    while p < html.len() {
        let rest = &html[p..];
        if !rest.starts_with('<') {
            let e = rest.find('<').unwrap_or(rest.len());
            let t = unescape(&rest[..e]);
            let t = ws.replace_all(&t, " ").trim().to_string();
            if !t.is_empty() { out.push(t); }
            p += e;
            continue;
        }
        if rest.starts_with("<!--") { let e = rest.find("-->").map(|e| e + 3).unwrap_or(rest.len()); out.push(ws.replace_all(&rest[..e], " ").into_owned()); p += e; continue; }
        let mut quote = None;
        let e = rest.char_indices().find(|(_, c)| { match (quote, *c) { (Some(q), c) if q == c => quote = None, (None, '"' | '\'') => quote = Some(*c), (None, '>') => return true, _ => {} } false }).map(|x| x.0 + 1).unwrap_or(rest.len());
        let tag = rest[1..e - 1].trim_end_matches('/').trim();
        p += e;
        let (name, attrs) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
        let name = name.to_lowercase();
        if name.starts_with('/') || name.starts_with('!') { out.push(format!("<{}>", name)); continue; }
        let mut list: Vec<String> = at.captures_iter(attrs).map(|a| {
            let k = a[1].to_lowercase();
            let v = unescape(a.get(2).or(a.get(3)).map(|m| m.as_str()).unwrap_or(""));
            let v = res.replace_all(&v, "[resource]").into_owned();
            let v = ws.replace_all(&v, " ").trim().to_string();
            if k == "style" { let mut s: Vec<String> = v.split(';').map(|x| x.trim().replace(": ", ":").to_lowercase()).filter(|x| !x.is_empty()).collect(); s.sort(); return format!("style=\"{}\"", s.join(";")); }
            format!("{}=\"{}\"", k, v)
        }).collect();
        list.sort();
        let line = format!("<{}{}{}>", name, if list.is_empty() { "" } else { " " }, list.join(" "));
        if ["__VIEWSTATE", "__VIEWSTATEENCRYPTED", "__VIEWSTATEGENERATOR", "__EVENTVALIDATION", "__PREVIOUSPAGE"].iter().any(|h| line.contains(&format!("name=\"{}\"", h))) { continue; }
        out.push(line);
        if name == "script" || name == "style" {
            let rest = &html[p..];
            let e = rest.find(&format!("</{}>", name)).unwrap_or(rest.len());
            let body = ws.replace_all(&res.replace_all(&rest[..e], "[resource]"), " ").replace("//<![CDATA[", "").replace("//]]>", "");
            // Client-side state of TreeView and Menu belongs to each server's own script library.
            let body = data.replace_all(body.trim(), "").into_owned();
            let body = body.trim();
            if body.contains("WebForm_InitCallback") { }
            else if body.contains("theForm") { out.push("[postback script]".into()); }
            else if body.contains("__wpmExportWarning") { out.push("[web parts messages]".into()); }
            else { for l in body.split_inclusive([';', '}']).filter(|l| !l.contains("_ImageArray") && !l.contains("_Data")) { let l = l.trim(); if !l.is_empty() { out.push(l.into()); } } }
            p += e;
        }
    }
    // How statements are grouped into script elements does not matter.
    let open = "<script type=\"text/javascript\">";
    let mut i = 0;
    while i + 1 < out.len() {
        if out[i] == "</script>" && out[i + 1] == open || out[i] == open && out[i + 1] == "</script>" {
            out.drain(i..i + 2);
            i = i.saturating_sub(2);
        } else {
            i += 1;
        }
    }
    out
}

fn normalize_delta(t: &str) -> Vec<String> {
    let mut out = Vec::new();
    let units: Vec<u16> = t.encode_utf16().collect();
    let find = |from: usize| units[from..].iter().position(|c| *c == b'|' as u16).map(|i| i + from);
    let mut p = 0;
    while let Some(a) = find(p) {
        let n: usize = String::from_utf16_lossy(&units[p..a]).parse().unwrap_or(0);
        let (Some(b), true) = (find(a + 1), a > p) else { break };
        let Some(c) = find(b + 1) else { break };
        let (ty, id) = (String::from_utf16_lossy(&units[a + 1..b]), String::from_utf16_lossy(&units[b + 1..c]));
        let body = String::from_utf16_lossy(&units[c + 1..(c + 1 + n).min(units.len())]);
        match ty.as_str() {
            "updatePanel" => { out.push(format!("[{} {}]", ty, id)); out.extend(normalize(&body)); }
            "scriptStartupBlock" if body.starts_with("Sys.Application.add_init") => {}
            "hiddenField" if id.starts_with("__") => out.push(format!("[{} {}]", ty, id)).to_owned(),
            "scriptBlock" | "scriptDispose" | "#" => {}
            _ => out.push(format!("[{} {}] {}", ty, id, body.trim())),
        }
        p = c + n + 2;
    }
    out.retain(|l| !l.contains("__EVENTVALIDATION") && !l.contains("__VIEWSTATEGENERATOR"));
    out
}

/// Longest-common-subsequence diff. Returns the matching count and the differing lines.
fn diff(want: &[String], got: &[String]) -> (usize, Vec<String>) {
    let pre = want.iter().zip(got).take_while(|(a, b)| a == b).count();
    let (w, g) = (&want[pre..], &got[pre..]);
    let suf = w.iter().rev().zip(g.iter().rev()).take_while(|(a, b)| a == b).count();
    let (w, g) = (&w[..w.len() - suf], &g[..g.len() - suf]);
    let mut t = vec![vec![0u32; g.len() + 1]; w.len() + 1];
    for i in (0..w.len()).rev() { for j in (0..g.len()).rev() { t[i][j] = if w[i] == g[j] { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) }; } }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < w.len() || j < g.len() {
        if i < w.len() && j < g.len() && w[i] == g[j] { i += 1; j += 1; }
        else if j >= g.len() || i < w.len() && t[i + 1][j] >= t[i][j + 1] { out.push(format!("- {}", w[i])); i += 1; }
        else { out.push(format!("+ {}", g[j])); j += 1; }
    }
    (pre + suf + t[0][0] as usize, out)
}

// ---- Report ----

struct Outcome {
    scenario: String,
    step: String,
    status: u16,
    lines: usize,
    same: usize,
    diff: Vec<String>,
    error: String,
    missing: Vec<String>,
    referenced: bool,
}

impl Outcome {
    fn passed(&self) -> bool {
        self.error.is_empty() && self.missing.is_empty() && self.diff.is_empty() && self.referenced
    }
}

fn walk_tags(nodes: &[Node], f: &mut dyn FnMut(&Tag)) {
    for n in nodes {
        if let Node::Tag(t) = n { f(t); walk_tags(&t.children, f); }
    }
}

/// Every server control class that the markup uses, with the pages that use it.
fn markup_classes(vm: &mut Vm) -> (BTreeMap<String, usize>, Vec<String>) {
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors = Vec::new();
    let mut stack = vec![vm.app_root.clone()];
    let mut files = Vec::new();
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { if !matches!(p.file_name().and_then(|n| n.to_str()), Some("bin" | "obj" | "lib")) { stack.push(p); } }
            else if matches!(p.extension().and_then(|x| x.to_str()).map(|x| x.to_lowercase()).as_deref(), Some("aspx" | "ascx" | "master")) { files.push(p); }
        }
    }
    files.sort();
    for f in files {
        let v = format!("/{}", f.strip_prefix(&vm.app_root).unwrap_or(&f).to_string_lossy().replace('\\', "/"));
        match super::page::load_file(vm, &v) {
            Ok(p) => walk_tags(&p.nodes, &mut |t| if !t.class.is_empty() { *found.entry(t.class.clone()).or_default() += 1; }),
            Err(e) => errors.push(format!("{}: {}", v, e)),
        }
    }
    (found, errors)
}

fn is_control(t: &types::Type) -> bool {
    !t.flags.contains('a') && types::is_a(&t.name, "System.Web.UI.Control") && (t.name.starts_with("System.Web.UI.WebControls.") || t.name.starts_with("System.Web.UI.HtmlControls.") || matches!(t.name.as_str(), "System.Web.UI.ScriptManager" | "System.Web.UI.ScriptManagerProxy" | "System.Web.UI.UpdatePanel" | "System.Web.UI.UpdateProgress" | "System.Web.UI.Timer"))
}

pub fn run(vm: Arc<Mutex<Vm>>, root: &Path, args: &[String]) -> i32 {
    let opt = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let tests = PathBuf::from(opt("--tests").unwrap_or("tests/webforms".into()));
    let report = PathBuf::from(opt("--report").unwrap_or("reports/webforms-coverage.md".into()));
    let only = opt("--only").unwrap_or_default();
    let text = match std::fs::read_to_string(tests.join("scenarios.json")) { Ok(t) => t, Err(e) => { eprintln!("{}: {}", tests.join("scenarios.json").display(), e); return 2; } };
    let plan: J = match serde_json::from_str(&text) { Ok(j) => j, Err(e) => { eprintln!("scenarios.json: {}", e); return 2; } };
    let reference = opt("--reference").map(|u| Host::Remote(u.trim_start_matches("http://").trim_end_matches('/').to_string()));
    let live = reference.as_ref().map(|h| h.send(format!("GET /Reset.ashx HTTP/1.1\r\nHost: localhost:8091\r\nUser-Agent: {}\r\nConnection: close\r\n\r\n", AGENT).as_bytes()).map(|r| r.status == 200).unwrap_or(false)).unwrap_or(false);
    println!("Reference: {}", if live { "live ASP.NET, responses will be saved" } else { "saved responses" });
    {
        let mut g = vm.lock().unwrap();
        g.soft = !args.iter().any(|a| a == "--hard");
        g.trace = Some(HashMap::default());
        crate::obj::WATCH.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let local = Host::Local(vm.clone(), root.to_path_buf());
    let mut results: Vec<Outcome> = Vec::new();
    for sc in plan["scenarios"].as_array().into_iter().flatten() {
        let name = sc["name"].as_str().unwrap_or("").to_string();
        if !only.is_empty() && !name.contains(&only) { continue; }
        let mut here = Session::new(&local);
        let mut steps = vec![serde_json::json!({"get": "/Reset.ashx", "name": "reset"})];
        steps.extend(sc["steps"].as_array().cloned().unwrap_or_default());
        let labels: Vec<String> = steps.iter().map(|st| st["name"].as_str().or(st["click"].as_str()).or(st["get"].as_str()).unwrap_or("step").to_string()).collect();
        let file = |i: usize| {
            let safe: String = labels[i].chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
            tests.join("reference").join(&name).join(format!("{:02}-{}.txt", i, safe.trim_matches('-')))
        };
        // The reference runs the whole scenario first: both hosts may share one database file.
        if let Some(r) = reference.as_ref().filter(|_| live) {
            let mut there = Session::new(r);
            let _ = std::fs::remove_dir_all(tests.join("reference").join(&name));
            for (i, st) in steps.iter().enumerate() {
                match there.run(st) {
                    Ok(r) if i > 0 => {
                        let mut l = vec![format!("HTTP {} {}", r.status, there.url)];
                        l.extend(normalize(&r.body));
                        let _ = std::fs::create_dir_all(file(i).parent().unwrap());
                        let _ = std::fs::write(file(i), l.join("\n"));
                    }
                    Err(e) => eprintln!("  reference {} / {}: {}", name, labels[i], e),
                    _ => {}
                }
            }
        }
        for (i, st) in steps.iter().enumerate() {
            let label = labels[i].clone();
            vm.lock().unwrap().missing.clear();
            let want: Option<Vec<String>> = std::fs::read_to_string(file(i)).ok().map(|t| t.lines().map(String::from).collect());            let r = here.run(st);
            if i == 0 { continue; }
            let missing: Vec<String> = { let mut g = vm.lock().unwrap(); let mut m: Vec<String> = g.missing.drain().map(|x| x.0).collect(); m.sort(); m };
            let mut o = Outcome { scenario: name.clone(), step: label, status: 0, lines: 0, same: 0, diff: vec![], error: String::new(), missing, referenced: want.is_some() };
            match r {
                Ok(r) => {
                    let mut got = vec![format!("HTTP {} {}", r.status, here.url)];
                    got.extend(normalize(&r.body));
                    o.status = r.status;
                    if r.status >= 500 { if want.as_ref().map(|w| w[..] != got[..]).unwrap_or(true) { o.error = got.get(1).cloned().unwrap_or_default(); } }
                    if let Some(w) = want { let (s, d) = diff(&w, &got); o.lines = w.len(); o.same = s; o.diff = d; }
                }
                Err(e) => o.error = e,
            }
            println!("{} {} / {} ({}/{})", if o.passed() { "ok  " } else { "FAIL" }, o.scenario, o.step, o.same, o.lines);
            results.push(o);
        }
    }
    let md = write_report(&vm, &results, live);
    if let Some(d) = report.parent() { let _ = std::fs::create_dir_all(d); }
    let _ = std::fs::write(&report, md);
    let failed = results.iter().filter(|r| !r.passed()).count();
    println!("\n{} of {} steps match real ASP.NET. Report: {}", results.len() - failed, results.len(), report.display());
    (failed > 0) as i32
}

fn write_report(vm: &Arc<Mutex<Vm>>, results: &[Outcome], live: bool) -> String {
    let mut g = vm.lock().unwrap();
    let mut md = String::from("# Web Forms coverage report\n\nGenerated by `tools/run-coverage.ps1`. Do not edit.\n\n");
    let ok = results.iter().filter(|r| r.passed()).count();
    let (same, lines) = results.iter().fold((0, 0), |a, r| (a.0 + r.same, a.1 + r.lines));
    let trace = g.trace.take().unwrap_or_default();
    let refs = g.asm.member_refs.clone();
    let ran = g.ran_refs.clone();
    let mut members: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    for (i, m) in refs.iter().enumerate().filter(|(_, m)| !m.is_field && !g.is_user_type(&m.class_name)) {
        let failed = trace.get(&(m.class_name.clone().to_string(), m.name.clone().to_string())).map(|t| t.1 > 0).unwrap_or(false);
        let e = members.entry(format!("{}::{}", m.class_name, m.name)).or_default();
        e.0 |= ran.contains(&(i + 1));
        e.1 |= failed;
    }
    let attribute = |n: &str| n.contains("Attribute::") ;
    members.retain(|k, _| !attribute(k));
    let used = members.values().filter(|m| m.0 && !m.1).count();
    let (markup, errors) = markup_classes(&mut g);
    let mut controls: Vec<&types::Type> = types::all().values().filter(|t| is_control(t)).collect();
    controls.sort_by(|a, b| a.name.cmp(&b.name));
    let covered = controls.iter().filter(|t| markup.contains_key(&t.name)).count();
    let _ = write!(md, "| Measure | Result |\n|---|---|\n| Scripted steps that match real ASP.NET | {} of {} |\n| Response lines that match | {} of {} |\n| External .NET members referenced by the DLL that ran without a missing shim | {} of {} |\n| Control classes declared in the sample's markup | {} of {} |\n| Reference | {} |\n\n", ok, results.len(), same, lines, used, members.len(), covered, controls.len(), if live { "live ASP.NET" } else { "saved responses" });
    let mut missing: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for r in results { for m in &r.missing { missing.entry(m).or_default().push(format!("{} / {}", r.scenario, r.step)); } }
    md.push_str("## Missing shims\n\n");
    if missing.is_empty() { md.push_str("None.\n\n"); }
    for (m, w) in &missing { let _ = writeln!(md, "- `{}` (first seen in {})", m, w[0]); }
    md.push_str("\n## Properties that markup sets but no code reads\n\nThe runtime accepts these and then ignores them.\n\n");
    let reads = crate::obj::READS.lock().unwrap().clone();
    let ignored: Vec<_> = crate::obj::SETS.lock().unwrap().iter().filter(|s| !reads.contains(s) && !HARMLESS.contains(&format!("{}.{}", s.0, s.1).as_str())).cloned().collect();
    if ignored.is_empty() { md.push_str("None.\n"); }
    for (t, p) in ignored { let _ = writeln!(md, "- `{}.{}`", t.trim_start_matches("System.Web.UI."), p); }
    if !errors.is_empty() { md.push_str("\n## Markup that does not parse\n\n"); for e in &errors { let _ = writeln!(md, "- {}", e); } }
    md.push_str("\n## Members never exercised by a scenario\n\nThese are referenced by the DLL, but no scenario reached them, so their shims are untested.\n\n");
    let idle: Vec<&String> = members.iter().filter(|m| !m.1 .0).map(|m| m.0).collect();
    if idle.is_empty() { md.push_str("None.\n"); }
    for m in idle { let _ = writeln!(md, "- `{}`", m); }
    md.push_str("\n## Scenarios\n\n| Scenario | Step | Status | Match | Result |\n|---|---|---|---|---|\n");
    for r in results { let _ = writeln!(md, "| {} | {} | {} | {}/{} | {} |", r.scenario, r.step.replace('|', "\\|"), r.status, r.same, r.lines, if r.passed() { "ok" } else if !r.error.is_empty() { "error" } else if !r.referenced { "no reference" } else { "differs" }); }
    md.push_str("\n## Differences\n\n`-` is real ASP.NET, `+` is this server.\n");
    let mut any = false;
    for r in results.iter().filter(|r| !r.passed()) {
        any = true;
        let _ = write!(md, "\n### {} / {}\n\n", r.scenario, r.step);
        if !r.error.is_empty() { let _ = writeln!(md, "Error: {}\n", r.error); }
        if !r.diff.is_empty() { let _ = write!(md, "```diff\n{}\n```\n", r.diff.iter().take(60).map(|l| l.chars().take(400).collect::<String>()).collect::<Vec<_>>().join("\n")); if r.diff.len() > 60 { let _ = writeln!(md, "({} more lines)", r.diff.len() - 60); } }
    }
    if !any { md.push_str("\nNone.\n"); }
    md.push_str("\n## Control classes\n\nEvery concrete control class in System.Web and System.Web.Extensions.\n\n| Class | Uses in markup |\n|---|---|\n");
    for t in controls { let _ = writeln!(md, "| `{}` | {} |", t.name.trim_start_matches("System.Web.UI."), markup.get(&t.name).map(|n| n.to_string()).unwrap_or("not in the sample".into())); }
    md
}
