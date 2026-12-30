//! The control tree: naming, building from markup, templates, view state and event routing.
use std::sync::Arc;

use super::expr::{self, Scope, E};
use super::parser::{Node, Page, Tag};
use super::{render, state, types};
use crate::value::{ObjData, Value};
use crate::vm::{throw, Vm};

pub type R<T> = Result<T, String>;

pub const INIT: i32 = 1;
pub const VIEWSTATE: i32 = 2;
pub const LOADED: i32 = 3;
pub const PRERENDERED: i32 = 4;

/// Markup of a template together with the object that owns its expressions and event handlers.
pub struct Template {
    pub nodes: Vec<Node>,
    pub page: Arc<Page>,
}

pub fn kids(c: &Value) -> Vec<Value> {
    c.f("$$kids").items()
}

pub fn is(vm: &Vm, c: &Value, ty: &str) -> bool {
    vm.is_type(&vm.type_name(c), ty)
}

pub fn wc(name: &str) -> String {
    format!("System.Web.UI.WebControls.{}", name)
}

pub fn literal(text: impl Into<String>) -> Value {
    Value::managed("System.Web.UI.LiteralControl").with("Text", Value::str(text.into()))
}

pub fn args(ty: &str, props: &[(&str, Value)]) -> Value {
    let a = Value::managed(ty);
    for (k, v) in props {
        a.set(k, v.clone());
    }
    a
}

pub fn event_args() -> Value {
    Value::managed("System.EventArgs")
}

/// The class name without its namespace, for framework types and classes derived from them.
pub fn short(c: &Value) -> String {
    let t = c.ftype();
    t.rsplit('.').next().unwrap_or("").to_string()
}

pub fn unique_id(c: &Value) -> String {
    let id = own_id(c);
    let nc = c.f("$$nc");
    if nc.is_null() || nc.is_a("System.Web.UI.Page") {
        return id;
    }
    let p = unique_id(&nc);
    if p.is_empty() { id } else { format!("{}${}", p, id) }
}

pub fn own_id(c: &Value) -> String {
    match c.get("ID") {
        Value::Str(s) if !s.is_empty() => s.to_string(),
        _ => c.f("$$auto").to_display_string(),
    }
}

/// ClientIDMode.Predictable, which is the default since .NET 4.
pub fn client_id(c: &Value) -> String {
    fn prefix(c: &Value) -> String {
        let id = own_id(c);
        let nc = c.f("$$nc");
        if nc.is_null() || nc.is_a("System.Web.UI.Page") || nc.is_a("System.Web.UI.MasterPage") {
            return id;
        }
        let p = client_id(&nc);
        let item = c.is_a("System.Web.UI.IDataItemContainer") && !c.is_a("System.Web.UI.WebControls.IDataBoundItemControl");
        if p.is_empty() { id } else if id.is_empty() || item { p } else { format!("{}_{}", p, id) }
    }
    fn suffix(c: &Value) -> String {
        let mut n = c.f("$$nc");
        while !n.is_null() {
            if n.is_a("System.Web.UI.IDataItemContainer") {
                break;
            }
            n = n.f("$$nc");
        }
        let c_item = c.is_a("System.Web.UI.IDataItemContainer") && !c.is_a("System.Web.UI.WebControls.IDataBoundItemControl");
        if n.is_null() || n.is_a("System.Web.UI.WebControls.IDataBoundItemControl") || c_item {
            return String::new();
        }
        // Only the nearest item counts: the outer index is already part of the prefix.
        let i = n.f("$$display");
        if i.is_null() || i.as_i32() < 0 { String::new() } else { format!("_{}", i.as_i32()) }
    }
    if c.has("ClientID") {
        return c.gs("ClientID");
    }
    match c.gi("ClientIDMode") {
        3 => return own_id(c),
        1 => return unique_id(c).replace('$', "_"),
        _ => {}
    }
    (prefix(c) + &suffix(c)).replace('$', "_")
}

pub fn find_control(vm: &mut Vm, c: &Value, id: &str) -> R<Value> {
    let (first, rest) = id.split_once(['$', ':']).map(|(a, b)| (a, Some(b))).unwrap_or((id, None));
    ensure_children(vm, c)?;
    let container = if is(vm, c, "System.Web.UI.INamingContainer") { c.clone() } else { c.f("$$nc") };
    fn walk(vm: &mut Vm, c: &Value, id: &str) -> R<Value> {
        for k in kids(c) {
            if own_id(&k).eq_ignore_ascii_case(id) {
                return Ok(k);
            }
            if !is(vm, &k, "System.Web.UI.INamingContainer") {
                let f = walk(vm, &k, id)?;
                if !f.is_null() {
                    return Ok(f);
                }
            }
        }
        Ok(Value::Null)
    }
    let mut hit = walk(vm, if container.is_null() { c } else { &container }, first)?;
    if hit.is_null() {
        // A master page finds the content that the page supplies through its own placeholders.
        if c.is_a("System.Web.UI.Page") && !c.f("$$master").is_null() && first == own_id(&c.f("$$master")) {
            hit = c.f("$$master");
        }
    }
    match rest {
        Some(r) if !hit.is_null() => find_control(vm, &hit, r),
        _ => Ok(hit),
    }
}

