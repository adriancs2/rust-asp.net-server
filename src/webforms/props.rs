//! Property and collection semantics of framework objects.
use super::tree::{self, add_child, args, client_id, kids, short, unique_id, wc, R};
use super::types;
use crate::format;
use crate::value::{ObjData, Value};
use crate::vm::{throw, Vm};

/// The declared spelling of a property that markup wrote in any case.
pub fn proper_name(c: &Value, name: &str) -> String {
    types::prop(&c.ftype(), name).map(|p| p.name.clone()).unwrap_or_else(|| name.to_string())
}

pub fn unit(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() { String::new() } else if s.parse::<f64>().is_ok() { format!("{}px", s) } else { s.to_lowercase() }
}

/// Converts markup text to a property type.
pub fn convert_text(vm: &mut Vm, s: &str, ty: &str, name: &str) -> R<Value> {
    let fail = |ty: &str| throw("System.Web.HttpParseException", format!("Cannot create an object of type '{}' from its string representation '{}' for the '{}' property.", ty, s, name));
    Ok(match ty {
        "System.String" | "System.Object" | "System.Drawing.Color" | "System.Char" => Value::str(s),
        "System.Web.UI.WebControls.Unit" => Value::str(unit(s)),
        "System.Web.UI.WebControls.FontUnit" => Value::Str(if s.parse::<f64>().is_ok() { format!("{}pt", s).into() } else { s.into() }),
        "System.String[]" => Value::array("System.String", s.split(',').map(|x| Value::str(x.trim())).collect()),
        "System.TimeSpan" => Value::str(s),
        _ if vm.is_enum(ty) => match types::enum_value(ty, s).or_else(|| vm.parse_as(s, ty).ok().map(|v| v.as_i64())) {
            Some(n) => Value::I4(n as i32),
            None => return fail(ty),
        },
        "System.Int16" | "System.Int32" | "System.Boolean" | "System.Double" | "System.Decimal" | "System.DateTime" | "System.Int64" | "System.Single" => match vm.parse_as(s, ty) { Ok(v) => v, Err(_) => return fail(ty) },
        _ => Value::str(s),
    })
}

/// Sets a property, sub-property (`Font-Bold`) or expando attribute from markup text.
pub fn set_text(vm: &mut Vm, c: &Value, name: &str, text: &str) -> R<()> {
    let ty = vm.type_name(c);
    if vm.is_user_type(&ty) {
        if let Some((n, asm_id, m)) = user_setter(vm, &ty, name) {
            let pt = vm.assemblies[asm_id].method_defs[m].sig.param_types[0].clone();
            let v = convert_text(vm, text, &pt, &n)?;
            vm.exec_method_def(asm_id, m, vec![c.clone(), v])?;
            return Ok(());
        }
    }
    let base = c.ftype();
    if let Some((first, rest)) = name.split_once('-') {
        if let Some(p) = types::prop(&base, first) {
            let sub = collection(vm, c, &p.name);
            return set_text(vm, &sub, rest, text);
        }
    }
    if let Some(p) = types::prop(&base, name).filter(|p| !p.flags.contains('n') && (p.flags.contains('w') || matches!(p.name.as_str(), "ID"))) {
        if base.ends_with(".Calendar") && p.name == "TodaysDate" {
            return throw("System.Web.HttpParseException", "The 'TodaysDate' property cannot be set declaratively.");
        }
        let v = convert_text(vm, text, &p.ty, &p.name)?;
        c.note(&p.name, &crate::obj::SETS);
        return set(vm, c, &p.name, v);
    }
    set_attribute(vm, c, name, text);
    Ok(())
}

fn user_setter(vm: &Vm, ty: &str, name: &str) -> Option<(String, usize, usize)> {
    let mut cur = ty.to_string();
    while vm.is_user_type(&cur) {
        if let Some(&asm_id) = vm.type_to_asm.get(&cur) {
            let asm = &vm.assemblies[asm_id];
            if let Some(p) = asm.properties.iter().find(|p| p.0 == cur && p.1.eq_ignore_ascii_case(name)) {
                return asm.find_method(&cur, &format!("set_{}", p.1)).map(|m| (p.1.to_string(), asm_id, m));
            }
        }
        cur = vm.base_of(&cur)?.to_string();
    }
    None
}

