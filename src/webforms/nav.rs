//! SiteMap, SiteMapPath, Menu and TreeView.
use std::sync::Arc;

use super::props::{collection, item_text};
use super::render::{add_style, attr, close, css, ea, eh, open, raw, sty};
use super::script::{post_link, post_ref, resource};
use super::services::{control_url, resolve_url};
use super::sources::{self, Select};
use super::tree::{self, add_child, args, client_id, event_args, instantiate, kids, new_control, raise, set_tracked, short, unique_id, wc, R};
use crate::value::Value;
use crate::vm::{throw, Vm};
use crate::xml::Xml;

const SKIP: &str = "position:absolute;left:-10000px;top:auto;width:1px;height:1px;overflow:hidden;";

// ---- Site map ----

fn site_node(vm: &mut Vm, x: &Arc<Xml>, parent: &Value) -> Value {
    let n = Value::managed("System.Web.SiteMapNode");
    let url = x.attr("url").map(|u| resolve_url(vm, u)).unwrap_or_default();
    for (k, v) in [("Title", x.attr("title").unwrap_or("")), ("Description", x.attr("description").unwrap_or("")), ("Url", &url)] {
        n.set(k, Value::str(v));
    }
    n.setf("$xmlAttrs", Value::list(x.attrs.iter().map(|(k, v)| Value::list(vec![Value::str(k.as_str()), Value::str(v.as_str())])).collect()));
    n.setf("$$parent", parent.clone());
    let list: Vec<Value> = x.elements().cloned().collect::<Vec<_>>().iter().map(|c| site_node(vm, c, &n)).collect();
    let coll = Value::managed("System.Web.SiteMapNodeCollection");
    coll.setf("$items", Value::list(list));
    n.set("ChildNodes", coll);
    n
}

pub fn site_map(vm: &mut Vm) -> R<Value> {
    if vm.web.sitemap.is_null() {
        let f = vm.app_root.join("Web.sitemap");
        let t = std::fs::read_to_string(&f).or_else(|_| throw("System.InvalidOperationException", format!("The file {} required by XmlSiteMapProvider does not exist.", f.display())))?;
        let doc = crate::xml::parse(&t)?;
        let Some(root) = doc.elements().next().cloned() else { return Ok(Value::Null) };
        vm.web.sitemap = site_node(vm, &root, &Value::Null);
    }
    Ok(vm.web.sitemap.clone())
}

fn children_of(n: &Value) -> Vec<Value> {
    n.get("ChildNodes").items()
}

fn find_node(n: &Value, url: &str) -> Value {
    if n.gs("Url").eq_ignore_ascii_case(url) {
        return n.clone();
    }
    children_of(n).iter().map(|c| find_node(c, url)).find(|x| !x.is_null()).unwrap_or(Value::Null)
}

pub fn current_node(vm: &mut Vm) -> R<Value> {
    let root = site_map(vm)?;
    Ok(find_node(&root, &vm.web.path.clone()))
}

pub fn source_nodes(vm: &mut Vm, ds: &Value) -> R<Vec<Value>> {
    let url = ds.gs("StartingNodeUrl");
    let root = site_map(vm)?;
    let start = if ds.gb("StartFromCurrentNode") { current_node(vm)? } else if url.is_empty() { root } else { let u = resolve_url(vm, &url); find_node(&root, &u) };
    if start.is_null() { return Ok(vec![]); }
    Ok(if ds.gb("ShowStartingNode") { vec![start] } else { children_of(&start) })
}

pub fn site_map_static(vm: &mut Vm, name: &str) -> Option<R<Value>> {
    match name {
        "get_RootNode" => Some(site_map(vm)),
        "get_CurrentNode" => Some(current_node(vm)),
        "get_Enabled" => Some(Ok(Value::Bool(true))),
        _ => None,
    }
}

// ---- Shared item helpers (MenuItem, TreeNode) ----

fn sub(i: &Value) -> Vec<Value> {
    i.f(if short(i) == "MenuItem" { "$ChildItems" } else { "$ChildNodes" }).items()
}

fn roots(c: &Value) -> Vec<Value> {
    c.f(if short(c) == "Menu" { "$Items" } else { "$Nodes" }).items()
}

fn parent_item(i: &Value) -> Value {
    let p = i.f("$$parent");
    if matches!(short(&p).as_str(), "MenuItem" | "TreeNode") { p } else { Value::Null }
}

fn depth(i: &Value) -> i32 {
    let p = parent_item(i);
    if p.is_null() { 0 } else { depth(&p) + 1 }
}

fn path(i: &Value, sep: &str) -> String {
    let p = parent_item(i);
    let v = item_text(i, "Value");
    if p.is_null() { v } else { format!("{}{}{}", path(&p, sep), sep, v) }
}

fn owner(i: &Value) -> Value {
    let mut p = i.clone();
    while !p.is_null() && !matches!(short(&p).as_str(), "Menu" | "TreeView") { p = p.f("$$parent"); }
    p
}

fn find_path(list: &[Value], full: &str, sep: &str) -> Value {
    for i in list {
        let p = path(i, sep);
        if p == full { return i.clone(); }
        if full.starts_with(&format!("{}{}", p, sep)) { return find_path(&sub(i), full, sep); }
    }
    Value::Null
}

