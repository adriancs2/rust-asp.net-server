//! The request pipeline: application events, handlers, page lifecycle, master pages and transfers.
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusthttp::web::static_files;
use rusthttp::{ambient, HttpContext, Request, Response};

use super::parser::{self, Node};
use super::tree::{self, add_child, event_args, hook, init_rec, is, kids, load_rec, load_state, make, prerender_rec, raise, short, unique_id, R};
use super::{data, render, script, services, state, validate, Scripts};
use crate::obj;
use crate::value::{ObjData, Value, ObjRef};
use crate::vm::{Vm, ABORT, EX};

enum Outcome {
    Done,
    Static,
    Missing,
}

pub fn handle_request(ctx: &mut HttpContext, vm: &Arc<Mutex<Vm>>, app_root: &Path) {
    let outcome = ambient::enter(ctx, || {
        crate::threads::request(vm, |vm| {
            let o = serve(vm);
            vm.report_profile(&Request::raw_url());
            o
        })
    });
    match outcome {
        Outcome::Done => {}
        Outcome::Static if serve_static(ctx, app_root) => {}
        _ => {
            ctx.response.status_code = 404;
            ctx.response.content_type = "text/html; charset=utf-8".into();
            ctx.response.write("<!DOCTYPE html><html><head><title>The resource cannot be found.</title></head><body><h1>Server Error in '/' Application.</h1><h2><i>The resource cannot be found.</i></h2></body></html>");
        }
    }
}

fn serve_static(ctx: &mut HttpContext, root: &Path) -> bool {
    // Browsers keep these files as long as web.config allows.
    let old = std::mem::replace(&mut ctx.response.cache_control, CLIENT_CACHE.get().cloned().flatten());
    let sent = static_files::try_serve(ctx, root);
    #[cfg(not(windows))]
    let sent = sent || try_serve_ci(ctx, root);
    if !sent { ctx.response.cache_control = old; }
    sent
}

#[cfg(not(windows))]
fn try_serve_ci(ctx: &mut HttpContext, root: &Path) -> bool {
    let raw = rusthttp::utility::url_decode(&ctx.request.path());
    if is_private(&raw) { return false; }
    let rel = raw.trim_start_matches('/');
    if rel.is_empty() { return false; }
    let candidate = root.join(rel);
    let resolved = std::path::PathBuf::from(crate::netfx::host_path(&candidate.to_string_lossy()));
    if !resolved.is_file() { return false; }
    let Ok(canon_root) = root.canonicalize() else { return false };
    let Ok(canon_file) = resolved.canonicalize() else { return false };
    if !canon_file.starts_with(&canon_root) { return false; }
    let ext = canon_file.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mime = match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "eot" => "application/vnd.ms-fontobject",
        "txt" => "text/plain; charset=utf-8",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    };
    ctx.response.content_type = mime.into();
    ctx.response.transmit_file(&canon_file).is_ok()
}

/// Cache-Control of static files, from system.webServer/staticContent/clientCache.
static CLIENT_CACHE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

fn client_cache(vm: &mut Vm) -> Option<String> {
    let cfg = services::config(vm);
    let c = cfg.select("system.webServer/staticContent/clientCache").into_iter().next()?;
    let custom = c.attr("cacheControlCustom").filter(|t| !t.is_empty()).map(|t| format!("{},", t)).unwrap_or_default();
    match c.attr("cacheControlMode").unwrap_or("") {
        "DisableCache" => Some("no-cache".into()),
        "UseMaxAge" => {
            let (days, clock) = c.attr("cacheControlMaxAge").unwrap_or("1.00:00:00").split_once('.').unwrap_or(("0", c.attr("cacheControlMaxAge").unwrap_or("0")));
            let seconds = clock.split(':').fold(0u64, |n, p| n * 60 + p.trim().parse::<u64>().unwrap_or(0));
            Some(format!("{}max-age={}", custom, days.trim().parse::<u64>().unwrap_or(0) * 86_400 + seconds))
        }
        _ => None,
    }
}

pub fn is_private(path: &str) -> bool {
    let l = path.to_ascii_lowercase();
    ["/app_data", "/bin/", "/obj/", "/app_globalresources", "/app_code", "/lib/"].iter().any(|p| l.starts_with(p))
        || [".config", ".cs", ".csproj", ".user", ".ascx", ".master", ".asax", ".sitemap", ".resx", ".slnx"].iter().any(|p| l.ends_with(p))
        || l.contains("..")
        || l.contains('\\')
}

/// Application_Start and other handlers of the HttpApplication class.
pub fn application_event(vm: &mut Vm, name: &str) -> R<()> {
    let global = vm.web.global.clone();
    if global.is_null() {
        return Ok(());
    }
    let ty = vm.type_name(&global);
    match vm.resolve_virtual(&ty, name, 2, None) {
        Some((asm_id, m)) => vm.exec_method_def(asm_id, m, vec![global.clone(), global, event_args()]).map(|_| ()),
        None => Ok(()),
    }
}