/// Searches outwards through the naming containers, as ControlID properties do.
pub fn find_near(vm: &mut Vm, from: &Value, id: &str) -> R<Value> {
    let mut nc = from.f("$$nc");
    while !nc.is_null() {
        let hit = find_control(vm, &nc, id)?;
        if !hit.is_null() {
            return Ok(hit);
        }
        nc = nc.f("$$nc");
    }
    Ok(Value::Null)
}

// ---- Tree changes ----

pub fn new_control(ty: &str) -> Value {
    let c = Value::managed(ty);
    c.setf("$$kids", Value::list(vec![]));
    c
}

fn name_control(c: &Value, nc: &Value) {
    if nc.is_null() {
        return;
    }
    c.setf("$$nc", nc.clone());
    // These classes call PreventAutoID in the framework.
    let auto_free = matches!(short(c).as_str(), "LiteralControl" | "DataBoundLiteralControl" | "TableRow" | "TableCell" | "TableHeaderCell" | "TableHeaderRow" | "TableFooterRow" | "DetailsViewRow" | "FormViewRow");
    let has_id = matches!(c.get("ID"), Value::Str(s) if !s.is_empty());
    if !has_id && c.f("$$auto").is_null() && !auto_free {
        let n = nc.f("$$autoN").as_i32();
        nc.setf("$$autoN", Value::I4(n + 1));
        c.setf("$$auto", Value::str(format!("ctl{:02}", n)));
    }
}

pub fn add_child(vm: &mut Vm, parent: &Value, child: &Value, at: Option<usize>) -> R<()> {
    if !child.f("$$parent").is_null() {
        remove_child(&child.f("$$parent"), child);
    }
    if parent.f("$$kids").is_null() {
        parent.setf("$$kids", Value::list(vec![]));
    }
    let index = parent.f("$$kids").edit_items(|k| { let i = at.unwrap_or(k.len()).min(k.len()); k.insert(i, child.clone()); i }).unwrap_or(0);
    child.setf("$$parent", parent.clone());
    let nc = if is(vm, parent, "System.Web.UI.INamingContainer") { parent.clone() } else { parent.f("$$nc") };
    name_control(child, &nc);
    let st = parent.f("$$state").as_i32();
    if st >= INIT {
        init_rec(vm, child, &nc)?;
    }
    if st >= VIEWSTATE {
        let pend = parent.f("$$pend");
        let key = Value::I4(index as i32);
        if let Some(Some(s)) = pend.map(|m| m.remove(&key)) {
            load_state(vm, child, &s)?;
        } else {
            mark(child, VIEWSTATE);
        }
    }
    if st >= LOADED {
        load_rec(vm, child)?;
    }
    if st >= PRERENDERED {
        prerender_rec(vm, child)?;
    }
    Ok(())
}

fn mark(c: &Value, st: i32) {
    c.setf("$$state", Value::I4(st));
    for k in kids(c) {
        mark(&k, st);
    }
}

pub fn remove_child(parent: &Value, child: &Value) {
    parent.f("$$kids").edit_items(|k| k.retain(|x| !x.same(child)));
    child.setf("$$parent", Value::Null);
}

pub fn clear_children(c: &Value) {
    for k in kids(c) {
        k.setf("$$parent", Value::Null);
    }
    c.f("$$kids").edit_items(|k| k.clear());
    c.setf("$$autoN", Value::I4(0));
}

// ---- Calling overridable methods ----

/// Calls a lifecycle method: the application's override when there is one, otherwise the built-in behavior.
pub fn hook(vm: &mut Vm, c: &Value, name: &str, args: Vec<Value>) -> R<Value> {
    let ty = vm.type_name(c);
    if vm.is_user_type(&ty) {
        if let Some((asm_id, m)) = vm.resolve_virtual(&ty, name, args.len(), None) {
            let mut all = vec![c.clone()];
            all.extend(args);
            return Ok(vm.exec_method_def(asm_id, m, all)?.unwrap_or(Value::Null));
        }
    }
    super::base_method(vm, c, name, &args)
}

pub fn raise(vm: &mut Vm, c: &Value, event: &str, e: Value) -> R<()> {
    for d in c.f(&format!("$$ev:{}", event)).items() {
        vm.invoke_delegate(&d, vec![c.clone(), e.clone()])?;
    }
    Ok(())
}

pub fn has_event(c: &Value, event: &str) -> bool {
    !c.f(&format!("$$ev:{}", event)).items().is_empty()
}

pub fn add_handler(c: &Value, event: &str, d: Value) {
    let key = format!("$$ev:{}", event);
    if c.f(&key).is_null() {
        c.setf(&key, Value::list(vec![]));
    }
    c.f(&key).edit_items(|l| l.push(d));
}