pub fn set_attribute(vm: &mut Vm, c: &Value, name: &str, text: &str) {
    let a = collection(vm, c, "Attributes");
    if name.eq_ignore_ascii_case("style") {
        let s = collection(vm, c, "Style");
        parse_style(&s, text);
        return;
    }
    a.map(|m| m.set(Value::str(name), Value::str(text)));
}

pub fn parse_style(style: &Value, text: &str) {
    for part in text.split(';') {
        if let Some((k, v)) = part.split_once(':') {
            style.map(|m| m.set(Value::str(k.trim()), Value::str(v.trim())));
        }
    }
}

/// Assigns the result of a data-binding expression.
pub fn set_value(vm: &mut Vm, c: &Value, name: &str, v: Value) -> R<()> {
    let ty = vm.type_name(c);
    if let Some((n, asm_id, m)) = vm.is_user_type(&ty).then(|| user_setter(vm, &ty, name)).flatten() {
        let pt = vm.assemblies[asm_id].method_defs[m].sig.param_types[0].clone();
        let v = if pt == "System.String" { Value::str(vm.to_s(&v)?) } else { vm.convert(&v, &pt)? };
        return vm.call_method(c, &format!("set_{}", n), vec![v]).map(|_| ());
    }
    if let Some((first, rest)) = name.split_once('-') {
        if types::prop(&c.ftype(), first).is_some() {
            let sub = collection(vm, c, &proper_name(c, first));
            return set_value(vm, &sub, rest, v);
        }
    }
    match types::prop(&c.ftype(), name) {
        Some(p) => {
            let v = match p.ty.as_str() {
                "System.String" => Value::Str(if v.is_null() { String::new().into() } else { vm.to_s(&v)?.into() }),
                "System.Object" => v,
                "System.Boolean" => if v.is_null() { Value::Bool(false) } else { vm.convert(&v, "System.Boolean")? },
                t if v.is_str() => { let s = v.to_display_string(); convert_text(vm, &s, t, &p.name)? }
                _ => v,
            };
            set(vm, c, &p.name, v)
        }
        None => { let s = vm.to_s(&v)?; set_attribute(vm, c, name, &s); Ok(()) }
    }
}

/// The object behind a complex property (style, collection), created on first use.
pub fn collection(vm: &mut Vm, c: &Value, name: &str) -> Value {
    let key = format!("${}", name);
    if let Some(v) = c.f_opt(&key).filter(|v| !v.is_null()) {
        return v;
    }
    let ty = types::prop(&c.ftype(), name).map(|p| p.ty.clone()).unwrap_or_else(|| match name { "Attributes" => "System.Web.UI.AttributeCollection".into(), "Style" => "System.Web.UI.CssStyleCollection".into(), _ => "System.Web.UI.WebControls.Style".into() });
    let ty = match name { "Views" => wc("ViewCollection"), _ => ty };
    let v = Value::managed(&ty);
    v.setf("$$owner", c.clone());
    if ty.ends_with(".WizardStepCollection") {
        // Steps live in an inner MultiView, whose children the collection exposes.
        let h = tree::new_control("System.Web.UI.Control");
        h.setf("$$auto", Value::str("WizardMultiView"));
        let _ = add_child(vm, c, &h, None);
        v.setf("$$owner", h.clone());
        v.setf("$items", h.f("$$kids"));
        c.setf(&key, v.clone());
        return v;
    }
    match ty.rsplit('.').next().unwrap_or("") {
        "AttributeCollection" | "CssStyleCollection" => v.setf("$map", Value::new_map(true)),
        "StateBag" => v.setf("$map", Value::new_map(false)),
        "ControlCollection" | "TableRowCollection" | "TableCellCollection" | "ViewCollection" | "HtmlTableRowCollection" | "HtmlTableCellCollection" => {
            if c.f("$$kids").is_null() { c.setf("$$kids", Value::list(vec![])); }
            v.setf("$items", c.f("$$kids"));
        }
        n if n.ends_with("Collection") => v.setf("$items", Value::list(vec![])),
        _ => {}
    }
    c.setf(&key, v.clone());
    // Other collections, such as Controls, refer back to the whole tree and are never saved here.
    if c.f("$$track").as_bool() && tree::saved_object(&ty) {
        // Created after tracking started: compare against an untouched object when saving.
        c.f("$$snap").map(|m| m.set(Value::str(key), Value::str(super::state::to_json(&v).to_string())));
    }
    let _ = vm;
    v
}