pub fn start_application(vm: &mut Vm) {
    if vm.web.started {
        return;
    }
    vm.web.started = true;
    let cache = client_cache(vm);
    let _ = CLIENT_CACHE.set(cache);
    if let Some(k) = services::setting(vm, "system.web/machineKey", "validationKey").filter(|k| !k.to_ascii_lowercase().contains("autogenerate")) { state::set_machine_key(&k); }
    vm.web.application = Value::new_map(true);
    vm.web.cache = Value::new_map(false);
    vm.web.request_items = Value::new_map(false);
    let global = vm.asm.type_defs.iter().map(|t| t.full_name.clone()).find(|t| vm.is_type(t, "System.Web.HttpApplication"));
    if let Some(g) = global {
        match vm.new_object(&g, vec![]) {
            Ok(v) => vm.web.global = v,
            Err(e) => eprintln!("Global.asax: {}", e),
        }
    }
    if let Err(e) = application_event(vm, "Application_Start") {
        eprintln!("Application_Start failed: {}", e);
    }
    init_http_modules(vm);
}

fn init_http_modules(vm: &mut Vm) {
    let app = vm.web.global.clone();
    if app.is_null() {
        return;
    }
    let cfg = services::config(vm);
    let mut mods: Vec<(String, String, bool)> = Vec::new();
    let every = services::flag(vm, "system.webServer/modules", "runAllManagedModulesForAllRequests");
    for m in cfg.select("system.webServer/modules/add") {
        if let (Some(name), Some(ty)) = (m.attr("name"), m.attr("type")) {
            mods.push((name.to_string(), ty.to_string(), every || !m.attr("preCondition").unwrap_or("").contains("managedHandler")));
        }
    }
    for (mname, raw_ty, always) in mods {
        let class_name = raw_ty.split(',').next().unwrap_or("").trim().to_string();
        if class_name.starts_with("System.Web.") {
            continue;
        }
        let _ = vm.ensure_type(&raw_ty);
        if !vm.is_user_type(&class_name) {
            continue;
        }
        match vm.activate(&class_name) {
            Ok(inst) => {
                let before = event_handlers(&app);
                if let Err(e) = vm.call_method(&inst, "Init", vec![app.clone()]) {
                    if vm.trace_errors {
                        eprintln!("HttpModule {}.Init failed: {}", mname, e);
                    }
                }
                // Remember what a module without the condition "managedHandler" listens to: it sees plain files too.
                for (k, list) in event_handlers(&app).into_iter().filter(|_| always) {
                    let known = before.iter().find(|b| b.0 == k).map(|b| b.1.len()).unwrap_or(0);
                    let key = k.replacen("$$ev:", "$$plain:", 1);
                    let mut all = app.f(&key).items();
                    all.extend(list.into_iter().skip(known));
                    app.setf(&key, Value::list(all));
                }
            }
            Err(e) => {
                if vm.trace_errors {
                    eprintln!("HttpModule {} ctor failed: {}", mname, e);
                }
            }
        }
    }
}

fn event_handlers(app: &Value) -> Vec<(String, Vec<Value>)> {
    let Value::Obj(o) = app else { return vec![] };
    let fields: Vec<(String, Value)> = match &*o.lock().unwrap() { ObjData::Managed { fields, .. } => fields.iter().filter(|(k, _)| k.starts_with("$$ev:")).map(|(k, v)| (k.to_string(), v.clone())).collect(), _ => vec![] };
    fields.into_iter().map(|(k, v)| (k, v.items())).collect()
}

/// Whether ASP.NET code answers this path: pages, handlers and addresses without an extension.
fn is_managed_path(vm: &mut Vm, path: &str) -> bool {
    if services::flag(vm, "system.webServer/modules", "runAllManagedModulesForAllRequests") { return true; }
    let file = path.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    let Some((_, ext)) = file.rsplit_once('.') else { return true };
    matches!(ext, "aspx" | "ashx" | "asmx" | "axd" | "svc" | "cshtml" | "vbhtml" | "rem" | "soap") || mapped_handler(vm, path).is_some()
}

fn raise_app_event(vm: &mut Vm, name: &str) -> R<()> {
    let app = vm.web.global.clone();
    if vm.web.plain_file {
        for d in app.f(&format!("$$plain:{}", name)).items() { vm.invoke_delegate(&d, vec![app.clone(), event_args()])?; }
        return Ok(());
    }
    if !app.is_null() {
        raise(vm, &app, name, event_args())?;
    }
    Ok(())
}

fn reset_request(vm: &mut Vm) {
    let w = &mut vm.web;
    w.raw_output = false;
    w.flushed = false;
    w.page = Value::Null;
    w.previous = Value::Null;
    w.previous_path.clear();
    w.user = None;
    w.principal = Value::Null;
    w.request_context = Value::Null;
    w.handler = Value::Null;
    w.session_id.clear();
    w.rewritten.clear();
    w.last_error = Value::Null;
    w.request_items = Value::new_map(false);
    w.async_target = None;
    reset_page(vm);
}

fn reset_page(vm: &mut Vm) {
    let w = &mut vm.web;
    w.form_control = Value::Null;
    w.is_postback = false;
    w.data_stack.clear();
    w.validators.clear();
    w.validated = false;
    w.scripts = Scripts::default();
    w.needs_postback.clear();
    w.control_state = Value::Null;
    w.script_manager = Value::Null;
}

/// Breaks parent/child reference cycles so that the request's objects are freed.
fn teardown(c: &Value) {
    let list = kids(c);
    if let Value::Obj(o) = c {
        if let Some(mut g) = o.try_lock() {
            if let ObjData::Managed { fields, .. } = &mut *g {
                fields.clear();
            }
        }
    }
    for k in list {
        teardown(&k);
    }
}