/// Control.RaiseBubbleEvent: walks up until a control handles the event.
pub fn bubble(vm: &mut Vm, c: &Value, e: Value) -> R<()> {
    let mut p = c.f("$$parent");
    while !p.is_null() {
        if hook(vm, &p, "OnBubbleEvent", vec![c.clone(), e.clone()])?.as_bool() {
            return Ok(());
        }
        p = p.f("$$parent");
    }
    Ok(())
}

pub fn handler(vm: &mut Vm, owner: &Value, method: &str) -> Option<Value> {
    let ty = vm.type_name(owner);
    // Page_Load() without parameters is allowed too.
    let (asm_id, m) = vm.resolve_virtual(&ty, method, 2, None).or_else(|| vm.resolve_virtual(&ty, method, 0, None))?;
    Some(Value::obj(ObjData::Delegate { asm_id: asm_id as u32, method_token: 0x0600_0000 | (m as u32 + 1), target: Box::new(owner.clone()), type_args: Default::default(), method_args: Default::default(), declared: Default::default() }))
}

// ---- Lifecycle recursion ----

pub fn init_rec(vm: &mut Vm, c: &Value, nc: &Value) -> R<()> {
    if c.f("$$state").as_i32() >= INIT {
        return Ok(());
    }
    let own = if is(vm, c, "System.Web.UI.INamingContainer") { c.clone() } else { nc.clone() };
    let mut i = 0;
    loop {
        let list = kids(c);
        let Some(k) = list.get(i) else { break };
        name_control(k, &own);
        init_rec(vm, k, &own)?;
        i += 1;
    }
    c.setf("$$state", Value::I4(INIT));
    hook(vm, c, "OnInit", vec![event_args()])?;
    track(c);
    Ok(())
}

pub fn load_rec(vm: &mut Vm, c: &Value) -> R<()> {
    if c.f("$$state").as_i32() >= LOADED {
        return Ok(());
    }
    hook(vm, c, "OnLoad", vec![event_args()])?;
    let mut i = 0;
    loop {
        let list = kids(c);
        let Some(k) = list.get(i) else { break };
        load_rec(vm, k)?;
        i += 1;
    }
    c.setf("$$state", Value::I4(LOADED));
    Ok(())
}

pub fn prerender_rec(vm: &mut Vm, c: &Value) -> R<()> {
    if c.f("$$state").as_i32() >= PRERENDERED {
        return Ok(());
    }
    if c.gb("Visible") || !types::prop(&c.ftype(), "Visible").is_some() {
        ensure_children(vm, c)?;
        hook(vm, c, "OnPreRender", vec![event_args()])?;
        let mut i = 0;
        loop {
            let list = kids(c);
            let Some(k) = list.get(i) else { break };
            prerender_rec(vm, k)?;
            i += 1;
        }
    }
    c.setf("$$state", Value::I4(PRERENDERED));
    Ok(())
}

pub fn ensure_children(vm: &mut Vm, c: &Value) -> R<()> {
    if c.f("$$made").as_bool() || c.f("$$making").as_bool() {
        return Ok(());
    }
    c.setf("$$making", Value::Bool(true));
    hook(vm, c, "CreateChildControls", vec![])?;
    c.setf("$$making", Value::Bool(false));
    c.setf("$$made", Value::Bool(true));
    Ok(())
}

pub fn visible(c: &Value) -> bool {
    let mut p = c.clone();
    while !p.is_null() {
        if types::prop(&p.ftype(), "Visible").is_some() && !p.gb("Visible") {
            return false;
        }
        p = p.f("$$parent");
    }
    true
}

pub fn enabled(c: &Value) -> bool {
    let mut p = c.clone();
    while !p.is_null() {
        if p.is_a("System.Web.UI.WebControls.WebControl") && !p.gb("Enabled") {
            return false;
        }
        p = p.f("$$parent");
    }
    true
}

pub fn walk(c: &Value, f: &mut dyn FnMut(&Value)) {
    f(c);
    for k in kids(c) {
        walk(&k, f);
    }
}

// ---- View state ----

pub fn saved_object(ty: &str) -> bool {
    ["Style", "FontInfo", "AttributeCollection", "CssStyleCollection", "ListItemCollection", "TreeNodeCollection", "MenuItemCollection", "SelectedDatesCollection", "StateBag"].iter().any(|s| ty.ends_with(s))
}