fn holds_controls(coll: &Value) -> bool {
    matches!(short(coll).as_str(), "ControlCollection" | "TableRowCollection" | "TableCellCollection" | "ViewCollection" | "HtmlTableRowCollection" | "HtmlTableCellCollection" | "WizardStepCollection")
}

pub fn collection_add(vm: &mut Vm, coll: &Value, item: &Value) -> R<()> {
    if holds_controls(coll) {
        return add_child(vm, &coll.f("$$owner"), item, None);
    }
    if coll.map(|_| ()).is_some() {
        coll.map(|m| m.set(item.clone(), item.clone()));
        return Ok(());
    }
    item.setf("$$parent", coll.f("$$owner"));
    coll.edit_items(|i| i.push(item.clone()));
    Ok(())
}

fn item_key(coll: &Value, item: &Value) -> Vec<String> {
    match short(coll).as_str() {
        "DataKeyCollection" | "DataKeyArray" => vec![],
        "RoleGroupCollection" => vec![],
        "MembershipUserCollection" => vec![item.gs("UserName")],
        "WizardStepCollection" | "WebPartCollection" => vec![item.gs("ID")],
        _ => vec![item.gs("ID"), item.gs("Name"), item.gs("Value")],
    }
}

pub fn collection_method(vm: &mut Vm, coll: &Value, name: &str, a: &[Value]) -> Option<R<Value>> {
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let at = |i: usize| arg(i).as_i32() as usize;
    let range = || Some(throw("System.ArgumentOutOfRangeException", "Specified argument was out of the range of valid values.\r\nParameter name: index"));
    // Dictionaries: Attributes, Style, ViewState
    if coll.map(|_| ()).is_some() {
        let key = |v: Value| match v { Value::I4(n) if short(coll) == "CssStyleCollection" => Value::str(css_name(n)), v => v };
        let v = match name {
            "get_Item" => { if short(coll) == "AttributeCollection" && arg(0).to_display_string().eq_ignore_ascii_case("style") { return Some(Ok(Value::str(style_text(&coll.f("$$owner").get("Style"))))); } coll.map(|m| m.get(&key(arg(0)))).flatten().unwrap_or(Value::Null) }
            "set_Item" | "Add" => {
                if short(coll) == "AttributeCollection" && arg(0).to_display_string().eq_ignore_ascii_case("style") { let s = collection(vm, &coll.f("$$owner"), "Style"); parse_style(&s, &arg(1).to_display_string()); return Some(Ok(Value::Null)); }
                if arg(1).is_null() && short(coll) != "StateBag" { coll.map(|m| m.remove(&key(arg(0)))); } else { coll.map(|m| m.set(key(arg(0)), arg(1))); }
                Value::Null
            }
            "Remove" => { coll.map(|m| m.remove(&key(arg(0)))); Value::Null }
            "Clear" => { coll.map(|m| m.clear()); Value::Null }
            "get_Count" => Value::I4(coll.map(|m| m.len())? as i32),
            "get_Keys" => Value::list(coll.map(|m| m.pairs().into_iter().map(|p| p.0).collect())?),
            "GetEnumerator" => Value::obj(ObjData::Enumerator { items: coll.map(|m| m.pairs().into_iter().map(|p| args("System.Collections.DictionaryEntry", &[("Key", p.0), ("Value", p.1)])).collect())?, index: -1 }),
            "get_Value" => Value::str(style_text(coll)),
            "set_Value" => { coll.map(|m| m.clear()); parse_style(coll, &arg(0).to_display_string()); Value::Null }
            "get_CssStyle" => collection(vm, &coll.f("$$owner"), "Style"),
            "SetItemDirty" | "SetDirty" => Value::Null,
            _ => return None,
        };
        return Some(Ok(v));
    }
    let items = coll.items();
    if holds_controls(coll) {
        let owner = coll.f("$$owner");
        let r = match name {
            "Add" => add_child(vm, &owner, &arg(0), None).map(|_| Value::I4(items.len() as i32)),
            "AddAt" => add_child(vm, &owner, &arg(1), if arg(0).as_i32() < 0 { None } else { Some(at(0)) }).map(|_| Value::Null),
            "Insert" => add_child(vm, &owner, &arg(1), Some(at(0))).map(|_| Value::Null),
            "AddRange" => { for k in arg(0).items() { if let Err(e) = add_child(vm, &owner, &k, None) { return Some(Err(e)); } } Ok(Value::Null) }
            "Remove" => { tree::remove_child(&owner, &arg(0)); Ok(Value::Null) }
            "RemoveAt" => match items.get(at(0)) { Some(k) => { tree::remove_child(&owner, k); Ok(Value::Null) } None => return range() },
            "Clear" => { tree::clear_children(&owner); Ok(Value::Null) }
            "get_Item" if matches!(a[0], Value::I4(_)) => match items.get(at(0)) { Some(k) => Ok(k.clone()), None => return range() },
            "get_Item" => tree::find_control(vm, &owner, &arg(0).to_display_string()),
            _ => return read_only(vm, coll, name, a),
        };
        return Some(r);
    }
    let is_list_item = short(coll) == "ListItemCollection";
    let wrap = |v: Value| if is_list_item && v.is_str() { args(&wc("ListItem"), &[("Text", v)]) } else { v };
    let r = match name {
        "Add" => { let v = wrap(arg(if short(coll) == "ScriptReferenceCollection" { 0 } else { 0 })); let v = if a.len() == 2 && short(coll) == "ParameterCollection" { args(&wc("Parameter"), &[("Name", arg(0)), ("DefaultValue", arg(1))]) } else { v }; v.setf("$$parent", coll.f("$$owner")); coll.edit_items(|i| i.push(v)); Ok(Value::I4(items.len() as i32)) }
        "AddRange" => { for v in arg(0).items() { let v = wrap(v); v.setf("$$parent", coll.f("$$owner")); coll.edit_items(|i| i.push(v)); } Ok(Value::Null) }
        "Insert" | "AddAt" => { let v = wrap(arg(1)); v.setf("$$parent", coll.f("$$owner")); coll.edit_items(|i| i.insert(at(0).min(i.len()), v)); Ok(Value::Null) }
        "RemoveAt" => { if at(0) >= items.len() { return range(); } coll.edit_items(|i| i.remove(at(0))); Ok(Value::Null) }
        "Remove" => { let v = arg(0); coll.edit_items(|i| if let Some(p) = i.iter().position(|x| x.same(&v) || v.is_str() && x.gs("Value") == v.to_display_string()) { i.remove(p); }); Ok(Value::Null) }
        "Clear" => { coll.edit_items(|i| i.clear()); Ok(Value::Null) }
        "FindByValue" | "FindByText" => { let k = if name == "FindByValue" { "Value" } else { "Text" }; Ok(items.into_iter().find(|i| item_text(i, k) == arg(0).to_display_string()).unwrap_or(Value::Null)) }
        "SelectRange" => { let (f, t) = (arg(0).ticks()?, arg(1).ticks()?); coll.edit_items(|i| { i.clear(); let mut d = f; while d <= t { i.push(Value::date(d)); d += format::TICKS_PER_DAY; } }); Ok(Value::Null) }
        "get_Item" if matches!(a.first(), Some(Value::I4(_))) => match items.get(at(0)) { Some(v) => Ok(v.clone()), None => return range() },
        "get_Item" => { let k = arg(0).to_display_string(); Ok(items.iter().find(|i| item_key(coll, i).iter().any(|x| x.eq_ignore_ascii_case(&k))).cloned().unwrap_or(Value::Null)) }
        "set_Item" => { coll.edit_items(|i| i[at(0)] = arg(1)); Ok(Value::Null) }
        _ => return read_only(vm, coll, name, a),
    };
    Some(r)
}