fn each(list: &[Value], f: &mut dyn FnMut(&Value)) {
    for i in list { f(i); each(&sub(i), f); }
}

/// Restores parent links after view state replaced a node collection.
pub fn relink(coll: &Value, c: &Value) {
    if !matches!(short(coll).as_str(), "TreeNodeCollection" | "MenuItemCollection") { return; }
    coll.setf("$$owner", c.clone());
    for i in coll.items() {
        i.setf("$$parent", c.clone());
        for k in ["$ChildNodes", "$ChildItems"] { let s = i.f(k); if !s.is_null() { relink(&s, &i); } }
    }
}

fn bind_items(vm: &mut Vm, c: &Value) -> R<()> {
    let id = c.gs("DataSourceID");
    if id.is_empty() && c.get("DataSource").is_null() { return Ok(()); }
    let ds = if id.is_empty() { c.get("DataSource") } else { tree::find_near(vm, c, &id)? };
    let nodes = if short(&ds) == "XmlDataSource" { sources::xml_nodes(vm, &ds)?.into_iter().map(crate::bcl::xml_value).collect() } else { sources::select(vm, &ds, &Select { sort: String::new(), start: 0, max: 0 })?.items };
    let menu = short(c) == "Menu";
    let coll = collection(vm, c, if menu { "Items" } else { "Nodes" });
    coll.edit_items(|i| i.clear());
    let bindings = c.f("$DataBindings").items();
    let here = vm.web.path.clone();
    for n in nodes {
        let i = bound_item(vm, c, &n, menu, 0, &bindings, &here)?;
        super::props::collection_add(vm, &coll, &i)?;
    }
    c.setf("$$rebind", Value::Bool(false));
    set_tracked(c, "DataBound", Value::Bool(true));
    raise(vm, c, "DataBound", event_args())
}

fn bound_item(vm: &mut Vm, c: &Value, n: &Value, menu: bool, level: i32, bindings: &[Value], here: &str) -> R<Value> {
    let i = Value::managed(&wc(if menu { "MenuItem" } else { "TreeNode" }));
    let xml: Option<Arc<Xml>> = n.f("$xml").as_native();
    let name = xml.as_ref().map(|x| x.name.clone()).unwrap_or("SiteMapNode".into());
    let b = bindings.iter().find(|b| b.gs("DataMember") == name && (!b.has("Depth") || b.gi("Depth") == level)).or_else(|| bindings.iter().find(|b| b.gs("DataMember").is_empty() && (!b.has("Depth") || b.gi("Depth") == level))).cloned();
    if let Some(b) = b {
        for p in ["Text", "Value", "NavigateUrl", "ToolTip", "ImageUrl"] {
            let f = b.gs(&format!("{}Field", p));
            let v = if f.is_empty() { b.gs(p) } else { let v = vm.data_eval(n, &f, None)?; vm.to_s(&v)? };
            if !v.is_empty() { let fm = b.gs("FormatString"); let v = if p == "Text" && !fm.is_empty() { vm.string_format(&fm, &[Value::str(v)])? } else { v }; i.set(p, Value::str(v)); }
        }
        if b.has("SelectAction") { i.set("SelectAction", b.get("SelectAction")); }
        if !i.has("Text") && !i.has("Value") { i.set("Text", Value::str(name.as_str())); }
    } else if xml.is_some() {
        i.set("Text", Value::str(name.as_str()));
    } else {
        i.set("Text", n.get("Title"));
        i.set("NavigateUrl", n.get("Url"));
        i.set("ToolTip", n.get("Description"));
        if n.gs("Url").is_empty() { if menu { i.set("Selectable", Value::Bool(false)); } else { i.set("SelectAction", Value::I4(3)); } }
        if !n.gs("Url").is_empty() && n.gs("Url").eq_ignore_ascii_case(here) { i.set("Selected", Value::Bool(true)); }
    }
    let list: Vec<Value> = match &xml { Some(x) => x.elements().cloned().map(crate::bcl::xml_value).collect(), None => children_of(n) };
    let coll = collection(vm, &i, if menu { "ChildItems" } else { "ChildNodes" });
    i.setf("$$parent", c.clone());
    raise(vm, c, if menu { "MenuItemDataBound" } else { "TreeNodeDataBound" }, args(&wc(if menu { "MenuEventArgs" } else { "TreeNodeEventArgs" }), &[(if menu { "Item" } else { "Node" }, i.clone())]))?;
    for k in list {
        let s = bound_item(vm, c, &k, menu, level + 1, bindings, here)?;
        super::props::collection_add(vm, &coll, &s)?;
    }
    Ok(i)
}

// ---- Properties and methods ----

