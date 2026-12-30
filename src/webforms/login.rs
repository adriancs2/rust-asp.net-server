//! Membership and role providers, the login controls, Wizard and CreateUserWizard, and Web Parts.
use super::props::{self, collection};
use super::render::{self, add_style, attr, close, eh, open, raw, sty};
use super::services::{self, client_url, default_url, login_url, redirect, sign_in, sign_out};
use super::tree::{self, add_child, args, client_id, enabled, event_args, instantiate, kids, new_control, raise, set_tracked, short, unique_id, wc, R};
use super::{hook, nav, types, validate};
use crate::obj;
use crate::text::Name;
use crate::value::{RefTarget, Value};
use crate::vm::{throw, Vm};

// ---- Providers ----

/// The default provider of `membership` or `roleManager`, created from Web.config on first use.
pub fn provider(vm: &mut Vm, section: &str) -> R<Value> {
    if let Some(p) = vm.web.providers.get(section) {
        return Ok(p.clone());
    }
    let c = services::config(vm);
    let path = format!("system.web/{}", section);
    let Some(s) = c.select(&path).into_iter().next() else { return Ok(Value::Null) };
    if section == "roleManager" && s.attr("enabled") != Some("true") {
        return Ok(Value::Null);
    }
    let name = s.attr("defaultProvider").unwrap_or("").to_string();
    let Some(e) = s.select("providers/add").into_iter().find(|e| e.attr("name") == Some(&name)) else {
        return throw("System.Configuration.ConfigurationErrorsException", format!("Default provider '{}' was not found.", name));
    };
    let ty = e.attr("type").unwrap_or("").split(',').next().unwrap_or("").trim().to_string();
    let cfg = obj::name_values(e.attrs.iter().filter(|a| !matches!(a.0.as_str(), "name" | "type")).cloned());
    if ty == super::membership::SQL {
        let p = super::membership::create(vm, &name, &cfg)?;
        vm.web.providers.insert(section.into(), p.clone());
        return Ok(p);
    }
    if !vm.is_user_type(&ty) {
        return super::unimplemented(&ty, "Initialize");
    }
    let p = vm.new_object(&ty, vec![])?;
    vm.call_method(&p, "Initialize", vec![Value::str(name.as_str()), cfg])?;
    vm.web.providers.insert(section.into(), p.clone());
    Ok(p)
}

fn membership(vm: &mut Vm) -> R<Value> {
    let p = provider(vm, "membership")?;
    if p.is_null() { return throw("System.Configuration.ConfigurationErrorsException", "No membership provider is configured."); }
    Ok(p)
}

/// Members of ProviderBase, MembershipProvider and RoleProvider that are not abstract.
pub fn provider_base(_vm: &mut Vm, _class: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    Some(Ok(match name {
        ".ctor" => Value::Null,
        "Initialize" => { a[0].set("Name", a[1].clone()); if let Some(d) = obj::nv_get(&a[2], "description") { a[0].set("Description", Value::str(d)); } Value::Null }
        "get_Name" | "get_Description" => a[0].get(&name[4..]),
        "OnValidatingPassword" => Value::Null,
        _ => return None,
    }))
}

/// Calls a provider method whose last parameter is `out`.
fn with_out(vm: &mut Vm, p: &Value, name: &str, mut a: Vec<Value>) -> R<(Value, Value)> {
    let slot = (Name::new("$out"), Name::new(name));
    vm.statics.insert(slot, Value::I4(0));
    a.push(Value::Ref(RefTarget::StaticField(slot.0, slot.1)));
    let r = vm.call_method(p, name, a)?;
    Ok((r, vm.statics.remove(&slot).unwrap_or(Value::Null)))
}

fn find_user(vm: &mut Vm, name: &str) -> R<Value> {
    let p = membership(vm)?;
    let ty = vm.type_name(&p);
    let sig = [Name::new("System.String"), Name::new("System.Boolean")];
    match vm.resolve_virtual(&ty, "GetUser", 2, Some(&sig)) {
        Some((asm_id, m)) => Ok(vm.exec_method_def(asm_id, m, vec![p, Value::str(name), Value::Bool(false)])?.unwrap_or(Value::Null)),
        None => Ok(Value::Null),
    }
}

pub fn statics(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let nil = || Some(Ok(Value::Null));
    match class {
        "System.Web.SiteMap" => nav::site_map_static(vm, name),
        "System.Web.Security.Membership" => {
            let p = match membership(vm) { Ok(p) => p, Err(e) => return Some(Err(e)) };
            Some(match name {
                "get_Provider" => Ok(p),
                "GetAllUsers" => with_out(vm, &p, name, vec![Value::I4(0), Value::I4(i32::MAX)]).map(|r| r.0),
                "GeneratePassword" => Ok(Value::str(super::membership::generate_password(a[0].as_i32().clamp(1, 128) as usize, a[1].as_i32().max(0) as usize))),
                "GetUser" if vm.type_name(&p) == super::membership::SQL => {
                    let (who, touch) = match a { [] => (Value::Null, true), [v] if !v.is_str() => (Value::Null, v.as_bool()), [v] => (v.clone(), false), [v, t, ..] => (v.clone(), t.as_bool()) };
                    let who = if who.is_null() { Value::str(vm.web.user.clone().unwrap_or_default()) } else { who };
                    vm.call_method(&p, "GetUser", vec![who, Value::Bool(touch)])
                }
                "GetUser" => { let u = if a.is_empty() || !a[0].is_str() { vm.web.user.clone().unwrap_or_default() } else { s(0) }; find_user(vm, &u) }
                "CreateUser" if a.len() >= 6 => { let mut x = a.to_vec(); if x.len() == 6 || matches!(x.get(6), Some(Value::Ref(_))) { x.insert(6, Value::Null); } vm.call_method(&p, name, x) }
                "CreateUser" => create_user(vm, &s(0), &s(1), &s(2), &s(3), &s(4)).map(|r| r.0),
                "DeleteUser" => vm.call_method(&p, name, vec![a[0].clone(), Value::Bool(true)]),
                "ValidateUser" | "GetUserNameByEmail" | "UpdateUser" => vm.call_method(&p, name, a.to_vec()),
                n if n.starts_with("get_") => vm.call_method(&p, n, vec![]),
                _ => return None,
            })
        }
        "System.Web.Security.Roles" => {
            let p = match provider(vm, "roleManager") { Ok(p) => p, Err(e) => return Some(Err(e)) };
            if name == "get_Enabled" { return Some(Ok(Value::Bool(!p.is_null()))); }
            let me = Value::str(vm.web.user.clone().unwrap_or_default());
            Some(match (name, a.len()) {
                ("IsUserInRole", 1) => vm.call_method(&p, name, vec![me, a[0].clone()]),
                ("GetRolesForUser", 0) => vm.call_method(&p, name, vec![me]),
                ("GetRolesForUser", _) if s(0).is_empty() => Ok(Value::array("System.String", vec![])),
                _ => vm.call_method(&p, name, a.to_vec()),
            })
        }
        "System.Web.Security.FormsAuthentication" => match name {
            "SignOut" => { sign_out(vm); nil() }
            "SetAuthCookie" => { sign_in(vm, &s(0), a[1].as_bool()); nil() }
            "RedirectFromLoginPage" => { sign_in(vm, &s(0), a[1].as_bool()); let u = return_url(vm); Some(Err(redirect(vm, &u))) }
            "RedirectToLoginPage" => { let u = login_redirect(vm); Some(Err(redirect(vm, &u))) }
            "get_LoginUrl" => Some(Ok(Value::str(login_url(vm)))),
            "get_DefaultUrl" => Some(Ok(Value::str(default_url(vm)))),
            "GetRedirectUrl" => Some(Ok(Value::str(return_url(vm)))),
            _ => None,
        },
        _ => None,
    }
}

/// ReturnUrl from the query string when it stays on this site, otherwise the default URL.
fn return_url(vm: &mut Vm) -> String {
    let u = obj::nv_get(&vm.web.query, "ReturnUrl").unwrap_or_default();
    if u.starts_with('/') && !u.starts_with("//") && !u.starts_with("/\\") { u } else { default_url(vm) }
}

fn login_redirect(vm: &mut Vm) -> String {
    let here = rusthttp::Request::raw_url();
    let mut q = String::new();
    for b in here.bytes() { match b { b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => q.push(b as char), b => q.push_str(&format!("%{:02x}", b)) } }
    format!("{}?ReturnUrl={}", login_url(vm), q)
}