fn read_only(_vm: &mut Vm, coll: &Value, name: &str, a: &[Value]) -> Option<R<Value>> {
    let items = coll.items();
    let arg = a.first().cloned().unwrap_or(Value::Null);
    let find = |v: &Value| items.iter().position(|x| x.same(v) || x.equals(v)).map(|i| i as i32).unwrap_or(-1);
    Some(Ok(match name {
        "get_Count" => Value::I4(items.len() as i32),
        "GetEnumerator" => Value::obj(ObjData::Enumerator { items, index: -1 }),
        "Contains" => Value::Bool(find(&arg) >= 0),
        "IndexOf" | "GetRowIndex" | "GetCellIndex" => Value::I4(find(&arg)),
        "CopyTo" => { let at = a.get(1).map(|v| v.as_i32() as usize).unwrap_or(0); arg.edit_items(|d| for (i, v) in items.into_iter().enumerate() { d[at + i] = v; }); Value::Null }
        "get_IsReadOnly" | "get_IsSynchronized" => Value::Bool(false),
        _ => return None,
    }))
}

pub fn css_name(n: i32) -> String {
    let s = types::enum_name("System.Web.UI.HtmlTextWriterStyle", n as i64).unwrap_or("");
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() && i > 0 { out.push('-'); }
        out.push(c.to_ascii_lowercase());
    }
    out
}