pub fn get(vm: &mut Vm, c: &Value, sh: &str, name: &str) -> Option<R<Value>> {
    let ok = |v: Value| Some(Ok(v));
    match (sh, name) {
        ("SiteMapNode", "ParentNode") => ok(c.f("$$parent")),
        ("SiteMapNode", "Key") => ok(if c.gs("Url").is_empty() { c.get("Title") } else { c.get("Url") }),
        ("SiteMapNode", "HasChildNodes") => ok(Value::Bool(!children_of(c).is_empty())),
        ("SiteMapNode", "RootNode") => Some(site_map(vm)),
        ("SiteMapNode", "NextSibling" | "PreviousSibling") => { let l = children_of(&c.f("$$parent")); let i = l.iter().position(|x| x.same(c))? as i32 + if name == "NextSibling" { 1 } else { -1 }; ok(l.get(i as usize).cloned().unwrap_or(Value::Null)) }
        ("MenuItem" | "TreeNode", "Text" | "Value") => ok(Value::str(item_text(c, name))),
        ("MenuItem" | "TreeNode", "Depth") => ok(Value::I4(depth(c))),
        ("MenuItem" | "TreeNode", "ValuePath") => { let s = owner(c).gs("PathSeparator"); ok(Value::str(path(c, if s.is_empty() { "/" } else { &s }))) }
        ("MenuItem" | "TreeNode", "Parent") => ok(parent_item(c)),
        ("TreeNode", "Expanded") => ok(c.get("Expanded")),
        ("Menu", "SelectedItem") | ("TreeView", "SelectedNode") => { let mut s = Value::Null; each(&roots(c), &mut |i| if i.gb("Selected") { s = i.clone() }); ok(s) }
        ("Menu" | "TreeView", "SelectedValue") => { let mut s = Value::str(""); each(&roots(c), &mut |i| if i.gb("Selected") { s = Value::str(item_text(i, "Value")) }); ok(s) }
        ("TreeView", "CheckedNodes") => { let mut l = Vec::new(); each(&roots(c), &mut |i| if i.gb("Checked") { l.push(i.clone()) }); let v = Value::managed(&wc("TreeNodeCollection")); v.setf("$items", Value::list(l)); ok(v) }
        _ => None,
    }
}

pub fn set(_vm: &mut Vm, c: &Value, sh: &str, name: &str, v: &Value) -> R<bool> {
    if matches!(sh, "MenuItem" | "TreeNode") {
        if name == "Selected" && v.as_bool() { each(&roots(&owner(c)), &mut |i| i.set("Selected", Value::Bool(false))); }
        c.set(name, v.clone());
        return Ok(true);
    }
    Ok(false)
}

fn node_event(vm: &mut Vm, c: &Value, n: &Value, event: &str) -> R<()> {
    raise(vm, c, event, args(&wc("TreeNodeEventArgs"), &[("Node", n.clone())]))
}

fn expand_all(vm: &mut Vm, c: &Value, list: &[Value], on: bool, deep: bool) -> R<()> {
    for n in list {
        let was = expanded(c, n);
        n.set("Expanded", Value::Bool(on));
        // Leaves report the first expansion, but never a collapse.
        if was != on && (on || !sub(n).is_empty()) { node_event(vm, c, n, if on { "TreeNodeExpanded" } else { "TreeNodeCollapsed" })?; }
        if deep { expand_all(vm, c, &sub(n), on, true)?; }
    }
    Ok(())
}

pub fn method(vm: &mut Vm, c: &Value, sh: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    let nil = |r: R<()>| Some(r.map(|_| Value::Null));
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    match (sh, name) {
        ("SiteMapNode", "get_Item") => { let k = s(0); Some(Ok(c.f("$xmlAttrs").items().iter().map(|p| p.items()).find(|p| p[0].to_display_string() == k).map(|p| p[1].clone()).unwrap_or(Value::Null))) }
        ("SiteMapNode", "IsDescendantOf") => { let mut p = c.f("$$parent"); while !p.is_null() { if p.same(&a[0]) { return Some(Ok(Value::Bool(true))); } p = p.f("$$parent"); } Some(Ok(Value::Bool(false))) }
        ("SiteMapNode", "ToString") => Some(Ok(c.get("Title"))),
        ("Menu" | "TreeView", "DataBind") => nil(tree::evaluate_bindings(vm, c).and_then(|_| raise(vm, c, "DataBinding", event_args())).and_then(|_| bind_items(vm, c))),
        ("Menu", "FindItem") | ("TreeView", "FindNode") => { let sep = c.gs("PathSeparator"); Some(Ok(find_path(&roots(c), &s(0), if sep.is_empty() { "/" } else { &sep }))) }
        ("TreeView", "ExpandAll" | "CollapseAll") => { let l = roots(c); nil(expand_all(vm, c, &l, name == "ExpandAll", true)) }
        ("TreeNode", "Expand" | "Collapse") => { let o = owner(c); nil(expand_all(vm, &o, &[c.clone()], name == "Expand", false)) }
        ("TreeNode", "ExpandAll" | "CollapseAll") => { let o = owner(c); nil(expand_all(vm, &o, &[c.clone()], name == "ExpandAll", true)) }
        ("TreeNode", "ToggleExpandState") => { let o = owner(c); let on = !expanded(&o, c); nil(expand_all(vm, &o, &[c.clone()], on, false)) }
        ("TreeNode", "Select") => { each(&roots(&owner(c)), &mut |i| i.set("Selected", Value::Bool(false))); c.set("Selected", Value::Bool(true)); Some(Ok(Value::Null)) }
        ("Menu", "RaisePostBackEvent") => {
            let i = find_path(&roots(c), &s(0), "\\");
            if i.is_null() || !i.gb("Enabled") { return Some(Ok(Value::Null)); }
            each(&roots(c), &mut |x| x.set("Selected", Value::Bool(false)));
            i.set("Selected", Value::Bool(true));
            nil(raise(vm, c, "MenuItemClick", args(&wc("MenuEventArgs"), &[("Item", i)])))
        }
        ("TreeView", "RaisePostBackEvent") => {
            let t = s(0);
            let (kind, p) = t.split_at(t.len().min(1));
            let n = find_path(&roots(c), p, "\\");
            if n.is_null() { return Some(Ok(Value::Null)); }
            if kind == "t" { let on = !expanded(c, &n); return nil(expand_all(vm, c, &[n], on, false)); }
            let was = n.gb("Selected");
            each(&roots(c), &mut |x| x.set("Selected", Value::Bool(false)));
            n.set("Selected", Value::Bool(true));
            if was { Some(Ok(Value::Null)) } else { nil(raise(vm, c, "SelectedNodeChanged", event_args())) }
        }
        ("SiteMapPath", "CreateChildControls") => nil(crumbs(vm, c)),
        _ => None,
    }
}