fn create_user(vm: &mut Vm, user: &str, pass: &str, mail: &str, q: &str, ans: &str) -> R<(Value, i64)> {
    let p = membership(vm)?;
    let opt = |s: &str| if s.is_empty() { Value::Null } else { Value::str(s) };
    let (u, st) = with_out(vm, &p, "CreateUser", vec![Value::str(user), Value::str(pass), opt(mail), opt(q), opt(ans), Value::Bool(true), Value::Null])?;
    Ok((u, st.as_i64()))
}

// ---- Building blocks of the login forms ----

fn text_box(vm: &mut Vm, holder: &Value, id: &str, password: bool, value: Value) -> R<Value> {
    let t = new_control(&wc("TextBox"));
    t.set("ID", Value::str(id));
    if password { t.set("TextMode", Value::I4(2)); } else if !value.is_null() { t.set("Text", value); }
    add_child(vm, holder, &t, None)?;
    Ok(t)
}

fn required(vm: &mut Vm, holder: &Value, target: &str, message: &str, group: &str) -> R<()> {
    let v = new_control(&wc("RequiredFieldValidator"));
    for (k, x) in [("ID", format!("{}Required", target)), ("ControlToValidate", target.into()), ("ErrorMessage", message.into()), ("ToolTip", message.into()), ("Text", "*".into()), ("ValidationGroup", group.into())] { v.set(k, Value::str(x)); }
    add_child(vm, holder, &v, None)
}

fn button(vm: &mut Vm, holder: &Value, c: &Value, id: &str, text: &str, cmd: &str, group: Option<&str>, style: &str) -> R<Value> {
    let b = new_control(&wc("Button"));
    for (k, v) in [("ID", id), ("Text", text), ("CommandName", cmd)] { b.set(k, Value::str(v)); }
    match group { Some(g) => b.set("ValidationGroup", Value::str(g)), None => b.set("CausesValidation", Value::Bool(false)) }
    let s = c.f(&format!("${}", style));
    if !s.is_null() { b.setf("$$style", s); }
    add_child(vm, holder, &b, None)?;
    Ok(b)
}

fn part(holder: &Value, id: &str) -> Value {
    kids(holder).into_iter().find(|k| k.gs("ID") == id).unwrap_or(Value::Null)
}

/// Copies late styles, then renders one named child.
fn show(vm: &mut Vm, holder: &Value, id: &str, w: &Value) -> R<()> {
    let k = part(holder, id);
    if k.is_null() { return Ok(()); }
    let s = k.f("$$style");
    if !s.is_null() { render::copy_style(vm, &s, &k, true); }
    render::control(vm, &k, w)
}

fn holder(vm: &mut Vm, c: &Value, id: &str) -> R<Value> {
    let h = new_control(&wc("CompositeControl"));
    h.set("ID", Value::str(id));
    h.setf("$$made", Value::Bool(true));
    add_child(vm, c, &h, None)?;
    Ok(h)
}

fn cell(w: &Value, align: &str, span: i32, style: &Value) {
    if !align.is_empty() { attr(w, "align", align); }
    if span > 1 { attr(w, "colspan", span.to_string()); }
    add_style(w, style);
    open(w, "td");
}

fn text_row(w: &Value, text: &str, align: &str, style: &Value) {
    if text.is_empty() { return; }
    open(w, "tr");
    cell(w, align, 2, style);
    raw(w, text);
    close(w);
    close(w);
}

fn label(w: &Value, target: &Value, text: &str) {
    attr(w, "for", client_id(target));
    open(w, "label");
    raw(w, text);
    close(w);
}

fn field_row(vm: &mut Vm, c: &Value, h: &Value, w: &Value, id: &str, text: &str) -> R<()> {
    let t = part(h, id);
    if t.is_null() { return Ok(()); }
    open(w, "tr");
    cell(w, "right", 1, &c.f("$LabelStyle"));
    label(w, &t, text);
    close(w);
    open(w, "td");
    let s = c.f("$TextBoxStyle");
    if !s.is_null() { render::copy_style(vm, &s, &t, true); }
    render::control(vm, &t, w)?;
    show(vm, h, &format!("{}Required", id), w)?;
    close(w);
    close(w);
    Ok(())
}

/// The outer one-cell table that the login controls share.
fn frame(vm: &mut Vm, c: &Value, w: &Value, body: &mut dyn FnMut(&mut Vm) -> R<()>) -> R<()> {
    attr(w, "cellspacing", "0");
    let p = c.gi("BorderPadding");
    attr(w, "cellpadding", p.to_string());
    if !c.gs("ID").is_empty() { attr(w, "id", client_id(c)); }
    add_style(w, c);
    sty(w, "border-collapse", "collapse");
    open(w, "table");
    raw(w, "<tr><td>");
    body(vm)?;
    raw(w, "</td></tr>");
    close(w);
    Ok(())
}

fn field_text(h: &Value, id: &str) -> String {
    part(h, id).gs("Text")
}

fn page_valid(vm: &Vm) -> bool {
    vm.web.validators.iter().all(|v| v.gb("IsValid"))
}

// ---- Child controls ----

/// TemplatedWizardStep: its template belongs to the step.
fn build_templated_steps(vm: &mut Vm, c: &Value) -> R<()> {
    let mut n = 3;
    for s in steps(c) {
        if short(&s) == "TemplatedWizardStep" && kids(&s).is_empty() {
            let h = new_control(&wc("CompositeControl"));
            // The framework numbers these containers after three controls of its own.
            h.setf("$$auto", Value::str(format!("ctl{:02}", n)));
            n += 1;
            h.setf("$$made", Value::Bool(true));
            instantiate(vm, &s.get("ContentTemplate"), &h)?;
            add_child(vm, &s, &h, None)?;
        }
    }
    Ok(())
}

fn build_login(vm: &mut Vm, c: &Value) -> R<()> {
    if !c.get("LayoutTemplate").is_null() { return instantiate(vm, &c.get("LayoutTemplate"), c); }
    let g = unique_id(c);
    text_box(vm, c, "UserName", false, c.get("UserNameValue"))?;
    required(vm, c, "UserName", &c.gs("UserNameRequiredErrorMessage"), &g)?;
    text_box(vm, c, "Password", true, Value::Null)?;
    required(vm, c, "Password", &c.gs("PasswordRequiredErrorMessage"), &g)?;
    if c.gb("DisplayRememberMe") {
        let r = new_control(&wc("CheckBox"));
        r.set("ID", Value::str("RememberMe"));
        r.set("Text", c.get("RememberMeText"));
        r.set("Checked", Value::Bool(c.gb("RememberMeSet")));
        add_child(vm, c, &r, None)?;
    }
    button(vm, c, c, "LoginButton", &c.gs("LoginButtonText"), "Login", Some(&g), "LoginButtonStyle")?;
    if !c.gs("CreateUserUrl").is_empty() {
        let l = new_control(&wc("HyperLink"));
        l.set("ID", Value::str("CreateUserLink"));
        l.set("Text", c.get("CreateUserText"));
        l.set("NavigateUrl", c.get("CreateUserUrl"));
        add_child(vm, c, &l, None)?;
    }
    Ok(())
}

fn build_recovery(vm: &mut Vm, c: &Value) -> R<()> {
    let g = unique_id(c);
    let h = holder(vm, c, "UserNameContainerID")?;
    text_box(vm, &h, "UserName", false, Value::Null)?;
    required(vm, &h, "UserName", &c.gs("UserNameRequiredErrorMessage"), &g)?;
    button(vm, &h, c, "SubmitButton", &c.gs("SubmitButtonText"), "Submit", Some(&g), "SubmitButtonStyle")?;
    let q = holder(vm, c, "QuestionContainerID")?;
    text_box(vm, &q, "Answer", false, Value::Null)?;
    required(vm, &q, "Answer", &c.gs("AnswerRequiredErrorMessage"), &g)?;
    button(vm, &q, c, "SubmitButton", &c.gs("SubmitButtonText"), "Submit", Some(&g), "SubmitButtonStyle")?;
    recovery_view(c);
    Ok(())
}

fn recovery_view(c: &Value) {
    let v = c.gi("ViewValue");
    part(c, "UserNameContainerID").set("Visible", Value::Bool(v == 0));
    part(c, "QuestionContainerID").set("Visible", Value::Bool(v == 1));
}

