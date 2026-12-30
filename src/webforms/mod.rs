//! Classic ASP.NET Web Forms on the CIL VM.
//!
//! `types` holds the framework's class metadata, `parser` reads markup, `tree` manages controls and view state,
//! `page` runs the request pipeline, and `render`, `data`, `nav` and `login` implement the controls.
pub mod config;
pub mod coverage;
pub mod data;
pub mod expr;
pub mod login;
pub mod membership;
pub mod nav;
pub mod page;
pub mod parser;
pub mod props;
pub mod razor;
pub mod render;
pub mod routing;
pub mod script;
pub mod services;
pub mod sources;
pub mod state;
pub mod tree;
pub mod types;
pub mod validate;

use std::collections::HashMap;
use std::sync::Arc;

use crate::bcl::Ret;
use crate::value::{ObjData, Value, WriterData};
use crate::vm::Vm;
use tree::{args, bubble, event_args, hook, kids, raise, short, R};

/// Scripts and hidden fields that controls register while the page runs.
#[derive(Default, Clone)]
pub struct Scripts {
    pub blocks: Vec<(String, String)>,
    pub startup: Vec<(String, String)>,
    pub includes: Vec<(String, String)>,
    pub hidden: Vec<(String, String)>,
    pub arrays: Vec<(String, Vec<String>)>,
    pub expandos: Vec<(String, Vec<(String, String)>)>,
    pub on_submit: Vec<(String, String)>,
    pub head_css: Vec<String>,
    pub postback: bool,
    pub web_forms: bool,
    pub web_forms_late: bool,
    pub last_focus: bool,
    pub focus_script: bool,
    pub force_validators: bool,
    /// Targets and arguments that this page may post back with (event validation).
    pub allowed: Vec<String>,
}

#[derive(Default)]
pub struct WebState {
    /// The request goes to a file of the site, not to ASP.NET code
    pub plain_file: bool,
    /// Bytes went to the response directly, not text in its encoding
    pub raw_output: bool,
    /// The application flushed the response
    pub flushed: bool,
    pub type_args: crate::text::Targs,
    pub ret_hint: crate::text::Name,
    /// Type of the last parameter of a DateTime constructor, where an enum looks like a number.
    pub last_param: crate::text::Name,
    pub page: Value,
    pub form_control: Value,
    pub is_postback: bool,
    pub data_stack: Vec<Value>,
    pub validators: Vec<Value>,
    pub validated: bool,
    pub scripts: Scripts,
    pub form: Value,
    pub query: Value,
    pub user: Option<String>,
    /// HttpContext.User when a ticket or the application set it
    pub principal: Value,
    /// HttpRequest.RequestContext after routing
    pub request_context: Value,
    /// HttpContext.RemapHandler or HttpContext.Handler set by a module
    pub handler: Value,
    pub path: String,
    /// Path and query after HttpContext.RewritePath, otherwise empty
    pub rewritten: String,
    /// The page that runs: differs from `path` after Server.Transfer.
    pub exec_path: String,
    pub previous: Value,
    pub previous_path: String,
    pub needs_postback: Vec<Value>,
    pub control_state: Value,
    pub script_manager: Value,
    pub async_target: Option<String>,
    pub session_id: String,
    pub last_error: Value,
    pub request_items: Value,
    // Application lifetime
    pub sessions: HashMap<String, Value>,
    pub application: Value,
    pub cache: Value,
    pub files: HashMap<String, (std::time::SystemTime, Arc<parser::Page>)>,
    pub config: Option<Arc<crate::xml::Xml>>,
    pub sitemap: Value,
    pub providers: HashMap<String, Value>,
    pub global: Value,
    pub started: bool,
}

impl WebState {
    /// Exchanges what belongs to one request, when another thread gets the turn.
    pub fn swap_request(&mut self, o: &mut WebState) {
        macro_rules! each { ($($f:ident),*) => { $(std::mem::swap(&mut self.$f, &mut o.$f);)* }; }
        each!(plain_file, raw_output, flushed, type_args, ret_hint, last_param, page, form_control, is_postback, data_stack, validators, validated, scripts, form, query, user, principal);
        each!(request_context, handler, path, rewritten, exec_path, previous, previous_path, needs_postback, control_state, script_manager, async_target, session_id, last_error, request_items);
    }
}

