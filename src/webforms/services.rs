//! HttpContext, Request, Response, Session, Application, Cache, Server, configuration and forms authentication.
use std::path::PathBuf;
use std::sync::Arc;

use rusthttp::{ambient, Request, Response};

use super::tree::{args, R};
use super::{state, unimplemented};
use crate::obj;
use crate::value::{ObjData, Value};
use crate::vm::{throw, Vm, ABORT};
use crate::xml::{self, Xml};

pub fn map(vm: &Vm, vpath: &str) -> PathBuf {
    let rel = vpath.trim_start_matches('~').trim_start_matches('/').split('?').next().unwrap_or("");
    let mut p = vm.app_root.clone();
    for s in rel.split(['/', '\\']).filter(|s| !s.is_empty() && *s != "." && *s != "..") {
        p.push(s);
    }
    #[cfg(not(windows))]
    {
        return PathBuf::from(crate::netfx::host_path(&p.to_string_lossy()));
    }
    #[cfg(windows)]
    p
}

pub fn map_path(vm: &Vm, url: &str) -> String {
    // A folder keeps its trailing separator: MapPath("~/x/") ends with one, and callers cut it off.
    let tail = if url.ends_with(['/', '\\']) || url == "~" { std::path::MAIN_SEPARATOR_STR } else { "" };
    let p = if url.starts_with(['~', '/', '\\']) {
        map(vm, url)
    } else {
        let dir = vm.web.exec_path.rsplit_once('/').map(|x| x.0).unwrap_or("");
        map(vm, &format!("{}/{}", dir, url))
    };
    p.to_string_lossy().trim_end_matches(['/', '\\']).to_string() + tail
}

/// `~/x` -> `/x`
pub fn resolve_url(_vm: &Vm, url: &str) -> String {
    match url.strip_prefix('~') {
        Some(r) => format!("/{}", r.trim_start_matches('/')),
        None => url.into(),
    }
}

/// An address without a scheme or root: it is relative to the file it is written in.
fn relative(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or("");
    !path.is_empty() && !url.starts_with(['~', '/', '\\']) && !path.contains(':')
}

/// `x` in the file of a control -> `/folder/x`
fn in_folder(c: &Value, url: &str) -> Option<String> {
    let file = super::props::template_file(c)?;
    let (path, rest) = url.split_at(url.find(['?', '#']).unwrap_or(url.len()));
    let mut parts: Vec<&str> = file.trim_start_matches('/').split('/').collect();
    parts.pop();
    for p in path.split('/') { match p { "." => {} ".." => { parts.pop()?; } p => parts.push(p) } }
    Some(format!("/{}{}", parts.join("/"), rest))
}

/// Control.ResolveUrl
pub fn absolute_url(vm: &Vm, c: &Value, url: &str) -> String {
    if relative(url) { if let Some(u) = in_folder(c, url) { return u; } }
    resolve_url(vm, url)
}

/// Control.ResolveClientUrl: an address in the file of a control, seen from the current page.
pub fn control_url(vm: &Vm, c: &Value, url: &str) -> String {
    if relative(url) {
        let folder = |p: &str| p.rsplit_once('/').map(|x| x.0.to_ascii_lowercase()).unwrap_or_default();
        let here = super::props::template_file(c).map(|f| folder(&f) == folder(&vm.web.path)).unwrap_or(true);
        if !here { if let Some(u) = in_folder(c, url) { return client_url(vm, &format!("~{}", u)); } }
        return url.into();
    }
    client_url(vm, url)
}

/// `~/x` -> a path relative to the current page.
pub fn client_url(vm: &Vm, url: &str) -> String {
    let Some(r) = url.strip_prefix('~') else { return url.into() };
    let target: Vec<&str> = r.trim_start_matches('/').split('/').collect();
    let here: Vec<&str> = vm.web.path.trim_start_matches('/').split('/').collect();
    let dirs = &here[..here.len() - 1];
    let same = dirs.iter().zip(&target[..target.len() - 1]).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
    format!("{}{}", "../".repeat(dirs.len() - same), target[same..].join("/"))
}

// ---- Configuration ----

pub fn config(vm: &mut Vm) -> Arc<Xml> {
    if vm.web.config.is_none() {
        let cfg_path = crate::netfx::host_path(&vm.app_root.join("Web.config").to_string_lossy());
        let t = std::fs::read_to_string(cfg_path).unwrap_or_default();
        vm.web.config = Some(xml::parse(&t).unwrap_or_else(|_| Arc::new(Xml { name: "configuration".into(), ..Default::default() })));
    }
    vm.web.config.clone().unwrap()
}

pub fn setting(vm: &mut Vm, path: &str, attr: &str) -> Option<String> {
    config(vm).select(path).first().and_then(|e| e.attr(attr).map(String::from))
}

pub fn config_tags(vm: &mut Vm) -> Vec<(String, String)> {
    config(vm).select("system.web/pages/controls/add").iter().filter_map(|e| Some((e.attr("tagPrefix")?.to_string(), e.attr("namespace")?.to_string()))).collect()
}

/// An attribute of the configuration that says true
pub fn flag(vm: &mut Vm, path: &str, attr: &str) -> bool { setting(vm, path, attr).map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false) }

pub fn debugging(vm: &mut Vm) -> bool { flag(vm, "system.web/compilation", "debug") }

/// The headers that Web.config adds to every response
pub fn custom_headers(vm: &mut Vm) -> Vec<(String, String)> {
    config(vm).select("system.webServer/httpProtocol/customHeaders/add").iter().filter_map(|e| Some((e.attr("name")?.to_string(), e.attr("value").unwrap_or("").to_string()))).collect()
}

/// Response.Cache. The headers follow from the settings so far, so each call writes them again.
fn cache_policy(vm: &mut Vm, name: &str, a: &[Value]) -> Option<R<Value>> {
    let key = Value::str("$cachepolicy");
    let p = match vm.web.request_items.map(|m| m.get(&key)).flatten() { Some(p) => p, None => { let p = Value::managed("System.Web.HttpCachePolicy"); vm.web.request_items.map(|m| m.set(key, p.clone())); p } };
    let v = a.get(1).cloned().unwrap_or(Value::Null);
    match name {
        // HttpCacheability has no 0; a lower value stays, as each call may only restrict further.
        "SetCacheability" => { let old = p.f("$level").as_i32(); let new = v.as_i32(); if old == 0 || new < old { p.setf("$level", Value::I4(new)); } }
        "SetNoStore" => p.setf("$nostore", Value::Bool(true)),
        "SetMaxAge" => p.setf("$age", v),
        "SetExpires" => p.setf("$expires", v),
        // Nothing is cached on the server, so what a copy would depend on does not matter.
        "get_VaryByParams" | "get_VaryByHeaders" | "get_VaryByContentEncodings" => return Some(Ok(Value::managed("System.Web.HttpCacheVaryByParams"))),
        _ => return Some(Ok(Value::Null)),
    }
    let (level, ticks) = (p.f("$level").as_i32(), |n: &str| p.f(n).ticks());
    let shared = matches!(level, 4);
    let mut cc = match level { 1 | 3 => "no-cache", 4 => "public", _ => "private" }.to_string();
    if p.f("$nostore").as_bool() { cc.push_str(", no-store"); }
    if matches!(level, 1 | 3) {
        Response::set_header("Pragma", "no-cache");
        Response::set_header("Expires", "-1");
    } else {
        if let Some(t) = ticks("$age").filter(|_| shared || level == 2) { cc.push_str(&format!(", max-age={}", t / 10_000_000)); }
        if let Some(t) = p.f("$expires").utc_ticks() { Response::set_header("Expires", &crate::format::date(t, "R")); }
    }
    Response::set_cache_control(&cc);
    Some(Ok(Value::Null))
}