fn build_change(vm: &mut Vm, c: &Value) -> R<()> {
    let g = unique_id(c);
    let h = holder(vm, c, "ChangePasswordContainerID")?;
    if c.gb("DisplayUserName") { text_box(vm, &h, "UserName", false, Value::Null)?; required(vm, &h, "UserName", &c.gs("UserNameRequiredErrorMessage"), &g)?; }
    for (id, m) in [("CurrentPassword", "PasswordRequiredErrorMessage"), ("NewPassword", "NewPasswordRequiredErrorMessage"), ("ConfirmNewPassword", "ConfirmPasswordRequiredErrorMessage")] {
        text_box(vm, &h, id, true, Value::Null)?;
        required(vm, &h, id, &c.gs(m), &g)?;
    }
    compare(vm, &h, "NewPasswordCompare", "ConfirmNewPassword", "NewPassword", &c.gs("ConfirmPasswordCompareErrorMessage"), &g)?;
    button(vm, &h, c, "ChangePasswordPushButton", &c.gs("ChangePasswordButtonText"), "ChangePassword", Some(&g), "ChangePasswordButtonStyle")?;
    button(vm, &h, c, "CancelPushButton", &c.gs("CancelButtonText"), "Cancel", None, "CancelButtonStyle")?;
    let s = holder(vm, c, "SuccessContainerID")?;
    button(vm, &s, c, "ContinuePushButton", &c.gs("ContinueButtonText"), "Continue", None, "ContinueButtonStyle")?;
    let done = c.gi("ViewValue") == 1;
    h.set("Visible", Value::Bool(!done));
    s.set("Visible", Value::Bool(done));
    Ok(())
}

fn compare(vm: &mut Vm, h: &Value, id: &str, target: &str, other: &str, message: &str, g: &str) -> R<()> {
    let v = new_control(&wc("CompareValidator"));
    for (k, x) in [("ID", id), ("ControlToValidate", target), ("ControlToCompare", other), ("ErrorMessage", message), ("ValidationGroup", g)] { v.set(k, Value::str(x)); }
    v.set("Display", Value::I4(2));
    add_child(vm, h, &v, None)
}

fn build_status(vm: &mut Vm, c: &Value) -> R<()> {
    // Two logout controls and two login controls; the image versions show only with an image URL.
    for (login, image) in [(false, false), (false, true), (true, false), (true, true)] {
        let b = new_control(&wc(if image { "ImageButton" } else { "LinkButton" }));
        b.setf("$$login", Value::Bool(login));
        b.setf("$$image", Value::Bool(image));
        b.set("CausesValidation", Value::Bool(false));
        b.set("CommandName", Value::str(if login { "$login" } else { "Logout" }));
        add_child(vm, c, &b, None)?;
    }
    Ok(())
}

fn status_view(vm: &Vm, c: &Value) {
    let user = vm.web.user.is_some();
    for b in kids(c) {
        let login = b.f("$$login").as_bool();
        let img = c.gs(if login { "LoginImageUrl" } else { "LogoutImageUrl" });
        let text = c.get(if login { "LoginText" } else { "LogoutText" });
        b.set("Visible", Value::Bool(login != user && b.f("$$image").as_bool() != img.is_empty()));
        if b.f("$$image").as_bool() { b.set("ImageUrl", Value::str(img)); b.set("AlternateText", text); } else { b.set("Text", text); }
    }
}

/// Index of the LoginView template for the current user: 0 anonymous, 1 logged in, 2+ role groups.
fn login_view_index(vm: &mut Vm, c: &Value) -> R<i32> {
    if vm.web.user.is_none() { return Ok(0); }
    for (i, g) in c.f("$RoleGroups").items().iter().enumerate() {
        for r in g.get("Roles").items() { if services::in_role(vm, &r.to_display_string())? { return Ok(i as i32 + 2); } }
    }
    Ok(1)
}

fn build_login_view(vm: &mut Vm, c: &Value, i: i32) -> R<()> {
    tree::clear_children(c);
    let t = match i { 0 => c.get("AnonymousTemplate"), 1 => c.get("LoggedInTemplate"), n => c.f("$RoleGroups").items().get(n as usize - 2).map(|g| g.get("ContentTemplate")).unwrap_or(Value::Null) };
    c.setf("$$index", Value::I4(i));
    let h = new_control("System.Web.UI.Control");
    instantiate(vm, &t, &h)?;
    add_child(vm, c, &h, None)
}

// ---- Wizard ----

fn steps(c: &Value) -> Vec<Value> {
    c.f("$WizardSteps").items()
}

fn step_type(c: &Value, i: usize) -> i32 {
    // 0 Auto, 1 Complete, 2 Finish, 3 Start, 4 Step
    let l = steps(c);
    let Some(s) = l.get(i) else { return 4 };
    let t = s.gi("StepType");
    if t != 0 { return t; }
    if matches!(short(s).as_str(), "CompleteWizardStep") { return 1; }
    if i + 1 == l.len() || l.get(i + 1).map(|n| n.gi("StepType") == 1 || short(n) == "CompleteWizardStep").unwrap_or(false) { return 2; }
    if i == 0 { 3 } else { 4 }
}

fn is_register(c: &Value) -> bool {
    c.is_a("System.Web.UI.WebControls.CreateUserWizard")
}

fn build_wizard(vm: &mut Vm, c: &Value) -> R<()> {
    if is_register(c) { return build_register(vm, c); }
    build_templated_steps(vm, c)?;
    if c.gb("DisplaySideBar") {
        let b = holder(vm, c, "SideBarContainer")?;
        let l = holder(vm, &b, "SideBarList")?;
        for (i, s) in steps(c).iter().enumerate() {
            let it = new_control(&wc("DataListItem"));
            it.setf("$$display", Value::I4(i as i32));
            add_child(vm, &l, &it, None)?;
            let k = new_control(&wc("LinkButton"));
            k.set("ID", Value::str("SideBarButton"));
            let t = s.gs("Title");
            k.set("Text", Value::Str(if t.is_empty() { s.gs("ID").into() } else { t.into() }));
            k.set("CommandName", Value::str("MoveTo"));
            k.set("CommandArgument", Value::str(i.to_string()));
            k.set("CausesValidation", Value::Bool(false));
            if step_type(c, i) == 1 { k.set("Enabled", Value::Bool(false)); }
            add_child(vm, &it, &k, None)?;
        }
    }
    let g = String::new();
    let cancel = c.gb("DisplayCancelButton");
    for (id, list) in [
        ("StartNavigationTemplateContainerID", vec![("StartNextButton", "StartNextButtonText", "MoveNext", "StartNextButtonStyle")]),
        ("StepNavigationTemplateContainerID", vec![("StepPreviousButton", "StepPreviousButtonText", "MovePrevious", "StepPreviousButtonStyle"), ("StepNextButton", "StepNextButtonText", "MoveNext", "StepNextButtonStyle")]),
        ("FinishNavigationTemplateContainerID", vec![("FinishPreviousButton", "FinishPreviousButtonText", "MovePrevious", "FinishPreviousButtonStyle"), ("FinishButton", "FinishCompleteButtonText", "MoveComplete", "FinishCompleteButtonStyle")]),
    ] {
        let h = holder(vm, c, id)?;
        for (bid, text, cmd, style) in list { button(vm, &h, c, bid, &c.gs(text), cmd, if cmd == "MovePrevious" { None } else { Some(&g) }, style)?; }
        if cancel { button(vm, &h, c, "CancelButton", &c.gs("CancelButtonText"), "Cancel", None, "CancelButtonStyle")?; }
    }
    Ok(())
}

fn build_register(vm: &mut Vm, c: &Value) -> R<()> {
    let g = c.gs("ID");
    let p = membership(vm)?;
    let ask = vm.call_method(&p, "get_RequiresQuestionAndAnswer", vec![])?.as_bool();
    let h = holder(vm, c, "CreateUserStepContainer")?;
    let mail = c.gb("RequireEmail");
    for (id, m, pw, on) in [("UserName", "UserNameRequiredErrorMessage", false, true), ("Password", "PasswordRequiredErrorMessage", true, true), ("ConfirmPassword", "ConfirmPasswordRequiredErrorMessage", true, true), ("Email", "EmailRequiredErrorMessage", false, mail), ("Question", "QuestionRequiredErrorMessage", false, ask), ("Answer", "AnswerRequiredErrorMessage", false, ask)] {
        if !on { continue; }
        text_box(vm, &h, id, pw, Value::Null)?;
        required(vm, &h, id, &c.gs(m), &g)?;
    }
    compare(vm, &h, "PasswordCompare", "ConfirmPassword", "Password", &c.gs("ConfirmPasswordCompareErrorMessage"), &g)?;
    let n = holder(vm, c, "__CustomNav0")?;
    button(vm, &n, c, "StepNextButtonButton", &c.gs("CreateUserButtonText"), "CreateUser", Some(&g), "CreateUserButtonStyle")?;
    let d = holder(vm, c, "CompleteStepContainer")?;
    button(vm, &d, c, "ContinueButtonButton", &c.gs("ContinueButtonText"), "Continue", None, "ContinueButtonStyle")?;
    register_view(c);
    Ok(())
}

