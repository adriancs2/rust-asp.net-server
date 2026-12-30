//! Client script: postback references, the form's hidden fields, ScriptManager and partial rendering.
use rusthttp::{Request, Response};

use super::props;
use super::render::{attr, children, close, eh, open, raw, sty};
use super::services::client_url;
use super::tree::{self, client_id, find_near, kids, short, unique_id, R};
use super::{state, validate, Scripts};
use crate::value::Value;
use crate::vm::Vm;

pub fn js(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'").replace('"', "\\\"").replace('\r', "\\r").replace('\n', "\\n")
}

pub fn post_ref(vm: &mut Vm, id: &str, arg: &str) -> String {
    vm.web.scripts.postback = true;
    vm.web.scripts.allowed.push(format!("{}|{}", id, arg));
    format!("__doPostBack('{}','{}')", id, arg.replace('\\', "\\\\").replace('\'', "\\'"))
}

pub fn post_link(vm: &mut Vm, id: &str, arg: &str) -> String {
    format!("javascript:{}", post_ref(vm, id, arg))
}

pub fn delayed(r: &str) -> String {
    format!("javascript:setTimeout('{}', 0)", r.replace('\\', "\\\\").replace('\'', "\\'"))
}

pub fn auto_post(vm: &mut Vm, c: &Value) -> String {
    let r = post_ref(vm, &unique_id(c), "");
    vm.web.scripts.last_focus = true;
    delayed(&r)
}

/// WebForm_DoPostBackWithOptions, when validation or cross-page posting needs it.
pub fn post_options(vm: &mut Vm, c: &Value, arg: &str, client_submit: bool) -> R<Option<String>> {
    let group = c.gs("ValidationGroup");
    let check = c.gb("CausesValidation") && vm.web.validators.iter().any(|v| v.gs("ValidationGroup") == group);
    let url = c.gs("PostBackUrl");
    if !check && url.is_empty() {
        return Ok(None);
    }
    vm.web.scripts.web_forms = true;
    vm.web.scripts.postback = true;
    vm.web.scripts.allowed.push(format!("{}|{}", unique_id(c), arg));
    let url = if url.is_empty() { url } else { vm.web.scripts.hidden.retain(|h| h.0 != "__PREVIOUSPAGE"); let p = state::seal(&Value::str(vm.web.path.as_str())); vm.web.scripts.hidden.push(("__PREVIOUSPAGE".into(), p)); client_url(vm, &url) };
    Ok(Some(format!("WebForm_DoPostBackWithOptions(new WebForm_PostBackOptions(\"{}\", \"{}\", {}, \"{}\", \"{}\", false, {}))", unique_id(c), js(arg), check, if check { group } else { String::new() }, url, client_submit)))
}

fn tag(body: &str) -> String {
    format!("\r\n<script type=\"text/javascript\">\r\n//<![CDATA[\r\n{}//]]>\r\n</script>\r\n", body)
}

fn include(url: &str) -> String {
    format!("\r\n<script src=\"{}\" type=\"text/javascript\"></script>\r\n", eh(url))
}

pub fn resource(name: &str) -> String {
    format!("/WebResource.axd?d={}{}", name, version())
}

const POSTBACK: &str = "var theForm = document.forms['{0}'];\r\nif (!theForm) {\r\n    theForm = document.{0};\r\n}\r\nfunction __doPostBack(eventTarget, eventArgument) {\r\n    if (!theForm.onsubmit || (theForm.onsubmit() != false)) {\r\n        theForm.__EVENTTARGET.value = eventTarget;\r\n        theForm.__EVENTARGUMENT.value = eventArgument;\r\n        theForm.submit();\r\n    }\r\n}\r\n";

pub fn validator(vm: &mut Vm, c: &Value) -> R<()> {
    let id = client_id(c);
    let e = validate::expandos(vm, c)?;
    let s = &mut vm.web.scripts;
    s.web_forms = true;
    push_array(s, "Page_Validators", format!("document.getElementById(\"{}\")", id));
    s.expandos.push((id, e));
    Ok(())
}