fn object_fields(c: &Value) -> Vec<(String, Value)> {
    let Value::Obj(o) = c else { return vec![] };
    let mut out: Vec<(String, Value)> = match &*o.lock().unwrap() {
        ObjData::Managed { fields, .. } => fields.iter().filter(|(k, v)| k.starts_with('$') && !k.starts_with("$$") && matches!(v, Value::Obj(_))).map(|(k, v)| (k.to_string(), v.clone())).collect(),
        _ => vec![],
    };
    out.retain(|(_, v)| saved_object(&v.ftype()));
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn track(c: &Value) {
    if c.f("$$track").as_bool() {
        return;
    }
    c.setf("$$track", Value::Bool(true));
    let snap = Value::new_map(false);
    for (k, v) in object_fields(c) {
        snap.map(|m| m.set(Value::str(k), Value::str(state::to_json(&v).to_string())));
    }
    c.setf("$$snap", snap);
}

pub fn set_tracked(c: &Value, name: &str, v: Value) {
    c.set(name, v);
    if c.f("$$track").as_bool() {
        touch(c, name);
    }
}

pub fn touch(c: &Value, name: &str) {
    if c.f("$$dirty").is_null() {
        c.setf("$$dirty", Value::new_map(false));
    }
    c.f("$$dirty").map(|m| m.set(Value::str(name), Value::Bool(true)));
}

pub fn save_own(c: &Value) -> Value {
    let out = Value::new_map(false);
    for (k, _) in c.f("$$dirty").map(|m| m.pairs()).unwrap_or_default() {
        let name = k.to_display_string();
        if matches!(name.as_str(), "ID" | "DataSource" | "DataItem" | "EnableViewState") {
            continue;
        }
        out.map(|m| m.set(k, c.get(&name)));
    }
    for (k, v) in object_fields(c) {
        let now = state::to_json(&v).to_string();
        let before = c.f("$$snap").map(|m| m.get(&Value::str(k.as_str()))).flatten();
        let empty = Value::managed(&v.ftype());
        if before.map(|b| b.to_display_string() != now).unwrap_or(now != state::to_json(&empty).to_string()) {
            out.map(|m| m.set(Value::str(k), v));
        }
    }
    let items = super::props::list_items(c);
    if !items.is_empty() && items[0].is_a("System.Web.UI.WebControls.ListItem") {
        let on = items.iter().enumerate().filter(|x| x.1.gb("Selected")).map(|x| Value::I4(x.0 as i32)).collect();
        out.map(|m| m.set(Value::str("SelectedIndices"), Value::list(on)));
    }
    if out.map(|m| m.len()) == Some(0) { Value::Null } else { out }
}

pub fn load_own(vm: &mut Vm, c: &Value, st: &Value) {
    for (k, v) in st.map(|m| m.pairs()).unwrap_or_default() {
        let k = k.to_display_string();
        if k.starts_with('$') {
            let cur = c.f(&k);
            if cur.is_managed() {
                if let (Value::Obj(src), Value::Obj(dst)) = (&v, &cur) {
                    let copy = match &*src.lock().unwrap() { ObjData::Managed { fields, .. } => fields.clone(), _ => continue };
                    if let ObjData::Managed { fields, .. } = &mut *dst.lock().unwrap() {
                        fields.retain(|k, _| k.starts_with("$$") || k == "$type");
                        fields.extend(copy);
                    }
                }
            } else {
                v.setf("$$owner", c.clone());
                c.setf(&k, v);
            }
            super::nav::relink(&c.f(&k), c);
            // Not in the snapshot, so it stays in view state.
            c.f("$$snap").map(|m| m.remove(&Value::str(k.as_str())));
            touch_object(c, &k);
        } else {
            if k == "InnerHtml" {
                // Text that code or a postback put into an HTML control
                clear_children(c);
                let _ = add_child(vm, c, &literal(v.to_display_string()), None);
            }
            c.set(&k, v);
            touch(c, &k);
        }
    }
    if let Some(Some(on)) = st.map(|m| m.get(&Value::str("SelectedIndices"))) {
        let on: Vec<i32> = on.items().iter().map(|v| v.as_i32()).collect();
        for (i, it) in super::props::list_items(c).iter().enumerate() {
            it.set("Selected", Value::Bool(on.contains(&(i as i32))));
        }
    }
    let _ = vm;
}

fn touch_object(c: &Value, k: &str) {
    c.f("$$snap").map(|m| m.set(Value::str(k), Value::str("restored")));
}

pub fn save_state(vm: &mut Vm, c: &Value) -> R<Value> {
    if types::prop(&c.ftype(), "EnableViewState").is_some() && !c.gb("EnableViewState") {
        return Ok(Value::Null);
    }
    let own = hook(vm, c, "SaveViewState", vec![])?;
    let mut list = Vec::new();
    for (i, k) in kids(c).iter().enumerate() {
        let s = save_state(vm, k)?;
        if !s.is_null() {
            list.push(Value::list(vec![Value::I4(i as i32), s]));
        }
    }
    Ok(if own.is_null() && list.is_empty() { Value::Null } else { Value::list(vec![own, Value::list(list)]) })
}

pub fn load_state(vm: &mut Vm, c: &Value, st: &Value) -> R<()> {
    let parts = st.items();
    let own = parts.first().cloned().unwrap_or(Value::Null);
    if !own.is_null() {
        hook(vm, c, "LoadViewState", vec![own])?;
    }
    c.setf("$$state", Value::I4(VIEWSTATE));
    let pend = Value::new_map(false);
    for k in parts.get(1).map(|l| l.items()).unwrap_or_default() {
        let p = k.items();
        pend.map(|m| m.set(p[0].clone(), p[1].clone()));
    }
    c.setf("$$pend", pend.clone());
    // Data-bound controls rebuild their rows from the saved item count before the rows load their own state.
    if c.is_a("System.Web.UI.WebControls.BaseDataBoundControl") || matches!(short(c).as_str(), "Repeater" | "DataList" | "DataGrid" | "DataPager") {
        // Rows are created without state first, because their final positions identify their saved state.
        c.setf("$$state", Value::I4(INIT));
        c.setf("$$pend", Value::Null);
        super::data::recreate(vm, c)?;
        c.setf("$$pend", pend.clone());
        c.setf("$$state", Value::I4(VIEWSTATE));
    }
    for (i, k) in kids(c).iter().enumerate() {
        if let Some(Some(s)) = pend.map(|m| m.remove(&Value::I4(i as i32))) {
            load_state(vm, k, &s)?;
        } else if k.f("$$state").as_i32() < VIEWSTATE {
            mark(k, VIEWSTATE);
        }
    }
    Ok(())
}

// ---- Building controls from markup ----

pub fn make(vm: &mut Vm, ty: &str) -> R<Value> {
    let c = vm.activate(ty)?;
    if c.f("$$kids").is_null() {
        c.setf("$$kids", Value::list(vec![]));
    }
    Ok(c)
}

pub fn build_nodes(vm: &mut Vm, parent: &Value, nodes: &[Node], owner: &Value, page: &Arc<Page>, fields: bool) -> R<()> {
    let has_code = nodes.iter().any(|n| matches!(n, Node::Code(_) | Node::Expr(_) | Node::Encoded(_)));
    let mut parts: Vec<Result<String, usize>> = Vec::new();
    let mut segments: Vec<render::Segment> = Vec::new();
    let mut i = 0;
    while i < nodes.len() {
        match &nodes[i] {
            Node::Text(_) | Node::Bind(_) => {
                // A run of text and binding expressions becomes one literal control.
                let start = i;
                while i < nodes.len() && matches!(nodes[i], Node::Text(_) | Node::Bind(_)) {
                    i += 1;
                }
                let run = &nodes[start..i];
                let lit = if let [Node::Text(t)] = run {
                    literal(t.as_str())
                } else {
                    let l = Value::managed("System.Web.UI.DataBoundLiteralControl");
                    let mut p = Vec::new();
                    for n in run {
                        match n {
                            Node::Text(t) => p.push(Ok(t.clone())),
                            Node::Bind(e) => p.push(Err(expr::parse_expr(e)?)),
                            _ => {}
                        }
                    }
                    l.setf("$$parts", Value::native(Arc::new(p)));
                    l.setf("$$tc", owner.clone());
                    l
                };
                lit.setf("$$kids", Value::list(vec![]));
                segments.push(render::Segment::Child(kids(parent).len()));
                add_child(vm, parent, &lit, None)?;
                parts.push(Err(segments.len() - 1));
                continue;
            }
            Node::Tag(t) => {
                if t.class == "System.Web.UI.WebControls.Content" {
                    i += 1;
                    continue;
                }
                let at = kids(parent).len();
                let c = build_tag(vm, t, owner, page, fields)?;
                segments.push(render::Segment::Child(at));
                add_child(vm, parent, &c, None)?;
                parts.push(Err(segments.len() - 1));
            }
            Node::Expr(e) => {
                segments.push(render::Segment::Expr(expr::parse_expr(e)?, false));
                parts.push(Err(segments.len() - 1));
            }
            Node::Encoded(e) => {
                segments.push(render::Segment::Expr(expr::parse_expr(e)?, true));
                parts.push(Err(segments.len() - 1));
            }
            Node::Code(c) => parts.push(Ok(c.clone())),
        }
        i += 1;
    }
    if has_code {
        let program = expr::parse_blocks(&parts)?;
        parent.setf("$$code", Value::native(Arc::new((program, segments))));
        parent.setf("$$tc", owner.clone());
    }
    Ok(())
}

/// Makes a control known to the class behind the file: as the field of that name, or through a property that sets it.
fn connect(vm: &mut Vm, owner: &Value, id: &str, c: &Value) -> R<()> {
    owner.setf(id, c.clone());
    let class = vm.type_name(owner);
    if let Some((name, ty)) = user_property(vm, &class, id) {
        if name == id && vm.is_instance(c, &ty) && vm.resolve_virtual(&class, &format!("set_{}", id), 1, None).is_some() { vm.set_member(owner, id, c.clone())?; }
    }
    Ok(())
}

fn build_tag(vm: &mut Vm, tag: &Arc<Tag>, owner: &Value, page: &Arc<Page>, fields: bool) -> R<Value> {
    let c = if tag.src.is_empty() { make(vm, &tag.class)? } else { super::page::load_control(vm, owner, &tag.src)? };
    if tag.prefix.is_empty() {
        c.set("TagName", Value::str(tag.name.to_lowercase()));
    }
    c.setf("$$tc", owner.clone());
    apply_attributes(vm, &c, tag, owner)?;
    apply_children(vm, &c, tag, owner, page, fields)?;
    if fields {
        let id = c.get("ID").to_display_string();
        if !id.is_empty() {
            connect(vm, owner, &id, &c)?;
        }
    }
    Ok(c)
}

fn apply_attributes(vm: &mut Vm, c: &Value, tag: &Tag, owner: &Value) -> R<()> {
    for (name, val) in &tag.attrs {
        if let Some(ev) = name.get(..2).filter(|p| p.eq_ignore_ascii_case("on")).map(|_| &name[2..]) {
            let ty = vm.type_name(c);
            let event = if let Some(e) = types::event(&c.ftype(), ev) { Some(e.0.clone()) } else { None };
            let user = vm.is_user_type(&ty).then(|| {
                vm.assemblies.iter().find_map(|asm| {
                    asm.method_defs
                        .iter()
                        .find(|m| m.name.strip_prefix("add_").map(|n| n.eq_ignore_ascii_case(ev)).unwrap_or(false) && vm.is_type(&ty, &m.owner_type))
                        .map(|m| m.name[4..].to_string())
                })
            }).flatten();
            if event.is_some() || user.is_some() {
                let Some(d) = handler(vm, owner, val) else {
                    return throw("System.Web.HttpCompileException", format!("'{}' does not contain a definition for '{}'", vm.type_name(owner), val));
                };
                match (user, event) {
                    (Some(e), _) => { vm.call_method(c, &format!("add_{}", e), vec![d])?; }
                    (_, Some(e)) => add_handler(c, &e, d),
                    _ => {}
                }
                continue;
            }
        }
        let v = val.trim();
        if let Some(e) = v.strip_prefix("<%#").and_then(|e| e.strip_suffix("%>")) {
            add_binding(c, name, e)?;
            c.setf("$$tc", owner.clone());
        } else if let Some(e) = v.strip_prefix("<%$").and_then(|e| e.strip_suffix("%>")) {
            let s = super::services::expression_builder(vm, e.trim())?;
            super::props::set_text(vm, c, name, &s)?;
        } else {
            super::props::set_text(vm, c, name, val)?;
        }
    }
    Ok(())
}

pub type Bindings = Vec<(String, Arc<E>, Option<String>)>;

fn add_binding(c: &Value, name: &str, src: &str) -> R<()> {
    let e = expr::parse_expr(src.trim())?;
    let field = match &*e {
        E::Call(f, a) if matches!(&**f, E::Id(n) if n == "Bind") => match a.first() { Some(E::Lit(v)) => Some(v.to_display_string()), _ => None },
        _ => None,
    };
    let mut list: Bindings = c.f("$$bind").as_native::<Bindings>().map(|b| (*b).clone()).unwrap_or_default();
    list.push((name.into(), e, field));
    c.setf("$$bind", Value::native(Arc::new(list)));
    Ok(())
}

fn apply_children(vm: &mut Vm, c: &Value, tag: &Tag, owner: &Value, page: &Arc<Page>, fields: bool) -> R<()> {
    if tag.children.is_empty() {
        return Ok(());
    }
    let base = c.ftype();
    let flags = types::get(&base).map(|t| t.flags.clone()).unwrap_or_default();
    if base == "System.Web.UI.HtmlControls.HtmlSelect" {
        for t in tag.tags() {
            // <option selected="selected"> is HTML, not a Boolean property.
            let on = t.attr("selected").is_some();
            let plain = Arc::new(Tag { attrs: t.attrs.iter().filter(|a| !a.0.eq_ignore_ascii_case("selected")).cloned().collect(), children: t.children.clone(), name: t.name.clone(), class: t.class.clone(), ..Default::default() });
            let item = build_object(vm, &plain, &wc("ListItem"), owner, page)?;
            item.set("Selected", Value::Bool(on));
            super::props::collection(vm, c, "Items").edit_items(|i| i.push(item));
        }
        return Ok(());
    }
    let class = vm.type_name(c);
    let control = vm.is_type(&class, "System.Web.UI.Control");
    if control && !vm.parse_children(&class).unwrap_or(flags.contains('p')) {
        // Text-only content sets the property of controls such as Label, LinkButton and TableCell.
        if let ([Node::Text(t)], true) = (tag.children.as_slice(), matches!(short(c).as_str(), "Label" | "LinkButton" | "HyperLink" | "TableCell" | "TableHeaderCell" | "Literal" | "Localize")) {
            c.set("Text", Value::str(t.clone()));
            return Ok(());
        }
        return build_nodes(vm, c, &tag.children, owner, page, fields);
    }
    let default = flags.split_once("p=").map(|x| x.1.to_string()).unwrap_or_default();
    if types::prop(&base, &default).map(|p| p.ty == "System.String").unwrap_or(false) {
        if tag.tags().next().is_none() {
            let raw = tag.text();
            c.set(&default, Value::Str(if short(c) == "ListItem" { crate::xml::unescape(raw.trim()).into() } else { crate::xml::unescape(&raw).into() }));
            return Ok(());
        }
    }
    apply_properties(vm, c, tag, &default, owner, page, fields)
}

/// A property that a class of the application declares: (declared name, type).
pub fn user_property(vm: &mut Vm, class: &str, name: &str) -> Option<(String, String)> {
    let mut cur = class.to_string();
    while vm.is_user_type(&cur) {
        if let Some(&id) = vm.type_to_asm.get(&cur) {
            let asm = &vm.assemblies[id];
            if let Some(p) = asm.properties.iter().find(|p| p.0 == cur && p.1.eq_ignore_ascii_case(name)) {
                let ty = asm.find_method(&cur, &format!("get_{}", p.1)).map(|m| asm.method_defs[m].sig.ret_type.clone())
                    .or_else(|| asm.find_method(&cur, &format!("set_{}", p.1)).and_then(|m| asm.method_defs[m].sig.param_types.first().cloned()))?;
                return Some((p.1.clone().to_string(), ty.to_string()));
            }
        }
        cur = vm.base_of(&cur)?.to_string();
    }
    None
}

/// Child tags for a property of an application class: an object to fill in or a collection to add to.
fn apply_user_property(vm: &mut Vm, c: &Value, name: &str, t: &Arc<Tag>, owner: &Value, page: &Arc<Page>, fields: bool) -> R<()> {
    let mut target = vm.get_member(c, name)?;
    if target.is_null() {
        let ty = user_property(vm, &vm.type_name(c), name).map(|p| p.1).unwrap_or_default();
        target = vm.new_object(&ty, vec![])?;
        vm.set_member(c, name, target.clone())?;
    }
    let mut items = false;
    for x in t.tags().filter(|x| !x.class.is_empty()) {
        items = true;
        let o = if vm.is_type(&x.class, "System.Web.UI.Control") { build_tag(vm, x, owner, page, fields)? } else {
            let o = build_object(vm, x, &x.class.clone(), owner, page)?;
            if fields { let id = o.gs("ID"); if !id.is_empty() { connect(vm, owner, &id, &o)?; } }
            o
        };
        if target.is_a("System.Web.UI.ControlCollection") { super::props::collection_add(vm, &target, &o)?; } else { vm.call_method(&target, "Add", vec![o])?; }
    }
    if !items {
        apply_attributes(vm, &target, t, owner)?;
        if target.is_managed() { apply_properties(vm, &target, t, "", owner, page, fields)?; }
    }
    Ok(())
}

fn apply_properties(vm: &mut Vm, c: &Value, tag: &Tag, default: &str, owner: &Value, page: &Arc<Page>, fields: bool) -> R<()> {
    let base = c.ftype();
    for t in tag.tags() {
        if !t.class.is_empty() {
            add_item(vm, c, default, t, owner, page, fields)?;
            continue;
        }
        let user_ty = vm.type_name(c);
        let prop = types::prop(&base, &t.name);
        if let Some((name, ty)) = if prop.is_none() { user_property(vm, &user_ty, &t.name) } else { None } {
            match ty.as_str() {
                "System.Web.UI.ITemplate" => {}
                "System.String" => { super::props::set_text(vm, c, &name, &crate::xml::unescape(&t.text()))?; continue; }
                _ => { apply_user_property(vm, c, &name, t, owner, page, fields)?; continue; }
            }
        }
        let ty = prop.map(|p| p.ty.clone()).unwrap_or("System.Web.UI.ITemplate".into());
        let name = prop.map(|p| p.name.clone()).unwrap_or(t.name.clone());
        if ty == "System.Web.UI.ITemplate" {
            let single = prop.map(|p| p.flags.contains('1')).unwrap_or(false);
            let v = Value::managed("System.Web.UI.CompiledTemplate");
            v.setf("$$nodes", Value::native(Arc::new(Template { nodes: t.children.clone(), page: page.clone() })));
            v.setf("$$tc", owner.clone());
            v.setf("$$fields", Value::Bool(single && fields));
            if vm.is_user_type(&user_ty) && prop.is_none() { vm.call_method(c, &format!("set_{}", name), vec![v])?; } else { c.set(&name, v); }
            if single && fields { super::early_template(vm, c, &name)?; }
        } else if ty == "System.String" {
            super::props::set_text(vm, c, &name, &crate::xml::unescape(&t.text()))?;
        } else {
            let sub = super::props::collection(vm, c, &name);
            if t.tags().any(|x| !x.class.is_empty()) || ty.ends_with("Collection") {
                for x in t.tags() { add_item(vm, c, &name, x, owner, page, fields)?; }
            }
            if !ty.ends_with("Collection") {
                for (k, v) in &t.attrs { super::props::set_text(vm, &sub, k, v)?; }
                apply_properties(vm, &sub, &Tag { children: t.children.iter().filter(|n| matches!(n, Node::Tag(x) if x.class.is_empty())).cloned().collect(), ..Default::default() }, "", owner, page, fields)?;
            }
        }
    }
    Ok(())
}

fn add_item(vm: &mut Vm, c: &Value, prop: &str, t: &Arc<Tag>, owner: &Value, page: &Arc<Page>, fields: bool) -> R<()> {
    let class = t.class.clone();
    let coll = super::props::collection(vm, c, prop);
    if vm.is_type(&class, "System.Web.UI.Control") {
        let k = build_tag(vm, t, owner, page, fields)?;
        super::props::collection_add(vm, &coll, &k)?;
    } else {
        let o = build_object(vm, t, &class, owner, page)?;
        if fields { let id = o.gs("ID"); if !id.is_empty() { connect(vm, owner, &id, &o)?; } }
        super::props::collection_add(vm, &coll, &o)?;
    }
    Ok(())
}

/// Builds a non-control object: list items, grid columns, parameters, menu items, tree nodes.
fn build_object(vm: &mut Vm, t: &Arc<Tag>, class: &str, owner: &Value, page: &Arc<Page>) -> R<Value> {
    let o = vm.new_object(class, vec![])?;
    o.setf("$$tc", owner.clone());
    apply_attributes(vm, &o, t, owner)?;
    if !t.children.is_empty() {
        apply_children(vm, &o, t, owner, page, false)?;
    }
    Ok(o)
}

/// ITemplate.InstantiateIn
pub fn instantiate(vm: &mut Vm, template: &Value, container: &Value) -> R<()> {
    if template.is_null() {
        return Ok(());
    }
    let Some(t) = template.f("$$nodes").as_native::<Template>() else {
        // A template class written by the application
        vm.call_method(template, "InstantiateIn", vec![container.clone()])?;
        return Ok(());
    };
    build_nodes(vm, container, &t.nodes, &template.f("$$tc"), &t.page, template.f("$$fields").as_bool())
}

// ---- Data binding ----

pub fn data_bind(vm: &mut Vm, c: &Value) -> R<()> {
    let item = is(vm, c, "System.Web.UI.IDataItemContainer") && !c.f("$DataItem").is_null();
    if item {
        vm.web.data_stack.push(c.f("$DataItem"));
    }
    let r = (|| {
        evaluate_bindings(vm, c)?;
        hook(vm, c, "OnDataBinding", vec![event_args()])?;
        ensure_children(vm, c)?;
        let mut i = 0;
        loop {
            let list = kids(c);
            let Some(k) = list.get(i) else { break };
            hook(vm, k, "DataBind", vec![])?;
            i += 1;
        }
        Ok(())
    })();
    if item {
        vm.web.data_stack.pop();
    }
    r
}

pub fn evaluate_bindings(vm: &mut Vm, c: &Value) -> R<()> {
    let container = c.f("$$nc");
    if let Some(parts) = c.f("$$parts").as_native::<Vec<Result<String, Arc<E>>>>() {
        let mut out = String::new();
        for p in parts.iter() {
            match p {
                Ok(t) => out.push_str(t),
                Err(e) => {
                    let mut s = Scope { this: c.f("$$tc"), container: container.clone(), vars: vec![], ..Default::default() };
                    let v = vm.eval(e, &mut s)?;
                    if !v.is_null() { out.push_str(&vm.to_s(&v)?); }
                }
            }
        }
        set_tracked(c, "Text", Value::str(out));
    }
    if let Some(b) = c.f("$$bind").as_native::<Bindings>() {
        for (name, e, field) in b.iter() {
            if field.is_some() && vm.web.data_stack.last().map(|v| v.is_null()).unwrap_or(true) { continue; }
            let mut s = Scope { this: c.f("$$tc"), container: container.clone(), vars: vec![], ..Default::default() };
            let v = vm.eval(e, &mut s)?;
            super::props::set_value(vm, c, name, v)?;
        }
    }
    Ok(())
}

/// Collects the values of two-way `Bind` expressions below a container.
pub fn extract_values(vm: &mut Vm, c: &Value, out: &Value) -> R<()> {
    if let Some(b) = c.f("$$bind").as_native::<Bindings>() {
        for (name, _, field) in b.iter() {
            if let Some(f) = field {
                let v = vm.get_member(c, &super::props::proper_name(c, name))?;
                out.map(|m| m.set(Value::str(f.as_str()), v));
            }
        }
    }
    for k in kids(c) {
        extract_values(vm, &k, out)?;
    }
    Ok(())
}