fn register_view(c: &Value) {
    let done = c.f("$$step").as_i32() == 1;
    for (k, on) in [("CreateUserStepContainer", !done), ("__CustomNav0", !done), ("CompleteStepContainer", done)] { part(c, k).set("Visible", Value::Bool(on)); }
}

fn show_step(c: &Value) {
    let n = c.f("$$step").as_i32();
    for (i, s) in steps(c).iter().enumerate() { s.set("Visible", Value::Bool(i as i32 == n)); }
    let t = step_type(c, n.max(0) as usize);
    for (k, want) in [("StartNavigationTemplateContainerID", 3), ("StepNavigationTemplateContainerID", 4), ("FinishNavigationTemplateContainerID", 2)] { let h = part(c, k); if !h.is_null() { h.set("Visible", Value::Bool(t == want)); } }
    if is_register(c) { register_view(c); }
}

fn move_to(vm: &mut Vm, c: &Value, n: i32) -> R<()> {
    let old = c.f("$$step");
    if !old.is_null() && old.as_i32() == n { return Ok(()); }
    let l = steps(c);
    if n < -1 || n >= l.len() as i32 { return throw("System.ArgumentOutOfRangeException", "ActiveStepIndex must be a valid step index."); }
    if let Some(s) = l.get(old.as_i32().max(0) as usize).filter(|_| !old.is_null() && old.as_i32() >= 0) { raise(vm, s, "Deactivate", event_args())?; }
    c.setf("$$step", Value::I4(n));
    let mut hist = c.f("$$history").items();
    if !old.is_null() && old.as_i32() >= 0 { hist.push(old); }
    c.setf("$$history", Value::list(hist));
    show_step(c);
    if let Some(s) = l.get(n.max(0) as usize) { raise(vm, s, "Activate", event_args())?; }
    raise(vm, c, "ActiveStepChanged", event_args())
}

fn wizard_command(vm: &mut Vm, c: &Value, cmd: &str, arg: &str) -> R<bool> {
    let cur = c.f("$$step").as_i32();
    let nav = |n: i32| args(&wc("WizardNavigationEventArgs"), &[("CurrentStepIndex", Value::I4(cur)), ("NextStepIndex", Value::I4(n))]);
    let last = steps(c).len() as i32 - 1;
    match cmd {
        "MoveNext" => { let e = nav((cur + 1).min(last)); if !page_valid(vm) { e.set("Cancel", Value::Bool(true)); } raise(vm, c, "NextButtonClick", e.clone())?; if !e.gb("Cancel") && c.f("$$step").as_i32() == cur { move_to(vm, c, (cur + 1).min(last))?; } }
        "MovePrevious" => {
            let mut to = cur - 1;
            while to > 0 && !steps(c)[to as usize].gb("AllowReturn") { to -= 1; }
            let e = nav(to);
            raise(vm, c, "PreviousButtonClick", e.clone())?;
            if !e.gb("Cancel") && c.f("$$step").as_i32() == cur && to >= 0 { move_to(vm, c, to)?; }
        }
        "MoveComplete" => {
            let e = nav((cur + 1).min(last));
            if !page_valid(vm) { e.set("Cancel", Value::Bool(true)); }
            raise(vm, c, "FinishButtonClick", e.clone())?;
            if !e.gb("Cancel") { let u = c.gs("FinishDestinationPageUrl"); if !u.is_empty() { return Err(redirect(vm, &u)); } move_to(vm, c, (cur + 1).min(last))?; }
        }
        "MoveTo" => { let n = arg.parse().unwrap_or(cur); let e = nav(n); raise(vm, c, "SideBarButtonClick", e.clone())?; if !e.gb("Cancel") { move_to(vm, c, n)?; } }
        "Cancel" => { raise(vm, c, "CancelButtonClick", event_args())?; let u = c.gs("CancelDestinationPageUrl"); if !u.is_empty() { return Err(redirect(vm, &u)); } }
        _ => return Ok(false),
    }
    Ok(true)
}

// ---- Web Parts ----

/// Runs a zone's template and keeps its controls until the WebPartManager can own them.
pub fn build_zone(vm: &mut Vm, c: &Value) -> R<()> {
    let h = new_control("System.Web.UI.Control");
    instantiate(vm, &c.get("ZoneTemplate"), &h)?;
    let l: Vec<Value> = kids(&h).into_iter().filter(|k| !short(k).contains("Literal")).collect();
    for k in &l { tree::remove_child(&h, k); }
    c.setf("$$pending", Value::list(l));
    Ok(())
}

fn adopt_parts(vm: &mut Vm, zone: &Value) -> R<()> {
    let mut m = Value::Null;
    tree::walk(&vm.web.page.clone(), &mut |c| if short(c) == "WebPartManager" { m = c.clone() });
    if m.is_null() { return throw("System.InvalidOperationException", "You must enable Web Parts by adding a WebPartManager to your page. The WebPartManager must be placed before any Web Part controls on the page."); }
    let mut parts = Vec::new();
    for k in zone.f("$$pending").items() {
        let part = if k.is_a("System.Web.UI.WebControls.WebParts.WebPart") { k.clone() } else {
            let p = new_control("System.Web.UI.WebControls.WebParts.GenericWebPart");
            p.set("ID", Value::str(format!("gwp{}", k.gs("ID"))));
            for (a, prop) in [("title", "Title"), ("description", "Description")] { if let Some(Some(t)) = k.f("$Attributes").map(|m| m.remove(&Value::str(a))) { p.set(prop, t); } }
            add_child(vm, &p, &k, None)?;
            p
        };
        part.set("ZoneID", zone.get("ID"));
        add_child(vm, &m, &part, None)?;
        parts.push(part);
    }
    zone.setf("$$pending", Value::Null);
    zone.setf("$$parts", Value::list(parts.clone()));
    let mut all = m.f("$$parts").items();
    all.extend(parts);
    m.setf("$$parts", Value::list(all));
    let mut z = m.f("$$zones").items();
    z.push(zone.clone());
    m.setf("$$zones", Value::list(z));
    Ok(())
}

fn part_title(p: &Value) -> String {
    let t = p.gs("Title");
    if t.is_empty() { "Untitled".into() } else { t }
}

fn render_zone(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let id = client_id(c);
    raw(w, &format!("<table cellspacing=\"0\" cellpadding=\"0\" border=\"0\" id=\"{}\"{}><tr><td style=\"height:100%;\"><table cellspacing=\"0\" cellpadding=\"2\" border=\"0\" style=\"width:100%;height:100%;\">", id, if c.gs("CssClass").is_empty() { String::new() } else { format!(" class=\"{}\"", eh(&c.gs("CssClass"))) }));
    let flat = c.gi("LayoutOrientation") == 0;
    if flat { raw(w, "<tr>"); }
    for p in c.f("$$parts").items() {
        let t = eh(&part_title(&p));
        raw(w, if flat { "<td valign=\"top\" style=\"height:100%;\">" } else { "<tr><td>" });
        raw(w, &format!("<table class=\"{}_0\" cellspacing=\"0\" cellpadding=\"2\" border=\"0\" style=\"width:100%;\"><tr><td><table cellspacing=\"0\" cellpadding=\"0\" border=\"0\" style=\"width:100%;\"><tr><td style=\"width:100%;white-space:nowrap;\"><span title=\"{1}\">{1}</span>&nbsp;</td></tr></table></td></tr><tr><td style=\"padding:5px;\">", id, t));
        render::children(vm, &p, w)?;
        raw(w, "</td></tr></table>");
        raw(w, if flat { "</td>" } else { "</td></tr>" });
    }
    if flat { raw(w, "</tr>"); }
    // The last row takes the remaining height
    raw(w, if flat { "" } else { "<tr><td style=\"padding:0;height:100%;\"></td></tr>" });
    raw(w, "</table></td></tr></table>");
    Ok(())
}

// ---- Hooks ----