fn serve(vm: &mut Vm) -> Outcome {
    start_application(vm);
    vm.call_stack.clear();
    vm.vals.clear();
    reset_request(vm);
    for (k, v) in services::custom_headers(vm) { Response::set_header(&k, &v); }
    let path = Request::path();
    if is_private(&path) {
        return Outcome::Missing;
    }
    vm.web.path = resolve_path(vm, &path);
    vm.web.exec_path = vm.web.path.clone();
    let nv = |c: rusthttp::NameValueCollection| obj::name_values(c.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    vm.web.query = nv(Request::query_string());
    vm.web.form = nv(Request::form_collection());
    super::membership::authenticate(vm);
    let r = run(vm);
    let ok = match r {
        Ok(Some(o)) => return finish(vm, o),
        Ok(None) => Ok(()),
        Err(e) if e == ABORT => Ok(()),
        Err(e) => Err(e),
    };
    if let Err(e) = ok {
        vm.web.last_error = vm.exception_value(&e);
        let _ = application_event(vm, "Application_Error");
        let _ = raise_app_event(vm, "Error");
        if !vm.web.last_error.is_null() {
            error_page(vm, &e);
        }
    }
    for e in ["LogRequest", "EndRequest", "PreSendRequestHeaders"] {
        let _ = pipeline_event(vm, e);
    }
    finish(vm, Outcome::Done)
}

fn finish(vm: &mut Vm, o: Outcome) -> Outcome {
    crate::netfx::send_cookies(vm);
    if matches!(o, Outcome::Done) {
        let raw = vm.web.raw_output;
        ambient::with(|c| {
            let r = &mut c.response;
            // A response without content has no content type.
            if !r.headers_written() && r.buffered_len() == 0 { r.content_type.clear(); }
            if r.cache_control.is_none() && r.headers().get("Cache-Control").is_none() { r.cache_control = Some("private".into()); }
            if !raw && r.content_type.starts_with("text/") && !r.content_type.contains("charset") { r.content_type.push_str("; charset=utf-8"); }
        });
    }
    for p in [vm.web.page.clone(), vm.web.previous.clone()] {
        teardown(&p);
    }
    reset_request(vm);
    o
}

fn error_page(vm: &mut Vm, e: &str) {
    let (ty, msg) = e.strip_prefix(EX).and_then(|r| r.split_once('|')).unwrap_or(("System.NotImplementedException", e));
    eprintln!("[500] {} -> {}: {}", vm.web.path, ty, msg);
    Response::clear();
    Response::set_status_code(500);
    Response::set_content_type("text/html; charset=utf-8");
    let detail = services::custom_errors_off(vm) || Request::user_host_address() == "127.0.0.1";
    let body = if detail { format!("<h2><i>{}</i></h2><p><b>Exception Details: </b>{}: {}</p>", render::eh(msg), render::eh(ty), render::eh(msg)) } else { "<h2><i>Runtime Error</i></h2>".into() };
    Response::write(format!("<!DOCTYPE html><html><head><title>{}</title></head><body><h1>Server Error in '/' Application.</h1>{}</body></html>", render::eh(msg), body));
}

fn resolve_path(vm: &Vm, path: &str) -> String {
    if path.ends_with('/') {
        let d = format!("{}Default.aspx", path);
        if services::map(vm, &d).is_file() {
            return d;
        }
    }
    path.to_string()
}

fn run(vm: &mut Vm) -> R<Option<Outcome>> {
    let asked = vm.web.path.clone();
    vm.web.plain_file = !is_managed_path(vm, &asked);
    for e in ["BeginRequest", "AuthenticateRequest", "PostAuthenticateRequest", "AuthorizeRequest", "PostAuthorizeRequest", "ResolveRequestCache", "PostResolveRequestCache"] {
        pipeline_event(vm, e)?;
    }
    let path = vm.web.path.clone();
    let mut h = std::mem::take(&mut vm.web.handler);
    if h.is_null() { h = super::routing::handler(vm)?; }
    if h.is_null() { if let Some(class) = mapped_handler(vm, &path) { h = vm.activate(&class)?; } }
    if !h.is_null() {
        let ty = vm.type_name(&h);
        if vm.is_type(&ty, "System.Web.SessionState.IRequiresSessionState") || vm.is_type(&ty, "System.Web.SessionState.IReadOnlySessionState") { begin_session(vm)?; }
        vm.web.page = h.clone();
        return execute(vm, |vm| super::routing::process(vm, &h));
    }
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".axd") {
        return Ok(Some(if script::serve_resource(&path) { Outcome::Done } else { Outcome::Missing }));
    }
    if !lower.ends_with(".aspx") && !lower.ends_with(".ashx") {
        return Ok(Some(Outcome::Static));
    }
    let file = services::map(vm, &path);
    if !file.is_file() {
        return Ok(Some(Outcome::Missing));
    }
    if !services::authorized(vm, &path) {
        let url = format!("{}?ReturnUrl={}", services::login_url(vm), services::url_encode(&path));
        Response::redirect(&url);
        return Ok(None);
    }
    if lower.ends_with(".aspx") && validates(vm, &path)? {
        validate_request(vm)?;
    }
    begin_session(vm)?;
    Response::set_content_type("text/html; charset=utf-8");
    Response::set_cache_control("private");
    if lower.ends_with(".ashx") {
        let page = load_file(vm, &path)?;
        let class = page.directive.get("class").cloned().unwrap_or_default();
        let h = vm.activate(&class)?;
        return execute(vm, |vm| super::routing::process(vm, &h));
    }
    execute(vm, |vm| {
        let html = run_page(vm, &path)?;
        Response::write(html);
        Ok(())
    })
}