fn push_array(s: &mut Scripts, name: &str, v: String) {
    match s.arrays.iter_mut().find(|a| a.0 == name) { Some(a) => a.1.push(v), None => s.arrays.push((name.into(), vec![v])) }
}

pub fn validation_summary(vm: &mut Vm, c: &Value) {
    let id = client_id(c);
    let mut e = Vec::new();
    if !c.gs("HeaderText").is_empty() { e.push(("headertext".to_string(), c.gs("HeaderText"))); }
    if c.gb("ShowMessageBox") { e.push(("showmessagebox".into(), "True".into())); }
    if !c.gb("ShowSummary") { e.push(("showsummary".into(), "False".into())); }
    if c.gi("DisplayMode") != 1 { e.push(("displaymode".into(), if c.gi("DisplayMode") == 0 { "List" } else { "SingleParagraph" }.into())); }
    if !c.gs("ValidationGroup").is_empty() { e.push(("validationGroup".into(), c.gs("ValidationGroup"))); }
    push_array(&mut vm.web.scripts, "Page_ValidationSummaries", format!("document.getElementById(\"{}\")", id));
    vm.web.scripts.expandos.push((id, e));
}

// ---- The form element ----

/// The attributes of the form tag, collected on the writer for the next tag.
fn form_attributes(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let validators = vm.web.scripts.arrays.iter().any(|a| a.0 == "Page_Validators") || vm.web.scripts.force_validators;
    let url = vm.web.exec_path.clone();
    let query: Vec<String> = vm.web.query.map(|m| m.pairs()).unwrap_or_default().into_iter().flat_map(|(k, v)| v.items().into_iter().map(move |x| format!("{}={}", super::services::url_encode(&k.to_display_string()), super::services::url_encode(&x.to_display_string())))).collect();
    let query = if query.is_empty() { String::new() } else { format!("?{}", query.join("&")) };
    attr(w, "method", "post");
    let own = vm.web.exec_path == vm.web.path;
    attr(w, "action", format!("{}{}{}", if own { "./" } else { "" }, url.rsplit('/').next().unwrap_or(""), query));
    if validators { attr(w, "onsubmit", "javascript:return WebForm_OnSubmit();"); }
    if !c.gs("Enctype").is_empty() { attr(w, "enctype", c.gs("Enctype")); }
    for (k, v) in c.f("$Attributes").map(|m| m.pairs()).unwrap_or_default() { attr(w, &k.to_display_string(), v.to_display_string()); }
    let d = c.gs("DefaultButton");
    if !d.is_empty() { let b = tree::find_control(vm, &vm.web.page.clone(), &d)?; attr(w, "onkeypress", format!("javascript:return WebForm_FireDefaultButton(event, '{}')", client_id(&b))); vm.web.scripts.web_forms = true; }
    attr(w, "id", client_id(c));
    Ok(())
}

/// HtmlControl.RenderAttributes: writes ` name="value"` pairs as text.
pub fn write_attributes(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let t = super::render::new_writer();
    if short(c) == "HtmlForm" {
        form_attributes(vm, c, &t)?;
    } else {
        for (k, v) in c.f("$Attributes").map(|m| m.pairs()).unwrap_or_default() { attr(&t, &k.to_display_string(), v.to_display_string()); }
    }
    for (k, v) in super::render::with(&t, |d| std::mem::take(&mut d.attrs)).unwrap_or_default() {
        raw(w, &format!(" {}=\"{}\"", k, super::render::ea(&v)));
    }
    Ok(())
}

/// Page state for a hidden field, encrypted when the site asks for it.
pub fn hide(vm: &mut Vm, v: &Value) -> R<String> {
    if super::services::encrypt_state(vm) { state::seal_secret(v) } else { Ok(state::seal(v)) }
}