/// Whether hidden page state must be encrypted, not only signed.
pub fn encrypt_state(vm: &mut Vm) -> bool {
    setting(vm, "system.web/pages", "viewStateEncryptionMode").map(|v| v.eq_ignore_ascii_case("Always")).unwrap_or(false)
}

pub fn custom_errors_off(vm: &mut Vm) -> bool {
    setting(vm, "system.web/customErrors", "mode").as_deref() == Some("Off")
}

pub fn login_url(vm: &mut Vm) -> String {
    let u = setting(vm, "system.web/authentication/forms", "loginUrl").unwrap_or("~/login.aspx".into());
    resolve_url(vm, &u)
}

pub fn default_url(vm: &mut Vm) -> String {
    let u = setting(vm, "system.web/authentication/forms", "defaultUrl").unwrap_or("~/default.aspx".into());
    resolve_url(vm, &u)
}

pub fn connection(vm: &mut Vm, name: &str) -> Option<(String, String)> {
    let c = config(vm);
    let e = c.select("connectionStrings/add").into_iter().find(|e| e.attr("name") == Some(name))?;
    let data = vm.app_root.join("App_Data").to_string_lossy().into_owned() + std::path::MAIN_SEPARATOR_STR;
    Some((e.attr("connectionString")?.replace("|DataDirectory|", &data), e.attr("providerName").unwrap_or("").into()))
}

fn find_section_handler(cfg: &Arc<Xml>, section_name: &str) -> Option<String> {
    let mut cur = cfg.elements().find(|e| e.name == "configSections")?.clone();
    let parts: Vec<&str> = section_name.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    for &grp in &parts[..parts.len() - 1] {
        let next = cur.elements().find(|e| e.name == "sectionGroup" && e.attr("name") == Some(grp))?.clone();
        cur = next;
    }
    let sec = cur.elements().find(|e| e.name == "section" && e.attr("name") == Some(parts[parts.len() - 1]))?;
    sec.attr("type").map(String::from)
}

fn get_config_section(vm: &mut Vm, section_name: &str) -> R<Value> {
    let cfg = config(vm);
    if section_name.eq_ignore_ascii_case("system.web/customErrors") {
        let node = cfg.select(section_name).into_iter().next();
        let attr = |n: &str| node.as_ref().and_then(|x| x.attr(n)).unwrap_or("").to_string();
        let mode = match attr("mode").to_ascii_lowercase().as_str() { "on" => 1, "off" => 2, _ => 0 };
        return Ok(args("System.Web.Configuration.CustomErrorsSection", &[("Mode", Value::Enum("System.Web.Configuration.CustomErrorsMode".into(), mode)), ("DefaultRedirect", Value::str(attr("defaultRedirect")))]));
    }
    if let Some(class) = match section_name.to_ascii_lowercase().as_str() { "system.web/httpruntime" => Some("System.Web.Configuration.HttpRuntimeSection"), "system.web/trace" => Some("System.Web.Configuration.TraceSection"), _ => None } {
        let node = cfg.select(section_name).into_iter().next();
        let get = |n: &str| node.as_ref().and_then(|x| x.attr(n)).map(String::from);
        let flag = |n: &str| Value::Bool(get(n).map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false));
        let num = |n: &str, none: i32| Value::I4(get(n).and_then(|v| v.parse().ok()).unwrap_or(none));
        return Ok(if class.ends_with("TraceSection") { args(class, &[("Enabled", flag("enabled")), ("LocalOnly", Value::Bool(get("localOnly").as_deref() != Some("false"))), ("PageOutput", flag("pageOutput"))]) }
            else { args(class, &[("MaxRequestLength", num("maxRequestLength", 4096)), ("MaxUrlLength", num("maxUrlLength", 260)), ("MaxQueryStringLength", num("maxQueryStringLength", 2048)), ("RequestLengthDiskThreshold", num("requestLengthDiskThreshold", 80)), ("Enable", Value::Bool(get("enable").as_deref() != Some("false")))]) });
    }
    if section_name.eq_ignore_ascii_case("system.web/machineKey") {
        let get = |n: &str, none: &str| Value::str(cfg.select(section_name).first().and_then(|x| x.attr(n)).unwrap_or(none).to_string());
        return Ok(args("System.Web.Configuration.MachineKeySection", &[("ValidationKey", get("validationKey", "AutoGenerate,IsolateApps")), ("DecryptionKey", get("decryptionKey", "AutoGenerate,IsolateApps")), ("Decryption", get("decryption", "Auto")), ("ValidationAlgorithm", get("validation", "HMACSHA256"))]));
    }
    let Some(node) = cfg.select(section_name).into_iter().next() else {
        return Ok(Value::Null);
    };
    if let Some(handler_type) = find_section_handler(&cfg, section_name) {
        let class_name = handler_type.split(',').next().unwrap_or("").trim().to_string();
        let _ = vm.ensure_type(&handler_type);
        if vm.is_type(&class_name, "System.Configuration.ConfigurationSection") { return super::config::section(vm, &class_name, &node); }
        if vm.is_user_type(&class_name) {
            let handler = vm.new_object(&class_name, vec![])?;
            let xml_node = crate::dom::from_xml(&node);
            return vm.call_method(&handler, "Create", vec![Value::Null, Value::Null, xml_node]);
        }
        if class_name.ends_with("NameValueSectionHandler") {
            return Ok(obj::name_values(node.elements().filter(|e| e.name == "add").filter_map(|e| Some((e.attr("key")?.to_string(), e.attr("value")?.to_string())))));
        }
        if class_name.ends_with("DictionarySectionHandler") {
            let m = Value::new_map(true);
            for e in node.elements().filter(|e| e.name == "add") {
                if let (Some(k), Some(v)) = (e.attr("key"), e.attr("value")) {
                    m.map(|d| d.set(Value::str(k), Value::str(v)));
                }
            }
            return Ok(m);
        }
    }
    Ok(crate::dom::from_xml(&node))
}

fn resource_text(vm: &Vm, v: &str) -> Option<String> {
    let (file, key) = match v.split_once(',') {
        Some((class, key)) => (vm.app_root.join("App_GlobalResources").join(format!("{}.resx", class.trim())), key.trim()),
        None => {
            let p = map(vm, &vm.web.path);
            (p.parent()?.join("App_LocalResources").join(format!("{}.resx", p.file_name()?.to_string_lossy())), v)
        }
    };
    let doc = xml::parse(&std::fs::read_to_string(file).ok()?).ok()?;
    let data = doc.elements().find(|e| e.name == "data" && e.attr("name") == Some(key))?.clone();
    let text = data.elements().find(|v| v.name == "value").map(|v| v.value());
    Some(text.unwrap_or_default())
}

/// `<%$ prefix:value %>`
pub fn expression_builder(vm: &mut Vm, e: &str) -> R<String> {
    let (p, v) = e.split_once(':').unwrap_or((e, ""));
    let v = v.trim();
    let found = match p.trim() {
        "AppSettings" => config(vm).select("appSettings/add").iter().find(|a| a.attr("key") == Some(v)).and_then(|a| a.attr("value").map(String::from)),
        "ConnectionStrings" => {
            let (n, part) = v.split_once('.').unwrap_or((v, ""));
            connection(vm, n).map(|c| if part.eq_ignore_ascii_case("ProviderName") { c.1 } else { c.0 })
        }
        "Resources" => resource_text(vm, v),
        _ => return unimplemented("System.Web.Compilation.ExpressionBuilder", p),
    };
    match found {
        Some(t) => Ok(t),
        None => throw("System.Web.HttpParseException", format!("The expression '{}' was not found.", e)),
    }
}