pub fn unimplemented<T>(class: &str, name: &str) -> R<T> {
    Err(format!("Unimplemented external method: {}::{}", class, name))
}

pub fn static_field(class: &str, name: &str) -> Option<Value> {
    let mode = |n: &str| Value::managed("System.Web.UI.WebControls.WebParts.WebPartDisplayMode").with("Name", Value::str(n));
    if class.starts_with("System.Drawing.") { return crate::drawing::field(class, name); }
    Some(match (class, name) {
        ("System.Web.UI.WebControls.WebParts.WebPartManager", n) => mode(n.strip_suffix("DisplayMode")?),
        ("System.Web.UI.HtmlTextWriter", "DefaultTabString") => Value::str("\t"),
        _ => return None,
    })
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    if !vm.strict {
        return None;
    }
    let wrap = |r: R<Value>| -> Ret { r.map(Some) };
    if let Some(r) = services::dispatch(vm, class, name, a) {
        return Some(wrap(r));
    }
    if matches!(class, "System.Web.UI.HtmlTextWriter" | "System.Web.UI.Html32TextWriter" | "System.IO.TextWriter" | "System.IO.StringWriter") {
        return render::writer_method(vm, name, a).map(wrap);
    }
    if class == "System.EventArgs" {
        return match name { ".ctor" => Some(Ok(Some(if a[0].is_null() { event_args() } else { Value::Null }))), _ => None };
    }
    if class == "System.ComponentModel.CancelEventArgs" {
        return match name { ".ctor" => Some(Ok(Some(Value::managed(class)))), "get_Cancel" => Some(Ok(Some(Value::Bool(a[0].gb("Cancel"))))), "set_Cancel" => { a[0].set("Cancel", a[1].clone()); Some(Ok(None)) } _ => None };
    }
    if class == "System.Configuration.Provider.ProviderBase" || class.ends_with("Provider") && class.starts_with("System.Web.") {
        if let Some(r) = login::provider_base(vm, class, name, a) {
            return Some(wrap(r));
        }
    }
    if class.starts_with("System.Web.HttpCookie") {
        return None; // handled by the original shims
    }
    types::get(class)?;
    if name == ".ctor" {
        return Some(wrap(construct(vm, class, a)));
    }
    let this = a.first().cloned().unwrap_or(Value::Null);
    if !this.is_managed() || !this.is_a(class) {
        return static_method(vm, class, name, a).map(wrap);
    }
    if let Some(e) = name.strip_prefix("add_") {
        if e == "PreSendRequestHeaders" { return Some(Ok(None)); }
        tree::add_handler(&this, e, a[1].clone());
        return Some(Ok(None));
    }
    if let Some(e) = name.strip_prefix("remove_") {
        let key = format!("$$ev:{}", e);
        let left = crate::bcl::dispatch(vm, "System.Delegate", "Remove", &[Value::obj(ObjData::Multicast(this.f(&key).items())), a[1].clone()]);
        if let Some(Ok(Some(v))) = left {
            let list = match &v { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Multicast(l) => l.clone(), ObjData::Delegate { .. } => vec![v.clone()], _ => vec![] }, _ => vec![] };
            this.setf(&key, Value::list(list));
        }
        return Some(Ok(None));
    }
    if this.map(|_| ()).is_some() && !this.is_a("System.Web.UI.Control") || this.ftype().ends_with("Collection") || this.f_opt("$items").is_some() && !this.is_a("System.Web.UI.Control") {
        if let Some(r) = props::collection_method(vm, &this, name, &a[1..]) {
            return Some(wrap(r));
        }
    }
    if let (Some(p), 1) = (name.strip_prefix("get_"), a.len()) {
        return props::get(vm, &this, p).map(wrap);
    }
    if let (Some(p), 2) = (name.strip_prefix("set_"), a.len()) {
        return types::prop(&this.ftype(), p).map(|_| props::set(vm, &this, p, a[1].clone()).map(|_| None));
    }
    // The call names a base class, so an override in the application must not run again.
    match base_method(vm, &this, name, &a[1..]) {
        // Name the class of the call, but keep the message of a failure further down.
        Err(m) if m == format!("Unimplemented external method: {}::{}", this.ftype(), name) => Some(Err(format!("Unimplemented external method: {}::{}", class, name))),
        r => Some(wrap(r)),
    }
}