pub fn form(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    // Children render first, because they register scripts and hidden fields.
    let inner = super::render::new_writer();
    children(vm, c, &inner)?;
    let validators = vm.web.scripts.arrays.iter().any(|a| a.0 == "Page_Validators") || vm.web.scripts.force_validators;
    let url = vm.web.exec_path.clone();
    let ty = vm.type_name(c);
    if vm.is_user_type(&ty) && vm.resolve_virtual(&ty, "RenderAttributes", 1, None).is_some() {
        // An application class that writes the attributes of its form itself
        raw(w, "<form");
        tree::hook(vm, c, "RenderAttributes", vec![w.clone()])?;
        raw(w, ">");
        super::render::with(w, |d| d.stack.push("form".into()));
    } else {
        form_attributes(vm, c, w)?;
        open(w, "form");
    }
    let page = vm.web.page.clone();
    let mut s = vm.web.scripts.clone();
    if validators { s.on_submit.push(("ValidatorOnSubmit".into(), "if (typeof(ValidatorOnSubmit) == \"function\" && ValidatorOnSubmit() == false) return false;".into())); s.postback = true; }
    let hidden = |n: &str, v: &str| format!("<input type=\"hidden\" name=\"{}\" id=\"{}\" value=\"{}\" />\r\n", n, n, eh(v));
    let mut top = String::from("\r\n<div class=\"aspNetHidden\">\r\n");
    let sm = !vm.web.script_manager.is_null();
    let post = s.postback || s.web_forms || sm;
    let own_hidden = |n: &str| ["_ExpandState", "_SelectedNode", "_PopulateLog"].iter().any(|x| n.ends_with(x));
    for (n, v) in s.hidden.iter().filter(|h| h.0 != "__PREVIOUSPAGE" && !own_hidden(&h.0)) { top.push_str(&hidden(n, v)); }
    if s.focus_script { top.push_str(&hidden("__LASTFOCUS", "")); }
    if post { top.push_str(&hidden("__EVENTTARGET", "")); top.push_str(&hidden("__EVENTARGUMENT", "")); }
    if s.last_focus && !s.focus_script { top.push_str(&hidden("__LASTFOCUS", "")); }
    for (n, v) in s.hidden.iter().filter(|h| own_hidden(&h.0)) { top.push_str(&hidden(n, v)); }
    top.push_str(&hidden("__VIEWSTATE", &page.f("$$viewstate").to_display_string()));
    top.push_str("</div>\r\n");
    raw(w, &top);
    if post { raw(w, &tag(&POSTBACK.replace("{0}", &client_id(c)))); }
    if s.web_forms || post && sm { raw(w, &include(&resource("WebForms.js"))); }
    if validators { raw(w, &include(&resource("WebUIValidation.js"))); }
    if s.focus_script { raw(w, &include(&resource("Focus.js"))); }
    for (_, u) in &s.includes { raw(w, &match u.strip_prefix("js:") { Some(j) => tag(j), None => include(u) }); }
    let blocks: String = s.blocks.iter().filter(|b| !b.1.starts_with('<')).map(|b| b.1.as_str()).collect();
    if !blocks.is_empty() { raw(w, &tag(&blocks)); }
    for b in s.blocks.iter().filter(|b| b.1.starts_with('<')) { raw(w, &b.1); }
    if !s.on_submit.is_empty() { raw(w, &tag(&format!("function WebForm_OnSubmit() {{\r\n{}\r\nreturn true;\r\n}}\r\n", s.on_submit.iter().map(|x| x.1.as_str()).collect::<String>()))); }
    let mut mid = String::from("\r\n<div class=\"aspNetHidden\">\r\n");
    let mut h: u32 = 0x811c9dc5;
    for b in url.to_ascii_lowercase().bytes() { h = (h ^ b as u32).wrapping_mul(0x01000193); }
    mid.push_str(&hidden("__VIEWSTATEGENERATOR", &format!("{:08X}", h)));
    if super::services::encrypt_state(vm) { mid.push_str(&hidden("__VIEWSTATEENCRYPTED", "")); }
    mid.push_str(&hidden("__EVENTVALIDATION", &hide(vm, &Value::list(s.allowed.iter().map(|a| Value::str(a.as_str())).collect()))?));
    if let Some(p) = s.hidden.iter().find(|h| h.0 == "__PREVIOUSPAGE") { mid.push_str(&hidden(&p.0, &p.1)); }
    mid.push_str("</div>\r\n");
    raw(w, &mid);
    raw(w, &super::render::text(&inner));
    if s.web_forms_late && !s.web_forms && !(post && sm) { raw(w, &include(&resource("WebForms.js"))); }
    raw(w, &end_scripts(&s));
    close(w);
    Ok(())
}