/// Raises a pipeline event on the application class and on the HTTP modules.
fn pipeline_event(vm: &mut Vm, name: &str) -> R<()> {
    // The events of Global.asax have the condition "managedHandler" as well.
    if !vm.web.plain_file { application_event(vm, &format!("Application_{}", name))?; }
    raise_app_event(vm, name)
}

/// Runs the handler between the events that surround it.
fn execute(vm: &mut Vm, handler: impl FnOnce(&mut Vm) -> R<()>) -> R<Option<Outcome>> {
    for e in ["PostMapRequestHandler", "AcquireRequestState", "PostAcquireRequestState", "PreRequestHandlerExecute"] {
        pipeline_event(vm, e)?;
    }
    handler(vm)?;
    for e in ["PostRequestHandlerExecute", "ReleaseRequestState", "PostReleaseRequestState", "UpdateRequestCache", "PostUpdateRequestCache"] {
        pipeline_event(vm, e)?;
    }
    Ok(None)
}

/// The application's own handler class for a path, from system.webServer/handlers in web.config.
fn mapped_handler(vm: &mut Vm, path: &str) -> Option<String> {
    let file = path.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    let verb = Request::http_method();
    for h in services::config(vm).select("system.webServer/handlers/add") {
        let (Some(pattern), Some(ty)) = (h.attr("path"), h.attr("type")) else { continue };
        let class = ty.split(',').next().unwrap_or("").trim().to_string();
        if class.starts_with("System.") {
            continue;
        }
        let verbs = h.attr("verb").unwrap_or("*");
        if verbs != "*" && !verbs.split(',').any(|v| v.trim().eq_ignore_ascii_case(&verb)) {
            continue;
        }
        let p = pattern.to_ascii_lowercase();
        let hit = match p.split_once('*') {
            Some((a, b)) => file.len() >= a.len() + b.len() && file.starts_with(a) && file.ends_with(b),
            None => file == p.trim_start_matches('/'),
        };
        if hit && vm.ensure_type(ty) {
            return Some(class);
        }
    }
    None
}

/// In validation mode 2.0 a page, or web.config for all pages, can turn request validation off. Later modes ignore that.
fn validates(vm: &mut Vm, path: &str) -> R<bool> {
    let old = services::setting(vm, "system.web/httpRuntime", "requestValidationMode").and_then(|m| m.parse::<f32>().ok()).map(|m| m < 4.0).unwrap_or(false);
    if !old { return Ok(true); }
    let off = |v: &str| v.eq_ignore_ascii_case("false");
    if let Some(v) = load_file(vm, path)?.directive.get("validaterequest") { return Ok(!off(v)); }
    Ok(!services::setting(vm, "system.web/pages", "validateRequest").map(|v| off(&v)).unwrap_or(false))
}

/// Request validation: refuses values that look like markup, as ASP.NET does before a page runs.
fn validate_request(vm: &mut Vm) -> R<()> {
    let risky = |s: &str| {
        let b = s.as_bytes();
        (0..b.len()).any(|i| match b[i] {
            b'<' => b.get(i + 1).map(|c| c.is_ascii_alphabetic() || matches!(c, b'!' | b'/' | b'?')).unwrap_or(false),
            b'&' => b.get(i + 1) == Some(&b'#'),
            _ => false,
        })
    };
    for (what, c) in [("QueryString", vm.web.query.clone()), ("Form", vm.web.form.clone())] {
        for (k, v) in c.map(|m| m.pairs()).unwrap_or_default() {
            let (k, v) = (k.to_display_string(), v.items().iter().map(|x| x.to_display_string()).collect::<Vec<_>>().join(","));
            if !k.starts_with("__") && risky(&v) {
                // Up to ten characters before the match are quoted, as in the ASP.NET message.
                let at = v.char_indices().find(|(i, _)| risky(&v[*i..]) && !risky(&v[*i + v[*i..].chars().next().unwrap().len_utf8()..])).map(|x| x.0).unwrap_or(0);
                let from = v[..at].chars().rev().take(10).map(|c| c.len_utf8()).sum::<usize>();
                let text: String = v[at - from..].chars().take(20).collect();
                let lead = if at - from > 0 { "..." } else { "" };
                let tail = if v[at - from..].chars().count() > 20 { "..." } else { "" };
                return crate::vm::throw("System.Web.HttpRequestValidationException", format!("A potentially dangerous Request.{} value was detected from the client ({}=\"{}{}{}\").", what, k, lead, text, tail));
            }
        }
    }
    Ok(())
}

fn begin_session(vm: &mut Vm) -> R<()> {
    let id = Request::cookie("ASP.NET_SessionId").filter(|i| vm.web.sessions.contains_key(i));
    match id {
        Some(i) => vm.web.session_id = i,
        None => {
            let id: String = (0..24).map(|_| char::from(b"abcdefghijklmnopqrstuvwxyz012345"[(rand::random::<u8>() % 32) as usize])).collect();
            if vm.web.sessions.len() > 10_000 {
                vm.web.sessions.clear();
            }
            vm.web.sessions.insert(id.clone(), Value::new_map(true));
            vm.web.session_id = id.clone();
            crate::netfx::set_cookie(vm, "ASP.NET_SessionId".into(), id, 1, None);
            application_event(vm, "Session_Start")?;
        }
    }
    Ok(())
}