fn construct(vm: &mut Vm, class: &str, a: &[Value]) -> R<Value> {
    if types::is_a(class, "System.Web.UI.HtmlTextWriter") {
        return Ok(Value::obj(ObjData::Writer(Box::new(WriterData::default()))));
    }
    let derived = a[0].is_managed();
    let c = if derived { a[0].clone() } else { Value::managed(class) };
    if types::is_a(class, "System.Web.UI.Control") && c.f("$$kids").is_null() {
        c.setf("$$kids", Value::list(vec![]));
    }
    if class.ends_with("Collection") {
        c.setf("$items", Value::list(vec![]));
    }
    let given = &a[1..];
    if !given.is_empty() {
        let ctor = types::get(class).and_then(|t| {
            let fits = |c: &Vec<(String, String)>| c.len() == given.len() && c.iter().zip(given).all(|(p, v)| (p.1 == "System.String") == v.is_str() || v.is_null() || p.1 == "System.Object" || p.1 == "System.Drawing.Color" || p.1.ends_with("Unit"));
            t.ctors.iter().find(|c| fits(c)).or_else(|| t.ctors.iter().find(|c| c.len() == given.len()))
        });
        for (i, v) in given.iter().enumerate() {
            let p = ctor.map(|c| c[i].0.clone()).unwrap_or_default();
            let mut n: String = p.chars().next().map(|f| f.to_uppercase().collect::<String>()).unwrap_or_default() + p.get(1..).unwrap_or("");
            n = match (class, n.as_str()) {
                ("System.Web.UI.HtmlControls.HtmlGenericControl", "Tag") => "TagName".into(),
                (_, "Tag") => "TagKey".into(),
                ("System.Web.Security.MembershipUser", "Name") => "UserName".into(),
                ("System.Web.UI.Pair", "X") => "First".into(),
                ("System.Web.UI.Pair", "Y") => "Second".into(),
                ("System.Web.UI.Triplet", "X") => "First".into(),
                ("System.Web.UI.Triplet", "Y") => "Second".into(),
                ("System.Web.UI.Triplet", "Z") => "Third".into(),
                (_, "NavigateUrl" | "Text" | "Value" | "ImageUrl") => n,
                _ => n,
            };
            if n == "TagKey" && v.is_str() { c.set("TagName", v.clone()); } else if class.ends_with(".Pair") || class.ends_with(".Triplet") { c.setf(&n, v.clone()); } else { c.set(&n, v.clone()); }
        }
    }
    let _ = vm;
    Ok(if derived { Value::Null } else { c })
}