pub fn on_init(vm: &mut Vm, c: &Value, sh: &str) -> R<()> {
    match sh {
        "Login" | "PasswordRecovery" | "ChangePassword" | "LoginStatus" => tree::ensure_children(vm, c)?,
        "LoginView" => tree::ensure_children(vm, c)?,
        "Wizard" | "CreateUserWizard" => {
            tree::ensure_children(vm, c)?;
            if sh == "CreateUserWizard" && steps(c).is_empty() { c.setf("$$step", Value::I4(0)); }
            let n = c.gi("ActiveStepIndex").max(0);
            if vm.web.is_postback { c.setf("$$step", Value::I4(n)); show_step(c); } else { move_to(vm, c, n)?; }
        }
        "WebPartZone" => adopt_parts(vm, c)?,
        "WebPartManager" => {}
        _ => {}
    }
    Ok(())
}

pub fn get(vm: &mut Vm, c: &Value, sh: &str, name: &str) -> Option<R<Value>> {
    let ok = |v: Value| Some(Ok(v));
    let coll = |ty: &str, l: Vec<Value>| { let v = Value::managed(ty); v.setf("$items", Value::list(l)); v };
    let create = || part(c, "CreateUserStepContainer");
    match (sh, name) {
        ("Login", "UserName") => ok(Value::Str({ let t = tree::find_control(vm, c, "UserName").ok()?; t.gs("Text").into() })),
        ("Login", "Password") => ok(Value::Str({ let t = tree::find_control(vm, c, "Password").ok()?; t.gs("Text").into() })),
        ("PasswordRecovery", "UserName") => ok(if c.has("UserNameValue") { c.get("UserNameValue") } else { Value::str(field_text(&part(c, "UserNameContainerID"), "UserName")) }),
        ("PasswordRecovery", "Answer") => ok(Value::str(field_text(&part(c, "QuestionContainerID"), "Answer"))),
        ("ChangePassword", "CurrentPassword" | "NewPassword" | "ConfirmNewPassword") => ok(Value::str(field_text(&part(c, "ChangePasswordContainerID"), name))),
        ("ChangePassword", "UserName") => ok(Value::str(vm.web.user.clone().unwrap_or_default())),
        ("CreateUserWizard", "UserName" | "Email" | "Question" | "Answer" | "Password" | "ConfirmPassword") => { let k = format!("Kept{}", name); ok(if c.has(&k) { c.get(&k) } else { Value::str(field_text(&create(), name)) }) }
        ("CreateUserWizard", "CreateUserStep") => ok(steps(c).into_iter().find(|s| short(s) == "CreateUserWizardStep").unwrap_or(Value::Null)),
        ("Wizard" | "CreateUserWizard", "ActiveStepIndex") => ok(if c.f("$$step").is_null() { c.get(name) } else { c.f("$$step") }),
        ("Wizard" | "CreateUserWizard", "ActiveStep") => ok(steps(c).get(c.f("$$step").as_i32().max(0) as usize).cloned().unwrap_or(Value::Null)),
        ("Wizard" | "CreateUserWizard", "WizardSteps") => ok(collection(vm, c, name)),
        ("WebPartManager", "WebParts") => ok(coll("System.Web.UI.WebControls.WebParts.WebPartCollection", c.f("$$parts").items())),
        ("WebPartManager", "Zones") => ok(coll("System.Web.UI.WebControls.WebParts.WebPartZoneCollection", c.f("$$zones").items())),
        ("WebPartManager", "DisplayMode") => ok(super::static_field("System.Web.UI.WebControls.WebParts.WebPartManager", "BrowseDisplayMode")?),
        ("WebPartZone", "WebParts") => ok(coll("System.Web.UI.WebControls.WebParts.WebPartCollection", c.f("$$parts").items())),
        ("GenericWebPart" | "WebPart", "DisplayTitle") => ok(Value::str(part_title(c))),
        ("GenericWebPart", "ChildControl") => ok(kids(c).into_iter().next().unwrap_or(Value::Null)),
        ("MembershipUser", "IsOnline") => ok(Value::Bool(false)),
        _ => None,
    }
}

pub fn set(vm: &mut Vm, c: &Value, sh: &str, name: &str, v: &Value) -> R<bool> {
    match (sh, name) {
        ("Login", "UserName") => { let t = part(c, "UserName"); if t.is_null() { c.set("UserNameValue", v.clone()); } else { set_tracked(&t, "Text", v.clone()); } }
        ("Wizard" | "CreateUserWizard", "ActiveStepIndex") => { if c.f("$$step").is_null() { c.set(name, v.clone()); } else { move_to(vm, c, v.as_i32())?; } }
        ("CreateUserWizard", "UserName" | "Email" | "Question" | "Answer") => { let t = part(&part(c, "CreateUserStepContainer"), name); if !t.is_null() { set_tracked(&t, "Text", v.clone()); } }
        ("WebPartManager", "DisplayMode") => if v.gs("Name") != "Browse" { return super::unimplemented("System.Web.UI.WebControls.WebParts.WebPartManager", &format!("DisplayMode={}", v.gs("Name"))); },
        ("RoleGroup", "Roles") => { c.set(name, v.clone()); }
        _ => return Ok(false),
    }
    Ok(true)
}

pub fn method(vm: &mut Vm, c: &Value, sh: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    let nil = |r: R<()>| Some(r.map(|_| Value::Null));
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    match (sh, name) {
        ("Login", "CreateChildControls") => nil(build_login(vm, c)),
        ("PasswordRecovery", "CreateChildControls") => nil(build_recovery(vm, c)),
        ("ChangePassword", "CreateChildControls") => nil(build_change(vm, c)),
        ("LoginStatus", "CreateChildControls") => nil(build_status(vm, c)),
        ("LoginView", "CreateChildControls") => nil(login_view_index(vm, c).and_then(|i| build_login_view(vm, c, i))),
        ("Wizard" | "CreateUserWizard", "CreateChildControls") => nil(build_wizard(vm, c)),
        // Active step, history and view belong to control state
        ("Wizard" | "CreateUserWizard", "SaveViewState") => Some(Ok(Value::list(vec![tree::save_own(c), c.f("$$step"), c.f("$$history")]))),
        ("Wizard" | "CreateUserWizard", "LoadViewState") => { let p = arg(0).items(); if p.len() == 3 { tree::load_own(vm, c, &p[0]); c.setf("$$step", p[1].clone()); c.setf("$$history", p[2].clone()); show_step(c); } Some(Ok(Value::Null)) }
        ("LoginView", "SaveViewState") => Some(Ok(Value::list(vec![tree::save_own(c), c.f("$$index")]))),
        ("LoginView", "LoadViewState") => { let p = arg(0).items(); if p.len() == 2 { tree::load_own(vm, c, &p[0]); if p[1].as_i32() != c.f("$$index").as_i32() { return nil(build_login_view(vm, c, p[1].as_i32())); } } Some(Ok(Value::Null)) }
        ("PasswordRecovery", "LoadViewState") => { tree::load_own(vm, c, &arg(0)); recovery_view(c); Some(Ok(Value::Null)) }
        ("Wizard" | "CreateUserWizard", "MoveTo") => { let i = steps(c).iter().position(|s| s.same(&a[0])); match i { Some(i) => nil(move_to(vm, c, i as i32)), None => Some(throw("System.ArgumentException", "The step is not part of this Wizard.")) } }
        ("Wizard" | "CreateUserWizard", "GetStepType") => { let i = a.get(1).map(|v| v.as_i32()).unwrap_or_else(|| arg(0).as_i32()); Some(Ok(Value::I4(step_type(c, i as usize)))) }
        ("Wizard" | "CreateUserWizard", "GetHistory") => Some(Ok(Value::list(c.f("$$history").items().iter().rev().filter_map(|i| steps(c).get(i.as_i32() as usize).cloned()).collect()))),
        ("MembershipUser", "ToString") => Some(Ok(c.get("UserName"))),
        ("MembershipUser", "ChangePassword" | "GetPassword" | "ResetPassword" | "UnlockUser" | "ChangePasswordQuestionAndAnswer") => { let p = match membership(vm) { Ok(p) => p, Err(e) => return Some(Err(e)) }; let mut x = vec![c.get("UserName")]; x.extend(a.iter().cloned()); if a.is_empty() && name != "UnlockUser" { x.push(Value::Null); } let r = vm.call_method(&p, name, x); if name == "UnlockUser" && matches!(&r, Ok(v) if v.as_bool()) { c.set("IsLockedOut", Value::Bool(false)); } Some(r) }
        _ => None,
    }
}