// ---- Files ----

/// The classes of the application, for the markup parser.
struct Known<'a>(&'a mut Vm);

impl parser::Classes for Known<'_> {
    fn class(&mut self, n: &str, asm: &str) -> Option<(String, bool, String)> {
        let vm = &mut *self.0;
        if !asm.is_empty() { let _ = vm.ensure_assembly(asm); }
        let n = &vm.declared_name(n)?;
        vm.is_user_type(n).then(|| (vm.framework_base(n).to_string(), vm.parse_children(n).unwrap_or(false), n.clone()))
    }
    fn property(&mut self, class: &str, name: &str) -> Option<(String, String)> {
        tree::user_property(self.0, class, name)
    }
}

pub fn load_file(vm: &mut Vm, vpath: &str) -> R<Arc<parser::Page>> {
    let file = services::map(vm, vpath);
    let time = std::fs::metadata(&file).and_then(|m| m.modified()).map_err(|_| format!("{}System.Web.HttpException|The file '{}' does not exist.", EX, vpath))?;
    if let Some((t, p)) = vm.web.files.get(vpath) {
        if *t == time {
            return Ok(p.clone());
        }
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}System.Web.HttpException|{}", EX, e))?;
    let text = include_files(vm, vpath, text, 0)?;
    let tags = services::config_tags(vm);
    let page = {
        Arc::new(parser::parse(vpath, &text, &tags, &mut Known(vm))?)
    };
    vm.web.files.insert(vpath.into(), (time, page.clone()));
    Ok(page)
}