fn static_method(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let num = |t: &str| t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').parse::<f64>().unwrap_or(0.0);
    match (class, name) {
        ("System.Web.UI.WebControls.Unit", _) => Some(Ok(match name {
            "Pixel" => Value::str(format!("{}px", s(0))),
            "Percentage" => Value::str(format!("{}%", s(0))),
            "Point" => Value::str(format!("{}pt", s(0))),
            "Parse" | "op_Implicit" | "ToString" => Value::str(props::unit(&s(0))),
            "get_Value" => Value::R8(num(&s(0))),
            "get_IsEmpty" => Value::Bool(s(0).is_empty()),
            "get_Type" => Value::I4(match s(0).trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-') { "pt" => 2, "pc" => 3, "in" => 4, "mm" => 5, "cm" => 6, "%" => 7, "em" => 8, "ex" => 9, _ => 1 }),
            "op_Equality" | "Equals" => Value::Bool(s(0) == s(1)),
            "op_Inequality" => Value::Bool(s(0) != s(1)),
            _ => return None,
        })),
        ("System.Web.UI.WebControls.FontUnit", "Point") => Some(Ok(Value::str(format!("{}pt", s(0))))),
        ("System.Web.UI.WebControls.FontUnit", "op_Implicit" | "Parse" | "ToString") => Some(Ok(Value::str(s(0)))),
        ("System.Web.UI.WebControls.FontUnit", _) if name.starts_with("get_") => Some(Ok(Value::str(&name[4..]))),
        ("System.Web.UI.DataBinder", "Eval") => Some(vm.data_eval(&a[0], &s(1), a.get(2).map(|f| f.to_display_string()).as_deref())),
        ("System.Web.UI.DataBinder", "GetPropertyValue") => Some(vm.data_member(&a[0], &s(1))),
        ("System.Web.UI.ScriptManager", _) => script::script_manager_static(vm, name, a),
        ("System.Web.UI.WebControls.WebParts.WebPartManager", "GetCurrentWebPartManager") => { let mut m = Value::Null; tree::walk(&vm.web.page.clone(), &mut |c| if short(c) == "WebPartManager" { m = c.clone() }); Some(Ok(m)) }
        ("System.Web.UI.HtmlTextWriter", _) => None,
        _ => login::statics(vm, class, name, a),
    }
}

/// A template with a single instance (UpdatePanel, WebPartZone) is built with the page, so that its controls
/// become page fields and exist before Init.
pub fn early_template(vm: &mut Vm, c: &Value, name: &str) -> R<()> {
    match (short(c).as_str(), name) {
        ("UpdatePanel", "ContentTemplate") => {
            let holder = tree::new_control("System.Web.UI.Control");
            tree::instantiate(vm, &c.get("ContentTemplate"), &holder)?;
            tree::add_child(vm, c, &holder, None)?;
            c.setf("$$made", Value::Bool(true));
            Ok(())
        }
        ("WebPartZone", "ZoneTemplate") => login::build_zone(vm, c),
        _ => Ok(()),
    }
}

/// Built-in implementation of the overridable and public methods of controls.
pub fn base_method(vm: &mut Vm, c: &Value, name: &str, a: &[Value]) -> R<Value> {
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let sh = short(c);
    let nil = Ok(Value::Null);
    if let Some(r) = data::method(vm, c, &sh, name, a) {
        return r;
    }
    if let Some(r) = nav::method(vm, c, &sh, name, a) {
        return r;
    }
    if let Some(r) = login::method(vm, c, &sh, name, a) {
        return r;
    }
    if let Some(r) = validate::method(vm, c, &sh, name, a) {
        return r;
    }
    if let Some(r) = script::method(vm, c, &sh, name, a) {
        return r;
    }
    match name {
        "OnInit" => { on_init(vm, c, &sh)?; raise(vm, c, "Init", arg(0))?; nil }
        "OnLoad" | "OnUnload" | "OnDataBinding" => { raise(vm, c, &name[2..], arg(0))?; nil }
        "OnPreRender" => { render::pre_render(vm, c, &sh)?; raise(vm, c, "PreRender", arg(0))?; nil }
        "OnPreInit" | "OnInitComplete" | "OnPreLoad" | "OnLoadComplete" | "OnPreRenderComplete" | "OnSaveStateComplete" | "OnError" => { raise(vm, c, &name[2..], arg(0))?; nil }
        "TrackViewState" => { tree::track(c); nil }
        "SaveViewState" => Ok(tree::save_own(c)),
        "LoadViewState" => { if arg(0).map(|_| ()).is_some() { tree::load_own(vm, c, &arg(0)); } nil }
        "SaveControlState" | "LoadControlState" | "InitializeCulture" | "FrameworkInitialize" | "AddParsedSubObject" | "CreateChildControls" | "ClearChildViewState" | "ClearChildState" | "SetDesignModeState" | "VerifyRenderingInServerForm" => {
            if sh == "WebPartZone" && name == "CreateChildControls" { return nil; }
            nil
        }
        "EnsureChildControls" => { tree::ensure_children(vm, c)?; nil }
        "Render" => { render::render(vm, c, &arg(0))?; nil }
        "RenderControl" => { render::control(vm, c, &arg(0))?; nil }
        "RenderChildren" => { render::children(vm, c, &arg(0))?; nil }
        "RenderContents" => { render::contents(vm, c, &arg(0))?; nil }
        "RenderAttributes" => { script::write_attributes(vm, c, &arg(0))?; nil }
        "RenderBeginTag" => { render::begin_tag(vm, c, &arg(0))?; nil }
        "RenderEndTag" => { render::close(&arg(0)); nil }
        "AddAttributesToRender" => { render::attributes(vm, c, &arg(0))?; nil }
        "DataBind" => { tree::data_bind(vm, c)?; nil }
        "DataBindChildren" => { for k in kids(c) { hook(vm, &k, "DataBind", vec![])?; } nil }
        "FindControl" => tree::find_control(vm, c, &arg(0).to_display_string()),
        "HasControls" => Ok(Value::Bool(!kids(c).is_empty())),
        "OnBubbleEvent" => on_bubble(vm, c, &sh, &arg(0), &arg(1)),
        "RaiseBubbleEvent" => { bubble(vm, c, arg(1))?; nil }
        "RaisePostBackEvent" => { if sh == "Page" { page::raise_postback(vm, &arg(0), &arg(1).to_display_string())?; } else { postback_event(vm, c, &sh, &arg(0).to_display_string())?; } nil }
        "LoadPostData" => post_data(vm, c, &sh, &arg(0).to_display_string()).map(Value::Bool),
        "RaisePostDataChangedEvent" => { changed_event(vm, c, &sh)?; nil }
        "ResolveUrl" => Ok(Value::str(services::absolute_url(vm, c, &arg(0).to_display_string()))),
        "ResolveClientUrl" => Ok(Value::str(services::control_url(vm, c, &arg(0).to_display_string()))),
        "MapPath" | "MapPathSecure" => Ok(Value::str(services::map_path(vm, &arg(0).to_display_string()))),
        "LoadControl" => page::load_control(vm, c, &arg(0).to_display_string()),
        "LoadTemplate" => Err("Unimplemented external method: System.Web.UI.TemplateControl::LoadTemplate".into()),
        "ParseControl" => page::parse_control(vm, c, &arg(0).to_display_string()),
        "InstantiateIn" => { tree::instantiate(vm, c, &arg(0))?; nil }
        "RegisterRequiresControlState" => { let k = arg(0); if vm.web.control_state.is_null() { vm.web.control_state = Value::list(vec![]); } vm.web.control_state.edit_items(|i| i.push(k)); nil }
        "RegisterRequiresPostBack" => { vm.web.needs_postback.push(arg(0)); nil }
        "RegisterRequiresRaiseEvent" | "RegisterRequiresViewStateEncryption" | "RegisterViewStateHandler" => nil,
        "GetDataItem" => Ok(vm.web.data_stack.last().cloned().unwrap_or(Value::Null)),
        "Eval" => { let item = vm.web.data_stack.last().cloned().unwrap_or(Value::Null); vm.data_eval(&item, &arg(0).to_display_string(), a.get(1).map(|f| f.to_display_string()).as_deref()) }
        "Focus" => { let id = tree::client_id(c); vm.web.scripts.startup.push(("focus".into(), format!("WebForm_AutoFocus('{}');", id))); vm.web.scripts.web_forms = true; nil }
        "GetType" => Ok(Value::str(vm.type_name(c))),
        "ApplyStyle" | "MergeStyle" | "CopyFrom" | "MergeWith" => { render::copy_style(vm, &arg(0), c, matches!(name, "MergeStyle" | "MergeWith")); nil }
        "AddCssClass" => { let v = format!("{} {}", c.gs("CssClass"), arg(0).to_display_string()); props::set(vm, c, "CssClass", Value::str(v.trim()))?; nil }
        "ClearSelection" => { props::select_only(c, None); nil }
        "Dispose" | "SetPropertyRow" | "EnsureID" | "DisposeUserControl" => nil,
        "GetAttribute" => { let at = props::collection(vm, c, "Attributes"); Ok(at.map(|m| m.get(&arg(0))).flatten().unwrap_or(Value::Null)) }
        "SetAttribute" => { props::set_attribute(vm, c, &arg(0).to_display_string(), &arg(1).to_display_string()); nil }
        "Equals" => Ok(Value::Bool(c.same(&arg(0)) || sh == "ListItem" && props::item_text(c, "Value") == props::item_text(&arg(0), "Value"))),
        "ToString" => Ok(match sh.as_str() { "ListItem" => Value::str(props::item_text(c, "Text")), _ => Value::str(vm.type_name(c)) }),
        "GetHashCode" => Ok(Value::I4(0)),
        "SetRenderMethodDelegate" => nil,
        _ => {
            // Protected On<Event> raisers
            if let Some((e, _)) = name.strip_prefix("On").and_then(|e| types::event(&c.ftype(), e)) {
                raise(vm, c, e, arg(0))?;
                if e == "Command" { bubble(vm, c, arg(0))?; }
                return nil;
            }
            unimplemented(&c.ftype(), name)
        }
    }
}

fn on_init(vm: &mut Vm, c: &Value, sh: &str) -> R<()> {
    if c.is_a("System.Web.UI.WebControls.BaseValidator") {
        vm.web.validators.push(c.clone());
    }
    match sh {
        "HtmlHead" => vm.web.page.setf("$$header", c.clone()),
        "HtmlForm" => vm.web.form_control = c.clone(),
        "ScriptManager" => vm.web.script_manager = c.clone(),
        _ => {}
    }
    data::on_init(vm, c, sh)
}

fn on_bubble(vm: &mut Vm, c: &Value, sh: &str, source: &Value, e: &Value) -> R<Value> {
    let is_cmd = e.is_a("System.Web.UI.WebControls.CommandEventArgs");
    if !is_cmd {
        return Ok(Value::Bool(false));
    }
    if let Some(r) = data::bubble_event(vm, c, sh, source, e)? {
        return Ok(Value::Bool(r));
    }
    if let Some(r) = login::bubble_event(vm, c, sh, source, e)? {
        return Ok(Value::Bool(r));
    }
    Ok(Value::Bool(false))
}

pub fn command_args(name: Value, argument: Value) -> Value {
    args("System.Web.UI.WebControls.CommandEventArgs", &[("CommandName", name), ("CommandArgument", argument)])
}

/// Raises the server-side event of the control that caused the postback.
fn postback_event(vm: &mut Vm, c: &Value, sh: &str, argument: &str) -> R<()> {
    let is_button = matches!(sh, "Button" | "LinkButton" | "ImageButton") || c.is_a("System.Web.UI.WebControls.Button") || c.is_a("System.Web.UI.WebControls.LinkButton");
    if is_button {
        if c.gb("CausesValidation") {
            validate::validate(vm, Some(&c.gs("ValidationGroup")))?;
        }
        let e = if sh == "ImageButton" { args("System.Web.UI.ImageClickEventArgs", &[("X", c.f("$$x")), ("Y", c.f("$$y"))]) } else { event_args() };
        if sh == "ImageButton" { for (k, p) in [("X", "$$x"), ("Y", "$$y")] { e.setf(k, c.f(p)); } }
        hook(vm, c, "OnClick", vec![e])?;
        let arg = if sh == "Button" && c.gs("CommandArgument").is_empty() { Value::str("") } else { c.get("CommandArgument") };
        return hook(vm, c, "OnCommand", vec![command_args(c.get("CommandName"), arg)]).map(|_| ());
    }
    match sh {
        "BulletedList" => raise(vm, c, "Click", args(&tree::wc("BulletedListEventArgs"), &[("Index", Value::I4(argument.parse().unwrap_or(0)))])),
        "ImageMap" => {
            let spot = c.f("$HotSpots").items().get(argument.parse::<usize>().unwrap_or(0)).cloned().unwrap_or(Value::Null);
            raise(vm, c, "Click", args(&tree::wc("ImageMapEventArgs"), &[("PostBackValue", spot.get("PostBackValue"))]))
        }
        "HtmlInputSubmit" | "HtmlInputButton" | "HtmlButton" | "HtmlAnchor" | "HtmlInputReset" => {
            if types::prop(&c.ftype(), "CausesValidation").is_some() && c.gb("CausesValidation") { validate::validate(vm, Some(&c.gs("ValidationGroup")))?; }
            raise(vm, c, "ServerClick", event_args())
        }
        "HtmlInputImage" => { let e = args("System.Web.UI.ImageClickEventArgs", &[]); e.setf("X", c.f("$$x")); e.setf("Y", c.f("$$y")); raise(vm, c, "ServerClick", e) }
        "Timer" => raise(vm, c, "Tick", event_args()),
        "Calendar" => render::calendar_event(vm, c, argument),
        _ => Ok(()),
    }
}

/// IPostBackDataHandler.LoadPostData. Returns true when the value changed.
fn post_data(vm: &mut Vm, c: &Value, sh: &str, key: &str) -> R<bool> {
    let posted = crate::obj::nv_get(&vm.web.form.clone(), key);
    let values: Vec<String> = vm.web.form.map(|m| m.get(&Value::str(key))).flatten().map(|l| l.items().iter().map(|v| v.to_display_string()).collect()).unwrap_or_default();
    let on = tree::enabled(c);
    match sh {
        "TextBox" | "HiddenField" | "HtmlInputText" | "HtmlInputHidden" | "HtmlTextArea" | "HtmlInputGenericControl" | "HtmlInputPassword" => {
            let Some(v) = posted else { return Ok(false) };
            let prop = if sh == "TextBox" { "Text" } else { "Value" };
            if sh == "TextBox" && (c.gb("ReadOnly") || !on) { return Ok(false); }
            let old = props::get(vm, c, prop).unwrap_or(Ok(Value::Null))?.to_display_string();
            if old == v { return Ok(false); }
            props::set(vm, c, prop, Value::str(v))?;
            Ok(true)
        }
        "CheckBox" | "HtmlInputCheckBox" => {
            if !on { return Ok(false); }
            let now = posted.map(|v| !v.is_empty()).unwrap_or(false);
            let changed = c.gb("Checked") != now;
            tree::set_tracked(c, "Checked", Value::Bool(now));
            Ok(changed)
        }
        "RadioButton" | "HtmlInputRadioButton" => {
            if !on { return Ok(false); }
            let mine = if sh == "RadioButton" { render::radio_value(c) } else { c.gs("Value") };
            let now = posted.as_deref() == Some(mine.as_str());
            let changed = c.gb("Checked") != now;
            tree::set_tracked(c, "Checked", Value::Bool(now));
            // Only the button that became checked raises CheckedChanged.
            Ok(changed && now)
        }
        "DropDownList" | "ListBox" | "RadioButtonList" | "CheckBoxList" | "HtmlSelect" => {
            if !on { return Ok(false); }
            let items = props::list_items(c);
            let before: Vec<bool> = items.iter().map(|i| i.gb("Selected")).collect();
            if sh == "CheckBoxList" {
                let uid = tree::unique_id(c);
                for (i, it) in items.iter().enumerate() {
                    if it.gb("Enabled") { it.set("Selected", Value::Bool(crate::obj::nv_get(&vm.web.form, &format!("{}${}", uid, i)).is_some())); }
                }
            } else {
                if posted.is_none() && matches!(sh, "DropDownList" | "RadioButtonList") { return Ok(false); }
                for it in &items { it.set("Selected", Value::Bool(values.contains(&props::item_text(it, "Value")))); }
            }
            let after: Vec<bool> = items.iter().map(|i| i.gb("Selected")).collect();
            // An unset drop-down shows its first item, so posting that item is not a change.
            let first_shown = matches!(sh, "DropDownList" | "HtmlSelect") && !before.contains(&true) && after.first() == Some(&true);
            Ok(before != after && !first_shown)
        }
        "ImageButton" | "HtmlInputImage" => {
            let get = |p: &str| crate::obj::nv_get(&vm.web.form, &format!("{}.{}", key, p)).and_then(|v| v.parse::<f64>().ok());
            if let (Some(x), Some(y)) = (get("x"), get("y")) {
                c.setf("$$x", Value::I4(x as i32));
                c.setf("$$y", Value::I4(y as i32));
                c.setf("$$clicked", Value::Bool(true));
            }
            Ok(false)
        }
        "TreeView" => nav::tree_post(vm, c),
        _ => Ok(false),
    }
}

fn changed_event(vm: &mut Vm, c: &Value, sh: &str) -> R<()> {
    if types::prop(&c.ftype(), "AutoPostBack").is_some() && c.gb("AutoPostBack") && c.gb("CausesValidation") {
        validate::validate(vm, Some(&c.gs("ValidationGroup")))?;
    }
    let event = match sh {
        "TextBox" => "TextChanged",
        "HiddenField" => "ValueChanged",
        "CheckBox" | "RadioButton" => "CheckedChanged",
        "TreeView" => return nav::tree_changed(vm, c),
        s if s.starts_with("Html") => "ServerChange",
        _ => "SelectedIndexChanged",
    };
    if sh.starts_with("Html") { return raise(vm, c, event, event_args()); }
    hook(vm, c, &format!("On{}", event), vec![event_args()]).map(|_| ())
}