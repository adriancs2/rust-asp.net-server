//! HttpContext, Request, Response, Session, Application, Cache, Server, configuration and forms authentication.
use std::path::PathBuf;
use std::sync::Arc;

use rusthttp::{HttpCookie, Request, Response, SameSite};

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
    p
}

pub fn map_path(vm: &Vm, url: &str) -> String {
    if url.starts_with('~') || url.starts_with('/') {
        return map(vm, url).to_string_lossy().into_owned();
    }
    let dir = vm.web.exec_path.rsplit_once('/').map(|x| x.0).unwrap_or("");
    map(vm, &format!("{}/{}", dir, url)).to_string_lossy().into_owned()
}

/// `~/x` -> `/x`
pub fn resolve_url(_vm: &Vm, url: &str) -> String {
    match url.strip_prefix('~') {
        Some(r) => format!("/{}", r.trim_start_matches('/')),
        None => url.into(),
    }
}

/// `~/x` -> a path relative to the current page, as Control.ResolveClientUrl returns it.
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
        let t = std::fs::read_to_string(vm.app_root.join("Web.config")).unwrap_or_default();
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

fn connection(vm: &mut Vm, name: &str) -> Option<(String, String)> {
    let c = config(vm);
    let e = c.select("connectionStrings/add").into_iter().find(|e| e.attr("name") == Some(name))?;
    let data = vm.app_root.join("App_Data").to_string_lossy().into_owned() + std::path::MAIN_SEPARATOR_STR;
    Some((e.attr("connectionString")?.replace("|DataDirectory|", &data), e.attr("providerName").unwrap_or("").into()))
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
    Ok(vm.call_method(&p, "IsUserInRole", vec![Value::Str(u), Value::str(role)])?.as_bool())
}

fn auth_cookie(vm: &mut Vm) -> String {
    setting(vm, "system.web/authentication/forms", "name").unwrap_or(".ASPXAUTH".into())
}

/// Reads the signed forms-authentication ticket.
pub fn read_ticket(vm: &mut Vm) -> Option<String> {
    let v = Request::cookie(&auth_cookie(vm))?;
    let p = state::open(&v.replace('-', "+").replace('_', "/"))?.items();
    (p.len() == 3 && p[0].to_display_string() == "ticket" && p[2].as_i64() > crate::datetime::now_utc_ticks()).then(|| p[1].to_display_string())
}

pub fn sign_in(vm: &mut Vm, user: &str, persistent: bool) {
    let minutes = setting(vm, "system.web/authentication/forms", "timeout").and_then(|t| t.parse::<i64>().ok()).unwrap_or(30);
    let end = crate::datetime::now_utc_ticks() + minutes * 60 * crate::datetime::TICKS_PER_SEC;
    let t = state::seal(&Value::list(vec![Value::str("ticket"), Value::str(user), Value::I8(end)])).replace('+', "-").replace('/', "_");
    let mut c = HttpCookie::new(auth_cookie(vm), t).with_path("/").with_http_only(true).with_same_site(SameSite::Lax);
    if persistent {
        c = c.with_max_age(minutes * 60);
    }
    Response::set_cookie(c);
}

pub fn sign_out(vm: &mut Vm) {
    Response::set_cookie(HttpCookie::expired(auth_cookie(vm)).with_path("/").with_http_only(true));
}