// ---- Authentication ----

/// URL authorization from Web.config: the first matching rule decides.
pub fn authorized(vm: &mut Vm, path: &str) -> bool {
    let c = config(vm);
    let user = vm.web.user.clone();
    let list = |x: &Arc<Xml>, p: &str| x.select(p).first().map(|a| a.elements().cloned().collect::<Vec<_>>()).unwrap_or_default();
    let mut rules: Vec<Arc<Xml>> = Vec::new();
    let here = path.trim_start_matches('/').to_ascii_lowercase();
    for l in c.select("location") {
        let p = l.attr("path").unwrap_or("").to_ascii_lowercase();
        if here == p || here.starts_with(&format!("{}/", p)) {
            rules.extend(list(&l, "system.web/authorization"));
        }
    }
    rules.extend(list(&c, "system.web/authorization"));
    for r in rules {
        let mut hit = r.attr("users").unwrap_or("").split(',').map(|u| u.trim()).any(|u| match u {
            "*" => true,
            "?" => user.is_none(),
            u => !u.is_empty() && user.as_deref().map(|x| x.eq_ignore_ascii_case(u)).unwrap_or(false),
        });
        for role in r.attr("roles").unwrap_or("").split(',').map(|x| x.trim()).filter(|x| !x.is_empty()) {
            hit |= in_role(vm, role).unwrap_or(false);
        }
        if hit {
            return r.name == "allow";
        }
    }
    true
}

pub fn in_role(vm: &mut Vm, role: &str) -> R<bool> {
    let Some(u) = vm.web.user.clone() else { return Ok(false) };
    let p = super::login::provider(vm, "roleManager")?;
    if p.is_null() {
        return Ok(false);
    }
    Ok(vm.call_method(&p, "IsUserInRole", vec![Value::str(u), Value::str(role)])?.as_bool())
}

fn auth_cookie(vm: &mut Vm) -> String {
    setting(vm, "system.web/authentication/forms", "name").unwrap_or(".ASPXAUTH".into())
}

pub fn sign_in(vm: &mut Vm, user: &str, persistent: bool) {
    super::membership::sign_in(vm, user, persistent)
}

pub fn sign_out(vm: &mut Vm) {
    let name = auth_cookie(vm);
    // ASP.NET expires the cookie on 1999-10-12.
    crate::netfx::set_cookie(vm, name, String::new(), 1, Some(630_752_832_000_000_000));
}

/// Writes the redirect and returns the error that ends the request.
pub fn redirect(vm: &mut Vm, url: &str) -> String {
    let u = resolve_url(vm, url);
    if vm.web.async_target.is_some() {
        Response::clear();
        Response::set_content_type("text/plain; charset=utf-8");
        Response::write(format!("{}|pageRedirect||{}|", u.encode_utf16().count(), u));
    } else {
        moved(&u, false);
    }
    ABORT.into()
}