// ---- SiteMapPath ----

fn crumbs(vm: &mut Vm, c: &Value) -> R<()> {
    tree::clear_children(c);
    let cur = current_node(vm)?;
    let mut list = Vec::new();
    let mut n = cur.clone();
    let levels = c.gi("ParentLevelsDisplayed");
    while !n.is_null() && (levels < 0 || list.len() <= levels as usize) { list.push(n.clone()); n = n.f("$$parent"); }
    if c.gi("PathDirection") == 0 { list.reverse(); }
    for (i, n) in list.iter().enumerate() {
        if i > 0 {
            let s = new_control(&wc("SiteMapNodeItem"));
            s.set("ItemType", Value::I4(3));
            let t = c.get("PathSeparatorTemplate");
            if t.is_null() { let l = new_control(&wc("Literal")); l.set("Mode", Value::I4(2)); l.set("Text", c.get("PathSeparator")); add_child(vm, &s, &l, None)?; } else { instantiate(vm, &t, &s)?; }
            add_item(vm, c, &s, Value::Null, "PathSeparatorStyle")?;
        }
        let is_cur = n.same(&cur);
        let is_root = n.f("$$parent").is_null();
        let s = new_control(&wc("SiteMapNodeItem"));
        s.set("ItemType", Value::I4(if is_cur { 2 } else if is_root { 0 } else { 1 }));
        s.set("SiteMapNode", n.clone());
        let pick = |x: &str| c.get(x);
        let mut t = if is_cur { pick("CurrentNodeTemplate") } else if is_root { pick("RootNodeTemplate") } else { Value::Null };
        if t.is_null() { t = pick("NodeTemplate"); }
        if !t.is_null() { instantiate(vm, &t, &s)?; } else if is_cur && !c.gb("RenderCurrentNodeAsLink") {
            let l = new_control(&wc("Literal")); l.set("Mode", Value::I4(2)); l.set("Text", n.get("Title")); add_child(vm, &s, &l, None)?;
        } else {
            let l = new_control(&wc("HyperLink"));
            l.set("Text", Value::str(eh(&n.gs("Title"))));
            l.set("NavigateUrl", n.get("Url"));
            if c.gb("ShowToolTips") { l.set("ToolTip", n.get("Description")); }
            add_child(vm, &s, &l, None)?;
        }
        let style = if is_cur { "CurrentNodeStyle" } else if is_root { "RootNodeStyle" } else { "NodeStyle" };
        add_item(vm, c, &s, n.clone(), style)?;
    }
    Ok(())
}

fn add_item(vm: &mut Vm, c: &Value, s: &Value, data: Value, style: &str) -> R<()> {
    s.setf("$$style", Value::str(style));
    s.set("DataItem", data);
    let e = args(&wc("SiteMapNodeItemEventArgs"), &[("Item", s.clone())]);
    raise(vm, c, "ItemCreated", e.clone())?;
    add_child(vm, c, s, None)?;
    tree::data_bind(vm, s)?;
    raise(vm, c, "ItemDataBound", e)
}

fn skip_link(c: &Value, w: &Value) -> bool {
    let t = c.gs("SkipLinkText");
    if t.is_empty() { return false; }
    raw(w, &format!("<a href=\"#{}_SkipLink\" style=\"{}\">{}</a>", client_id(c), SKIP, eh(&t)));
    true
}

fn skip_target(c: &Value, w: &Value) {
    raw(w, &format!("<a id=\"{}_SkipLink\"></a>", client_id(c)));
}

// ---- Style sheets in the page header ----

fn css_text(s: &Value) -> String {
    let name = |k: &str, v: String| if k == "border-style" { let mut c = v.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() } else { v };
    css(s).into_iter().map(|(k, v)| { let v = name(&k, v); format!("{}:{};", k, v) }).collect()
}

fn padding(s: &Value) -> String {
    if s.is_null() { return String::new(); }
    let (h, v) = (s.gs("HorizontalPadding"), s.gs("VerticalPadding"));
    if h.is_empty() && v.is_empty() { return String::new(); }
    let z = |x: &str| if x.is_empty() { "0px".to_string() } else { x.to_string() };
    format!("padding:{0} {1} {0} {1};", z(&v), z(&h))
}

fn is_list(c: &Value) -> bool {
    c.gi("RenderingMode") != 1
}