/// Writes the redirect and returns the error that ends the request.
pub fn redirect(vm: &mut Vm, url: &str) -> String {
    let u = resolve_url(vm, url);
    if vm.web.async_target.is_some() {
        Response::clear();
        Response::set_content_type("text/plain; charset=utf-8");
        Response::write(format!("{}|pageRedirect||{}|", u.encode_utf16().count(), u));
    } else {
        Response::redirect(&u);
    }
    ABORT.into()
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
        "User" => Value::managed("System.Security.Principal.GenericPrincipal"),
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
    let st = |t: String| Some(Ok(Value::Str(t)));
    let nil = || Some(Ok(Value::Null));
    match class {
        "System.Web.HttpContext" | "System.Web.HttpApplication" => match name {
            ".ctor" => Some(Ok(if a[0].is_managed() { Value::Null } else { Value::managed(class) })),
            "get_Current" => Some(Ok(Value::obj(ObjData::HttpContextMarker))),
            "get_Items" | "get_Session" | "get_Application" | "get_Cache" | "get_Server" | "get_User" | "get_Request" | "get_Response" | "get_Context" => Some(intrinsic(vm, &name[4..])),
            "get_Handler" | "get_CurrentHandler" => Some(Ok(vm.web.page.clone())),
            "get_Error" => Some(Ok(vm.web.last_error.clone())),
            "ClearError" => { vm.web.last_error = Value::Null; nil() }
            "RewritePath" => { vm.web.path = resolve_url(vm, &s(1)); nil() }
            "get_ApplicationInstance" => Some(Ok(vm.web.global.clone())),
            "CompleteRequest" => Some(Err(ABORT.into())),
            _ => None,
        },
        "System.Web.HttpRequest" => request(vm, name, a),
        "System.Web.HttpResponse" => match name {
            "Redirect" => {
                let e = redirect(vm, &s(1));
                if a.get(2).map(|v| !v.as_bool()).unwrap_or(false) { nil() } else { Some(Err(e)) }
            }
            "RedirectPermanent" => { Response::redirect_permanent(&resolve_url(vm, &s(1))); Some(Err(ABORT.into())) }
            "End" => Some(Err(ABORT.into())),
            "Clear" | "ClearContent" => { Response::clear(); nil() }
            "Write" => match vm.to_s(&a[1]) { Ok(t) => { Response::write(t); nil() } Err(e) => Some(Err(e)) },
            "BinaryWrite" => { let b: Vec<u8> = a[1].items().iter().map(|v| v.as_i32() as u8).collect(); Response::write_bytes(&b); nil() }
            "ClearHeaders" | "set_Charset" | "set_ContentEncoding" | "set_Expires" | "set_CacheControl" | "set_StatusDescription" => nil(),
            "get_Cache" => Some(Ok(Value::obj(ObjData::HttpCacheMarker))),
            _ => None,
        },
        "System.Web.HttpCachePolicy" => nil(),
        "System.Web.HttpServerUtility" | "System.Web.HttpUtility" => {
            let k = (class == "System.Web.HttpServerUtility") as usize;
            match name {
                "HtmlEncode" => st(html_encode(&s(k))),
                "HtmlAttributeEncode" => st(super::render::ea(&s(k))),
                "HtmlDecode" => st(xml::unescape(&s(k))),
                "UrlEncode" => st(url_encode(&s(k))),
                "UrlPathEncode" => st(s(k).replace(' ', "%20")),
                "UrlDecode" => st(rusthttp::utility::url_decode(&s(k))),
                "JavaScriptStringEncode" => { let t = super::script::js(&s(k)); st(if a.get(k + 1).map(|v| v.as_bool()).unwrap_or(false) { format!("\"{}\"", t) } else { t }) }
                "ParseQueryString" => { let t = s(k); let q = rusthttp::utility::parse_urlencoded(t.trim_start_matches('?')); Some(Ok(obj::name_values(q.iter().map(|(a, b)| (a.to_string(), b.to_string()))))) }
                "MapPath" => st(map_path(vm, &s(1))),
                "Transfer" => Some(super::page::transfer(vm, &s(1))),
                "GetLastError" => Some(Ok(vm.web.last_error.clone())),
                "ClearError" => { vm.web.last_error = Value::Null; nil() }
                "get_MachineName" => st("localhost".into()),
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
            "get_ConnectionStrings" => Some(Ok(Value::managed("System.Configuration.ConnectionStringSettingsCollection"))),
            _ => None,
        },
        "System.Configuration.ConnectionStringSettingsCollection" if name == "get_Item" => Some(Ok(match connection(vm, &s(1)) {
            Some((cs, p)) => args("System.Configuration.ConnectionStringSettings", &[("ConnectionString", Value::Str(cs)), ("ProviderName", Value::Str(p)), ("Name", arg(1))]),
            None => Value::Null,
        })),
        "System.Configuration.ConnectionStringSettings" => name.strip_prefix("get_").map(|p| Ok(a[0].get(p))),
        "System.Web.Hosting.HostingEnvironment" => match name {
            "MapPath" => st(map_path(vm, &s(0))),
            "get_ApplicationPhysicalPath" => st(map(vm, "~/").to_string_lossy().into_owned()),
            "get_ApplicationVirtualPath" => st("/".into()),
            _ => None,
        },
        "System.Web.VirtualPathUtility" => match name {
            "ToAbsolute" => st(resolve_url(vm, &s(0))),
            "GetFileName" => st(s(0).rsplit('/').next().unwrap_or("").into()),
            "GetExtension" => st(s(0).rfind('.').map(|i| s(0)[i..].to_string()).unwrap_or_default()),
            _ => None,
        },
        "System.Web.HttpPostedFile" => match name {
            "get_FileName" | "get_ContentType" | "get_ContentLength" => Some(Ok(a[0].get(&name[4..]))),
            "SaveAs" => {
                let b: Vec<u8> = a[0].f("$bytes").items().iter().map(|v| v.as_i32() as u8).collect();
                Some(std::fs::write(s(1), b).map(|_| Value::Null).map_err(|e| format!("{}System.IO.IOException|{}", crate::vm::EX, e)))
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
        "System.Web.HttpCookie" => cookie(name, a),
        c if c.starts_with("System.Net.Mail.") => match name {
            "get_Item" | "get_Count" => Some(Ok(if name == "get_Count" { Value::I4(a[0].items().len() as i32) } else { a[0].items().get(a[1].as_i32() as usize).cloned().unwrap_or(Value::Null) })),
            ".ctor" => Some(Ok(Value::managed(class))),
            n => { if let Some(p) = n.strip_prefix("get_") { Some(Ok(a[0].get(p))) } else if let Some(p) = n.strip_prefix("set_") { a[0].set(p, arg(1)); nil() } else { None } }
        },
        _ => None,
    }
}

fn cookie(name: &str, a: &[Value]) -> Option<R<Value>> {
    if name == ".ctor" && a.len() == 2 {
        return Some(Ok(Value::obj(ObjData::HttpCookie { name: a[1].to_display_string(), value: String::new(), path: "/".into(), http_only: false, secure: false, same_site: -1, expires_ticks: None })));
    }
    let Some(Value::Obj(o)) = a.first() else { return None };
    match (&mut *o.lock().unwrap(), name) {
        (ObjData::HttpCookie { name, .. }, "get_Name") => Some(Ok(Value::str(name.as_str()))),
        (ObjData::HttpCookie { value, .. }, "set_Value") => { *value = a[1].to_display_string(); Some(Ok(Value::Null)) }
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
                let abs = a.get(4).and_then(|x| x.ticks()).unwrap_or(i64::MAX);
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
        "get_SessionID" => Value::Str(vm.web.session_id.clone()),
        "get_IsNewSession" => Value::Bool(Request::cookie("ASP.NET_SessionId").as_deref() != Some(&vm.web.session_id)),
        "get_Timeout" => Value::I4(20),
        "get_Keys" | "get_AllKeys" => Value::list(m.map(|m| m.pairs().into_iter().map(|p| p.0).collect())?),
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
    let st = |t: String| Some(Ok(Value::Str(t)));
    match name {
        "get_QueryString" => Some(Ok(vm.web.query.clone())),
        "get_Form" => Some(Ok(vm.web.form.clone())),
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
            Some(Ok(v.map(Value::Str).unwrap_or(Value::Null)))
        }
        "get_Path" | "get_FilePath" => st(vm.web.path.clone()),
        "get_CurrentExecutionFilePath" => st(vm.web.exec_path.clone()),
        "get_AppRelativeCurrentExecutionFilePath" => st(format!("~{}", vm.web.exec_path)),
        "get_ApplicationPath" => st("/".into()),
        "get_PhysicalApplicationPath" => st(map(vm, "~/").to_string_lossy().into_owned()),
        "get_PhysicalPath" => st(map(vm, &vm.web.path.clone()).to_string_lossy().into_owned()),
        "get_PathInfo" => st(String::new()),
        "get_RawUrl" => st(Request::raw_url()),
        "get_RequestType" => st(Request::http_method()),
        "get_ContentType" => st(Request::content_type()),
        "get_ContentLength" => Some(Ok(Value::I4(Request::body_bytes().len() as i32))),
        "get_UserAgent" => st(Request::user_agent()),
        "get_IsAuthenticated" => Some(Ok(Value::Bool(vm.web.user.is_some()))),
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
        "FromName" | "FromHtml" | "ToHtml" => Value::Str(s(0)),
        "FromArgb" => {
            let n: Vec<i32> = a.iter().map(|v| v.as_i32()).collect();
            let c = &n[n.len().saturating_sub(3)..];
            Value::Str(if c.len() == 3 { format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]) } else { format!("#{:06X}", n[0] & 0xFF_FFFF) })
        }
        "op_Equality" | "Equals" => Value::Bool(s(0).eq_ignore_ascii_case(&s(1))),
        "op_Inequality" => Value::Bool(!s(0).eq_ignore_ascii_case(&s(1))),
        "get_IsEmpty" => Value::Bool(s(0).is_empty()),
        "get_Name" | "ToString" => Value::Str(s(0)),
        _ if a.is_empty() => Value::str(name.strip_prefix("get_")?),
        _ => return None,
    }))
}