/// Server-side includes: `<!--#include file="..." -->`. They are part of the markup, directives included.
/// A change to an included file is noticed when the outer file changes or the server restarts.
fn include_files(vm: &Vm, vpath: &str, text: String, depth: usize) -> R<String> {
    if !text.contains("<!--#include") || depth > 10 {
        return Ok(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.trim_start_matches('\u{feff}');
    while let Some(i) = rest.find("<!--#include") {
        out.push_str(&rest[..i]);
        let Some(end) = rest[i..].find("-->") else { break };
        let tag = &rest[i + 12..i + end];
        let (kind, target) = tag.split_once('=').unwrap_or((tag, ""));
        let target = target.trim().trim_matches(['"', '\'']).replace('\\', "/");
        let path = if kind.trim().eq_ignore_ascii_case("virtual") { absolute(vm, vpath, &target) } else { format!("{}/{}", vpath.rsplit_once('/').map(|x| x.0).unwrap_or(""), target) };
        let body = std::fs::read_to_string(services::map(vm, &path)).map_err(|_| format!("{}System.Web.HttpParseException|Could not find the include file '{}'.", EX, path))?;
        out.push_str(&include_files(vm, &path, body.trim_start_matches('\u{feff}').to_string(), depth + 1)?);
        rest = &rest[i + end + 3..];
    }
    out.push_str(rest);
    Ok(out)
}

fn absolute(vm: &Vm, base: &str, url: &str) -> String {
    if let Some(r) = url.strip_prefix("~/") {
        return format!("/{}", r.trim_start_matches('/'));
    }
    if url.starts_with('/') {
        return url.into();
    }
    let _ = vm;
    format!("{}/{}", base.rsplit_once('/').map(|x| x.0).unwrap_or(""), url)
}

/// Page_Load and the other methods that AutoEventWireup connects by name.
fn auto_events(vm: &mut Vm, c: &Value) {
    for e in ["PreInit", "Init", "InitComplete", "PreLoad", "Load", "LoadComplete", "DataBinding", "PreRender", "PreRenderComplete", "SaveStateComplete", "Unload", "Error"] {
        let method = format!("Page_{}", if e == "DataBinding" { "DataBind" } else { e });
        // The markup class derives from the code-behind class, so its own method hides one with the same name.
        let own = c.f("$$script").as_native::<Vec<super::expr::Func>>().and_then(|l| l.iter().find(|f| f.name == method).cloned());
        if let Some(f) = own {
            // A closure that held the control itself would keep it alive forever.
            let me = match c { Value::Obj(o) => ObjRef::downgrade(o), _ => continue };
            tree::add_handler(c, e, crate::vm::host_delegate(2, move |vm, a| { let Some(me) = me.upgrade() else { return Ok(None) }; vm.call_func(&Value::Obj(me), &f, a).map(|_| None) }));
        } else if let Some(d) = tree::handler(vm, c, &method) {
            tree::add_handler(c, e, d);
        }
    }
}

fn create(vm: &mut Vm, file: &Arc<parser::Page>, fallback: &str) -> R<Value> {
    let class = file.directive.get("inherits").cloned().unwrap_or_else(|| fallback.into());
    if !vm.is_user_type(&class) && super::types::get(&class).is_none() {
        let _ = vm.ensure_type(&class);
    }
    if !vm.is_user_type(&class) && super::types::get(&class).is_none() {
        return crate::vm::throw("System.Web.HttpParseException", format!("Could not load type '{}'.", class));
    }
    let c = make(vm, &class)?;
    c.setf("$$tc", c.clone());
    c.setf("$$path", Value::str(file.path.as_str()));
    if !file.script.is_empty() {
        c.setf("$$script", Value::native(file.script.clone()));
    }
    if file.directive.get("autoeventwireup").map(|v| !v.eq_ignore_ascii_case("false")).unwrap_or(true) {
        auto_events(vm, &c);
    }
    Ok(c)
}

/// TemplateControl.LoadControl: a relative address starts at the file of the control that asks.
pub fn load_control(vm: &mut Vm, from: &Value, url: &str) -> R<Value> {
    let own = from.f("$$path").to_display_string();
    let base = if own.is_empty() { vm.web.exec_path.clone() } else { own };
    let path = absolute(vm, &base, url);
    let file = load_file(vm, &path)?;
    let c = create(vm, &file, "System.Web.UI.UserControl")?;
    tree::build_nodes(vm, &c, &file.nodes, &c, &file, true)?;
    Ok(c)
}

pub fn parse_control(vm: &mut Vm, owner: &Value, markup: &str) -> R<Value> {
    let tags = services::config_tags(vm);
    let page = {
        Arc::new(parser::parse("ParseControl", markup, &tags, &mut Known(vm))?)
    };
    let c = tree::new_control("System.Web.UI.Control");
    tree::build_nodes(vm, &c, &page.nodes, owner, &page, false)?;
    let mut k = kids(&c);
    if k.len() == 1 { tree::remove_child(&c, &k[0]); return Ok(k.remove(0)); }
    Ok(c)
}

/// Builds the chain of master pages and moves the page's content into the placeholders.
fn apply_master(vm: &mut Vm, page: &Value, file: &Arc<parser::Page>) -> R<()> {
    let from_code = page.gs("MasterPageFile");
    let Some(url) = Some(from_code).filter(|s| !s.is_empty()).or_else(|| file.directive.get("masterpagefile").cloned()) else { return Ok(()) };
    let path = absolute(vm, &file.path, &url);
    let mfile = load_file(vm, &path)?;
    let master = create(vm, &mfile, "System.Web.UI.MasterPage")?;
    // Contents of the inner file, by placeholder name
    let contents: Vec<(String, Arc<parser::Tag>)> = file.nodes.iter().filter_map(|n| match n { Node::Tag(t) if t.class.ends_with(".Content") => Some((t.attr("ContentPlaceHolderID").unwrap_or("").to_string(), t.clone())), _ => None }).collect();
    master.setf("$$contents", Value::native(Arc::new((contents, file.clone()))));
    master.setf("$$contentOwner", page.clone());
    page.setf("$$master", master.clone());
    if mfile.directive.contains_key("masterpagefile") {
        // A nested master page: its own contents go into the outer one.
        tree::clear_children(page);
        apply_master(vm, &master, &mfile)?;
        let outer = master.f("$$master");
        add_child(vm, &master, &outer, None)?;
    } else {
        tree::build_nodes(vm, &master, &mfile.nodes, &master, &mfile, true)?;
    }
    // Fill the placeholders of this master, wherever they ended up in the tree
    fill(vm, &master, &master)?;
    Ok(())
}

type Contents = (Vec<(String, Arc<parser::Tag>)>, Arc<parser::Page>);

fn fill(vm: &mut Vm, master: &Value, root: &Value) -> R<()> {
    let Some(c) = master.f("$$contents").as_native::<Contents>() else { return Ok(()) };
    let owner = master.f("$$contentOwner");
    let mut holders = Vec::new();
    tree::walk(root, &mut |k| if short(k) == "ContentPlaceHolder" && k.f("$$tc").same(master) { holders.push(k.clone()) });
    for (id, tag) in &c.0 {
        let Some(h) = holders.iter().find(|h| h.gs("ID").eq_ignore_ascii_case(id)) else {
            return crate::vm::throw("System.Web.HttpException", format!("Cannot find ContentPlaceHolder '{}' in the master page '{}', verify content control's ContentPlaceHolderID attribute in the content page.", id, master.f("$$path").to_display_string()));
        };
        tree::clear_children(h);
        h.setf("$$code", Value::Null);
        tree::build_nodes(vm, h, &tag.children, &owner, &c.1, true)?;
    }
    Ok(())
}

// ---- Lifecycle ----

fn page_event(vm: &mut Vm, page: &Value, name: &str) -> R<()> {
    hook(vm, page, name, vec![event_args()]).map(|_| ())
}

fn build(vm: &mut Vm, path: &str) -> R<(Value, Arc<parser::Page>)> {
    let file = load_file(vm, path)?;
    let page = create(vm, &file, "System.Web.UI.Page")?;
    vm.web.page = page.clone();
    if let Some(t) = file.directive.get("title") {
        page.set("Title", Value::str(t.as_str()));
    }
    if file.directive.get("enableviewstate").map(|v| v.eq_ignore_ascii_case("false")).unwrap_or(false) {
        page.set("EnableViewState", Value::Bool(false));
    }
    if !file.directive.contains_key("masterpagefile") {
        tree::build_nodes(vm, &page, &file.nodes, &page, &file, true)?;
    }
    Ok((page, file))
}

/// Runs a page up to LoadComplete.
fn load_phase(vm: &mut Vm, path: &str, postback: bool) -> R<Value> {
    let (page, file) = build(vm, path)?;
    vm.web.is_postback = postback;
    page_event(vm, &page, "OnPreInit")?;
    if file.directive.contains_key("masterpagefile") || !page.gs("MasterPageFile").is_empty() {
        apply_master(vm, &page, &file)?;
        let m = page.f("$$master");
        add_child(vm, &page, &m, None)?;
    }
    init_rec(vm, &page, &Value::Null)?;
    page_event(vm, &page, "OnInitComplete")?;
    let mut changed: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    if postback {
        let raw = obj::nv_get(&vm.web.form, "__VIEWSTATE").unwrap_or_default();
        let Some(st) = state::open(&raw) else {
            return crate::vm::throw("System.Web.HttpException", "Validation of viewstate MAC failed. If this application is hosted by a Web Farm or cluster, ensure that <machineKey> configuration specifies the same validationKey and validation algorithm. AutoGenerate cannot be used in a cluster.");
        };
        let parts = st.items();
        page.setf("$$controlState", parts.get(1).cloned().unwrap_or(Value::Null));
        load_control_state(vm, &page)?;
        load_state(vm, &page, &parts[0])?;
        process_post(vm, &page, &mut seen, &mut changed)?;
    } else {
        page.setf("$$state", Value::I4(tree::VIEWSTATE));
        let list = kids(&page);
        for k in list { mark_viewstate(&k); }
    }
    page_event(vm, &page, "OnPreLoad")?;
    load_rec(vm, &page)?;
    if postback {
        process_post(vm, &page, &mut seen, &mut changed)?;
        for c in &changed {
            hook(vm, c, "RaisePostDataChangedEvent", vec![])?;
        }
        raise_event(vm, &page)?;
    }
    page_event(vm, &page, "OnLoadComplete")?;
    data::update_parameters(vm, &page)?;
    Ok(page)
}

fn mark_viewstate(c: &Value) {
    c.setf("$$state", Value::I4(tree::VIEWSTATE));
    for k in kids(c) {
        mark_viewstate(&k);
    }
}

fn load_control_state(vm: &mut Vm, page: &Value) -> R<()> {
    let saved = page.f("$$controlState");
    for (k, v) in saved.map(|m| m.pairs()).unwrap_or_default() {
        let id = k.to_display_string();
        let c = by_unique_id(vm, page, &id)?;
        if !c.is_null() {
            hook(vm, &c, "LoadControlState", vec![v])?;
        }
    }
    Ok(())
}

pub fn by_unique_id(vm: &mut Vm, page: &Value, id: &str) -> R<Value> {
    tree::find_control(vm, page, id)
}

fn is_data_handler(vm: &Vm, c: &Value) -> bool {
    is(vm, c, "System.Web.UI.IPostBackDataHandler")
}

fn process_post(vm: &mut Vm, page: &Value, seen: &mut Vec<String>, changed: &mut Vec<Value>) -> R<()> {
    let coll = vm.web.form.clone();
    let keys: Vec<String> = coll.map(|m| m.pairs().iter().map(|p| p.0.to_display_string()).collect()).unwrap_or_default();
    for k in keys {
        if k.starts_with("__") || seen.contains(&k) {
            continue;
        }
        let mut c = by_unique_id(vm, page, &k)?;
        if c.is_null() {
            // The boxes of a CheckBoxList post as list$0, list$1 and so on.
            let Some((list, _)) = k.rsplit_once('$') else { continue };
            c = by_unique_id(vm, page, list)?;
            if short(&c) != "CheckBoxList" || seen.iter().any(|s| s == list) {
                continue;
            }
            seen.push(list.to_string());
        }
        seen.push(k.clone());
        if is_data_handler(vm, &c) {
            if hook(vm, &c, "LoadPostData", vec![Value::str(k.as_str()), coll.clone()])?.as_bool() {
                changed.push(c);
            }
        }
    }
    // Controls whose cleared state is not posted: check boxes, lists and image buttons
    let mut rest = Vec::new();
    tree::walk(page, &mut |c| {
        if matches!(short(c).as_str(), "CheckBox" | "CheckBoxList" | "ListBox" | "RadioButton" | "HtmlInputCheckBox" | "HtmlInputRadioButton" | "HtmlSelect" | "ImageButton" | "HtmlInputImage" | "TreeView") && c.f("$$state").as_i32() >= tree::VIEWSTATE {
            rest.push(c.clone());
        }
    });
    for c in rest {
        let mut id = unique_id(&c);
        if matches!(short(&c).as_str(), "RadioButton" | "HtmlInputRadioButton") {
            id = render::group_name(&c);
        }
        let mark = format!("*{}", unique_id(&c));
        if seen.contains(&unique_id(&c)) || seen.contains(&mark) || !tree::visible(&c) {
            continue;
        }
        seen.push(mark);
        if hook(vm, &c, "LoadPostData", vec![Value::str(id.as_str()), coll.clone()])?.as_bool() {
            changed.push(c);
        }
    }
    Ok(())
}

pub fn raise_postback(vm: &mut Vm, c: &Value, argument: &str) -> R<()> {
    hook(vm, c, "RaisePostBackEvent", vec![Value::str(argument)]).map(|_| ())
}

fn raise_event(vm: &mut Vm, page: &Value) -> R<()> {
    let target = obj::nv_get(&vm.web.form, "__EVENTTARGET").unwrap_or_default();
    let argument = obj::nv_get(&vm.web.form, "__EVENTARGUMENT").unwrap_or_default();
    let mut source = Value::Null;
    if !target.is_empty() {
        // Event validation: the page must have offered this target and argument.
        let offered = obj::nv_get(&vm.web.form, "__EVENTVALIDATION").and_then(|v| state::open(&v)).map(|v| v.items()).unwrap_or_default();
        let want = format!("{}|{}", target, argument);
        if vm.web.async_target.is_none() && !offered.iter().any(|o| o.to_display_string() == want) && !vm.web.path.is_empty() {
            return crate::vm::throw("System.ArgumentException", "Invalid postback or callback argument.  Event validation is enabled using <pages enableEventValidation=\"true\"/> in configuration or <%@ Page EnableEventValidation=\"true\" %> in a page.");
        }
        source = by_unique_id(vm, page, &target)?;
    } else {
        let keys: Vec<String> = vm.web.form.map(|m| m.pairs().iter().map(|p| p.0.to_display_string()).collect()).unwrap_or_default();
        for k in keys.iter().filter(|k| !k.starts_with("__")) {
            let id = k.strip_suffix(".x").unwrap_or(k);
            let c = by_unique_id(vm, page, id)?;
            if !c.is_null() && !is_data_handler(vm, &c) && is(vm, &c, "System.Web.UI.IPostBackEventHandler") || !c.is_null() && c.f("$$clicked").as_bool() {
                source = c;
                break;
            }
        }
    }
    let handles = !source.is_null() && is(vm, &source, "System.Web.UI.IPostBackEventHandler");
    if handles {
        hook(vm, page, "RaisePostBackEvent", vec![source, Value::str(argument)])?;
    } else if source.is_null() && target.is_empty() && !vm.web.validated {
        // A submit without a known source validates the whole page.
        validate::validate(vm, None)?;
    }
    Ok(())
}

pub fn run_page(vm: &mut Vm, path: &str) -> R<String> {
    let form = vm.web.form.clone();
    let has = |k: &str| obj::nv_get(&form, k).is_some();
    let cross = obj::nv_get(&form, "__PREVIOUSPAGE").and_then(|p| state::open(&p)).map(|v| v.to_display_string()).filter(|p| !p.eq_ignore_ascii_case(path));
    let postback = Request::is_post() && (has("__VIEWSTATE") || has("__EVENTTARGET")) && cross.is_none();
    if let Some(p) = cross {
        vm.web.previous_path = p;
    }
    render_phase(vm, path, postback)
}

fn render_phase(vm: &mut Vm, path: &str, postback: bool) -> R<String> {
    script::detect_async(vm);
    let page = load_phase(vm, path, postback)?;
    prerender_rec(vm, &page)?;
    page_event(vm, &page, "OnPreRenderComplete")?;
    // Save state
    let cs = Value::new_map(false);
    for c in vm.web.control_state.items() {
        let v = hook(vm, &c, "SaveControlState", vec![])?;
        cs.map(|m| m.set(Value::str(unique_id(&c)), v));
    }
    let st = tree::save_state(vm, &page)?;
    page.setf("$$viewstate", Value::str(super::script::hide(vm, &Value::list(vec![st, cs]))?));
    page_event(vm, &page, "OnSaveStateComplete")?;
    let w = render::new_writer();
    hook(vm, &page, "RenderControl", vec![w.clone()])?;
    let html = render::text(&w);
    let html = script::finish_async(vm, html)?;
    raise(vm, &page, "Unload", event_args())?;
    Ok(html)
}

/// Server.Transfer
pub fn transfer(vm: &mut Vm, url: &str) -> R<Value> {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let current = vm.web.exec_path.clone();
    let target = absolute(vm, &current, path);
    if !query.is_empty() {
        vm.web.query = obj::name_values(rusthttp::utility::parse_urlencoded(query).iter().map(|(k, v)| (k.to_string(), v.to_string())));
    }
    let prev = vm.web.page.clone();
    reset_page(vm);
    vm.web.previous = prev;
    vm.web.exec_path = target.clone();
    let html = render_phase(vm, &target, false)?;
    Response::clear();
    Response::write(html);
    Err(ABORT.into())
}

/// Page.PreviousPage: the source of a transfer, or the page that posted across pages.
pub fn previous_page(vm: &mut Vm) -> R<Value> {
    if vm.web.previous.is_null() && !vm.web.previous_path.is_empty() {
        let path = std::mem::take(&mut vm.web.previous_path);
        // Run the source page in isolation, then restore the current one.
        let keep = std::mem::take(&mut vm.web.scripts);
        let (page, form, validators, needs, cs, sm) = (vm.web.page.clone(), vm.web.form_control.clone(), std::mem::take(&mut vm.web.validators), std::mem::take(&mut vm.web.needs_postback), vm.web.control_state.clone(), vm.web.script_manager.clone());
        let posted = vm.web.form.clone();
        let here = std::mem::replace(&mut vm.web.path, path.clone());
        let here_exec = std::mem::replace(&mut vm.web.exec_path, path.clone());
        vm.web.control_state = Value::Null;
        let r = load_phase(vm, &path, true);
        vm.web.path = here;
        vm.web.exec_path = here_exec;
        vm.web.page = page;
        vm.web.form_control = form;
        vm.web.validators = validators;
        vm.web.needs_postback = needs;
        vm.web.control_state = cs;
        vm.web.script_manager = sm;
        vm.web.scripts = keep;
        vm.web.form = posted;
        vm.web.is_postback = false;
        let p = r?;
        p.setf("$$cross", Value::Bool(true));
        vm.web.previous = p;
    }
    Ok(vm.web.previous.clone())
}