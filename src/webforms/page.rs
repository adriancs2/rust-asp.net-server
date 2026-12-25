//! The request pipeline: application events, handlers, page lifecycle, master pages and transfers.
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusthttp::web::static_files;
use rusthttp::{ambient, HttpContext, HttpCookie, Request, Response, SameSite};

use super::parser::{self, Node};
use super::tree::{self, add_child, event_args, hook, init_rec, is, kids, load_rec, load_state, make, prerender_rec, raise, short, unique_id, R};
use super::{data, render, script, services, state, validate, Scripts};
use crate::obj;
use crate::value::{ObjData, Value};
use crate::vm::{Vm, ABORT, EX};

enum Outcome {
    Done,
    Static,
    Missing,
}

pub fn handle_request(ctx: &mut HttpContext, vm: &Arc<Mutex<Vm>>, app_root: &Path) {
    let outcome = ambient::enter(ctx, || {
        let mut guard = vm.lock().unwrap_or_else(|p| p.into_inner());
        serve(&mut guard)
    });
    match outcome {
        Outcome::Done => {}
        Outcome::Static if static_files::try_serve(ctx, app_root) => {}
        _ => {
            ctx.response.status_code = 404;
            ctx.response.content_type = "text/html; charset=utf-8".into();
            ctx.response.write("<!DOCTYPE html><html><head><title>The resource cannot be found.</title></head><body><h1>Server Error in '/' Application.</h1><h2><i>The resource cannot be found.</i></h2></body></html>");
        }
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
    vm.web.application = Value::new_map(true);
    vm.web.cache = Value::new_map(false);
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
}

fn reset_request(vm: &mut Vm) {
    let w = &mut vm.web;
    w.page = Value::Null;
    w.previous = Value::Null;
    w.previous_path.clear();
    w.user = None;
    w.session_id.clear();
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
        if let Ok(mut g) = o.try_lock() {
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
    reset_request(vm);
    let path = Request::path();
    if is_private(&path) {
        return Outcome::Missing;
    }
    vm.web.path = resolve_path(vm, &path);
    vm.web.exec_path = vm.web.path.clone();
    let nv = |c: rusthttp::NameValueCollection| obj::name_values(c.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    vm.web.query = nv(Request::query_string());
    vm.web.form = nv(Request::form_collection());
    vm.web.user = services::read_ticket(vm);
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
        if !vm.web.last_error.is_null() {
            error_page(vm, &e);
        }
    }
    let _ = application_event(vm, "Application_EndRequest");
    finish(vm, Outcome::Done)
}

fn finish(vm: &mut Vm, o: Outcome) -> Outcome {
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
    application_event(vm, "Application_BeginRequest")?;
    application_event(vm, "Application_AuthenticateRequest")?;
    let path = vm.web.path.clone();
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
    if lower.ends_with(".aspx") {
        validate_request(vm)?;
    }
    begin_session(vm)?;
    Response::set_content_type("text/html; charset=utf-8");
    Response::set_cache_control("private");
    if lower.ends_with(".ashx") {
        let page = load_file(vm, &path)?;
        let class = page.directive.get("class").cloned().unwrap_or_default();
        let h = vm.new_object(&class, vec![])?;
        let context = Value::obj(ObjData::HttpContextMarker);
        vm.call_method(&h, "ProcessRequest", vec![context])?;
        return Ok(None);
    }
    let html = run_page(vm, &path)?;
    Response::write(html);
    Ok(None)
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
            Response::set_cookie(HttpCookie::new("ASP.NET_SessionId", id).with_path("/").with_http_only(true).with_same_site(SameSite::Lax));
            application_event(vm, "Session_Start")?;
        }
    }
    Ok(())
}

// ---- Files ----

pub fn load_file(vm: &mut Vm, vpath: &str) -> R<Arc<parser::Page>> {
    let file = services::map(vm, vpath);
    let time = std::fs::metadata(&file).and_then(|m| m.modified()).map_err(|_| format!("{}System.Web.HttpException|The file '{}' does not exist.", EX, vpath))?;
    if let Some((t, p)) = vm.web.files.get(vpath) {
        if *t == time {
            return Ok(p.clone());
        }
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}System.Web.HttpException|{}", EX, e))?;
    let tags = services::config_tags(vm);
    let page = {
        let v: &Vm = vm;
        let class = |n: &str| v.is_user_type(n).then(|| (v.framework_base(n), v.parse_children(n).unwrap_or(false)));
        Arc::new(parser::parse(vpath, &text, &tags, &class)?)
    };
    vm.web.files.insert(vpath.into(), (time, page.clone()));
    Ok(page)
}

fn absolute(vm: &Vm, base: &str, url: &str) -> String {
    if let Some(r) = url.strip_prefix("~/") {
        return format!("/{}", r);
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
        if let Some(d) = tree::handler(vm, c, &format!("Page_{}", if e == "DataBinding" { "DataBind" } else { e })) {
            tree::add_handler(c, e, d);
        }
    }
}

fn create(vm: &mut Vm, file: &Arc<parser::Page>, fallback: &str) -> R<Value> {
    let class = file.directive.get("inherits").cloned().unwrap_or_else(|| fallback.into());
    if !vm.is_user_type(&class) && super::types::get(&class).is_none() {
        return crate::vm::throw("System.Web.HttpParseException", format!("Could not load type '{}'.", class));
    }
    let c = make(vm, &class)?;
    c.setf("$$tc", c.clone());
    c.setf("$$path", Value::str(file.path.as_str()));
    if file.directive.get("autoeventwireup").map(|v| !v.eq_ignore_ascii_case("false")).unwrap_or(true) {
        auto_events(vm, &c);
    }
    Ok(c)
}

pub fn load_control(vm: &mut Vm, url: &str) -> R<Value> {
    let base = vm.web.exec_path.clone();
    let path = absolute(vm, &base, url);
    let file = load_file(vm, &path)?;
    let c = create(vm, &file, "System.Web.UI.UserControl")?;
    tree::build_nodes(vm, &c, &file.nodes, &c, &file, true)?;
    Ok(c)
}

pub fn parse_control(vm: &mut Vm, owner: &Value, markup: &str) -> R<Value> {
    let tags = services::config_tags(vm);
    let page = {
        let v: &Vm = vm;
        let class = |n: &str| v.is_user_type(n).then(|| (v.framework_base(n), v.parse_children(n).unwrap_or(false)));
        Arc::new(parser::parse("ParseControl", markup, &tags, &class)?)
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
        cs.map(|m| m.set(Value::Str(unique_id(&c)), v));
    }
    let st = tree::save_state(vm, &page)?;
    page.setf("$$viewstate", Value::Str(state::seal(&Value::list(vec![st, cs]))));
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