pub fn style_text(s: &Value) -> String {
    s.map(|m| m.pairs().iter().map(|(k, v)| format!("{}:{};", k.to_display_string(), v.to_display_string())).collect::<String>()).unwrap_or_default()
}

/// ListItem.Text and ListItem.Value fall back to each other.
pub fn item_text(i: &Value, which: &str) -> String {
    let other = if which == "Text" { "Value" } else { "Text" };
    if i.has(which) && !i.get(which).is_null() { i.gs(which) } else { i.gs(other) }
}

fn selected(c: &Value) -> Option<usize> {
    list_items(c).iter().position(|i| i.gb("Selected"))
}

pub fn list_items(c: &Value) -> Vec<Value> {
    c.f("$Items").items()
}

pub fn select_only(c: &Value, index: Option<usize>) {
    for (i, it) in list_items(c).iter().enumerate() {
        it.set("Selected", Value::Bool(Some(i) == index));
    }
}

pub fn get(vm: &mut Vm, c: &Value, name: &str) -> Option<R<Value>> {
    let ok = |v: Value| Some(Ok(v));
    let b = |v: bool| Some(Ok(Value::Bool(v)));
    let ty = c.ftype();
    let sh = short(c);
    if types::is_a(&ty, "System.Web.UI.Control") {
        match name {
            "ClientID" => return ok(Value::str(client_id(c))),
            "UniqueID" => return ok(Value::str(unique_id(c))),
            "ID" => return ok(match c.get("ID") { Value::Str(s) if s.is_empty() => Value::Null, v => v }),
            "Page" => { let p = page_root(c); return ok(if p.is_null() { vm.web.page.clone() } else { p }); }
            "Parent" => return ok(c.f("$$parent")),
            "TemplateSourceDirectory" | "AppRelativeTemplateSourceDirectory" | "AppRelativeVirtualPath" => {
                let Some(p) = template_file(c) else { return ok(Value::str("")) };
                let dir = p.rsplit_once('/').map(|x| x.0).unwrap_or("");
                return ok(Value::Str(match name { "AppRelativeVirtualPath" => format!("~{}", p).into(), "TemplateSourceDirectory" => if dir.is_empty() { "/".into() } else { dir.to_string().into() }, _ => format!("~{}/", dir).into() }));
            }
            "NamingContainer" | "BindingContainer" => return ok(c.f("$$nc")),
            "TemplateControl" => return ok(c.f("$$tc")),
            "Visible" => return b(tree::visible(c)),
            "IsEnabled" => return b(tree::enabled(c)),
            "Controls" => { if let Err(e) = tree::ensure_children(vm, c) { return Some(Err(e)); } return ok(collection(vm, c, name)); }
            "HasChildViewState" | "ChildControlsCreated" => return b(c.f("$$made").as_bool()),
            "IsTrackingViewState" => return b(c.f("$$track").as_bool()),
            "ControlStyle" => return ok(c.clone()),
            "ControlStyleCreated" | "HasAttributes" => return b(true),
            "TagKey" | "TagName" if types::is_a(&ty, "System.Web.UI.WebControls.WebControl") => return ok(if name == "TagKey" { c.get(name) } else { Value::str(super::render::tag_of(c)) }),
            "Style" if types::is_a(&ty, "System.Web.UI.WebControls.WebControl") || types::is_a(&ty, "System.Web.UI.HtmlControls.HtmlControl") => return ok(collection(vm, c, "Style")),
            "Request" | "Response" | "Server" | "Session" | "Application" | "Cache" | "User" | "Context" if !c.has(name) => return Some(super::services::intrinsic(vm, name)),
            "ClientScript" => return ok(Value::managed("System.Web.UI.ClientScriptManager")),
            "IsPostBack" => return b(vm.web.is_postback),
            "IsAsync" | "IsCallback" => return b(false),
            "Master" => return ok(c.f("$$master")),
            "Header" => return ok(c.f("$$header")),
            "Form" => return ok(vm.web.form_control.clone()),
            "ViewStateUserKey" | "Theme" | "StyleSheetTheme" => return ok(c.get(name)),
            _ => {}
        }
    }
    if ty == "System.Web.UI.Page" {
        match name {
            "IsValid" => { let l = vm.web.validators.clone(); return b(l.iter().all(|v| v.gb("IsValid"))); }
            "Validators" => { let v = Value::managed("System.Web.UI.ValidatorCollection"); v.setf("$items", Value::list(vm.web.validators.clone())); return ok(v); }
            "PreviousPage" => return Some(super::page::previous_page(vm)),
            "IsCrossPagePostBack" => return b(c.f("$$cross").as_bool()),
            "Items" => return Some(super::services::intrinsic(vm, "Items")),
            _ => {}
        }
    }
    if types::is_a(&ty, "System.Web.UI.WebControls.ListControl") || sh == "HtmlSelect" {
        match name {
            "SelectedIndex" => { let s = selected(c); return ok(Value::I4(match s { Some(i) => i as i32, None if matches!(sh.as_str(), "DropDownList" | "HtmlSelect") && !list_items(c).is_empty() && !(sh == "HtmlSelect" && c.gb("Multiple")) => { select_only(c, Some(0)); 0 } None => -1 })); }
            "SelectedItem" => { let _ = get(vm, c, "SelectedIndex"); return ok(selected(c).map(|i| list_items(c)[i].clone()).unwrap_or(Value::Null)); }
            "SelectedValue" | "Text" | "Value" => { let _ = get(vm, c, "SelectedIndex"); return ok(selected(c).map(|i| Value::str(item_text(&list_items(c)[i], "Value"))).unwrap_or(Value::str(""))); }
            _ => {}
        }
    }
    match (sh.as_str(), name) {
        ("ListItem", "Text" | "Value") => return ok(Value::str(item_text(c, name))),
        ("UpdatePanel", "ContentTemplateContainer") => {
            // Markup builds it from the template; code gets an empty one to fill.
            if let Some(k) = kids(c).into_iter().next() { return ok(k); }
            let holder = tree::new_control("System.Web.UI.Control");
            if let Err(e) = add_child(vm, c, &holder, None) { return Some(Err(e)); }
            c.setf("$$made", Value::Bool(true));
            return ok(holder);
        }
        ("FontInfo", "Name") => return ok(c.get("Names").items().first().cloned().unwrap_or(Value::str(""))),
        ("Calendar", "SelectedDate") => return ok(collection(vm, c, "SelectedDates").items().first().cloned().unwrap_or(Value::date(0))),
        ("Calendar", "TodaysDate") if !c.has(name) => return ok(Value::date(crate::datetime::now_local_ticks() / format::TICKS_PER_DAY * format::TICKS_PER_DAY)),
        ("HtmlGenericControl" | "HtmlAnchor" | "HtmlTableCell" | "HtmlButton" | "HtmlTextArea" | "HtmlTitle", "InnerText" | "InnerHtml") | ("HtmlTextArea", "Value") => {
            let t: String = kids(c).iter().map(|k| k.gs("Text")).collect();
            return ok(Value::Str(if name == "InnerHtml" { t.into() } else { crate::xml::unescape(&t).into() }));
        }
        _ => {}
    }
    if let Some(r) = super::data::get(vm, c, &sh, name).or_else(|| super::nav::get(vm, c, &sh, name)).or_else(|| super::login::get(vm, c, &sh, name)) {
        return Some(r);
    }
    if c.has(name) {
        return ok(c.get(name));
    }
    let p = types::prop(&ty, name)?;
    let created = types::get(&p.ty).map(|t| !t.flags.contains('a') && !t.flags.contains('e') && !t.flags.contains('i')).unwrap_or(false)
        && ["Style", "FontInfo", "Collection", "Settings", "Definition", "StateBag"].iter().any(|s| p.ty.ends_with(s));
    if created {
        return ok(collection(vm, c, &p.name));
    }
    ok(c.get(name))
}