pub fn pre_render(vm: &mut Vm, c: &Value, sh: &str) -> R<()> {
    match sh {
        "LoginStatus" => status_view(vm, c),
        "LoginView" => {
            let i = login_view_index(vm, c)?;
            if i != c.f("$$index").as_i32() { raise(vm, c, "ViewChanging", event_args())?; build_login_view(vm, c, i)?; raise(vm, c, "ViewChanged", event_args())?; }
        }
        "WebPartManager" => {
            let s = &mut vm.web.scripts;
            s.hidden.insert(0, ("__WPPS".into(), "s".into()));
            s.postback = true;
            s.startup.push(("wpm".into(), "\r\nvar __wpmExportWarning='';var __wpmCloseProviderWarning='';var __wpmDeleteWarning='';".into()));
        }
        "WebPartZone" => { let id = client_id(c); vm.web.scripts.head_css.push(format!("tree:.{}_0 {{ border-color:Black;border-width:1px;border-style:Solid; }}", id)); }
        _ => {}
    }
    Ok(())
}

pub fn bubble_event(vm: &mut Vm, c: &Value, sh: &str, _source: &Value, e: &Value) -> R<Option<bool>> {
    let cmd = e.gs("CommandName");
    match sh {
        "Login" if cmd.eq_ignore_ascii_case("Login") => { attempt_login(vm, c)?; Ok(Some(true)) }
        "LoginStatus" if cmd == "$login" => { let u = login_redirect(vm); Err(redirect(vm, &u)) }
        "LoginStatus" if cmd == "Logout" => { log_out(vm, c)?; Ok(Some(true)) }
        "Wizard" => wizard_command(vm, c, &cmd, &e.gs("CommandArgument")).map(Some),
        "CreateUserWizard" => match cmd.as_str() {
            "CreateUser" | "MoveNext" => { register(vm, c)?; Ok(Some(true)) }
            "Continue" => { raise(vm, c, "ContinueButtonClick", event_args())?; let u = c.gs("ContinueDestinationPageUrl"); if u.is_empty() { Ok(Some(true)) } else { Err(redirect(vm, &u)) } }
            _ => wizard_command(vm, c, &cmd, &e.gs("CommandArgument")).map(Some),
        },
        "PasswordRecovery" if cmd == "Submit" => { recover(vm, c)?; Ok(Some(true)) }
        "ChangePassword" => match cmd.as_str() {
            "ChangePassword" => { change_password(vm, c)?; Ok(Some(true)) }
            "Cancel" => { raise(vm, c, "CancelButtonClick", event_args())?; let u = c.gs("CancelDestinationPageUrl"); if u.is_empty() { Ok(Some(true)) } else { Err(redirect(vm, &u)) } }
            "Continue" => { raise(vm, c, "ContinueButtonClick", event_args())?; let u = c.gs("ContinueDestinationPageUrl"); if u.is_empty() { Ok(Some(true)) } else { Err(redirect(vm, &u)) } }
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

fn cancel_args() -> Value {
    args(&wc("LoginCancelEventArgs"), &[("Cancel", Value::Bool(false))])
}

fn attempt_login(vm: &mut Vm, c: &Value) -> R<()> {
    if !page_valid(vm) { return Ok(()); }
    let e = cancel_args();
    raise(vm, c, "LoggingIn", e.clone())?;
    if e.gb("Cancel") { return Ok(()); }
    let user = props::get(vm, c, "UserName").unwrap()?;
    let pass = props::get(vm, c, "Password").unwrap()?;
    let ok = if tree::has_event(c, "Authenticate") { let e = args(&wc("AuthenticateEventArgs"), &[("Authenticated", Value::Bool(false))]); raise(vm, c, "Authenticate", e.clone())?; e.gb("Authenticated") } else { let p = membership(vm)?; vm.call_method(&p, "ValidateUser", vec![user.clone(), pass])?.as_bool() };
    if !ok {
        raise(vm, c, "LoginError", event_args())?;
        c.setf("$$failed", Value::Bool(true));
        let t = part(c, "FailureText");
        if !t.is_null() { t.set("Text", c.get("FailureText")); }
        return Ok(());
    }
    let keep = tree::find_control(vm, c, "RememberMe")?;
    sign_in(vm, &user.to_display_string(), !keep.is_null() && keep.gb("Checked"));
    raise(vm, c, "LoggedIn", event_args())?;
    let has_return = obj::nv_get(&vm.web.query, "ReturnUrl").is_some();
    let dest = c.gs("DestinationPageUrl");
    let u = if !has_return && !dest.is_empty() { dest } else { return_url(vm) };
    Err(redirect(vm, &u))
}

fn log_out(vm: &mut Vm, c: &Value) -> R<()> {
    let e = cancel_args();
    raise(vm, c, "LoggingOut", e.clone())?;
    if e.gb("Cancel") { return Ok(()); }
    sign_out(vm);
    vm.web.user = None;
    raise(vm, c, "LoggedOut", event_args())?;
    let u = match c.gi("LogoutAction") { 1 => { let u = c.gs("LogoutPageUrl"); if u.is_empty() { vm.web.path.clone() } else { u } } 2 => format!("{}?ReturnUrl={}", login_url(vm), rusthttp::utility::url_encode(&vm.web.path).to_lowercase()), _ => rusthttp::Request::raw_url() };
    let u = if c.gi("LogoutAction") == 2 { login_url(vm) } else { u };
    Err(redirect(vm, &u))
}

fn register(vm: &mut Vm, c: &Value) -> R<()> {
    if !page_valid(vm) { return Ok(()); }
    let h = part(c, "CreateUserStepContainer");
    raise(vm, c, "CreatingUser", cancel_args())?;
    let t = |n: &str| field_text(&h, n);
    let (_, status) = create_user(vm, &t("UserName"), &t("Password"), &t("Email"), &t("Question"), &t("Answer"))?;
    if status != 0 {
        raise(vm, c, "CreateUserError", args(&wc("CreateUserErrorEventArgs"), &[("CreateUserError", Value::I4(status as i32))]))?;
        let m = types::enum_name("System.Web.Security.MembershipCreateStatus", status).unwrap_or("");
        let text = match m { "DuplicateUserName" => c.gs("DuplicateUserNameErrorMessage"), "DuplicateEmail" => c.gs("DuplicateEmailErrorMessage"), "InvalidPassword" => { let p = membership(vm)?; let a = vm.call_method(&p, "get_MinRequiredPasswordLength", vec![])?; let b = vm.call_method(&p, "get_MinRequiredNonAlphanumericCharacters", vec![])?; vm.string_format(&c.gs("InvalidPasswordErrorMessage"), &[a, b])? } "InvalidEmail" => c.gs("InvalidEmailErrorMessage"), "InvalidQuestion" => c.gs("InvalidQuestionErrorMessage"), "InvalidAnswer" => c.gs("InvalidAnswerErrorMessage"), _ => c.gs("UnknownErrorMessage") };
        c.setf("$$error", Value::str(text));
        return Ok(());
    }
    for n in ["UserName", "Email", "Question"] { set_tracked(c, &format!("Kept{}", n), Value::str(t(n))); }
    raise(vm, c, "CreatedUser", event_args())?;
    if c.gb("LoginCreatedUser") { sign_in(vm, &t("UserName"), false); vm.web.user = Some(t("UserName")); }
    move_to(vm, c, 1)
}

fn recover(vm: &mut Vm, c: &Value) -> R<()> {
    if !page_valid(vm) { return Ok(()); }
    let p = membership(vm)?;
    if c.gi("ViewValue") == 0 {
        let e = cancel_args();
        raise(vm, c, "VerifyingUser", e.clone())?;
        if e.gb("Cancel") { return Ok(()); }
        let name = field_text(&part(c, "UserNameContainerID"), "UserName");
        let u = find_user(vm, &name)?;
        if u.is_null() { raise(vm, c, "UserLookupError", event_args())?; c.setf("$$error", c.get("UserNameFailureText")); return Ok(()); }
        set_tracked(c, "UserNameValue", u.get("UserName"));
        if vm.call_method(&p, "get_RequiresQuestionAndAnswer", vec![])?.as_bool() {
            set_tracked(c, "QuestionValue", u.get("PasswordQuestion"));
            set_tracked(c, "ViewValue", Value::I4(1));
            recovery_view(c);
            return Ok(());
        }
        return send_password(vm, c, &p, Value::Null);
    }
    let e = cancel_args();
    raise(vm, c, "VerifyingAnswer", e.clone())?;
    if e.gb("Cancel") { return Ok(()); }
    let a = Value::str(field_text(&part(c, "QuestionContainerID"), "Answer"));
    send_password(vm, c, &p, a)
}

fn send_password(vm: &mut Vm, c: &Value, p: &Value, answer: Value) -> R<()> {
    let user = c.get("UserNameValue");
    let method = if vm.call_method(p, "get_EnablePasswordRetrieval", vec![])?.as_bool() { "GetPassword" } else { "ResetPassword" };
    match vm.call_method(p, method, vec![user.clone(), answer]) {
        Err(e) if e.contains("MembershipPasswordException") => { raise(vm, c, "AnswerLookupError", event_args())?; c.setf("$$error", c.get("QuestionFailureText")); set_tracked(&part(&part(c, "QuestionContainerID"), "Answer"), "Text", Value::str("")); return Ok(()); }
        r => { r?; }
    }
    let u = find_user(vm, &user.to_display_string())?;
    let to = args("System.Net.Mail.MailAddress", &[("Address", u.get("Email"))]);
    let list = Value::managed("System.Net.Mail.MailAddressCollection");
    list.setf("$items", Value::list(vec![to]));
    let mail = args("System.Net.Mail.MailMessage", &[("To", list), ("From", c.f("$MailDefinition").get("From")), ("Subject", Value::str("Password"))]);
    let e = args(&wc("MailMessageEventArgs"), &[("Message", mail), ("Cancel", Value::Bool(false))]);
    raise(vm, c, "SendingMail", e.clone())?;
    if !e.gb("Cancel") { return super::unimplemented("System.Net.Mail.SmtpClient", "Send"); }
    set_tracked(c, "ViewValue", Value::I4(2));
    recovery_view(c);
    Ok(())
}

fn change_password(vm: &mut Vm, c: &Value) -> R<()> {
    if !page_valid(vm) { return Ok(()); }
    let e = cancel_args();
    raise(vm, c, "ChangingPassword", e.clone())?;
    if e.gb("Cancel") { return Ok(()); }
    let h = part(c, "ChangePasswordContainerID");
    let user = vm.web.user.clone().unwrap_or_else(|| field_text(&h, "UserName"));
    let p = membership(vm)?;
    let ok = vm.call_method(&p, "ChangePassword", vec![Value::str(user), Value::str(field_text(&h, "CurrentPassword")), Value::str(field_text(&h, "NewPassword"))])?.as_bool();
    if !ok {
        raise(vm, c, "ChangePasswordError", event_args())?;
        let a = vm.call_method(&p, "get_MinRequiredPasswordLength", vec![])?;
        let b = vm.call_method(&p, "get_MinRequiredNonAlphanumericCharacters", vec![])?;
        let t = vm.string_format(&c.gs("ChangePasswordFailureText"), &[a, b])?;
        c.setf("$$error", Value::str(t));
        return Ok(());
    }
    raise(vm, c, "ChangedPassword", event_args())?;
    let u = c.gs("SuccessPageUrl");
    if !u.is_empty() { return Err(redirect(vm, &u)); }
    set_tracked(c, "ViewValue", Value::I4(1));
    // The hidden form still registers its validation scripts, as in ASP.NET.
    vm.web.scripts.force_validators = true;
    vm.web.scripts.web_forms = true;
    h.set("Visible", Value::Bool(false));
    part(c, "SuccessContainerID").set("Visible", Value::Bool(true));
    Ok(())
}

// ---- Rendering ----

fn error_row(c: &Value, w: &Value) {
    let e = c.f("$$error").to_display_string();
    if !e.is_empty() {
        open(w, "tr");
        attr(w, "align", "center");
        attr(w, "colspan", "2");
        let s = c.f("$FailureTextStyle");
        if s.is_null() { sty(w, "color", "Red"); } else { add_style(w, &s); }
        open(w, "td");
        raw(w, &e);
        close(w);
        close(w);
    }
}

pub fn render(vm: &mut Vm, c: &Value, sh: &str, w: &Value) -> R<bool> {
    match sh {
        "LoginName" => {
            let Some(u) = vm.web.user.clone() else { return Ok(true) };
            attr(w, "id", client_id(c));
            add_style(w, c);
            open(w, "span");
            let t = vm.string_format(&c.gs("FormatString"), &[Value::str(u)])?;
            raw(w, &eh(&t));
            close(w);
        }
        "LoginStatus" => {
            status_view(vm, c);
            for b in kids(c).iter().filter(|b| b.gb("Visible")) {
                attr(w, "id", client_id(c));
                add_style(w, c);
                if !enabled(c) { attr(w, "class", "aspNetDisabled"); }
                if b.f("$$image").as_bool() { render::control(vm, b, w)?; } else { let h = super::script::post_link(vm, &unique_id(b), ""); attr(w, "href", h); open(w, "a"); raw(w, &b.gs("Text")); close(w); }
            }
        }
        "Login" => {
            if !c.get("LayoutTemplate").is_null() && !c.gb("RenderOuterTable") { render::children(vm, c, w)?; return Ok(true); }
            if !c.get("LayoutTemplate").is_null() { return frame(vm, c, w, &mut |vm| render::children(vm, c, w)).map(|_| true); }
            frame(vm, c, w, &mut |vm| {
                attr(w, "cellpadding", "0");
                open(w, "table");
                text_row(w, &c.gs("TitleText"), "center", &c.f("$TitleTextStyle"));
                text_row(w, &c.gs("InstructionText"), "center", &c.f("$InstructionTextStyle"));
                field_row(vm, c, c, w, "UserName", &c.gs("UserNameLabelText"))?;
                field_row(vm, c, c, w, "Password", &c.gs("PasswordLabelText"))?;
                if c.gb("DisplayRememberMe") { open(w, "tr"); cell(w, "", 2, &c.f("$CheckBoxStyle")); show(vm, c, "RememberMe", w)?; close(w); close(w); }
                if c.f("$$failed").as_bool() { c.setf("$$error", c.get("FailureText")); error_row(c, w); }
                open(w, "tr");
                cell(w, "right", 2, &Value::Null);
                show(vm, c, "LoginButton", w)?;
                close(w);
                close(w);
                if !part(c, "CreateUserLink").is_null() { open(w, "tr"); cell(w, "", 2, &c.f("$HyperLinkStyle")); show(vm, c, "CreateUserLink", w)?; close(w); close(w); }
                close(w);
                Ok(())
            })?;
        }
        "PasswordRecovery" => {
            let view = c.gi("ViewValue");
            let h = part(c, if view == 0 { "UserNameContainerID" } else { "QuestionContainerID" });
            frame(vm, c, w, &mut |vm| {
                attr(w, "cellpadding", "0");
                open(w, "table");
                if view == 2 { open(w, "tr"); add_style(w, &c.f("$SuccessTextStyle")); open(w, "td"); raw(w, &c.gs("SuccessText")); close(w); close(w); close(w); return Ok(()); }
                let p = if view == 0 { "UserName" } else { "Question" };
                text_row(w, &c.gs(&format!("{}TitleText", p)), "center", &c.f("$TitleTextStyle"));
                text_row(w, &c.gs(&format!("{}InstructionText", p)), "center", &c.f("$InstructionTextStyle"));
                if view == 0 { field_row(vm, c, &h, w, "UserName", &c.gs("UserNameLabelText"))?; } else {
                    for (l, v) in [(c.gs("UserNameLabelText"), c.gs("UserNameValue")), (c.gs("QuestionLabelText"), c.gs("QuestionValue"))] { open(w, "tr"); cell(w, "right", 1, &c.f("$LabelStyle")); raw(w, &l); close(w); open(w, "td"); raw(w, &eh(&v)); close(w); close(w); }
                    field_row(vm, c, &h, w, "Answer", &c.gs("AnswerLabelText"))?;
                }
                error_row(c, w);
                open(w, "tr");
                cell(w, "right", 2, &Value::Null);
                show(vm, &h, "SubmitButton", w)?;
                close(w);
                close(w);
                close(w);
                Ok(())
            })?;
        }
        "ChangePassword" => {
            let done = c.gi("ViewValue") == 1;
            let h = part(c, if done { "SuccessContainerID" } else { "ChangePasswordContainerID" });
            frame(vm, c, w, &mut |vm| {
                attr(w, "cellpadding", "0");
                open(w, "table");
                if done {
                    text_row(w, &c.gs("SuccessTitleText"), "center", &c.f("$TitleTextStyle"));
                    open(w, "tr"); add_style(w, &c.f("$SuccessTextStyle")); open(w, "td"); raw(w, &c.gs("SuccessText")); close(w); close(w);
                    open(w, "tr"); cell(w, "right", 2, &Value::Null); show(vm, &h, "ContinuePushButton", w)?; close(w); close(w);
                    close(w);
                    return Ok(());
                }
                text_row(w, &c.gs("ChangePasswordTitleText"), "center", &c.f("$TitleTextStyle"));
                text_row(w, &c.gs("InstructionText"), "center", &c.f("$InstructionTextStyle"));
                field_row(vm, c, &h, w, "UserName", &c.gs("UserNameLabelText"))?;
                field_row(vm, c, &h, w, "CurrentPassword", &c.gs("PasswordLabelText"))?;
                field_row(vm, c, &h, w, "NewPassword", &c.gs("NewPasswordLabelText"))?;
                field_row(vm, c, &h, w, "ConfirmNewPassword", &c.gs("ConfirmNewPasswordLabelText"))?;
                open(w, "tr"); cell(w, "center", 2, &Value::Null); show(vm, &h, "NewPasswordCompare", w)?; close(w); close(w);
                error_row(c, w);
                open(w, "tr");
                cell(w, "right", 1, &Value::Null); show(vm, &h, "ChangePasswordPushButton", w)?; close(w);
                open(w, "td"); show(vm, &h, "CancelPushButton", w)?; close(w);
                close(w);
                close(w);
                Ok(())
            })?;
        }
        "Wizard" | "CreateUserWizard" => render_wizard(vm, c, w)?,
        "WebPartManager" => {}
        "WebPartZone" => render_zone(vm, c, w)?,
        "GenericWebPart" => {}
        _ => return Ok(false),
    }
    Ok(true)
}

fn render_wizard(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let reg = is_register(c);
    let n = c.f("$$step").as_i32().max(0) as usize;
    let kind = step_type(c, n);
    let side = !reg && c.gb("DisplaySideBar") && kind != 1;
    attr(w, "cellspacing", c.gs("CellSpacing"));
    attr(w, "cellpadding", c.gs("CellPadding"));
    if !c.gs("ID").is_empty() { attr(w, "id", client_id(c)); }
    add_style(w, c);
    sty(w, "border-collapse", "collapse");
    open(w, "table");
    if reg { sty(w, "height", "100%"); }
    open(w, "tr");
    if side {
        sty(w, "height", "100%");
        add_style(w, &c.f("$SideBarStyle"));
        open(w, "td");
        raw(w, &format!("<a href=\"#{0}_SkipLink\" style=\"position:absolute;left:-10000px;top:auto;width:1px;height:1px;overflow:hidden;\">{1}</a>", client_id(c), eh(&c.gs("SkipLinkText"))));
        let l = part(&part(c, "SideBarContainer"), "SideBarList");
        raw(w, &format!("<table id=\"{}\" cellspacing=\"0\" style=\"border-collapse:collapse;\">", client_id(&l)));
        for (i, it) in kids(&l).iter().enumerate() {
            open(w, "tr");
            if i == n { sty(w, "font-weight", "bold"); }
            open(w, "td");
            let k = part(it, "SideBarButton");
            let s = c.f("$SideBarButtonStyle");
            if !s.is_null() { render::copy_style(vm, &s, &k, true); }
            render::control(vm, &k, w)?;
            close(w);
            close(w);
        }
        raw(w, &format!("</table><a id=\"{}_SkipLink\"></a>", client_id(c)));
        close(w);
    }
    if !reg { sty(w, "height", "100%"); }
    open(w, "td");
    for (k, v) in [("cellspacing", "0"), ("cellpadding", "0")] { attr(w, k, v); }
    for (k, v) in [("height", "100%"), ("width", "100%"), ("border-collapse", "collapse")] { sty(w, k, v); }
    open(w, "table");
    if !reg {
        let h = c.gs("HeaderText");
        if kind != 1 && (!h.is_empty() || !c.get("HeaderTemplate").is_null()) { open(w, "tr"); add_style(w, &c.f("$HeaderStyle")); open(w, "td"); raw(w, &h); close(w); close(w); }
        sty(w, "height", "100%");
        open(w, "tr");
        add_style(w, &c.f("$StepStyle"));
        open(w, "td");
        if let Some(s) = steps(c).get(n) {
            let holder = kids(s).into_iter().next().filter(|_| short(s) == "TemplatedWizardStep");
            if let Some(h) = holder {
                raw(w, "<table cellspacing=\"0\" cellpadding=\"0\" style=\"height:100%;width:100%;border-collapse:collapse;\"><tr><td style=\"height:100%;width:100%;\">");
                render::children(vm, &h, w)?;
                raw(w, "</td></tr></table>");
            } else {
                render::children(vm, s, w)?;
            }
        }
        close(w);
        close(w);
        let nav = part(c, match kind { 3 => "StartNavigationTemplateContainerID", 2 => "FinishNavigationTemplateContainerID", _ => "StepNavigationTemplateContainerID" });
        if kind != 1 {
            open(w, "tr");
            attr(w, "align", "right");
            add_style(w, &c.f("$NavigationStyle"));
            open(w, "td");
            raw(w, "<table cellspacing=\"5\" cellpadding=\"5\"><tr>");
            let back = n > 0 && steps(c)[..n].iter().any(|s| s.gb("AllowReturn"));
            for b in kids(&nav) {
                if b.gs("CommandName") == "MovePrevious" && !back { continue; }
                attr(w, "align", "right");
                open(w, "td");
                show(vm, &nav, &b.gs("ID"), w)?;
                close(w);
            }
            raw(w, "</tr></table>");
            close(w);
            close(w);
        }
        close(w);
        close(w);
        close(w);
        close(w);
        return Ok(());
    }
    render_register(vm, c, w, n)
}

fn render_register(vm: &mut Vm, c: &Value, w: &Value, n: usize) -> R<()> {
    let title = steps(c).get(n).map(|s| s.gs("Title")).filter(|t| !t.is_empty());
    let (h, x) = (part(c, "CreateUserStepContainer"), part(c, "CompleteStepContainer"));
    open(w, "tr");
    sty(w, "height", "100%");
    sty(w, "width", "100%");
    open(w, "td");
    if n == 1 { vm.web.scripts.web_forms = true; } else { sty(w, "height", "100%"); sty(w, "width", "100%"); }
    open(w, "table");
    if n == 1 {
        text_row(w, &title.unwrap_or("Complete".into()), "center", &c.f("$TitleTextStyle"));
        open(w, "tr"); add_style(w, &c.f("$CompleteSuccessTextStyle")); open(w, "td"); raw(w, &c.gs("CompleteSuccessText")); close(w); close(w);
        open(w, "tr"); cell(w, "right", 2, &Value::Null); show(vm, &x, "ContinueButtonButton", w)?; close(w); close(w);
        for _ in 0..6 { close(w); }
        close(w);
        return Ok(());
    }
    text_row(w, &title.unwrap_or("Sign Up for Your New Account".into()), "center", &c.f("$TitleTextStyle"));
    text_row(w, &c.gs("InstructionText"), "center", &c.f("$InstructionTextStyle"));
    for (id, l) in [("UserName", "UserNameLabelText"), ("Password", "PasswordLabelText"), ("ConfirmPassword", "ConfirmPasswordLabelText"), ("Email", "EmailLabelText"), ("Question", "QuestionLabelText"), ("Answer", "AnswerLabelText")] { field_row(vm, c, &h, w, id, &c.gs(l))?; }
    open(w, "tr"); cell(w, "center", 2, &Value::Null); show(vm, &h, "PasswordCompare", w)?; close(w); close(w);
    error_row(c, w);
    close(w); // inner table
    close(w); // td
    close(w); // tr
    close(w); // step table
    close(w); // td
    close(w); // tr
    open(w, "tr");
    attr(w, "align", "right");
    open(w, "td");
    raw(w, "<table cellspacing=\"5\" cellpadding=\"5\" style=\"height:100%;width:100%;\"><tr align=\"right\"><td align=\"right\">");
    show(vm, &part(c, "__CustomNav0"), "StepNextButtonButton", w)?;
    raw(w, "</td></tr></table>");
    close(w);
    close(w);
    close(w);
    let _ = (hook, validate::validate, client_url);
    Ok(())
}