/// Array declarations, expando attributes and startup scripts at the end of the form.
fn end_scripts(s: &Scripts) -> String {
    let mut out = String::new();
    if !s.arrays.is_empty() {
        let mut a: Vec<_> = s.arrays.iter().collect();
        a.sort_by_key(|x| x.0 == "Page_Validators");
        out.push_str(&tag(&a.iter().map(|(n, v)| format!("var {} =  new Array({});\r\n", n, v.join(", "))).collect::<String>()));
    }
    if !s.expandos.is_empty() {
        let mut t = String::new();
        for (id, list) in &s.expandos {
            t.push_str(&format!("var {0} = document.all ? document.all[\"{0}\"] : document.getElementById(\"{0}\");\r\n", id));
            for (k, v) in list { t.push_str(&format!("{}.{} = \"{}\";\r\n", id, k, js(v))); }
        }
        out.push_str(&tag(&t));
    }
    let mut plain: String = s.startup.iter().filter(|x| !x.1.starts_with('<')).map(|x| x.1.as_str()).collect();
    if s.arrays.iter().any(|a| a.0 == "Page_Validators") || s.force_validators {
        plain = format!("\r\nvar Page_ValidationActive = false;\r\nif (typeof(ValidatorOnLoad) == \"function\") {{\r\n    ValidatorOnLoad();\r\n}}\r\n\r\nfunction ValidatorOnSubmit() {{\r\n    if (Page_ValidationActive) {{\r\n        return ValidatorCommonOnSubmit();\r\n    }}\r\n    else {{\r\n        return true;\r\n    }}\r\n}}\r\n{}", plain);
    }
    if !plain.is_empty() { out.push_str(&tag(&plain)); }
    for x in s.startup.iter().filter(|x| x.1.starts_with('<')) { out.push_str(&x.1); }
    out
}

// ---- ClientScriptManager ----

fn register(list: &mut Vec<(String, String)>, key: String, script: String) {
    if !list.iter().any(|x| x.0 == key) { list.push((key, script)); }
}