fn page_root(c: &Value) -> Value {
    let mut p = c.clone();
    while !p.is_null() {
        if p.is_a("System.Web.UI.Page") { return p; }
        p = p.f("$$parent");
    }
    Value::Null
}

pub fn set(vm: &mut Vm, c: &Value, name: &str, v: Value) -> R<()> {
    let ty = c.ftype();
    let sh = short(c);
    let v = match v { Value::Enum(_, n) => Value::I4(n as i32), v => v };
    if types::is_a(&ty, "System.Web.UI.WebControls.ListControl") || sh == "HtmlSelect" {
        match name {
            "SelectedIndex" => { select_only(c, usize::try_from(v.as_i32()).ok()); return Ok(()); }
            "SelectedValue" | "Text" | "Value" => {
                let s = v.to_display_string();
                let i = list_items(c).iter().position(|i| item_text(i, "Value") == s);
                if i.is_none() && !v.is_null() { if list_items(c).is_empty() { c.set("$pendingValue", v); } else if !s.is_empty() { return throw("System.ArgumentOutOfRangeException", format!("'{}' has a SelectedValue which is invalid because it does not exist in the list of items.\r\nParameter name: value", c.gs("ID"))); } }
                select_only(c, i);
                return Ok(());
            }
            _ => {}
        }
    }
    match (sh.as_str(), name) {
        ("ListItem", "Selected") => {
            c.set(name, v);
            return Ok(());
        }
        ("FontInfo", "Name") => { c.set("Names", Value::array("System.String", vec![v])); return Ok(()); }
        ("Calendar", "SelectedDate") => { c.note(name, &crate::obj::READS); let d = collection(vm, c, "SelectedDates"); let day = v.ticks().unwrap_or(0) / format::TICKS_PER_DAY * format::TICKS_PER_DAY; d.edit_items(|i| { i.clear(); if day > 0 { i.push(Value::date(day)); } }); return Ok(()); }
        ("HtmlGenericControl" | "HtmlAnchor" | "HtmlTableCell" | "HtmlButton" | "HtmlTextArea" | "HtmlTitle", "InnerText" | "InnerHtml" | "Text") | ("HtmlTextArea", "Value") => {
            let t = v.to_display_string();
            let t = if name == "InnerHtml" { t } else { super::render::eh(&t) };
            tree::clear_children(c);
            add_child(vm, c, &tree::literal(t.as_str()), None)?;
            tree::set_tracked(c, "InnerHtml", Value::str(t));
            return Ok(());
        }
        ("Page", "Title") => { c.set(name, v.clone()); return Ok(()); }
        ("HtmlHead", "Title") => { vm.web.page.set(name, v.clone()); return Ok(()); }
        (_, "Parent" | "Page") => return Ok(()),
        _ => {}
    }
    // Text replaces any child controls that markup created.
    if name == "Text" && matches!(sh.as_str(), "Label" | "LinkButton" | "HyperLink" | "TableCell" | "TableHeaderCell") && !kids(c).is_empty() {
        tree::clear_children(c);
    }
    if super::data::set(vm, c, &sh, name, &v)? || super::nav::set(vm, c, &sh, name, &v)? || super::login::set(vm, c, &sh, name, &v)? {
        return Ok(());
    }
    if c.f("$$track").as_bool() && c.is_a("System.Web.UI.Control") {
        tree::set_tracked(c, name, v);
    } else {
        c.set(name, v);
        // Styles report changes to view state through a comparison with their snapshot.
    }
    Ok(())
}
/// The file that declares a control: its own, or the one of its template control or parents.
pub fn template_file(c: &Value) -> Option<String> {
    let own = |c: &Value| Some(c.f("$$path").to_display_string()).filter(|p| !p.is_empty());
    if c.has("AppRelativeVirtualPath") { return Some(c.gs("AppRelativeVirtualPath").trim_start_matches('~').to_string()); }
    let mut path = own(c).or_else(|| own(&c.f("$$tc")));
    let mut up = c.f("$$parent");
    while path.is_none() && !up.is_null() { path = own(&up).or_else(|| own(&up.f("$$tc"))); up = up.f("$$parent"); }
    path
}