/// A redirect with the short page that ASP.NET sends along.
fn moved(url: &str, permanent: bool) {
    let url: String = url.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
    Response::clear();
    Response::set_status_code(if permanent { 301 } else { 302 });
    Response::set_header("Location", &url);
    Response::set_content_type("text/html; charset=utf-8");
    Response::write(format!("<html><head><title>Object moved</title></head><body>\r\n<h2>Object moved to <a href=\"{}\">here</a>.</h2>\r\n</body></html>\r\n", url.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")));
}

// ---- Intrinsic objects ----

fn with_map(ty: &str, map: Value) -> Value {
    let v = Value::managed(ty);
    v.setf("$map", map);
    v
}

pub fn intrinsic(vm: &mut Vm, name: &str) -> R<Value> {
    Ok(match name {
        "Request" => Value::obj(ObjData::HttpRequestMarker),
        "Response" => Value::obj(ObjData::HttpResponseMarker),
        "Context" => Value::obj(ObjData::HttpContextMarker),
        "Server" => Value::managed("System.Web.HttpServerUtility"),
        "Session" => with_map("System.Web.SessionState.HttpSessionState", vm.web.sessions.get(&vm.web.session_id).cloned().unwrap_or_else(|| Value::new_map(true))),
        "Application" => with_map("System.Web.HttpApplicationState", vm.web.application.clone()),
        "Cache" => with_map("System.Web.Caching.Cache", vm.web.cache.clone()),
        "User" => if vm.web.principal.is_null() { Value::managed("System.Security.Principal.GenericPrincipal") } else { vm.web.principal.clone() },
        "Items" => vm.web.request_items.clone(),
        _ => Value::Null,
    })
}

fn html_encode(s: &str) -> String {
    super::render::eh(s)
}

pub fn url_encode(t: &str) -> String {
    let mut o = String::new();
    for b in t.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'*' | b'(' | b')' => o.push(b as char),
            b' ' => o.push('+'),
            b => o.push_str(&format!("%{:02x}", b)),
        }
    }
    o
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let st = |t: String| Some(Ok(Value::str(t)));
    let nil = || Some(Ok(Value::Null));
    if (class.starts_with("System.Web.Security.") || class == "System.Configuration.Provider.ProviderBase") && a.first().map(|p| p.ftype() == super::membership::SQL).unwrap_or(false) {
        return super::membership::dispatch(vm, name, a);
    }
    if class.starts_with("System.Web.Security.Forms") || class.starts_with("System.Security.Principal.") || class.starts_with("System.Security.Claims.Claims") {
        if let Some(r) = super::membership::forms(vm, class, name, a) { return Some(r); }
    }
    if matches!(class, "System.Configuration.ConfigurationSection" | "System.Configuration.ConfigurationElement" | "System.Configuration.ConfigurationElementCollection") { return super::config::dispatch(vm, name, a); }
    match class {
        "System.Web.HttpContext" | "System.Web.HttpApplication" | "System.Web.HttpContextBase" | "System.Web.HttpContextWrapper" => match name {
            ".ctor" => Some(Ok(if a.first().map(|v| v.is_managed()).unwrap_or(false) { Value::Null } else { Value::managed(class) })),
            "get_Current" => Some(Ok(if vm.thread.background { Value::Null } else { Value::obj(ObjData::HttpContextMarker) })),
            "get_Items" | "get_Session" | "get_Application" | "get_Cache" | "get_Server" | "get_User" | "get_Request" | "get_Response" | "get_Context" => Some(intrinsic(vm, &name[4..])),
            "set_User" => {
                vm.web.principal = arg(1);
                let id = if arg(1).is_null() { Value::Null } else { match vm.call_method(&arg(1), "get_Identity", vec![]) { Ok(i) => i, Err(e) => return Some(Err(e)) } };
                let known = !id.is_null() && vm.call_method(&id, "get_IsAuthenticated", vec![]).map(|v| v.as_bool()).unwrap_or(false);
                vm.web.user = if known { vm.call_method(&id, "get_Name", vec![]).ok().map(|n| n.to_display_string()) } else { None };
                nil()
            }
            "set_SkipAuthorization" => nil(),
            "GetSection" => Some(get_config_section(vm, &s(1))),
            "get_Trace" => Some(Ok(Value::managed("System.Web.TraceContext"))),
            "set_Handler" | "RemapHandler" => { vm.web.handler = arg(1); nil() }
            "get_IsDebuggingEnabled" => Some(Ok(Value::Bool(debugging(vm)))),
            "get_IsCustomErrorEnabled" | "get_SkipAuthorization" => Some(Ok(Value::Bool(false))),
            "get_Timestamp" => Some(Ok(Value::date_k(crate::datetime::now_local_ticks(), 2))),
            "get_Handler" | "get_CurrentHandler" => Some(Ok(vm.web.page.clone())),
            "get_Error" => Some(Ok(vm.web.last_error.clone())),
            "get_AllErrors" => Some(Ok(if vm.web.last_error.is_null() { Value::Null } else { Value::array("System.Exception", vec![vm.web.last_error.clone()]) })),
            "ClearError" => { vm.web.last_error = Value::Null; nil() }
            "RewritePath" => {
                let (raw_path, qs) = if a.len() >= 4 {
                    (s(1), s(3))
                } else {
                    let full = s(1);
                    match full.split_once('?') {
                        Some((p, q)) => (p.to_string(), q.to_string()),
                        None => (full, String::new()),
                    }
                };
                let p = resolve_url(vm, raw_path.split('?').next().unwrap_or(&raw_path));
                vm.web.path = p.clone();
                vm.web.exec_path = p.clone();
                // Request.Url follows the new path, only RawUrl keeps what the browser asked for.
                let query = if qs.is_empty() { Request::raw_url().split_once('?').map(|x| x.1.to_string()).unwrap_or_default() } else { qs.trim_start_matches('?').to_string() };
                vm.web.rewritten = if query.is_empty() { p } else { format!("{}?{}", p, query) };
                if !qs.is_empty() {
                    let parsed = rusthttp::utility::parse_urlencoded(qs.trim_start_matches('?'));
                    vm.web.query = obj::name_values(parsed.iter().map(|(k, v)| (k.to_string(), v.to_string())));
                }
                nil()
            }
            "get_ApplicationInstance" => Some(Ok(vm.web.global.clone())),
            "AddOnRequestCompleted" | "DisposeOnPipelineCompleted" => Some(Ok(Value::managed("System.Web.ISubscriptionToken"))),
            "CompleteRequest" => Some(Err(ABORT.into())),
            n if n.starts_with("AddOn") && n.ends_with("Async") => nil(),
            n if n.starts_with("add_") => {
                let ev = &n[4..];
                if !vm.web.global.is_null() && a.len() > 1 {
                    super::tree::add_handler(&vm.web.global.clone(), ev, a[1].clone());
                }
                nil()
            }
            n if n.starts_with("remove_") => nil(),
            _ => None,
        },
        "System.Web.HttpRequest" | "System.Web.HttpRequestBase" | "System.Web.HttpRequestWrapper" => request(vm, name, a),
        "System.Web.HttpResponse" | "System.Web.HttpResponseBase" | "System.Web.HttpResponseWrapper" => match name {
            "Redirect" => {
                let e = redirect(vm, &s(1));
                if a.get(2).map(|v| !v.as_bool()).unwrap_or(false) { nil() } else { Some(Err(e)) }
            }
            "RedirectPermanent" => { let u = resolve_url(vm, &s(1)); moved(&u, true); Some(Err(ABORT.into())) }
            "End" => Some(Err(ABORT.into())),
            "Clear" | "ClearContent" => { Response::clear(); nil() }
            "Write" => match vm.to_s(&a[1]) { Ok(t) => { Response::write(t); nil() } Err(e) => Some(Err(e)) },
            "BinaryWrite" => { vm.web.raw_output = true; let b: Vec<u8> = a[1].items().iter().map(|v| v.as_i32() as u8).collect(); Response::write_bytes(&b); nil() }
            "ClearHeaders" | "Flush" | "set_Buffer" | "set_BufferOutput" | "set_Charset" | "set_ContentEncoding" | "set_Expires" | "set_CacheControl" | "set_StatusDescription" | "set_SuppressFormsAuthenticationRedirect" => nil(),
            "get_Buffer" | "get_BufferOutput" | "get_IsClientConnected" => Some(Ok(Value::Bool(true))),
            // "404 Not Found"
            "set_Status" => { Response::set_status_code(s(1).split_whitespace().next().and_then(|c| c.parse().ok()).unwrap_or(200)); nil() }
            "set_StatusCode" => { Response::set_status_code(a.get(1).map(|v| v.as_i32() as u16).unwrap_or(200)); nil() }
            "set_ContentType" => { Response::set_content_type(&s(1)); nil() }
            "AddHeader" | "AppendHeader" => { Response::set_header(&s(1), &s(2)); nil() }
            "get_Cache" => Some(Ok(Value::obj(ObjData::HttpCacheMarker))),
            _ => None,
        },
        "System.Web.Configuration.CustomErrorsSection" | "System.Web.Configuration.MachineKeySection" | "System.Web.Configuration.HttpRuntimeSection" | "System.Web.Configuration.TraceSection" => name.strip_prefix("get_").map(|p| Ok(a[0].get(p))),
        "System.Web.HttpBrowserCapabilities" | "System.Web.Configuration.HttpCapabilitiesBase" | "System.Web.HttpBrowserCapabilitiesBase" | "System.Web.HttpBrowserCapabilitiesWrapper" => browser(name, a),
        "System.Web.Configuration.BrowserCapabilitiesFactory" | "System.Web.Configuration.BrowserCapabilitiesFactoryBase" => match name {
            ".ctor" => Some(Ok(Value::managed(class))),
            "ConfigureBrowserCapabilities" => {
                let ua = obj::nv_get(&arg(1), "User-Agent").unwrap_or_default();
                let caps = arg(2);
                caps.setf("$ua", Value::str(ua.as_str()));
                let table = caps.get("Capabilities");
                for (k, p) in [("browser", "get_Browser"), ("type", "get_Type"), ("version", "get_Version"), ("majorversion", "get_MajorVersion"), ("minorversion", "get_MinorVersion"), ("platform", "get_Platform"), ("crawler", "get_Crawler"), ("isMobileDevice", "get_IsMobileDevice"), ("cookies", "get_Cookies"), ("javascript", "get_JavaScript")] {
                    if let Some(Ok(v)) = browser(p, &[caps.clone()]) { let t = v.to_display_string(); let t = if matches!(v, Value::Bool(_)) { t.to_lowercase() } else { t }; table.map(|m| m.set(Value::str(k), Value::str(t))); }
                }
                table.map(|m| m.set(Value::str(""), Value::str(ua)));
                nil()
            }
            _ => nil(),
        },
        // Page tracing is not collected.
        "System.Web.TraceContext" | "System.Web.TraceContextBase" | "System.Web.TraceContextWrapper" => match name { "get_IsEnabled" => Some(Ok(Value::Bool(false))), "get_TraceMode" => Some(Ok(Value::I4(0))), ".ctor" => Some(Ok(Value::managed(class))), _ => nil() },
        "System.Web.HttpCachePolicy" | "System.Web.HttpCachePolicyBase" | "System.Web.HttpCachePolicyWrapper" => cache_policy(vm, name, a),
        "System.Web.HttpServerUtility" | "System.Web.HttpServerUtilityBase" | "System.Web.HttpServerUtilityWrapper" | "System.Web.HttpUtility" => {
            let k = (class != "System.Web.HttpUtility") as usize;
            match name {
                "HtmlEncode" => st(html_encode(&s(k))),
                "HtmlAttributeEncode" => st(super::render::ea(&s(k))),
                "HtmlDecode" => st(xml::unescape(&s(k))),
                "UrlEncode" => st(url_encode(&s(k))),
                // Base64 for URLs; the last character counts the padding.
                "UrlTokenEncode" => {
                    use base64::Engine as _;
                    let b = crate::io::bytes(&arg(a.len() - 1));
                    if b.is_empty() { return st(String::new()); }
                    let t = base64::engine::general_purpose::STANDARD.encode(b);
                    let core = t.trim_end_matches('=');
                    st(format!("{}{}", core.replace('+', "-").replace('/', "_"), t.len() - core.len()))
                }
                "UrlTokenDecode" => {
                    use base64::Engine as _;
                    let t = s(a.len() - 1);
                    if t.is_empty() { return Some(Ok(crate::io::array(&[]))); }
                    let pad = t.chars().last().and_then(|c| c.to_digit(10)).filter(|p| *p < 3);
                    let Some(pad) = pad else { return nil() };
                    let body = t[..t.len() - 1].replace('-', "+").replace('_', "/") + &"=".repeat(pad as usize);
                    Some(Ok(base64::engine::general_purpose::STANDARD.decode(body).map(|b| crate::io::array(&b)).unwrap_or(Value::Null)))
                }
                "UrlPathEncode" => st(s(k).replace(' ', "%20")),
                "UrlDecode" => st(rusthttp::utility::url_decode(&s(k))),
                "JavaScriptStringEncode" => { let t = super::script::js(&s(k)); st(if a.get(k + 1).map(|v| v.as_bool()).unwrap_or(false) { format!("\"{}\"", t) } else { t }) }
                "ParseQueryString" => { let t = s(k); let q = rusthttp::utility::parse_urlencoded(t.trim_start_matches('?')); Some(Ok(obj::name_values(q.iter().map(|(a, b)| (a.to_string(), b.to_string()))))) }
                "MapPath" => st(map_path(vm, &s(1))),
                "Transfer" => Some(super::page::transfer(vm, &s(1))),
                "GetLastError" => Some(Ok(vm.web.last_error.clone())),
                "ClearError" => { vm.web.last_error = Value::Null; nil() }
                "get_MachineName" => Some(vm.external("System.Environment", "get_MachineName", vec![], None).map(|v| v.unwrap_or(Value::Null))),
                "get_ScriptTimeout" => Some(Ok(Value::I4(110))),
                "set_ScriptTimeout" => nil(),
                _ => None,
            }
        }
        "System.Web.SessionState.HttpSessionState" | "System.Web.HttpApplicationState" | "System.Web.Caching.Cache" => state_store(vm, class, name, a),
        "System.Security.Principal.IPrincipal" | "System.Security.Principal.GenericPrincipal" => match name {
            "get_Identity" => Some(Ok(Value::managed("System.Security.Principal.GenericIdentity"))),
            "IsInRole" => Some(in_role(vm, &s(1)).map(Value::Bool)),
            _ => None,
        },
        "System.Security.Principal.IIdentity" | "System.Security.Principal.GenericIdentity" | "System.Web.Security.FormsIdentity" => match name {
            "get_Name" => st(vm.web.user.clone().unwrap_or_default()),
            "get_IsAuthenticated" => Some(Ok(Value::Bool(vm.web.user.is_some()))),
            "get_AuthenticationType" => st(if vm.web.user.is_some() { "Forms".into() } else { String::new() }),
            _ => None,
        },
        "System.Configuration.ConfigurationManager" | "System.Web.Configuration.WebConfigurationManager" => match name {
            "get_AppSettings" => Some(Ok(obj::name_values(config(vm).select("appSettings/add").iter().filter_map(|e| Some((e.attr("key")?.to_string(), e.attr("value")?.to_string())))))),
            "get_ConnectionStrings" => {
                let names: Vec<String> = config(vm).select("connectionStrings/add").iter().filter_map(|e| e.attr("name").map(String::from)).collect();
                let list = names.iter().filter_map(|n| connection(vm, n).map(|(cs, p)| args("System.Configuration.ConnectionStringSettings", &[("ConnectionString", Value::str(cs)), ("ProviderName", Value::str(p)), ("Name", Value::str(n.as_str()))]))).collect();
                let c = Value::managed("System.Configuration.ConnectionStringSettingsCollection");
                c.setf("$items", Value::list(list));
                Some(Ok(c))
            }
            "GetSection" | "GetWebApplicationSection" => Some(get_config_section(vm, &s(0))),
            _ => None,
        },
        "System.Configuration.ConnectionStringSettingsCollection" if name == "get_Item" && matches!(a[1], Value::I4(_)) => Some(Ok(a[0].f("$items").items().get(a[1].as_i32() as usize).cloned().unwrap_or(Value::Null))),
        "System.Configuration.ConnectionStringSettingsCollection" if name == "get_Item" => Some(Ok(match connection(vm, &s(1)) {
            Some((cs, p)) => args("System.Configuration.ConnectionStringSettings", &[("ConnectionString", Value::str(cs)), ("ProviderName", Value::str(p)), ("Name", arg(1))]),
            None => Value::Null,
        })),
        "System.Configuration.ConnectionStringSettings" => name.strip_prefix("get_").map(|p| Ok(a[0].get(p))),
        "System.Web.Hosting.HostingEnvironment" => match name {
            "MapPath" => st(map_path(vm, &s(0))),
            "get_ApplicationPhysicalPath" => st(map_path(vm, "~/")),
            "get_ApplicationVirtualPath" => st("/".into()),
            "get_IsHosted" => Some(Ok(Value::Bool(true))),
            "get_SiteName" => st("DnnClassic".into()),
            _ => None,
        },
        "System.Web.Security.FormsAuthentication" => match name {
            "get_FormsCookieName" => st(auth_cookie(vm)),
            "get_FormsCookiePath" => st("/".into()),
            "get_CookieDomain" => st(String::new()),
            "get_RequireSSL" => Some(Ok(Value::Bool(false))),
            "get_LoginUrl" => st(login_url(vm)),
            "get_DefaultUrl" => st(default_url(vm)),
            _ => None,
        },
        "System.Web.Security.MachineKey" => {
            let purpose = a.get(1).map(|p| p.items().iter().map(|x| x.to_display_string()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
            let data = crate::io::bytes(&arg(0));
            match name {
                "Protect" => Some(state::protect(&data, &purpose).map(|b| crate::io::array(&b))),
                "Unprotect" => Some(match state::unprotect(&data, &purpose) { Some(b) => Ok(crate::io::array(&b)), None => throw("System.Security.Cryptography.CryptographicException", "Error occurred during a cryptographic operation.") }),
                _ => None,
            }
        }
        "System.Web.HttpRuntime" => match name {
            "set_WebObjectActivator" => { vm.statics.insert(("System.Web.HttpRuntime".into(), "WebObjectActivator".into()), arg(0)); nil() }
            "get_WebObjectActivator" => Some(Ok(vm.statics.get(&("System.Web.HttpRuntime".into(), "WebObjectActivator".into())).cloned().unwrap_or(Value::Null))),
            "get_AppDomainAppPath" => st(map_path(vm, "~/")),
            "get_AppDomainAppVirtualPath" => st("/".into()),
            "get_BinDirectory" => st(map(vm, "~/bin").to_string_lossy().into_owned()),
            "get_Cache" => Some(intrinsic(vm, "Cache")),
            "get_UsingIntegratedPipeline" => Some(Ok(Value::Bool(true))),
            "get_IISVersion" => Some(Ok(Value::managed("System.Version").with("Major", Value::I4(10)).with("Minor", Value::I4(0)))),
            "get_TargetFramework" => Some(Ok(Value::managed("System.Version").with("Major", Value::I4(4)).with("Minor", Value::I4(7)))),
            "UnloadAppDomain" => nil(),
            _ => None,
        },
        "System.Web.Compilation.BuildManager" => match name {
            "CreateInstanceFromVirtualPath" if s(0).to_lowercase().ends_with(".cshtml") => Some(super::razor::compiled_type(vm, &s(0)).and_then(|t| vm.activate(&t.to_display_string()))),
            "GetObjectFactory" if s(0).to_lowercase().ends_with(".cshtml") => {
                let p = s(0);
                if !map(vm, &p).is_file() { return nil(); }
                let f = Value::managed("System.Web.Util.IWebObjectFactory");
                f.setf("$path", Value::str(p));
                Some(Ok(f))
            }
            "GetCompiledType" => { let p = s(0); if p.to_lowercase().ends_with(".cshtml") { Some(super::razor::compiled_type(vm, &p)) } else { None } }
            "GetType" => {
                let raw = s(0);
                let tname = raw.split(',').next().unwrap_or("").trim().to_string();
                let _ = vm.ensure_type(&raw);
                if vm.is_user_type(&tname) || super::types::get(&tname).is_some() || crate::netfx::is_known_type(&tname) {
                    Some(Ok(Value::str(tname)))
                } else if a.get(1).map(|v| v.as_bool()).unwrap_or(false) {
                    Some(throw("System.Web.HttpException", format!("Could not load type '{}'.", raw)))
                } else {
                    Some(Ok(Value::Null))
                }
            }
            "GetReferencedAssemblies" => {
                vm.ensure_bin_assemblies();
                let items: Vec<Value> = vm
                    .assemblies
                    .iter()
                    .enumerate()
                    .map(|(i, asm)| Value::managed("System.Reflection.Assembly").with("$asmId", Value::I4(i as i32)).with("$name", Value::str(asm.name.clone())))
                    .collect();
                Some(Ok(Value::list(items)))
            }
            _ => None,
        },
        "System.Web.VirtualPathUtility" => match name {
            "ToAbsolute" => st(resolve_url(vm, &s(0).replace('\\', "/"))),
            "GetFileName" => st(s(0).rsplit('/').next().unwrap_or("").into()),
            "GetDirectory" => { let p = s(0); let p = p.trim_end_matches('/'); st(p.rsplit_once('/').map(|x| format!("{}/", x.0)).unwrap_or_default()) }
            "ToAppRelative" => { let p = s(0); st(if p.starts_with('~') { p } else { format!("~/{}", p.trim_start_matches('/')) }) }
            "Combine" => { let (b, r) = (s(0), s(1)); st(if r.starts_with(['/', '~']) { r } else { format!("{}/{}", b.rsplit_once('/').map(|x| x.0).unwrap_or(""), r) }) }
            "IsAbsolute" => Some(Ok(Value::Bool(s(0).starts_with('/')))),
            "IsAppRelative" => Some(Ok(Value::Bool(s(0).starts_with('~')))),
            "AppendTrailingSlash" => { let p = s(0); st(if p.is_empty() || p.ends_with('/') { p } else { p + "/" }) }
            "RemoveTrailingSlash" => { let p = s(0); st(if p.len() > 1 { p.trim_end_matches('/').to_string() } else { p }) }
            "GetExtension" => st(s(0).rfind('.').map(|i| s(0)[i..].to_string()).unwrap_or_default()),
            _ => None,
        },
        "System.Web.HttpPostedFile" => match name {
            "get_FileName" | "get_ContentType" | "get_ContentLength" => Some(Ok(a[0].get(&name[4..]))),
            "SaveAs" => {
                let b: Vec<u8> = a[0].f("$bytes").items().iter().map(|v| v.as_i32() as u8).collect();
                Some(std::fs::write(crate::netfx::host_path(&s(1)), b).map(|_| Value::Null).map_err(|e| format!("{}System.IO.IOException|{}", crate::vm::EX, e)))
            }
            _ => None,
        },
        "System.Web.HttpFileCollection" => match name {
            "get_Count" => Some(Ok(Value::I4(Request::files().len() as i32))),
            "get_Item" => { let l = files(None); Some(Ok(match &a[1] { Value::I4(i) => l.get(*i as usize).cloned(), k => l.into_iter().find(|f| f.f("$field").equals(k)) }.unwrap_or(Value::Null))) }
            "get_AllKeys" => Some(Ok(Value::array("System.String", files(None).iter().map(|f| f.f("$field")).collect()))),
            _ => None,
        },
        "System.Collections.Specialized.NameObjectCollectionBase" if a.first().map(|v| v.ftype() == "System.Web.HttpFileCollection").unwrap_or(false) => dispatch(vm, "System.Web.HttpFileCollection", name, a),
        "System.Drawing.Color" | "System.Drawing.ColorTranslator" => color(name, a),
        "System.Web.HttpCookieCollection" if name == "get_Count" => Some(Ok(Value::I4(Request::header("Cookie").map(|c| c.split(';').count()).unwrap_or(0) as i32))),
        "System.Web.HttpCookie" => cookie(vm, name, a),
        c if c.starts_with("System.Net.Mail.") => match name {
            "get_Item" | "get_Count" => Some(Ok(if name == "get_Count" { Value::I4(a[0].items().len() as i32) } else { a[0].items().get(a[1].as_i32() as usize).cloned().unwrap_or(Value::Null) })),
            ".ctor" => Some(Ok(Value::managed(class))),
            n => { if let Some(p) = n.strip_prefix("get_") { Some(Ok(a[0].get(p))) } else if let Some(p) = n.strip_prefix("set_") { a[0].set(p, arg(1)); nil() } else { None } }
        },
        _ => None,
    }
}

/// Request.Browser, derived from the user agent.
fn browser(name: &str, a: &[Value]) -> Option<R<Value>> {
    // Capabilities made by BrowserCapabilitiesFactory describe the user agent that it was given.
    let given = a.first().map(|c| c.f("$ua")).unwrap_or(Value::Null);
    let ua = if given.is_null() { Request::user_agent() } else { given.to_display_string() };
    match name {
        ".ctor" => return Some(Ok(Value::managed("System.Web.HttpBrowserCapabilities"))),
        "get_Capabilities" => return Some(Ok(a[0].get("Capabilities"))),
        "set_Capabilities" => { a[0].set("Capabilities", a[1].clone()); return Some(Ok(Value::Null)); }
        "get_Browsers" | "AddBrowser" => return Some(Ok(Value::list(vec![]))),
        _ => {}
    }
    let low = ua.to_ascii_lowercase();
    let has = |t: &str| low.contains(t);
    let (id, mark) = if has("edg/") { ("Edge", "edg/") } else if has("firefox/") { ("Firefox", "firefox/") } else if has("chrome/") { ("Chrome", "chrome/") } else if has("version/") && has("safari/") { ("Safari", "version/") } else if has("trident/") { ("InternetExplorer", "rv:") } else { ("Unknown", "\0") };
    let ver: String = low.split(mark).nth(1).unwrap_or("0.0").chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut part = ver.split('.').map(|p| p.parse::<i32>().unwrap_or(0));
    let (major, minor) = (part.next().unwrap_or(0), part.next().unwrap_or(0));
    let crawler = ["bot", "crawl", "spider", "slurp"].iter().any(|t| has(t));
    let mobile = has("mobi") || has("android") || has("iphone");
    // An unknown client gets no script features, as in the framework's own browser definitions.
    let script = id != "Unknown";
    let yes = |b: bool| Some(Ok(Value::Bool(b)));
    let st = |t: String| Some(Ok(Value::str(t)));
    match name {
        "get_Browser" | "get_Id" => st(id.into()),
        "get_Type" => st(format!("{}{}", id, major)),
        "get_Version" => st(format!("{}.{}", major, minor)),
        "get_MajorVersion" => Some(Ok(Value::I4(major))),
        "get_MinorVersion" => Some(Ok(Value::R8(minor as f64))),
        "get_Platform" => st(if has("windows") { "WinNT" } else if has("mac os") { "MacOS" } else if has("linux") || has("android") { "Linux" } else { "Unknown" }.into()),
        "get_ScreenPixelsWidth" => Some(Ok(Value::I4(640))),
        "get_ScreenPixelsHeight" => Some(Ok(Value::I4(480))),
        "get_Crawler" => yes(crawler),
        "get_IsMobileDevice" => yes(mobile),
        "get_Cookies" | "get_Frames" | "get_Tables" => yes(true),
        "get_SupportsCallback" | "get_SupportsXmlHttp" | "get_JavaScript" | "get_SupportsCss" => yes(script),
        "get_EcmaScriptVersion" | "get_W3CDomVersion" => { let v = Value::managed("System.Version"); for (k, n) in [("Major", if !script { 0 } else if name == "get_W3CDomVersion" { 1 } else { 3 }), ("Minor", 0), ("Build", -1), ("Revision", -1)] { v.set(k, Value::I4(n)); } Some(Ok(v)) }
        "get_Item" => match a.get(1)?.to_display_string().to_ascii_lowercase().as_str() {
            "browser" => st(id.into()),
            "version" => st(format!("{}.{}", major, minor)),
            "type" => st(format!("{}{}", id, major)),
            "ismobiledevice" => st(mobile.to_string()),
            "crawler" => st(crawler.to_string()),
            "" => st(ua),
            _ => Some(Ok(Value::Null)),
        },
        _ => None,
    }
}

fn cookie(vm: &mut Vm, name: &str, a: &[Value]) -> Option<R<Value>> {
    if name == ".ctor" && a.len() == 2 {
        let (http_only, secure) = (flag(vm, "system.web/httpCookies", "httpOnlyCookies"), flag(vm, "system.web/httpCookies", "requireSSL"));
        return Some(Ok(Value::cookie(a[1].to_display_string(), String::new(), http_only, secure, -1, None)));
    }
    let Some(Value::Obj(o)) = a.first() else { return None };
    match (&mut *o.lock().unwrap(), name) {
        (ObjData::HttpCookie { name, .. }, "get_Name") => Some(Ok(Value::str(name.as_str()))),
        (ObjData::HttpCookie { value, .. }, "set_Value") => { **value = a[1].to_display_string(); Some(Ok(Value::Null)) }
        _ => None,
    }
}

/// Session, Application and Cache share one dictionary shape; Cache entries also expire.
fn state_store(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    let m = a[0].clone();
    let cache = class.ends_with(".Cache");
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let index = |v: &Value| match v { Value::I4(i) => m.map(|m| m.pairs().get(*i as usize).map(|p| p.0.clone())).flatten().unwrap_or(Value::Null), v => v.clone() };
    let now = crate::datetime::now_utc_ticks();
    let inner = |v: Value| if v.ftype() == "$entry" { v.get("Value") } else { v };
    Some(Ok(match name {
        "get_Item" | "Get" => {
            let k = index(&a[1]);
            let v = m.map(|m| m.get(&k)).flatten().unwrap_or(Value::Null);
            if cache && v.ftype() == "$entry" && v.get("Expires").as_i64() < now {
                m.map(|m| m.remove(&k));
                return Some(Ok(Value::Null));
            }
            inner(v)
        }
        "set_Item" | "Set" | "Add" | "Insert" => {
            let mut v = arg(2);
            if cache {
                let abs = a.get(4).and_then(|x| x.utc_ticks()).unwrap_or(i64::MAX);
                let slide = a.get(5).and_then(|x| x.ticks()).unwrap_or(0);
                v = args("$entry", &[("Value", v), ("Expires", Value::I8(if slide > 0 { now + slide } else { abs }))]);
                if name == "Add" {
                    if let Some(old) = m.map(|m| m.get(&a[1])).flatten() { return Some(Ok(inner(old))); }
                }
            }
            m.map(|m| m.set(arg(1), v));
            Value::Null
        }
        "Remove" => m.map(|m| m.remove(&a[1])).flatten().map(inner).unwrap_or(Value::Null),
        "RemoveAt" => { let k = index(&a[1]); m.map(|m| m.remove(&k)); Value::Null }
        "Clear" | "RemoveAll" => { m.map(|m| m.clear()); Value::Null }
        "Abandon" => { let id = vm.web.session_id.clone(); m.map(|m| m.clear()); vm.web.sessions.remove(&id); Value::Null }
        "get_Count" => Value::I4(m.map(|m| m.len()).unwrap_or(0) as i32),
        "get_SessionID" => Value::str(vm.web.session_id.clone()),
        "get_IsNewSession" => Value::Bool(Request::cookie("ASP.NET_SessionId").as_deref() != Some(&vm.web.session_id)),
        "get_Timeout" => Value::I4(20),
        "get_Keys" | "get_AllKeys" => Value::list(m.map(|m| m.pairs().into_iter().map(|p| p.0).collect())?),
        // The cache lists entries, session and application state list names.
        "GetEnumerator" if cache => Value::obj(ObjData::Enumerator { items: m.map(|m| m.pairs().into_iter().filter(|p| p.1.ftype() != "$entry" || p.1.get("Expires").as_i64() >= now).map(|p| args("System.Collections.DictionaryEntry", &[("Key", p.0), ("Value", inner(p.1))])).collect())?, index: -1 }),
        "GetEnumerator" => Value::obj(ObjData::Enumerator { items: m.map(|m| m.pairs().into_iter().map(|p| p.0).collect())?, index: -1 }),
        "Lock" | "UnLock" | "set_Timeout" => Value::Null,
        _ => return None,
    }))
}

/// Posted files as HttpPostedFile objects.
pub fn files(field: Option<&str>) -> Vec<Value> {
    Request::files()
        .iter()
        .filter(|f| field.map(|n| n == f.field_name).unwrap_or(true) && !f.file_name.is_empty())
        .map(|f| {
            let v = args("System.Web.HttpPostedFile", &[("FileName", Value::str(f.file_name.as_str())), ("ContentType", Value::str(f.content_type.as_str())), ("ContentLength", Value::I4(f.data.len() as i32))]);
            v.setf("$bytes", Value::array("System.Byte", f.data.iter().map(|b| Value::I4(*b as i32)).collect()));
            v.setf("$field", Value::str(f.field_name.as_str()));
            v
        })
        .collect()
}

fn request(vm: &mut Vm, name: &str, a: &[Value]) -> Option<R<Value>> {
    let st = |t: String| Some(Ok(Value::str(t)));
    match name {
        "get_QueryString" => Some(Ok(vm.web.query.clone())),
        "get_Form" => Some(Ok(vm.web.form.clone())),
        "get_ServerVariables" => {
            let host = Request::header("Host").unwrap_or_else(|| "localhost".into());
            let (sname, sport) = host.split_once(':').unwrap_or((&host, "80"));
            let sv = obj::name_values([
                ("HTTP_HOST".into(), host.clone()),
                ("SERVER_NAME".into(), sname.into()),
                ("SERVER_PORT".into(), sport.into()),
                ("REQUEST_METHOD".into(), Request::http_method()),
                ("SCRIPT_NAME".into(), vm.web.path.clone()),
                ("URL".into(), vm.web.path.clone()),
                ("PATH_INFO".into(), String::new()),
                ("REMOTE_ADDR".into(), Request::user_host_address()),
                ("HTTPS".into(), "off".into()),
                ("HTTP_USER_AGENT".into(), Request::user_agent()),
                ("APPL_PHYSICAL_PATH".into(), map(vm, "~/").to_string_lossy().into_owned()),
                ("APPL_MD_PATH".into(), "/LM/W3SVC/1/ROOT".into()),
                ("INSTANCE_ID".into(), "1".into()),
                ("INSTANCE_META_PATH".into(), "/LM/W3SVC/1".into()),
                ("LOCAL_ADDR".into(), "127.0.0.1".into()),
                ("SERVER_PROTOCOL".into(), "HTTP/1.1".into()),
                ("SERVER_SOFTWARE".into(), "Microsoft-IIS/10.0".into()),
            ]);
            Some(Ok(sv))
        }
        "get_Params" => {
            let v = obj::name_values([]);
            for src in [vm.web.query.clone(), vm.web.form.clone()] {
                for (k, l) in src.map(|m| m.pairs()).unwrap_or_default() {
                    for x in l.items() { obj::nv_add(&v, &k.to_display_string(), &x.to_display_string()); }
                }
            }
            Some(Ok(v))
        }
        "get_Item" => {
            let k = a[1].to_display_string();
            let v = obj::nv_get(&vm.web.query, &k).or_else(|| obj::nv_get(&vm.web.form, &k)).or_else(|| Request::cookie(&k));
            Some(Ok(v.map(Value::str).unwrap_or(Value::Null)))
        }
        "get_Path" | "get_FilePath" => st(vm.web.path.clone()),
        "get_CurrentExecutionFilePath" => st(vm.web.exec_path.clone()),
        "get_AppRelativeCurrentExecutionFilePath" => st(format!("~{}", vm.web.exec_path)),
        "get_ApplicationPath" => st("/".into()),
        "get_PhysicalApplicationPath" => st(map_path(vm, "~/")),
        "get_PhysicalPath" => st(map(vm, &vm.web.path.clone()).to_string_lossy().into_owned()),
        "get_PathInfo" => st(String::new()),
        "get_RawUrl" => st(Request::raw_url()),
        "get_RequestType" | "get_HttpMethod" => st(Request::http_method()),
        "get_ContentType" => st(Request::content_type()),
        "get_ContentLength" => Some(Ok(Value::I4(Request::body_bytes().len() as i32))),
        "get_UserAgent" => st(Request::user_agent()),
        "get_UserLanguages" => Some(Ok(match Request::header("Accept-Language") {
            Some(l) => Value::array("System.String", l.split(',').map(|x| Value::str(x.trim())).collect()),
            None => Value::Null,
        })),
        "get_RequestContext" => {
            let k = Value::str("$requestContext");
            let kept = vm.web.request_items.map(|m| m.get(&k)).flatten();
            Some(Ok(kept.unwrap_or_else(|| {
                let c = args("System.Web.Routing.RequestContext", &[("HttpContext", Value::obj(ObjData::HttpContextMarker)), ("RouteData", Value::managed("System.Web.Routing.RouteData"))]);
                vm.web.request_items.map(|m| m.set(k, c.clone()));
                c
            })))
        }
        // The body has always been read completely. 1 is Classic: readers take InputStream.
        "get_ReadEntityBodyMode" => Some(Ok(Value::Enum("System.Web.ReadEntityBodyMode".into(), 1))),
        "get_InputStream" | "GetBufferedInputStream" | "GetBufferlessInputStream" => {
            let k = Value::str("$inputStream");
            if let Some(s) = vm.web.request_items.map(|m| m.get(&k)).flatten() { return Some(Ok(s)); }
            let bytes = Value::array("System.Byte", Request::body_bytes().iter().map(|b| Value::I4(*b as i32)).collect());
            Some(vm.external("System.IO.MemoryStream", ".ctor", vec![Value::Null, bytes], None).map(|v| { let s = v.unwrap_or(Value::Null); vm.web.request_items.map(|m| m.set(k, s.clone())); s }))
        }
        "get_Browser" => Some(Ok(Value::managed("System.Web.HttpBrowserCapabilities"))),
        "get_UserHostAddress" | "get_UserHostName" => st(Request::user_host_address()),
        "get_IsAuthenticated" => Some(Ok(Value::Bool(vm.web.user.is_some()))),
        "get_IsLocal" => Some(Ok(Value::Bool(true))),
        "get_IsSecureConnection" => Some(Ok(Value::Bool(false))),
        "get_Url" => {
            let host = Request::header("Host").unwrap_or_else(|| "localhost".into());
            let local = if vm.web.rewritten.is_empty() { Request::raw_url() } else { vm.web.rewritten.clone() };
            Some(Ok(Value::obj(ObjData::Uri(format!("http://{}{}", host, local)))))
        }
        // One collection for the whole request: modules add headers for the code after them.
        "get_Headers" => {
            let k = Value::str("$headers");
            let kept = vm.web.request_items.map(|m| m.get(&k)).flatten();
            Some(Ok(kept.unwrap_or_else(|| {
                let h = obj::name_values(ambient::with(|c| c.request.headers().iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>()));
                vm.web.request_items.map(|m| m.set(k, h.clone()));
                h
            })))
        }
        "get_Cookies" => Some(Ok(Value::obj(ObjData::HttpCookieCollectionMarker { is_response: false }))),
        "get_UrlReferrer" => Some(Ok(Request::header("Referer").map(|u| Value::obj(ObjData::Uri(u))).unwrap_or(Value::Null))),
        "get_Files" => Some(Ok(Value::managed("System.Web.HttpFileCollection"))),
        "MapPath" => st(map_path(vm, &a[1].to_display_string())),
        "ValidateInput" => Some(Ok(Value::Null)),
        _ => None,
    }
}

fn color(name: &str, a: &[Value]) -> Option<R<Value>> {
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    Some(Ok(match name {
        "FromName" | "FromHtml" | "ToHtml" => Value::str(s(0)),
        "FromArgb" => {
            let n: Vec<i32> = a.iter().map(|v| v.as_i32()).collect();
            let c = &n[n.len().saturating_sub(3)..];
            Value::Str(if c.len() == 3 { format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]).into() } else { format!("#{:06X}", n[0] & 0xFF_FFFF).into() })
        }
        "op_Equality" | "Equals" => Value::Bool(s(0).eq_ignore_ascii_case(&s(1))),
        "op_Inequality" => Value::Bool(!s(0).eq_ignore_ascii_case(&s(1))),
        "get_IsEmpty" => Value::Bool(s(0).is_empty()),
        "get_Name" | "ToString" => Value::str(s(0)),
        _ if a.is_empty() => Value::str(name.strip_prefix("get_")?),
        _ => return None,
    }))
}