pub fn method(vm: &mut Vm, c: &Value, sh: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    match sh {
        // Who asks wants to register them again for the page. They already belong to the page here.
        "ScriptManager" if name.starts_with("GetRegistered") => Some(Ok(Value::list(vec![]))),
        "ClientScriptManager" | "Page" => {
            let typed = !a.is_empty() && a.len() >= 3;
            match name {
                "RegisterStartupScript" | "RegisterClientScriptBlock" | "RegisterOnSubmitStatement" => {
                    let (key, script) = if typed { (format!("{}|{}", s(0), s(1)), s(2)) } else { (s(0), s(1)) };
                    let script = if name == "RegisterOnSubmitStatement" || a.get(3).map(|v| v.as_bool()).unwrap_or(false) || script.trim_start().starts_with('<') { script } else { script };
                    let l = &mut vm.web.scripts;
                    register(match name { "RegisterStartupScript" => &mut l.startup, "RegisterClientScriptBlock" => &mut l.blocks, _ => &mut l.on_submit }, key, script);
                }
                "RegisterClientScriptInclude" | "RegisterClientScriptResource" => { let (k, u) = if name.ends_with("Resource") { (s(1), resource(&s(1))) } else if typed { (s(1), s(2)) } else { (s(0), s(1)) }; register(&mut vm.web.scripts.includes, k, u); }
                "RegisterHiddenField" => register(&mut vm.web.scripts.hidden, s(0), s(1)),
                "RegisterArrayDeclaration" => push_array(&mut vm.web.scripts, &s(0), s(1)),
                "RegisterExpandoAttribute" => { let l = &mut vm.web.scripts.expandos; match l.iter_mut().find(|x| x.0 == s(0)) { Some(x) => x.1.push((s(1), s(2))), None => l.push((s(0), vec![(s(1), s(2))])) } }
                "IsStartupScriptRegistered" | "IsClientScriptBlockRegistered" | "IsClientScriptIncludeRegistered" => { let k = if a.len() > 1 { format!("{}|{}", s(0), s(1)) } else { s(0) }; let l = &vm.web.scripts; let l = match name { "IsStartupScriptRegistered" => &l.startup, "IsClientScriptBlockRegistered" => &l.blocks, _ => &l.includes }; return Some(Ok(Value::Bool(l.iter().any(|x| x.0 == k)))); }
                "GetPostBackEventReference" | "GetPostBackClientHyperlink" | "GetPostBackClientEvent" => {
                    let (t, arg) = if short(&a[0]) == "PostBackOptions" { (a[0].get("TargetControl"), a[0].gs("Argument")) } else { (a[0].clone(), s(1)) };
                    let r = post_ref(vm, &unique_id(&t), &arg);
                    return Some(Ok(Value::Str(if name.ends_with("Hyperlink") { format!("javascript:{}", r).into() } else { r.into() })));
                }
                "GetWebResourceUrl" => return Some(Ok(Value::str(resource(&s(1))))),
                "RegisterForEventValidation" | "ValidateEvent" => {}
                _ => return None,
            }
            Some(Ok(Value::Null))
        }
        "UpdatePanel" => match name {
            "Update" => { c.setf("$$update", Value::Bool(true)); Some(Ok(Value::Null)) }
            "CreateChildControls" => Some((|| { if kids(c).is_empty() { let h = tree::new_control("System.Web.UI.Control"); tree::instantiate(vm, &c.get("ContentTemplate"), &h)?; tree::add_child(vm, c, &h, None)?; } Ok(Value::Null) })()),
            _ => None,
        },
        "UpdateProgress" if name == "CreateChildControls" => Some(tree::instantiate(vm, &c.get("ProgressTemplate"), c).map(|_| Value::Null)),
        "ScriptManager" => match name {
            "RegisterAsyncPostBackControl" | "RegisterPostBackControl" => { let k = if name.contains("Async") { "$$async" } else { "$$sync" }; if c.f(k).is_null() { c.setf(k, Value::list(vec![])); } c.f(k).edit_items(|l| l.push(a[0].clone())); Some(Ok(Value::Null)) }
            "SetFocus" => { let id = if a[0].is_str() { s(0) } else { client_id(&a[0]) }; vm.web.scripts.startup.push(("focus".into(), format!("WebForm_AutoFocus('{}');", id))); Some(Ok(Value::Null)) }
            "get_IsInAsyncPostBack" => Some(Ok(Value::Bool(vm.web.async_target.is_some()))),
            _ => None,
        },
        _ => None,
    }
}

pub fn script_manager_static(vm: &mut Vm, name: &str, a: &[Value]) -> Option<R<Value>> {
    match name {
        "GetCurrent" => Some(Ok(vm.web.script_manager.clone())),

        _ => None,
    }
    // The static methods name the control or page first.
    .or_else(|| { let c = Value::managed("System.Web.UI.ClientScriptManager"); let a = if name.starts_with("Register") && a.first().map(|x| x.is_managed()).unwrap_or(false) { &a[1..] } else { a }; method(vm, &c, "ClientScriptManager", name, a) })
}

// ---- ScriptManager and partial rendering ----

pub fn detect_async(vm: &mut Vm) {
    let on = Request::header("X-MicrosoftAjax").map(|h| h.contains("Delta=true")).unwrap_or(false) || crate::obj::nv_get(&vm.web.form, "__ASYNCPOST").is_some();
    vm.web.async_target = on.then(String::new);
}