pub fn pre_render(vm: &mut Vm, c: &Value, sh: &str) -> R<()> {
    if !matches!(sh, "Menu" | "TreeView") { return Ok(()); }
    if (!c.gs("DataSourceID").is_empty() && !c.gb("DataBound")) || c.f("$$rebind").as_bool() { super::hook(vm, c, "DataBind", vec![])?; }
    let id = client_id(c);
    vm.web.scripts.web_forms = true;
    vm.web.scripts.postback = true;
    let mut need = |f: &str| { let l = &mut vm.web.scripts.includes; if !l.iter().any(|x| x.0 == f) { l.push((f.into(), resource(f))); } };
    if sh == "TreeView" { if c.gb("EnableClientScript") { need("TreeView.js"); } } else if is_list(c) { need("MenuStandards.js"); } else { need("Menu.js"); }
    if sh == "TreeView" {
        let deco = |s: &Value| if s.is_null() { String::new() } else { css_text(s) };
        let mut rules = vec![format!(".{}_0 {{ text-decoration:none; }}", id)];
        let mut n = 1;
        for p in ["NodeStyle", "RootNodeStyle", "ParentNodeStyle", "LeafNodeStyle", "SelectedNodeStyle", "HoverNodeStyle"] {
            let s = c.f(&format!("${}", p));
            if s.is_null() { continue; }
            c.setf(&format!("$$css{}", p), Value::str(format!("{0}_{2} {0}_{1}", id, n, n + 1)));
            rules.push(format!(".{}_{} {{ {} }}", id, n, deco(&s)));
            rules.push(format!(".{}_{} {{ {} }}", id, n + 1, padding(&s)));
            n += 2;
        }
        vm.web.scripts.head_css.push(format!("tree:{}", rules.join("\r\n")));
        if c.gb("EnableClientScript") {
            // Numbers every node and records which ones are open
            let mut state = String::new();
            let mut selected = String::new();
            let mut i = 0;
            each(&roots(c), &mut |x| { state.push(if sub(x).is_empty() { 'n' } else if expanded(c, x) { 'e' } else { 'c' }); if x.gb("Selected") { selected = format!("{}{}{}", id, if c.gb("ShowExpandCollapse") { 't' } else { 'n' }, i); } i += 1; });
            for (k, v) in [("ExpandState", state), ("SelectedNode", selected), ("PopulateLog", String::new())] { vm.web.scripts.hidden.push((format!("{}_{}", id, k), v)); }
            if !vm.web.scripts.blocks.iter().any(|b| b.0 == "tree") { vm.web.scripts.blocks.push(("tree".into(), "\r\n    function TreeView_PopulateNodeDoCallBack(context,param) {\r\n        WebForm_DoCallback(context.data.treeViewID,param,TreeView_ProcessNodeData,context,TreeView_ProcessNodeData,false);\r\n    }\r\n".into())); }
            vm.web.scripts.blocks.push((id.clone(), format!("var {}_Data = null;", id)));
            vm.web.scripts.startup.push((id.clone(), format!("window.{0}_Data = {{ treeViewID: '{1}' }};", id, unique_id(c))));
        }
        return Ok(());
    }
    if !is_list(c) {
        vm.web.scripts.head_css.push(format!("tree:.{0}_0 {{ background-color:white;visibility:hidden;display:none;position:absolute;left:0px;top:0px; }}\r\n.{0}_1 {{ text-decoration:none; }}\r\n.{0}_2 {{  }}", id));
        vm.web.scripts.startup.push((id.clone(), format!("window.{}_Data = {{}};", id)));
        return Ok(());
    }
    let horizontal = c.gi("Orientation") == 0;
    let style = |p: &str| { let s = c.f(&format!("${}", p)); if s.is_null() { None } else { Some(format!("{}{}", padding(&s), css_text(&s))) } };
    let mut r = vec![format!("#{} img.icon {{ border-style:none;vertical-align:middle; }}", id), format!("#{} img.separator {{ border-style:none;display:block; }}", id)];
    if horizontal { r.push(format!("#{} img.horizontal-separator {{ border-style:none;vertical-align:middle; }}", id)); }
    r.push(format!("#{} ul {{ list-style:none;margin:0;padding:0;width:auto; }}", id));
    if let Some(s) = style("StaticMenuStyle") { r.push(format!("#{} ul.static {{ {} }}", id, s)); }
    r.push(format!("#{} ul.dynamic {{ {}z-index:1; }}", id, style("DynamicMenuStyle").unwrap_or_default()));
    r.push(format!("#{} a {{ text-decoration:none;white-space:nowrap;display:block; }}", id));
    if let Some(s) = style("StaticMenuItemStyle") { r.push(format!("#{} a.static {{ {}text-decoration:none; }}", id, s)); }
    let (sp, dp) = (c.gb("StaticEnableDefaultPopOutImage"), c.gb("DynamicEnableDefaultPopOutImage"));
    let img = resource("arrow.gif");
    if sp && dp { r.push(format!("#{} a.popout {{ background-image:url(\"{}\");background-repeat:no-repeat;background-position:right center;padding-right:14px; }}", id, img)); }
    else { for (on, k) in [(sp, "popout"), (dp, "popout-dynamic")] { if on { r.push(format!("#{} a.{} {{ background:url(\"{}\") no-repeat right center;padding-right:14px; }}", id, k, img)); } } }
    if let Some(s) = style("DynamicMenuItemStyle") { r.push(format!("#{} a.dynamic {{ {}text-decoration:none; }}", id, s)); }
    if let Some(s) = style("StaticSelectedStyle") { r.push(format!("#{} a.static.selected {{ {}text-decoration:none; }}", id, s)); }
    if let Some(s) = style("DynamicSelectedStyle") { r.push(format!("#{} a.dynamic.selected {{ {}text-decoration:none; }}", id, s)); }
    if let Some(s) = style("StaticHoverStyle") { r.push(format!("#{} a.static.highlighted {{ {} }}", id, s)); }
    if let Some(s) = style("DynamicHoverStyle") { r.push(format!("#{} a.dynamic.highlighted {{ {} }}", id, s)); }
    vm.web.scripts.head_css.push(format!("\t/* <![CDATA[ */\r\n\t{}\r\n\t/* ]]> */", r.join("\r\n\t")));
    vm.web.scripts.startup.push((id.clone(), format!("new Sys.WebForms.Menu({{ element: '{}', disappearAfter: {}, orientation: '{}', tabIndex: {}, disabled: {} }});", id, c.gs("DisappearAfter"), if horizontal { "horizontal" } else { "vertical" }, c.gs("TabIndex"), !tree::enabled(c))));
    Ok(())
}

pub fn render(vm: &mut Vm, c: &Value, sh: &str, w: &Value) -> R<bool> {
    match sh {
        "SiteMapPath" => {
            attr(w, "id", client_id(c));
            add_style(w, c);
            open(w, "span");
            let skip = skip_link(c, w);
            for k in kids(c) { add_style(w, &c.f(&format!("${}", k.f("$$style").to_display_string()))); open(w, "span"); super::render::children(vm, &k, w)?; close(w); }
            if skip { skip_target(c, w); }
            close(w);
        }
        "Menu" => {
            if roots(c).is_empty() { return Ok(true); }
            let skip = skip_link(c, w);
            if is_list(c) {
                add_style(w, c);
                attr(w, "id", client_id(c));
                open(w, "div");
                menu_list(vm, c, &roots(c), 1, w)?;
                close(w);
            } else { menu_table(vm, c, w)?; }
            if skip { skip_target(c, w); }
        }
        "TreeView" => {
            if c.gb("ShowLines") { *vm.missing.entry("System.Web.UI.WebControls.TreeView::ShowLines".into()).or_insert(0) += 1; }
            let skip = skip_link(c, w);
            add_style(w, c);
            attr(w, "id", client_id(c));
            open(w, "div");
            let mut n = 0;
            let l = roots(c);
            tree_nodes(vm, c, &l, 0, &mut n, true, w)?;
            close(w);
            if skip { skip_target(c, w); }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn item_href(vm: &mut Vm, c: &Value, i: &Value) -> (Option<String>, Option<String>) {
    let on = i.gb("Enabled") && tree::enabled(c);
    let url = i.gs("NavigateUrl");
    if !on || !i.gb("Selectable") { return (None, None); }
    if !url.is_empty() { return (Some(control_url(vm, c, &url)), None); }
    let r = post_ref(vm, &unique_id(c), &path(i, "\\"));
    (Some("#".into()), Some(r))
}

fn menu_list(vm: &mut Vm, c: &Value, items: &[Value], level: i32, w: &Value) -> R<()> {
    raw(w, &format!("<ul class=\"level{}\">", level));
    let statics = c.gi("StaticDisplayLevels");
    let max = c.gi("MaximumDynamicDisplayLevels");
    for i in items {
        raw(w, "<li>");
        let s = sub(i);
        let more = !s.is_empty() && level < statics + max;
        let mut class = Vec::new();
        let (sp, dp) = (c.gb("StaticEnableDefaultPopOutImage"), c.gb("DynamicEnableDefaultPopOutImage"));
        if more && level >= statics { let st = level <= statics; if sp && dp { class.push("popout".to_string()); } else if st && sp { class.push("popout".into()); } else if !st && dp { class.push("popout-dynamic".into()); } }
        class.push(format!("level{}", level));
        if i.gb("Selected") { class.push("selected".into()); }
        if !i.gb("Enabled") { class.push("aspNetDisabled".into()); }
        if !i.gs("ToolTip").is_empty() { attr(w, "title", i.gs("ToolTip")); }
        attr(w, "class", class.join(" "));
        let (href, click) = item_href(vm, c, i);
        if let Some(h) = href { attr(w, "href", h); }
        if let Some(k) = click { attr(w, "onclick", k); }
        let t = if i.gs("Target").is_empty() { c.gs("Target") } else { i.gs("Target") };
        if !t.is_empty() { attr(w, "target", t); }
        open(w, "a");
        if !i.gs("ImageUrl").is_empty() { let u = control_url(vm, c, &i.gs("ImageUrl")); raw(w, &format!("<img class=\"icon\" alt=\"\" src=\"{}\" />", ea(&u))); }
        raw(w, &item_text(i, "Text"));
        close(w);
        if more { menu_list(vm, c, &s, level + 1, w)?; }
        raw(w, "</li>");
    }
    raw(w, "</ul>");
    Ok(())
}

fn menu_table(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let id = client_id(c);
    let uid = unique_id(c);
    // Items are numbered in document order
    let mut all: Vec<Value> = Vec::new();
    each(&roots(c), &mut |i| all.push(i.clone()));
    let index = |i: &Value| all.iter().position(|x| x.same(i)).unwrap_or(0);
    let row = |vm: &mut Vm, i: &Value, dynamic: bool| {
        let n = index(i);
        raw(w, &format!("<tr onmouseover=\"Menu_Hover{}(this)\" onmouseout=\"Menu_Unhover(this)\" onkeyup=\"Menu_Key(event)\" id=\"{}n{}\"><td>", if dynamic { "Dynamic" } else { "Static" }, id, n));
        raw(w, "<table cellpadding=\"0\" cellspacing=\"0\" border=\"0\" width=\"100%\"><tr><td style=\"white-space:nowrap;width:100%;\">");
        attr(w, "class", format!("{}_1", id));
        let url = i.gs("NavigateUrl");
        if i.gb("Enabled") { let h = if url.is_empty() { post_link(vm, &uid, &path(i, "\\")) } else { control_url(vm, c, &url) }; attr(w, "href", h); }
        open(w, "a");
        raw(w, &item_text(i, "Text"));
        close(w);
        raw(w, "</td>");
        if !sub(i).is_empty() { raw(w, &format!("<td style=\"width:0;\"><img src=\"{}\" alt=\"Expand {}\" style=\"border-style:none;vertical-align:middle;\" /></td>", resource("arrow.gif"), ea(&item_text(i, "Text")))); }
        raw(w, "</tr></table></td></tr>");
    };
    attr(w, "id", &id);
    attr(w, "class", format!("{}{}_2", if c.gs("CssClass").is_empty() { String::new() } else { format!("{} ", c.gs("CssClass")) }, id));
    for (k, v) in [("cellpadding", "0"), ("cellspacing", "0"), ("border", "0")] { attr(w, k, v); }
    open(w, "table");
    for i in roots(c) { row(vm, &i, false); }
    close(w);
    for i in all.iter().filter(|i| !sub(i).is_empty()) {
        let n = index(i);
        raw(w, &format!("<div id=\"{0}n{1}Items\" class=\"{0}_0\"><table border=\"0\" cellpadding=\"0\" cellspacing=\"0\">", id, n));
        for k in sub(i) { row(vm, &k, true); }
        raw(w, "</table>");
        for (s, f, alt, g) in [("Up", "Up", "Scroll up", "arrowup"), ("Dn", "Down", "Scroll down", "arrowdown")] {
            raw(w, &format!("<div class=\"{0}_0\" id=\"{0}n{1}Items{2}\" onmouseover=\"PopOut_{3}(this)\" onmouseout=\"PopOut_Stop(this)\" style=\"text-align:center;\"><img src=\"{4}\" alt=\"{5}\" /></div>", id, n, s, f, resource(&format!("{}.gif", g)), alt));
        }
        raw(w, "</div>");
    }
    Ok(())
}

// ---- TreeView ----

fn expanded(c: &Value, n: &Value) -> bool {
    match n.get("Expanded") {
        Value::Null => { let d = c.gi("ExpandDepth"); d < 0 || depth(n) < d }
        v => v.as_bool(),
    }
}

fn has_box(c: &Value, n: &Value) -> bool {
    if n.has("ShowCheckBox") && !n.get("ShowCheckBox").is_null() { return n.gb("ShowCheckBox"); }
    let k = c.gi("ShowCheckBoxes");
    let kind = if parent_item(n).is_null() && !sub(n).is_empty() { 1 } else if sub(n).is_empty() { 4 } else { 2 };
    k & kind != 0
}

fn tree_nodes(vm: &mut Vm, c: &Value, list: &[Value], level: i32, n: &mut i32, shown: bool, w: &Value) -> R<()> {
    let id = client_id(c);
    let uid = unique_id(c);
    let client = c.gb("EnableClientScript");
    let expand = c.gb("ShowExpandCollapse");
    let indent = c.gi("NodeIndent");
    for i in list {
        let k = *n;
        *n += 1;
        let s = sub(i);
        let open_now = expanded(c, i);
        if shown {
            raw(w, "<table cellpadding=\"0\" cellspacing=\"0\" style=\"border-width:0;\"><tr>");
            for _ in 0..level { raw(w, &format!("<td><div style=\"width:{}px;height:1px\"></div></td>", indent)); }
            let text = item_text(i, "Text");
            if expand {
                raw(w, "<td>");
                if s.is_empty() { raw(w, &format!("<img src=\"{}\" alt=\"\" />", resource("noexpand.gif"))); } else {
                    let label = format!("{} {}", if open_now { "Collapse" } else { "Expand" }, text);
                    if client { attr(w, "id", format!("{}n{}", id, k)); attr(w, "href", format!("javascript:TreeView_ToggleNode({0}_Data,{1},document.getElementById('{0}n{1}'),' ',document.getElementById('{0}n{1}Nodes'))", id, k)); }
                    else { let h = post_link(vm, &uid, &format!("t{}", path(i, "\\"))); attr(w, "href", h); }
                    open(w, "a");
                    let arrows = c.gi("ImageSet") == 10;
                    let glyph = match (open_now, arrows) { (true, false) => "minus.gif", (false, false) => "plus.gif", (true, true) => "arrowdown.gif", _ => "arrow.gif" };
                    raw(w, &format!("<img src=\"{}\" alt=\"{}\" title=\"{1}\" style=\"border-width:0;\" />", resource(glyph), ea(&label)));
                    close(w);
                }
                raw(w, "</td>");
            }
            let node_id = format!("{}{}{}", id, if expand { 't' } else { 'n' }, k);
            // What a click on the picture or the text of the node does.
            let url = i.gs("NavigateUrl");
            let action = i.gi("SelectAction");
            let tag = if url.is_empty() && action == 3 { "span" } else { "a" };
            let mut click: Vec<(&str, String)> = Vec::new();
            if !url.is_empty() { click.push(("href", control_url(vm, c, &url))); let t = if i.gs("Target").is_empty() { c.gs("Target") } else { i.gs("Target") }; if !t.is_empty() { click.push(("target", t)); } }
            else if action != 3 { let a = format!("{}{}", if action == 1 { 't' } else { 's' }, path(i, "\\")); click.push(("href", post_link(vm, &uid, &a))); if client && action != 1 { click.push(("onclick", format!("TreeView_SelectNode({}_Data, this,'{}');", id, node_id))); } }
            if !i.gs("ToolTip").is_empty() { click.push(("title", i.gs("ToolTip"))); }
            let picture = i.gs("ImageUrl");
            if !picture.is_empty() {
                raw(w, "<td>");
                for (n, v) in &click { attr(w, n, v); }
                attr(w, "id", format!("{}i", node_id));
                attr(w, "tabindex", "-1");
                open(w, tag);
                let tip = ea(&i.gs("ImageToolTip"));
                raw(w, &format!("<img src=\"{}\" alt=\"{}\" title=\"{1}\" style=\"border-width:0;\" />", ea(&control_url(vm, c, &picture)), tip));
                close(w);
                raw(w, "</td>");
            }
            let mut class = format!("{}_0", id);
            let mut cell = String::new();
            let kind = if parent_item(i).is_null() { "RootNodeStyle" } else if s.is_empty() { "LeafNodeStyle" } else { "ParentNodeStyle" };
            for p in ["NodeStyle", kind, if i.gb("Selected") { "SelectedNodeStyle" } else { "" }] {
                let k = c.f(&format!("$$css{}", p)).to_display_string();
                if let Some((pad, st)) = k.split_once(' ') { class.push_str(&format!(" {}", st)); cell = format!("{} {}", cell, pad).trim().to_string(); }
            }
            if !cell.is_empty() { attr(w, "class", cell); }
            sty(w, "white-space", "nowrap");
            open(w, "td");
            if has_box(c, i) {
                let b = format!("{}n{}CheckBox", id, k);
                attr(w, "type", "checkbox");
                attr(w, "name", &b);
                attr(w, "id", &b);
                if i.gb("Checked") { attr(w, "checked", "checked"); }
                if !i.gs("ToolTip").is_empty() { attr(w, "title", i.gs("ToolTip")); }
                open(w, "input");
                close(w);
            }
            attr(w, "class", class);
            for (n, v) in &click { attr(w, n, v); }
            attr(w, "id", node_id);
            open(w, tag);
            raw(w, &text);
            close(w);
            close(w);
            raw(w, "</tr></table>");
        }
        if s.is_empty() { continue; }
        if client {
            if shown { raw(w, &format!("<div id=\"{}n{}Nodes\" style=\"display:{};\">", id, k, if open_now { "block" } else { "none" })); }
            tree_nodes(vm, c, &s, level + 1, n, shown, w)?;
            if shown { raw(w, "</div>"); }
        } else {
            tree_nodes(vm, c, &s, level + 1, n, shown && open_now, w)?;
        }
    }
    Ok(())
}

/// Reads check boxes and, with client script, the expand state.
pub fn tree_post(vm: &mut Vm, c: &Value) -> R<bool> {
    let id = client_id(c);
    let client = c.gb("EnableClientScript");
    let state = if client { crate::obj::nv_get(&vm.web.form, &format!("{}_ExpandState", id)) } else { None };
    let mut changed = Vec::new();
    let mut n = 0;
    each(&roots(c), &mut |i| {
        let k = n;
        n += 1;
        if let Some(s) = &state { match s.as_bytes().get(k) { Some(b'e') => i.set("Expanded", Value::Bool(true)), Some(b'c') => i.set("Expanded", Value::Bool(false)), _ => {} } }
        let mut p = parent_item(i);
        let mut shown = true;
        while !p.is_null() { shown &= client || expanded(c, &p); p = parent_item(&p); }
        if has_box(c, i) && shown {
            let on = crate::obj::nv_get(&vm.web.form, &format!("{}n{}CheckBox", id, k)).is_some();
            if on != i.gb("Checked") { i.set("Checked", Value::Bool(on)); changed.push(i.clone()); }
        }
    });
    let any = !changed.is_empty();
    c.setf("$$checkChanged", Value::list(changed));
    Ok(any)
}

pub fn tree_changed(vm: &mut Vm, c: &Value) -> R<()> {
    for n in c.f("$$checkChanged").items() { node_event(vm, c, &n, "TreeNodeCheckChanged")?; }
    Ok(())
}