pub fn pre_render(vm: &mut Vm, c: &Value, sh: &str) -> R<()> {
    match sh {
        "ScriptManager" if !c.gb("EnablePartialRendering") => {}
        "ScriptManager" => {
            c.set("IsInAsyncPostBack", Value::Bool(vm.web.async_target.is_some()));
            let debug = super::services::debugging(vm);
            let s = &mut vm.web.scripts;
            register(&mut s.includes, "MicrosoftAjax.js".into(), format!("/ScriptResource.axd?d=MicrosoftAjax.js{}", version()));
            if debug { register(&mut s.includes, "ajax-check".into(), "js:if (typeof(Sys) === 'undefined') throw new Error('ASP.NET Ajax client-side framework failed to load.');\r\n".into()); }
            register(&mut s.includes, "MicrosoftAjaxWebForms.js".into(), format!("/ScriptResource.axd?d=MicrosoftAjaxWebForms.js{}", version()));
        }
        "UpdateProgress" => {
            let t = c.gs("AssociatedUpdatePanelID");
            let p = if t.is_empty() { "null".into() } else { let p = find_near(vm, c, &t)?; format!("\"{}\"", client_id(&p)) };
            vm.web.scripts.startup.push((format!("progress{}", client_id(c)), format!("Sys.Application.add_init(function() {{\r\n    $create(Sys.UI._UpdateProgress, {{\"associatedUpdatePanelId\":{},\"displayAfter\":{},\"dynamicLayout\":{}}}, null, null, $get(\"{}\"));\r\n}});\r\n", p, c.gs("DisplayAfter"), c.gb("DynamicLayout"), client_id(c))));
        }
        "Timer" => {
            let id = unique_id(c);
            post_ref(vm, &id, "");
            register(&mut vm.web.scripts.includes, "MicrosoftAjaxTimer.js".into(), format!("/ScriptResource.axd?d=MicrosoftAjaxTimer.js{}", version()));
            vm.web.scripts.startup.push((format!("timer{}", client_id(c)), format!("Sys.Application.add_init(function() {{\r\n    $create(Sys.UI._Timer, {{\"enabled\":{},\"interval\":{},\"uniqueID\":\"{}\"}}, null, null, $get(\"{}\"));\r\n}});\r\n", c.gb("Enabled"), c.gs("Interval"), unique_id(c), client_id(c))));
        }
        _ => {}
    }
    Ok(())
}

fn panels(vm: &Vm) -> Vec<Value> {
    let mut l = Vec::new();
    tree::walk(&vm.web.page.clone(), &mut |c| if short(c) == "UpdatePanel" && c.gb("Visible") { l.push(c.clone()) });
    l
}

fn triggers(vm: &mut Vm, sync: bool) -> R<Vec<Value>> {
    let mut out = Vec::new();
    let sm = vm.web.script_manager.clone();
    out.extend(sm.f(if sync { "$$sync" } else { "$$async" }).items());
    for p in panels(vm) {
        for t in p.f("$Triggers").items() {
            if (short(&t) == "PostBackTrigger") == sync { let c = find_near(vm, &p, &t.gs("ControlID"))?; if c.is_null() { return crate::vm::throw("System.InvalidOperationException", format!("A control with ID '{}' could not be found for the trigger in UpdatePanel '{}'.", t.gs("ControlID"), p.gs("ID"))); } out.push(c); }
        }
    }
    Ok(out)
}

pub fn render(vm: &mut Vm, c: &Value, sh: &str, w: &Value) -> R<bool> {
    match sh {
        "ScriptManager" if !c.gb("EnablePartialRendering") => {}
        "ScriptManager" => {
            let quote = |l: Vec<String>| l.iter().map(|x| format!("'{}'", x)).collect::<Vec<_>>().join(",");
            let mut p = Vec::new();
            for u in panels(vm) { p.push(format!("{}{}", if u.gb("ChildrenAsTriggers") { 't' } else { 'f' }, unique_id(&u))); p.push(client_id(&u)); }
            let pairs = |l: Vec<Value>| l.iter().flat_map(|c| [unique_id(c), client_id(c)]).collect::<Vec<_>>();
            let (a, s) = (pairs(triggers(vm, false)?), pairs(triggers(vm, true)?));
            let master = if vm.web.page.f("$$master").is_null() { String::new() } else { "ctl00".into() };
            let form = client_id(&vm.web.form_control.clone());
            raw(w, &tag(&format!("Sys.WebForms.PageRequestManager._initialize('{}', '{}', [{}], [{}], [{}], {}, '{}');\r\n", unique_id(c), form, quote(p), quote(a), quote(s), c.gs("AsyncPostBackTimeout"), master)));
            vm.web.scripts.postback = true;
            // Script files listed in markup load between the two framework files.
            let refs: Vec<String> = c.f("$Scripts").items().iter().map(|r| r.gs("Path")).filter(|p| !p.is_empty()).collect();
            for (i, r) in refs.into_iter().enumerate() { let u = client_url(vm, &r); let at = vm.web.scripts.includes.iter().position(|x| x.0 == "MicrosoftAjaxWebForms.js").map(|p| p + 1 + i).unwrap_or(0); vm.web.scripts.includes.insert(at, (r, u)); }
        }
        "ScriptManagerProxy" => {}
        "UpdatePanel" => {
            attr(w, "id", client_id(c));
            for (k, v) in c.f("$Attributes").map(|m| m.pairs()).unwrap_or_default() { attr(w, &k.to_display_string(), v.to_display_string()); }
            open(w, if c.gi("RenderMode") == 1 { "span" } else { "div" });
            let inner = super::render::new_writer();
            children(vm, c, &inner)?;
            let t = super::render::text(&inner);
            c.setf("$$html", Value::str(t.clone()));
            raw(w, &t);
            close(w);
        }
        "UpdateProgress" => { attr(w, "id", client_id(c)); if c.gb("DynamicLayout") { sty(w, "display", "none"); } else { sty(w, "visibility", "hidden"); sty(w, "display", "block"); } open(w, "div"); children(vm, c, w)?; close(w); }
        "Timer" => { attr(w, "id", client_id(c)); sty(w, "visibility", "hidden"); sty(w, "display", "none"); open(w, "span"); close(w); }
        "ValidationSummary" => super::render::summary(vm, c, w)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// Turns a full page into the delta format that the client library reads: length|type|id|content|
pub fn finish_async(vm: &mut Vm, html: String) -> R<String> {
    if vm.web.async_target.is_none() || vm.web.script_manager.is_null() {
        return Ok(html);
    }
    let target = crate::obj::nv_get(&vm.web.form, "__EVENTTARGET").filter(|t| !t.is_empty()).or_else(|| vm.web.form.map(|m| m.pairs().iter().map(|p| p.0.to_display_string()).filter(|k| !k.starts_with("__")).last()).flatten()).unwrap_or_default();
    let mut from = super::page::by_unique_id(vm, &vm.web.page.clone(), &target)?;
    // The clicked button is the last posted name that is not a data field.
    if crate::obj::nv_get(&vm.web.form, "__EVENTTARGET").unwrap_or_default().is_empty() {
        let keys: Vec<String> = vm.web.form.map(|m| m.pairs().iter().map(|p| p.0.to_display_string()).collect()).unwrap_or_default();
        for k in keys { let c = super::page::by_unique_id(vm, &vm.web.page.clone(), k.strip_suffix(".x").unwrap_or(&k))?; if matches!(short(&c).as_str(), "Button" | "ImageButton") { from = c; } }
    }
    let mut out = String::new();
    let mut part = |ty: &str, id: &str, body: &str| out.push_str(&format!("{}|{}|{}|{}|", body.encode_utf16().count(), ty, id, body));
    let mut ids = (Vec::new(), Vec::new());
    let pair = |c: &Value| format!("{},{}", unique_id(c), client_id(c));
    // The client names the panel that contains the source: panel|source.
    let named = crate::obj::nv_get(&vm.web.form, &unique_id(&vm.web.script_manager)).and_then(|v| v.split('|').next().map(String::from)).unwrap_or_default();
    for p in panels(vm) {
        let mut inside = false;
        let mut n = from.clone();
        while !n.is_null() { if n.same(&p) { inside = !from.same(&p); break; } n = n.f("$$parent"); }
        let mut hit = p.gi("UpdateMode") == 0 || p.f("$$update").as_bool() || inside && p.gb("ChildrenAsTriggers");
        hit |= unique_id(&p) == named;
        for t in p.f("$Triggers").items() { if short(&t) == "AsyncPostBackTrigger" { let c = find_near(vm, &p, &t.gs("ControlID"))?; hit |= c.same(&from); } }
        ids.1.push(format!("{}{}", if p.gb("ChildrenAsTriggers") { 't' } else { 'f' }, pair(&p)));
        if hit { part("updatePanel", &client_id(&p), &p.f("$$html").to_display_string()); ids.0.push(pair(&p)); }
    }
    let vs = vm.web.page.f("$$viewstate").to_display_string();
    part("hiddenField", "__EVENTTARGET", "");
    part("hiddenField", "__EVENTARGUMENT", "");
    part("hiddenField", "__VIEWSTATE", &vs);
    let a: Vec<String> = triggers(vm, false)?.iter().map(pair).collect();
    let s: Vec<String> = triggers(vm, true)?.iter().map(pair).collect();
    part("asyncPostBackControlIDs", "", &a.join(","));
    part("postBackControlIDs", "", &s.join(","));
    part("updatePanelIDs", "", &ids.1.join(","));
    part("childUpdatePanelIDs", "", "");
    part("panelsToRefreshIDs", "", &ids.0.join(","));
    part("asyncPostBackTimeout", "", &vm.web.script_manager.gs("AsyncPostBackTimeout"));
    let action = format!("./{}", vm.web.path.rsplit('/').next().unwrap_or(""));
    part("formAction", "", &action);
    part("pageTitle", "", &vm.web.page.gs("Title"));
    for (_, x) in vm.web.scripts.startup.clone() { if !x.starts_with("Sys.Application.add_init") { part("scriptStartupBlock", "ScriptContentNoTags", &x); } }
    Response::set_content_type("text/plain; charset=utf-8");
    let _ = props::item_text;
    Ok(out)
}

/// Browsers keep the scripts for a day, so the address changes with their content.
fn version() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        let all = [include_str!("client/ajax.js"), include_str!("client/validation.js"), include_str!("client/webforms.js")].concat();
        format!("&t={:x}", all.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)))
    })
}
pub fn serve_resource(path: &str) -> bool {
    let d = Request::query("d");
    let l = path.to_ascii_lowercase();
    if !l.ends_with("webresource.axd") && !l.ends_with("scriptresource.axd") { return false; }
    Response::set_cache_control("public, max-age=86400");
    if d.ends_with(".gif") {
        // Tree and menu glyphs are small SVG images.
        let shape = match d.trim_end_matches(".gif") { "minus" => "M4 8h8", "plus" => "M4 8h8M8 4v8", "arrow" => "M6 4l4 4-4 4", "arrowdown" => "M4 6l4 4 4-4", _ => "" };
        Response::set_content_type("image/svg+xml");
        Response::write(format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\"><path d=\"{}\" fill=\"none\" stroke=\"#5d6b79\" stroke-width=\"1.5\"/></svg>", shape));
        return true;
    }
    Response::set_content_type("application/x-javascript; charset=utf-8");
    Response::write(match d.as_str() {
        "WebUIValidation.js" => include_str!("client/validation.js"),
        "TreeView.js" | "Menu.js" | "MenuStandards.js" | "Focus.js" => "// Included in WebForms.js.",
        "MicrosoftAjax.js" => include_str!("client/ajax.js"),
        "MicrosoftAjaxWebForms.js" | "MicrosoftAjaxTimer.js" => "// Included in MicrosoftAjax.js.",
        _ => include_str!("client/webforms.js"),
    });
    true
}