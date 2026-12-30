//! Data-bound controls: list controls, Repeater, DataList, DataGrid, GridView, DetailsView, FormView,
//! ListView and DataPager, plus MultiView, whose commands bubble the same way.
use super::render::{self, add_style, attr, close, eh, open, raw, repeat, sty};
use super::sources::{self, dictionary, plain, select, Rows, Select};
use super::tree::{self, add_child, args, clear_children, client_id, event_args, extract_values, find_near, hook, instantiate, kids, literal, new_control, raise, set_tracked, short, unique_id, wc, R};
use super::{props, script};
use crate::value::Value;
use crate::vm::{throw, Vm};

pub use sources::update_parameters;

fn columns_of(c: &Value) -> Vec<Value> {
    c.f(if short(c) == "DetailsView" { "$Fields" } else { "$Columns" }).items()
}

fn rebind(c: &Value) {
    c.setf("$$rebind", Value::Bool(true));
}

fn bound_by_id(c: &Value) -> bool {
    !c.gs("DataSourceID").is_empty()
}

fn source(vm: &mut Vm, c: &Value) -> R<Value> {
    let id = c.gs("DataSourceID");
    let ds = find_near(vm, c, &id)?;
    if ds.is_null() {
        return throw("System.Web.HttpException", format!("The DataSourceID of '{}' must be the ID of a control of type IDataSource. A control with ID '{}' could not be found.", c.gs("ID"), id));
    }
    Ok(ds)
}

/// Loads the rows of a control. Paging is applied by the caller unless the source did it.
fn fetch(vm: &mut Vm, c: &Value, s: Select) -> R<Rows> {
    if bound_by_id(c) {
        let ds = source(vm, c)?;
        return select(vm, &ds, &s);
    }
    let v = c.get("DataSource");
    plain(vm, &v)
}

pub fn on_init(vm: &mut Vm, c: &Value, sh: &str) -> R<()> {
    if sh == "MultiView" && c.f("$$active").is_null() {
        for v in kids(c) { v.set("Visible", Value::Bool(false)); }
        c.setf("$$active", Value::I4(-1));
        if c.has("ActiveViewIndex") && c.gi("ActiveViewIndex") >= 0 {
            let i = c.gi("ActiveViewIndex");
            if vm.web.is_postback { c.setf("$$active", Value::I4(i)); show_view(c); } else { activate(vm, c, i)?; }
        }
    }
    super::login::on_init(vm, c, sh)
}

/// PreRender: controls with a DataSourceID bind themselves when they need to.
pub fn ensure_bound(vm: &mut Vm, c: &Value) -> R<()> {
    if c.f("$$rebind").as_bool() || bound_by_id(c) && !c.gb("DataBound") {
        hook(vm, c, "DataBind", vec![])?;
        if bound_by_id(c) {
            // Reading a parameter (such as the value of a list that was bound a moment ago) can change the query.
            let ds = source(vm, c)?;
            if ds.f("$$paramsChanged").as_bool() {
                ds.setf("$$paramsChanged", Value::Bool(false));
                hook(vm, c, "DataBind", vec![])?;
            }
        }
    }
    Ok(())
}

// ---- List controls ----

fn bind_list(vm: &mut Vm, c: &Value) -> R<()> {
    let hierarchical = false;
    let _ = hierarchical;
    if !bound_by_id(c) && c.get("DataSource").is_null() { return Ok(()); }
    let r = fetch(vm, c, Select { sort: String::new(), start: 0, max: 0 })?;
    let keep = props::get(vm, c, "SelectedValue").unwrap()?.to_display_string();
    let had = props::list_items(c).iter().any(|i| i.gb("Selected"));
    let items = props::collection(vm, c, "Items");
    if !c.gb("AppendDataBoundItems") { items.edit_items(|i| i.clear()); }
    let (tf, vf, fmt) = (c.gs("DataTextField"), c.gs("DataValueField"), c.gs("DataTextFormatString"));
    for x in r.items {
        let (t, v) = if tf.is_empty() && vf.is_empty() {
            let t = if fmt.is_empty() { vm.to_s(&x)? } else { vm.string_format(&fmt, &[x.clone()])? };
            let v = vm.to_s(&x)?;
            (t, v)
        } else {
            let tv = if tf.is_empty() { Value::Null } else { vm.data_eval(&x, &tf, None)? };
            let vv = if vf.is_empty() { tv.clone() } else { vm.data_eval(&x, &vf, None)? };
            let tv = if tf.is_empty() { vv.clone() } else { tv };
            (if fmt.is_empty() { vm.to_s(&tv)? } else { vm.string_format(&fmt, &[tv])? }, vm.to_s(&vv)?)
        };
        let it = args(&wc("ListItem"), &[("Text", Value::str(t)), ("Value", Value::str(v))]);
        items.edit_items(|i| i.push(it));
    }
    let pending = c.f("$$pendingValue");
    let want = if pending.is_null() { if had { Some(keep) } else { None } } else { c.setf("$$pendingValue", Value::Null); Some(pending.to_display_string()) };
    if let Some(w) = want {
        let i = props::list_items(c).iter().position(|i| props::item_text(i, "Value") == w);
        props::select_only(c, i);
    }
    Ok(())
}

// ---- Item containers ----

fn add_template_item(vm: &mut Vm, c: &Value, holder: &Value, ty: &str, props: &[(&str, Value)], template: &Value, data: Option<Value>, events: (&str, &str, &str)) -> R<Value> {
    let item = new_control(ty);
    for (k, v) in props { item.set(k, v.clone()); }
    let index = item.gi("ItemIndex");
    item.setf("$$display", Value::I4(if item.has("ItemIndex") { index } else { -1 }));
    instantiate(vm, template, &item)?;
    if let Some(d) = &data { item.set("DataItem", d.clone()); }
    let e = args(events.2, &[("Item", item.clone())]);
    raise(vm, c, events.0, e.clone())?;
    add_child(vm, holder, &item, None)?;
    if data.is_some() {
        hook(vm, &item, "DataBind", vec![])?;
        raise(vm, c, events.1, e)?;
    }
    Ok(item)
}

const ITEM_TYPE: [&str; 8] = ["HeaderTemplate", "FooterTemplate", "ItemTemplate", "AlternatingItemTemplate", "SelectedItemTemplate", "EditItemTemplate", "SeparatorTemplate", ""];

/// Repeater and DataList
fn build_items(vm: &mut Vm, c: &Value, sh: &str, rows: Option<Vec<Value>>, count: usize) -> R<()> {
    clear_children(c);
    let list = sh == "DataList";
    let ty = wc(if list { "DataListItem" } else { "RepeaterItem" });
    let ev_ty = wc(if list { "DataListItemEventArgs" } else { "RepeaterItemEventArgs" });
    let events = ("ItemCreated", "ItemDataBound", ev_ty.as_str());
    let has = |t: &str| !c.get(t).is_null();
    let binding = rows.is_some();
    let part = |vm: &mut Vm, kind: i32, index: i32, data: Option<Value>, tpl: &str| -> R<Value> { add_template_item(vm, c, c, &ty, &[("ItemType", Value::I4(kind)), ("ItemIndex", Value::I4(index))], &c.get(tpl), data, events) };
    let empty = |b: bool| if b { Some(Value::Null) } else { None };
    let mut items = Vec::new();
    if has("HeaderTemplate") && (count > 0 || !list || c.gb("ShowHeader")) { part(vm, 0, -1, empty(binding), "HeaderTemplate")?; }
    for i in 0..count {
        let kind = if list && c.gi("EditItemIndex") == i as i32 { 5 } else if list && c.gi("SelectedIndex") == i as i32 { 4 } else if i % 2 == 1 { 3 } else { 2 };
        let mut tpl = ITEM_TYPE[kind as usize];
        if !has(tpl) { tpl = if kind >= 4 && i % 2 == 1 && has("AlternatingItemTemplate") { "AlternatingItemTemplate" } else { "ItemTemplate" }; }
        let data = rows.as_ref().map(|r| r[i].clone());
        items.push(part(vm, kind, i as i32, data, tpl)?);
        if has("SeparatorTemplate") && (i + 1 < count || list) { part(vm, 6, i as i32, empty(binding), "SeparatorTemplate")?; }
    }
    if has("FooterTemplate") { part(vm, 1, -1, empty(binding), "FooterTemplate")?; }
    c.setf("$$items", Value::list(items));
    Ok(())
}

fn keys_of(vm: &mut Vm, rows: &[Value], names: &[String]) -> R<Value> {
    let mut out = Vec::new();
    for r in rows {
        let mut k = Vec::new();
        for n in names { k.push(vm.data_eval(r, n, None)?); }
        out.push(Value::list(k));
    }
    Ok(Value::list(out))
}

fn key_names(c: &Value) -> Vec<String> {
    match short(c).as_str() {
        "DataList" | "DataGrid" => Some(c.gs("DataKeyField")).filter(|s| !s.is_empty()).into_iter().collect(),
        _ => c.get("DataKeyNames").items().iter().map(|v| v.to_display_string()).collect(),
    }
}

// ---- Fields (GridView, DetailsView, DataGrid) ----

const READ: i32 = 0;
const EDIT: i32 = 1;
const INSERT: i32 = 2;
const HEADER: i32 = 10;
const FOOTER: i32 = 11;

fn command_button(c: &Value, kind: i32, text: &str, cmd: &str, arg: String, posts_itself: bool, image: String) -> Value {
    let b = new_control(&wc(["Button", "ImageButton", "LinkButton"][kind.clamp(0, 2) as usize]));
    b.set(if kind == 1 { "AlternateText" } else { "Text" }, Value::str(text));
    if kind == 1 { b.set("ImageUrl", Value::str(image)); }
    b.set("CommandName", Value::str(cmd));
    b.set("CommandArgument", Value::str(arg.as_str()));
    b.set("CausesValidation", Value::Bool(posts_itself));
    if !posts_itself { b.setf("$$container", c.clone()); }
    b
}

/// Creates the controls of one cell.
fn init_cell(vm: &mut Vm, c: &Value, field: &Value, cell: &Value, mode: i32, row: i32) -> R<()> {
    let f = short(field);
    let grid1 = short(c) == "DataGrid";
    let set_text = |t: &str| if !t.is_empty() { cell.set("Text", Value::str(t)); };
    if mode == HEADER {
        if f == "TemplateField" || f == "TemplateColumn" { let t = field.get("HeaderTemplate"); if !t.is_null() { return instantiate(vm, &t, cell); } }
        let text = field.gs("HeaderText");
        let sort = field.gs("SortExpression");
        if c.gb("AllowSorting") && !sort.is_empty() && !text.is_empty() {
            let l = if grid1 { let l = new_control(&wc("LinkButton")); l.set("Text", Value::str(text)); l.set("CommandName", Value::str("Sort")); l.set("CommandArgument", Value::str(sort)); l.set("CausesValidation", Value::Bool(false)); l } else { command_button(c, 2, &text, "Sort", sort, false, String::new()) };
            return add_child(vm, cell, &l, None);
        }
        set_text(if text.is_empty() { "&nbsp;" } else { &text });
        return Ok(());
    }
    if mode == FOOTER {
        if f == "TemplateField" || f == "TemplateColumn" { let t = field.get("FooterTemplate"); if !t.is_null() { return instantiate(vm, &t, cell); } }
        let t = field.gs("FooterText");
        set_text(if t.is_empty() { "&nbsp;" } else { &t });
        return Ok(());
    }
    // A read-only field still gets a text box while inserting.
    let editing = mode != READ && !(field.gb("ReadOnly") && mode == EDIT);
    match f.as_str() {
        "BoundField" | "BoundColumn" => if editing { let t = new_control(&wc("TextBox")); if !grid1 { t.set("ToolTip", field.get("HeaderText")); } add_child(vm, cell, &t, None)?; },
        "CheckBoxField" => { let k = new_control(&wc("CheckBox")); k.set("Enabled", Value::Bool(editing)); if editing || field.f("$$auto").as_bool() { k.set("ToolTip", field.get("HeaderText")); } if !field.gs("Text").is_empty() { k.set("Text", field.get("Text")); } add_child(vm, cell, &k, None)?; }
        "HyperLinkField" | "HyperLinkColumn" => { let h = new_control(&wc("HyperLink")); h.set("Text", field.get("Text")); h.set("NavigateUrl", field.get("NavigateUrl")); if !field.gs("Target").is_empty() { h.set("Target", field.get("Target")); } add_child(vm, cell, &h, None)?; }
        "ImageField" => { let h = new_control(&wc("Image")); add_child(vm, cell, &h, None)?; }
        "ButtonField" => { let b = command_button(c, field.gi("ButtonType"), &field.gs("Text"), &field.gs("CommandName"), row.to_string(), field.gb("CausesValidation"), field.gs("ImageUrl")); add_child(vm, cell, &b, None)?; }
        "ButtonColumn" => { let b = new_control(&wc(if field.gi("ButtonType") == 1 { "Button" } else { "LinkButton" })); b.set("Text", field.get("Text")); b.set("CommandName", field.get("CommandName")); b.set("CausesValidation", Value::Bool(field.gb("CausesValidation"))); add_child(vm, cell, &b, None)?; }
        "EditCommandColumn" => {
            let names: &[(&str, &str)] = if mode == EDIT { &[("UpdateText", "Update"), ("CancelText", "Cancel")] } else { &[("EditText", "Edit")] };
            for (i, (t, n)) in names.iter().enumerate() {
                if i > 0 { add_child(vm, cell, &literal("&nbsp;"), None)?; }
                let b = new_control(&wc(if field.gi("ButtonType") == 1 { "Button" } else { "LinkButton" }));
                b.set("Text", field.get(t));
                b.set("CommandName", Value::str(*n));
                b.set("CausesValidation", Value::Bool(*n == "Update" && field.gb("CausesValidation")));
                add_child(vm, cell, &b, None)?;
            }
        }
        "CommandField" => {
            let show = |p: &str| field.gb(&format!("Show{}Button", p));
            let list: Vec<(&str, &str)> = match mode {
                EDIT if show("Edit") => vec![("Update", "Update"), ("Cancel", "Cancel")],
                INSERT if show("Insert") => vec![("Insert", "Insert"), ("Cancel", "Cancel")],
                READ => [("Edit", "Edit"), ("Delete", "Delete"), ("Insert", "New"), ("Select", "Select")].into_iter().filter(|x| show(x.0)).collect(),
                _ => vec![],
            };
            let mut first = true;
            for (_, n) in list {
                if n == "Cancel" && !field.gb("ShowCancelButton") { continue; }
                if !first { add_child(vm, cell, &literal("&nbsp;"), None)?; }
                first = false;
                let b = command_button(c, field.gi("ButtonType"), &field.gs(&format!("{}Text", n)), n, row.to_string(), matches!(n, "Update" | "Insert") && field.gb("CausesValidation"), field.gs(&format!("{}ImageUrl", n)));
                add_child(vm, cell, &b, None)?;
            }
            if first { cell.set("Text", Value::str("&nbsp;")); }
        }
        "TemplateField" | "TemplateColumn" => {
            let alt = row % 2 == 1 && !field.get("AlternatingItemTemplate").is_null();
            let t = if mode == EDIT { field.get("EditItemTemplate") } else if mode == INSERT { let t = field.get("InsertItemTemplate"); if t.is_null() { field.get("EditItemTemplate") } else { t } } else if alt { field.get("AlternatingItemTemplate") } else { Value::Null };
            let t = if t.is_null() { field.get("ItemTemplate") } else { t };
            if t.is_null() { cell.set("Text", Value::str("&nbsp;")); } else { instantiate(vm, &t, cell)?; }
        }
        other => return super::unimplemented(&wc(other), "InitializeCell"),
    }
    Ok(())
}

fn bound_text(vm: &mut Vm, field: &Value, v: &Value, column: bool) -> R<String> {
    let fmt = field.gs("DataFormatString");
    let enc = if column { false } else { field.gb("HtmlEncode") };
    if v.is_null() { return Ok(if column { "&nbsp;".into() } else { let n = field.gs("NullDisplayText"); if n.is_empty() { "&nbsp;".into() } else { n } }); }
    let t = if fmt.is_empty() { vm.to_s(v)? } else { vm.string_format(&fmt, &[v.clone()])? };
    let t = if enc { eh(&t) } else { t };
    Ok(if t.is_empty() { "&nbsp;".into() } else { t })
}

/// Fills one cell from the data item.
fn bind_cell(vm: &mut Vm, field: &Value, cell: &Value, mode: i32, data: &Value) -> R<()> {
    let first = kids(cell).into_iter().next().unwrap_or(Value::Null);
    let f = short(field);
    match f.as_str() {
        "BoundField" | "BoundColumn" => {
            let name = field.gs("DataField");
            let v = if data.is_null() || name.is_empty() { Value::Null } else { vm.data_eval(data, &name, None)? };
            if first.is_null() { let t = bound_text(vm, field, &v, f == "BoundColumn")?; set_tracked(cell, "Text", Value::str(t)); }
            else if mode != INSERT { let t = if field.gb("ApplyFormatInEditMode") && !field.gs("DataFormatString").is_empty() { vm.string_format(&field.gs("DataFormatString"), &[v])? } else if v.is_null() { String::new() } else { if f == "BoundField" && matches!(v, Value::I4(_) | Value::I8(_) | Value::R8(_) | Value::Char(_)) { set_tracked(&first, "Columns", Value::I4(5)); } vm.to_s(&v)? }; set_tracked(&first, "Text", Value::str(t)); }
        }
        "CheckBoxField" => if mode != INSERT && !data.is_null() { let v = vm.data_eval(data, &field.gs("DataField"), None)?; set_tracked(&first, "Checked", Value::Bool(v.as_bool())); },
        "HyperLinkField" | "HyperLinkColumn" => {
            let (nf, tf) = if f == "HyperLinkField" { (field.get("DataNavigateUrlFields").items().iter().map(|v| v.to_display_string()).collect::<Vec<_>>(), "DataTextFormatString") } else { (Some(field.gs("DataNavigateUrlField")).filter(|s| !s.is_empty()).into_iter().collect(), "DataTextFormatString") };
            if !nf.is_empty() { let mut vals = Vec::new(); for n in &nf { vals.push(vm.data_eval(data, n, None)?); } let fm = field.gs("DataNavigateUrlFormatString"); let u = if fm.is_empty() { vm.to_s(&vals[0])? } else { vm.string_format(&fm, &vals)? }; set_tracked(&first, "NavigateUrl", Value::str(u)); }
            if !field.gs("DataTextField").is_empty() { let v = vm.data_eval(data, &field.gs("DataTextField"), None)?; let fm = field.gs(tf); let t = if fm.is_empty() { vm.to_s(&v)? } else { vm.string_format(&fm, &[v])? }; set_tracked(&first, "Text", Value::str(t)); }
        }
        "ImageField" => { let af = field.gs("DataAlternateTextField"); if !af.is_empty() { let v = vm.data_eval(data, &af, None)?; let t = vm.to_s(&v)?; set_tracked(&first, "AlternateText", Value::str(t)); } let v = vm.data_eval(data, &field.gs("DataImageUrlField"), None)?; let fm = field.gs("DataImageUrlFormatString"); let u = if fm.is_empty() { vm.to_s(&v)? } else { vm.string_format(&fm, &[v])? }; set_tracked(&first, "ImageUrl", Value::str(u)); }
        "ButtonField" | "ButtonColumn" if !field.gs("DataTextField").is_empty() => { let v = vm.data_eval(data, &field.gs("DataTextField"), None)?; let fm = field.gs("DataTextFormatString"); let t = if fm.is_empty() { vm.to_s(&v)? } else { vm.string_format(&fm, &[v])? }; set_tracked(&first, "Text", Value::str(t)); }
        _ => {}
    }
    Ok(())
}

fn auto_field(name: &str, ty: &str) -> Value {
    let f = Value::managed(&wc(if ty == "System.Boolean" { "CheckBoxField" } else { "BoundField" }));
    f.set("DataField", Value::str(name));
    f.set("HeaderText", Value::str(name));
    f.set("SortExpression", Value::str(name));
    f.setf("$$auto", Value::Bool(true));
    f
}

/// Columns that AutoGenerateColumns derives from the data.
fn generated(vm: &mut Vm, r: &Rows) -> R<Vec<(String, String)>> {
    let bindable = |t: &str| { let t = t.strip_prefix("System.Nullable`1<").and_then(|x| x.strip_suffix('>')).unwrap_or(t); matches!(t, "System.String" | "System.Int32" | "System.Int64" | "System.Int16" | "System.Byte" | "System.Double" | "System.Single" | "System.Decimal" | "System.Boolean" | "System.DateTime" | "System.Guid" | "System.TimeSpan" | "System.Char") };
    if !r.columns.is_empty() { return Ok(r.columns.clone()); }
    let Some(first) = r.items.first() else { return Ok(vec![]) };
    let ty = vm.type_name(first);
    let mut p = vm.property_names(&ty);
    if p.is_empty() {
        if ty.ends_with("KeyValuePair`2") { p = vec![("Key".into(), "System.String".into()), ("Value".into(), "System.String".into())]; }
        else if bindable(&ty) { return Ok(vec![("Item".into(), ty.to_string())]); }
    }
    Ok(p.into_iter().filter(|x| bindable(&x.1)).collect())
}

fn all_fields(vm: &mut Vm, c: &Value) -> Vec<Value> {
    if !c.f("$$fields").is_null() { return c.f("$$fields").items(); }
    let mut out = Vec::new();
    let (e, d, s, n) = (c.gb("AutoGenerateEditButton"), c.gb("AutoGenerateDeleteButton"), c.gb("AutoGenerateSelectButton"), c.gb("AutoGenerateInsertButton"));
    let command = args(&wc("CommandField"), &[("ShowEditButton", Value::Bool(e)), ("ShowDeleteButton", Value::Bool(d)), ("ShowSelectButton", Value::Bool(s)), ("ShowInsertButton", Value::Bool(n)), ("CausesValidation", Value::Bool(true))]);
    let details = short(c) == "DetailsView";
    if (e || d || s || n) && !details { out.push(command.clone()); }
    out.extend(columns_of(c));
    let auto = if details { c.gb("AutoGenerateRows") } else { c.gb("AutoGenerateColumns") };
    let keys = key_names(c);
    if auto { for p in c.get("AutoCols").items() { let p = p.items(); let f = if short(c) == "DataGrid" { let f = args(&wc("BoundColumn"), &[]); for k in ["DataField", "HeaderText", "SortExpression"] { f.set(k, p[0].clone()); } f } else { auto_field(&p[0].to_display_string(), &p[1].to_display_string()) }; if keys.contains(&p[0].to_display_string()) && short(c) != "DataGrid" { f.set("ReadOnly", Value::Bool(true)); } out.push(f); } }
    if (e || d || s || n) && details { out.push(command); }
    let _ = vm;
    c.setf("$$fields", Value::list(out.clone()));
    out
}

fn new_row(ty: &str, p: &[(&str, Value)]) -> Value {
    let r = new_control(&wc(ty));
    for (k, v) in p { r.set(k, v.clone()); }
    r.setf("$$display", p.iter().find(|x| x.0 == "RowIndex" || x.0 == "ItemIndex").map(|x| x.1.clone()).unwrap_or(Value::I4(-1)));
    r
}

fn new_cell(vm: &mut Vm, row: &Value, th: bool, span: i32) -> R<Value> {
    let c = new_control(&wc(if th { "TableHeaderCell" } else { "TableCell" }));
    if span > 1 { c.set("ColumnSpan", Value::I4(span)); }
    add_child(vm, row, &c, None)?;
    Ok(c)
}

// ---- GridView and DataGrid ----

struct Page { index: i32, count: i32 }

fn build_grid(vm: &mut Vm, c: &Value, rows: Option<Vec<Value>>, count: usize) -> R<()> {
    clear_children(c);
    c.setf("$$fields", Value::Null);
    let old = short(c) == "DataGrid";
    let table = new_control(&wc("Table"));
    add_child(vm, c, &table, None)?;
    let fields: Vec<Value> = all_fields(vm, c).into_iter().filter(|f| f.gb("Visible")).collect();
    let span = fields.len() as i32;
    let (ty, cell_ev, bound_ev, arg_ty, item) = if old { ("DataGridItem", "ItemCreated", "ItemDataBound", "DataGridItemEventArgs", "Item") } else { ("GridViewRow", "RowCreated", "RowDataBound", "GridViewRowEventArgs", "Row") };
    let binding = rows.is_some();
    let edit = c.gi(if old { "EditItemIndex" } else { "EditIndex" });
    let selected = c.gi("SelectedIndex");
    let finish = |vm: &mut Vm, row: &Value, data: Option<Value>, bind: &mut dyn FnMut(&mut Vm) -> R<()>| -> R<()> {
        if let Some(d) = &data { row.set("DataItem", d.clone()); }
        let e = args(&wc(arg_ty), &[(item, row.clone())]);
        raise(vm, c, cell_ev, e.clone())?;
        add_child(vm, &table, row, None)?;
        if binding { bind(vm)?; hook(vm, row, "DataBind", vec![])?; raise(vm, c, bound_ev, e)?; }
        Ok(())
    };
    let plain_row = |vm: &mut Vm, kind: i32| -> R<Value> {
        // kind: 0 header, 1 footer
        let row = new_row(ty, &[(if old { "ItemType" } else { "RowType" }, Value::I4(kind)), (if old { "ItemIndex" } else { "RowIndex" }, Value::I4(-1))]);
        for f in &fields {
            let th = kind == 0 && !old;
            let cell = new_cell(vm, &row, th, 0)?;
            cell.setf("$$field", f.clone());
            if th && c.gb("UseAccessibleHeader") { cell.setf("$$scope", Value::str("col")); }
            init_cell(vm, c, f, &cell, if kind == 0 { HEADER } else { FOOTER }, -1)?;
        }
        finish(vm, &row, None, &mut |_| Ok(()))?;
        Ok(row)
    };
    let page = Page { index: c.gi(if old { "CurrentPageIndex" } else { "PageIndex" }), count: c.gi("PageCountValue") };
    let paging = c.gb("AllowPaging") && page.count > 1;
    let allow = c.gb("AllowPaging");
    if old && allow { let r = pager_row(vm, c, &table, &page, span, true)?; r.set("Visible", Value::Bool(false)); }
    let show_header = c.gb("ShowHeader") && (count > 0 || c.gb("ShowHeaderWhenEmpty") || old);
    let mut header = Value::Null;
    if count > 0 || show_header { header = plain_row(vm, 0)?; if !show_header { header.set("Visible", Value::Bool(false)); } }
    let mut list = Vec::new();
    let base = if c.gb("AllowPaging") { page.index * c.gi("PageSize") } else { 0 };
    for i in 0..count {
        let n = i as i32;
        let state = (n % 2) | if n == selected { 2 } else { 0 } | if n == edit { 4 } else { 0 };
        let row = if old { new_row(ty, &[("ItemIndex", Value::I4(n)), ("DataSetIndex", Value::I4(base + n)), ("ItemType", Value::I4(if n == edit { 5 } else if n == selected { 4 } else { 2 + n % 2 }))]) } else { new_row(ty, &[("RowIndex", Value::I4(n)), ("DataItemIndex", Value::I4(base + n)), ("RowType", Value::I4(2)), ("RowState", Value::I4(state))]) };
        let mode = if n == edit { EDIT } else { READ };
        let mut cells = Vec::new();
        for f in &fields {
            let cell = new_cell(vm, &row, false, 0)?;
            cell.setf("$$field", f.clone());
            init_cell(vm, c, f, &cell, mode, n)?;
            cells.push((f.clone(), cell));
        }
        let data = rows.as_ref().map(|r| r[i].clone());
        let d2 = data.clone().unwrap_or(Value::Null);
        finish(vm, &row, data, &mut |vm| { for (f, cell) in &cells { bind_cell(vm, f, cell, mode, &d2)?; } Ok(()) })?;
        if n == edit && binding { let o = dictionary(); for f in &fields { collect_field(vm, f, &d2, &o)?; } for (_, cell) in &cells { collect_bound(vm, cell, &d2, &o)?; } set_tracked(c, "EditValues", o); }
        list.push(row);
    }
    if count == 0 && !old {
        let t = c.get("EmptyDataTemplate");
        let text = c.gs("EmptyDataText");
        if !t.is_null() || !text.is_empty() {
            let row = new_row(ty, &[("RowType", Value::I4(5)), ("RowIndex", Value::I4(-1))]);
            let cell = new_cell(vm, &row, false, span)?;
            if t.is_null() { cell.set("Text", Value::str(text)); } else { instantiate(vm, &t, &cell)?; }
            finish(vm, &row, None, &mut |_| Ok(()))?;
            row.setf("$$empty", Value::Bool(true));
        }
    }
    let mut footer = Value::Null;
    if count > 0 { footer = plain_row(vm, 1)?; footer.set("Visible", Value::Bool(c.gb("ShowFooter"))); }
    if old && allow || paging { pager_row(vm, c, &table, &page, span, old)?; }
    c.setf("$$rows", Value::list(list));
    c.setf("$$headerRow", header);
    c.setf("$$footerRow", footer);
    Ok(())
}

fn collect_field(vm: &mut Vm, f: &Value, data: &Value, out: &Value) -> R<()> {
    if matches!(short(f).as_str(), "BoundField" | "CheckBoxField") && !f.gb("ReadOnly") {
        let v = vm.data_eval(data, &f.gs("DataField"), None)?;
        out.map(|m| m.set(f.get("DataField"), v));
    }
    Ok(())
}

/// Original values of the fields that `Bind` expressions name.
fn collect_bound(vm: &mut Vm, c: &Value, data: &Value, out: &Value) -> R<()> {
    let mut names = Vec::new();
    tree::walk(c, &mut |k| if let Some(b) = k.f("$$bind").as_native::<tree::Bindings>() { for x in b.iter() { if let Some(f) = &x.2 { names.push(f.clone()); } } });
    for n in names { let v = vm.data_eval(data, &n, None)?; out.map(|m| m.set(Value::str(n), v)); }
    Ok(())
}

fn pager_row(vm: &mut Vm, c: &Value, table: &Value, p: &Page, span: i32, old: bool) -> R<Value> {
    let sh = short(c);
    let settings = c.f(if old { "$PagerStyle" } else { "$PagerSettings" });
    let (mode, buttons) = if settings.is_null() { (if old { 0 } else { 1 }, 10) } else { (settings.gi("Mode"), settings.gi("PageButtonCount")) };
    let text = |n: &str, d: &str| { let t = settings.gs(n); if settings.is_null() || t.is_empty() { d.to_string() } else { t } };
    let row = new_row(match sh.as_str() { "DataGrid" => "DataGridItem", "DetailsView" => "DetailsViewPagerRow", "FormView" => "FormViewPagerRow", _ => "GridViewRow" }, &[(if old { "ItemType" } else { "RowType" }, Value::I4(if old { 7 } else { 4 })), (if old { "ItemIndex" } else { "RowIndex" }, Value::I4(-1))]);
    let cell = new_cell(vm, &row, false, span)?;
    let custom = if old { Value::Null } else { c.get("PagerTemplate") };
    if !custom.is_null() {
        instantiate(vm, &custom, &cell)?;
        if sh == "GridView" { raise(vm, c, "RowCreated", args(&wc("GridViewRowEventArgs"), &[("Row", row.clone())]))?; }
        add_child(vm, table, &row, None)?;
        if c.f("$$bindingNow").as_bool() || matches!(sh.as_str(), "DetailsView" | "FormView") { hook(vm, &row, "DataBind", vec![])?; }
        if sh == "GridView" && c.f("$$bindingNow").as_bool() { raise(vm, c, "RowDataBound", args(&wc("GridViewRowEventArgs"), &[("Row", row.clone())]))?; }
        return Ok(row);
    }
    // One entry per position: text and target, or the current page.
    let mut parts: Vec<(String, Option<String>)> = Vec::new();
    let cur = p.index + 1;
    if old && mode == 0 {
        parts.push((text("PrevPageText", "&lt;"), (cur > 1).then(|| "Prev".to_string())));
        parts.push((text("NextPageText", "&gt;"), (cur < p.count).then(|| "Next".to_string())));
    } else if !old && matches!(mode, 0 | 2) {
        if cur > 1 { if mode == 2 { parts.push((text("FirstPageText", "&lt;&lt;"), Some("First".into()))); } parts.push((text("PreviousPageText", "&lt;"), Some("Prev".into()))); }
        if cur < p.count { parts.push((text("NextPageText", "&gt;"), Some("Next".into()))); if mode == 2 { parts.push((text("LastPageText", "&gt;&gt;"), Some("Last".into()))); } }
    } else {
        let (mut first, mut last) = (1, buttons.min(p.count));
        if cur > last { first = p.index / buttons * buttons + 1; last = first + buttons - 1; if last > p.count { last = p.count; } if last - first + 1 < buttons { first = (last - buttons + 1).max(1); } }
        let ends = !old && mode == 3;
        if ends && cur != 1 && first != 1 { parts.push((text("FirstPageText", "&lt;&lt;"), Some("First".into()))); }
        if first != 1 { parts.push(("...".into(), Some((first - 1).to_string()))); }
        for n in first..=last { parts.push((n.to_string(), (n != cur).then(|| n.to_string()))); }
        if last < p.count { parts.push(("...".into(), Some((last + 1).to_string()))); if ends { parts.push((text("LastPageText", "&gt;&gt;"), Some("Last".into()))); } }
    }
    let make = |t: String, target: Option<String>| -> Value {
        match target {
            Some(a) if old => { let l = new_control(&wc("LinkButton")); l.set("Text", Value::str(t)); l.set("CommandName", Value::str("Page")); l.set("CommandArgument", Value::str(a)); l.set("CausesValidation", Value::Bool(false)); l }
            Some(a) => command_button(c, 2, &t, "Page", a, false, String::new()),
            None => { let l = new_control(&wc("Label")); l.set("Text", Value::str(t)); l }
        }
    };
    let e_args = |row: &Value| args(&wc(if old { "DataGridItemEventArgs" } else { "GridViewRowEventArgs" }), &[(if old { "Item" } else { "Row" }, row.clone())]);
    if old {
        for (i, (t, a)) in parts.into_iter().enumerate() {
            if i > 0 { add_child(vm, &cell, &literal("&nbsp;"), None)?; }
            add_child(vm, &cell, &make(t, a), None)?;
        }
        raise(vm, c, "ItemCreated", e_args(&row))?;
    } else {
        let inner = new_control(&wc("Table"));
        inner.setf("$$plain", Value::Bool(true));
        let tr = new_control(&wc("TableRow"));
        for (t, a) in parts { let td = new_control(&wc("TableCell")); add_child(vm, &td, &make(t, a), None)?; add_child(vm, &tr, &td, None)?; }
        add_child(vm, &inner, &tr, None)?;
        add_child(vm, &cell, &inner, None)?;
        if sh == "GridView" { raise(vm, c, "RowCreated", e_args(&row))?; }
    }
    add_child(vm, table, &row, None)?;
    if sh == "GridView" && c.f("$$bindingNow").as_bool() { raise(vm, c, "RowDataBound", e_args(&row))?; }
    if old && c.f("$$bindingNow").as_bool() { raise(vm, c, "ItemDataBound", e_args(&row))?; }
    Ok(row)
}

fn bind_grid(vm: &mut Vm, c: &Value) -> R<()> {
    let old = short(c) == "DataGrid";
    let (idx, size) = (if old { "CurrentPageIndex" } else { "PageIndex" }, c.gi("PageSize").max(1));
    let paging = c.gb("AllowPaging");
    let mut sort = c.gs("SortExpression");
    if !old && !sort.is_empty() && c.gi("SortDirection") == 1 { sort.push_str(" DESC"); }
    let mut page = if paging { c.gi(idx) } else { 0 };
    let mut r = fetch(vm, c, Select { sort: sort.clone(), start: page * size, max: if paging { size } else { 0 } })?;
    let mut total = r.total.unwrap_or(r.items.len() as i32);
    let pages = |t: i32| (t + size - 1) / size;
    if paging && page > 0 && page >= pages(total) {
        // The last page disappeared, for example after a delete.
        page = (pages(total) - 1).max(0);
        set_tracked(c, idx, Value::I4(page));
        if r.total.is_some() { r = fetch(vm, c, Select { sort, start: page * size, max: size })?; total = r.total.unwrap_or(total); }
    }
    let auto = generated(vm, &r)?;
    set_tracked(c, "AutoCols", Value::list(auto.into_iter().map(|(n, t)| Value::list(vec![Value::str(n), Value::str(t)])).collect()));
    let paged = r.total.is_some();
    let mut rows = r.items;
    if paging && !paged { rows = rows.into_iter().skip((page * size) as usize).take(size as usize).collect(); }
    let names = key_names(c);
    let keys = keys_of(vm, &rows, &names)?;
    set_tracked(c, "KeyValues", keys);
    set_tracked(c, "PageCountValue", Value::I4(if paging { pages(total) } else if rows.is_empty() { 0 } else { 1 }));
    set_tracked(c, "ItemCount", Value::I4(rows.len() as i32));
    let n = rows.len();
    c.setf("$$bindingNow", Value::Bool(true));
    let r = build_grid(vm, c, Some(rows), n);
    c.setf("$$bindingNow", Value::Bool(false));
    r
}

// ---- DetailsView and FormView ----

fn mode_of(c: &Value) -> i32 {
    if c.has("ModeValue") { c.gi("ModeValue") } else { c.gi("DefaultMode") }
}

fn build_record(vm: &mut Vm, c: &Value, data: Option<Value>, has: bool) -> R<()> {
    clear_children(c);
    c.setf("$$fields", Value::Null);
    let form = short(c) == "FormView";
    let ty = if form { "FormViewRow" } else { "DetailsViewRow" };
    let table = new_control(&wc("Table"));
    add_child(vm, c, &table, None)?;
    let mode = mode_of(c);
    let binding = data.is_some();
    let d = data.unwrap_or(Value::Null);
    c.setf("$DataItem", d.clone());
    let bind_row = |vm: &mut Vm, row: &Value| -> R<()> { vm.web.data_stack.push(d.clone()); let r = hook(vm, row, "DataBind", vec![]); vm.web.data_stack.pop(); r.map(|_| ()) };
    let add = |vm: &mut Vm, row: &Value| -> R<()> { add_child(vm, &table, row, None)?; if binding { bind_row(vm, row)?; } Ok(()) };
    let wide = |vm: &mut Vm, kind: i32, tpl: &str, text: String| -> R<Option<Value>> {
        let t = c.get(tpl);
        if t.is_null() && text.is_empty() { return Ok(None); }
        let row = new_row(ty, &[("RowType", Value::I4(kind))]);
        let cell = new_cell(vm, &row, false, 2)?;
        if t.is_null() { cell.set("Text", Value::str(text)); } else { instantiate(vm, &t, &cell)?; }
        Ok(Some(row))
    };
    if has || mode == INSERT {
        if let Some(r) = wide(vm, 0, "HeaderTemplate", c.gs("HeaderText"))? { add(vm, &r)?; }
        if form {
            let pick = |a: &str, b: &str| { let t = c.get(a); if t.is_null() { c.get(b) } else { t } };
            let t = match mode { EDIT => pick("EditItemTemplate", "ItemTemplate"), INSERT => pick("InsertItemTemplate", "EditItemTemplate"), _ => c.get("ItemTemplate") };
            let row = new_row(ty, &[("RowType", Value::I4(2)), ("RowState", Value::I4([0, 4, 8][mode as usize]))]);
            let cell = new_cell(vm, &row, false, 2)?;
            instantiate(vm, &t, &cell)?;
            c.setf("$$row", row.clone());
            raise(vm, c, "ItemCreated", event_args())?;
            add(vm, &row)?;
            if binding && mode == EDIT { let o = dictionary(); collect_bound(vm, &cell, &d, &o)?; set_tracked(c, "EditValues", o); }
        } else {
            let mut list = Vec::new();
            for f in all_fields(vm, c) {
                let command = matches!(short(&f).as_str(), "CommandField" | "ButtonField");
                if !f.gb("Visible") { continue; }
                let row = new_row(ty, &[("RowType", Value::I4(2)), ("RowIndex", Value::I4(list.len() as i32)), ("RowState", Value::I4([0, 4, 8][mode as usize]))]);
                row.setf("$$display", Value::Null);
                if mode == INSERT && !f.gb("InsertVisible") { row.set("Visible", Value::Bool(false)); }
                if !(command && !f.gb("ShowHeader")) { let h = new_cell(vm, &row, false, 0)?; h.setf("$$field", f.clone()); h.setf("$$isHeader", Value::Bool(true)); init_cell(vm, c, &f, &h, HEADER, 0)?; }
                let cell = new_cell(vm, &row, false, if command && !f.gb("ShowHeader") { 2 } else { 0 })?;
                cell.setf("$$field", f.clone());
                let index = if mode == INSERT { -1 } else { c.gi("PageIndex") };
                init_cell(vm, c, &f, &cell, mode, index)?;
                raise(vm, c, "ItemCreated", event_args())?;
                add_child(vm, &table, &row, None)?;
                if binding || mode == INSERT { bind_cell(vm, &f, &cell, mode, &d)?; if binding { bind_row(vm, &row)?; } }
                list.push(row);
            }
            if binding && mode == EDIT { let o = dictionary(); for f in all_fields(vm, c) { collect_field(vm, &f, &d, &o)?; } set_tracked(c, "EditValues", o); }
            c.setf("$$rows", Value::list(list));
        }
        if let Some(r) = wide(vm, 1, "FooterTemplate", c.gs("FooterText"))? { add(vm, &r)?; }
        let p = Page { index: c.gi("PageIndex"), count: c.gi("DataItemCountValue") };
        if c.gb("AllowPaging") && p.count > 1 && mode != INSERT { pager_row(vm, c, &table, &p, 2, false)?; }
    } else if let Some(r) = wide(vm, 5, "EmptyDataTemplate", c.gs("EmptyDataText"))? {
        add(vm, &r)?;
    }
    Ok(())
}

fn bind_record(vm: &mut Vm, c: &Value) -> R<()> {
    let mode = mode_of(c);
    let mut page = c.gi("PageIndex");
    let r = if mode == INSERT { Rows { items: vec![], total: None, columns: vec![] } } else { fetch(vm, c, Select { sort: String::new(), start: page, max: 1 })? };
    if mode != INSERT {
        let total = r.total.unwrap_or(r.items.len() as i32);
        if page >= total && total > 0 { page = total - 1; set_tracked(c, "PageIndex", Value::I4(page)); }
        set_tracked(c, "DataItemCountValue", Value::I4(total));
        let auto = generated(vm, &r)?;
        set_tracked(c, "AutoCols", Value::list(auto.into_iter().map(|(n, t)| Value::list(vec![Value::str(n), Value::str(t)])).collect()));
    }
    let item = r.items.get(if r.total.is_some() { 0 } else { page as usize }).cloned();
    let names = key_names(c);
    let keys = match &item { Some(i) => keys_of(vm, &[i.clone()], &names)?, None => Value::list(vec![]) };
    set_tracked(c, "KeyValues", keys);
    set_tracked(c, "ItemCount", Value::I4(item.is_some() as i32));
    let has = item.is_some();
    let data = if mode == INSERT { Some(Value::Null) } else { item };
    build_record(vm, c, Some(data.unwrap_or(Value::Null)), has)
}

// ---- ListView and DataPager ----

fn build_list(vm: &mut Vm, c: &Value, rows: Option<Vec<Value>>, count: usize) -> R<()> {
    clear_children(c);
    c.setf("$$autoItem", Value::I4(0));
    let binding = rows.is_some();
    let insert = c.gi("InsertItemPosition");
    if count == 0 && insert == 0 {
        let h = new_control(&wc("ListViewItem"));
        h.set("ItemType", Value::I4(2));
        h.setf("$$display", Value::I4(-1));
        instantiate(vm, &c.get("EmptyDataTemplate"), &h)?;
        return add_child(vm, c, &h, None);
    }
    let layout = c.get("LayoutTemplate");
    let shell = new_control("System.Web.UI.Control");
    instantiate(vm, &layout, &shell)?;
    let per = c.gi("GroupItemCount").max(1) as usize;
    let place = |root: &Value, id: &str| -> R<(Value, usize)> {
        let mut p = Value::Null;
        tree::walk(root, &mut |k| if p.is_null() && k.gs("ID").eq_ignore_ascii_case(id) { p = k.clone(); });
        if p.is_null() { return throw("System.InvalidOperationException", format!("An item placeholder must be specified on ListView '{}'. Specify an item placeholder by setting a control's ID property to \"{}\". The item placeholder control must also specify runat=\"server\".", c.gs("ID"), id)); }
        let parent = p.f("$$parent");
        let at = kids(&parent).iter().position(|k| k.same(&p)).unwrap_or(0);
        tree::remove_child(&parent, &p);
        Ok((parent, at))
    };
    let (item_ph, group_ph) = (c.gs("ItemPlaceholderID"), c.gs("GroupPlaceholderID"));
    let groups = !c.get("GroupTemplate").is_null();
    let (mut parent, mut at) = place(&shell, if groups { &group_ph } else { &item_ph })?;
    add_child(vm, c, &shell, None)?;
    raise(vm, c, "LayoutCreated", event_args())?;
    let next_id = |x: &Value| { let n = c.f("$$autoItem").as_i32(); c.setf("$$autoItem", Value::I4(n + 1)); x.set("ID", Value::str(format!("ctrl{}", n))); };
    let extra = |vm: &mut Vm, tpl: &str, parent: &Value, at: &mut usize| -> R<()> {
        let t = c.get(tpl);
        if t.is_null() { return Ok(()); }
        let h = new_control(&wc("ListViewItem"));
        h.setf("$$display", Value::I4(-1));
        next_id(&h);
        instantiate(vm, &t, &h)?;
        add_child(vm, parent, &h, Some(*at))?;
        *at += 1;
        if binding { hook(vm, &h, "DataBind", vec![])?; }
        Ok(())
    };
    let (outer, mut outer_at) = (parent.clone(), at);
    let insert_item = |vm: &mut Vm, parent: &Value, at: &mut usize| -> R<()> {
        let it = new_control(&wc("ListViewItem"));
        it.set("ItemType", Value::I4(1));
        it.setf("$$display", Value::I4(-1));
        next_id(&it);
        instantiate(vm, &c.get("InsertItemTemplate"), &it)?;
        raise(vm, c, "ItemCreated", args(&wc("ListViewItemEventArgs"), &[("Item", it.clone())]))?;
        add_child(vm, parent, &it, Some(*at))?;
        *at += 1;
        if binding { hook(vm, &it, "DataBind", vec![])?; }
        c.setf("$$insertItem", it);
        Ok(())
    };
    if insert == 1 { insert_item(vm, &parent, &mut at)?; }
    let mut list = Vec::new();
    let start = c.gi("StartRowIndexValue");
    let total = if groups { count.div_ceil(per) * per } else { count };
    for i in 0..total {
        if groups && i % per == 0 {
            if i > 0 { extra(vm, "GroupSeparatorTemplate", &outer, &mut outer_at)?; }
            let g = new_control(&wc("ListViewItem"));
            g.setf("$$display", Value::I4(-1));
            next_id(&g);
            instantiate(vm, &c.get("GroupTemplate"), &g)?;
            let p = place(&g, &item_ph)?;
            add_child(vm, &outer, &g, Some(outer_at))?;
            outer_at += 1;
            parent = p.0;
            at = p.1;
        } else if i > 0 {
            extra(vm, "ItemSeparatorTemplate", &parent, &mut at)?;
        }
        if i >= count { extra(vm, "EmptyItemTemplate", &parent, &mut at)?; continue; }
        let n = i as i32;
        let pick = |names: &[&str]| names.iter().map(|x| c.get(x)).find(|t| !t.is_null()).unwrap_or(Value::Null);
        let alt: &[&str] = if n % 2 == 1 { &["AlternatingItemTemplate", "ItemTemplate"] } else { &["ItemTemplate"] };
        let t = if n == c.gi("EditIndex") { pick(&["EditItemTemplate"]) } else if n == c.gi("SelectedIndex") { let t = pick(&["SelectedItemTemplate"]); if t.is_null() { pick(alt) } else { t } } else { pick(alt) };
        let it = new_control(&wc("ListViewDataItem"));
        for (k, v) in [("DisplayIndex", n), ("DataItemIndex", start + n), ("ItemType", 0)] { it.set(k, Value::I4(v)); }
        it.setf("$$display", Value::I4(n));
        next_id(&it);
        instantiate(vm, &t, &it)?;
        let data = rows.as_ref().map(|r| r[i].clone());
        if let Some(d) = &data { it.set("DataItem", d.clone()); }
        let e = args(&wc("ListViewItemEventArgs"), &[("Item", it.clone())]);
        raise(vm, c, "ItemCreated", e.clone())?;
        add_child(vm, &parent, &it, Some(at))?;
        at += 1;
        if let Some(d) = data {
            hook(vm, &it, "DataBind", vec![])?;
            raise(vm, c, "ItemDataBound", e)?;
            if n == c.gi("EditIndex") { let o = dictionary(); collect_bound(vm, &it, &d, &o)?; set_tracked(c, "EditValues", o); }
        }
        list.push(it);
    }
    if insert == 2 { insert_item(vm, &parent, &mut at)?; }
    c.setf("$$rows", Value::list(list));
    Ok(())
}

fn bind_list_view(vm: &mut Vm, c: &Value) -> R<()> {
    let (start, max) = (c.gi("StartRowIndexValue"), if c.has("MaximumRowsValue") { c.gi("MaximumRowsValue") } else { -1 });
    // A DataPager sets the page size before the first bind.
    let (start, max) = if max < 0 { match pager_for(vm, c)? { Some(p) => (0, p.gi("PageSize")), None => (start, -1) } } else { (start, max) };
    let mut sort = c.gs("SortExpression");
    if !sort.is_empty() && c.gi("SortDirection") == 1 { sort.push_str(" DESC"); }
    let r = fetch(vm, c, Select { sort, start, max: max.max(0) })?;
    let total = r.total.unwrap_or(r.items.len() as i32);
    let paged = r.total.is_some();
    let mut rows = r.items;
    if max > 0 && !paged { rows = rows.into_iter().skip(start as usize).take(max as usize).collect(); }
    let names = key_names(c);
    let keys = keys_of(vm, &rows, &names)?;
    set_tracked(c, "KeyValues", keys);
    set_tracked(c, "ItemCount", Value::I4(rows.len() as i32));
    set_tracked(c, "StartRowIndexValue", Value::I4(start));
    set_tracked(c, "MaximumRowsValue", Value::I4(max));
    set_tracked(c, "TotalRowCountValue", Value::I4(total));
    let n = rows.len();
    build_list(vm, c, Some(rows), n)?;
    if let Some(p) = pager_for(vm, c)? {
        for (k, v) in [("StartRowIndex", start), ("MaximumRows", if max > 0 { max } else { p.gi("PageSize") }), ("TotalRowCount", total)] { set_tracked(&p, k, Value::I4(v)); }
        build_pager(vm, &p)?;
    }
    Ok(())
}

fn pager_for(vm: &mut Vm, list: &Value) -> R<Option<Value>> {
    let mut all = Vec::new();
    tree::walk(&vm.web.page.clone(), &mut |c| if short(c) == "DataPager" { all.push(c.clone()) });
    for p in all {
        let id = p.gs("PagedControlID");
        let t = if id.is_empty() { let mut n = p.f("$$parent"); while !n.is_null() && short(&n) != "ListView" { n = n.f("$$parent"); } n } else { find_near(vm, &p, &id)? };
        if t.same(list) { return Ok(Some(p)); }
    }
    Ok(None)
}

fn build_pager(vm: &mut Vm, c: &Value) -> R<()> {
    clear_children(c);
    let (start, size, total) = (c.gi("StartRowIndex"), c.gi("MaximumRows").max(1), c.gi("TotalRowCount"));
    for (i, f) in c.f("$Fields").items().iter().enumerate() {
        let holder = new_control(&wc("DataPagerFieldItem"));
        holder.setf("$$fieldIndex", Value::I4(i as i32));
        for (k, v) in [("StartRowIndex", start), ("MaximumRows", size), ("TotalRowCount", total)] { holder.set(k, Value::I4(v)); }
        add_child(vm, c, &holder, None)?;
        if !f.gb("Visible") { continue; }
        let nb = |vm: &mut Vm| if f.gb("RenderNonBreakingSpacesBetweenControls") { add_child(vm, &holder, &literal("&nbsp;"), None) } else { Ok(()) };
        let button = |vm: &mut Vm, text: String, cmd: String, on: bool, css: String| -> R<()> {
            let b = new_control(&wc(["Button", "ImageButton", "LinkButton"][f.gi("ButtonType").clamp(0, 2) as usize]));
            b.set("Text", Value::str(text));
            b.set("CommandName", Value::str(cmd));
            b.set("CausesValidation", Value::Bool(false));
            if !on { b.set("Enabled", Value::Bool(false)); }
            if !css.is_empty() { b.set("CssClass", Value::str(css)); }
            add_child(vm, &holder, &b, None)
        };
        match short(f).as_str() {
            "NextPreviousPagerField" => {
                let css = f.gs("ButtonCssClass");
                let (back, more) = (start > 0, start + size < total);
                for (show, text, cmd, on) in [("ShowFirstPageButton", "FirstPageText", "First", back), ("ShowPreviousPageButton", "PreviousPageText", "Previous", back), ("ShowNextPageButton", "NextPageText", "Next", more), ("ShowLastPageButton", "LastPageText", "Last", more)] {
                    if f.gb(show) { button(vm, f.gs(text), cmd.into(), on, css.clone())?; nb(vm)?; }
                }
            }
            "NumericPagerField" => {
                let n = f.gi("ButtonCount").max(1);
                let cur = start / size;
                let first = cur / n * n;
                if first > 0 { button(vm, f.gs("PreviousPageText"), "PreviousGroup".into(), true, f.gs("NextPreviousButtonCssClass"))?; nb(vm)?; nb(vm)?; }
                let mut p = first;
                while p < first + n && p * size < total {
                    if p == cur { let l = new_control(&wc("Label")); l.set("Text", Value::str((p + 1).to_string())); if !f.gs("CurrentPageLabelCssClass").is_empty() { l.set("CssClass", f.get("CurrentPageLabelCssClass")); } add_child(vm, &holder, &l, None)?; }
                    else { button(vm, (p + 1).to_string(), p.to_string(), true, f.gs("NumericButtonCssClass"))?; }
                    nb(vm)?;
                    p += 1;
                }
                if p * size < total { nb(vm)?; button(vm, f.gs("NextPageText"), "NextGroup".into(), true, f.gs("NextPreviousButtonCssClass"))?; nb(vm)?; }
            }
            "TemplatePagerField" => { instantiate(vm, &f.get("PagerTemplate"), &holder)?; tree::data_bind(vm, &holder)?; }
            other => return super::unimplemented(&wc(other), "CreateDataPagers"),
        }
    }
    Ok(())
}

fn pager_command(vm: &mut Vm, c: &Value, holder: &Value, cmd: &str) -> R<()> {
    let (start, size, total) = (c.gi("StartRowIndex"), c.gi("MaximumRows").max(1), c.gi("TotalRowCount"));
    let f = c.f("$Fields").items().get(holder.f("$$fieldIndex").as_i32() as usize).cloned().unwrap_or(Value::Null);
    let n = f.gi("ButtonCount").max(1);
    let group = start / size / n;
    let to = match cmd { "First" => 0, "Previous" => (start - size).max(0), "Next" => start + size, "Last" => (total - 1) / size * size, "PreviousGroup" => (group * n - 1) * size, "NextGroup" => (group + 1) * n * size, p => p.parse::<i32>().unwrap_or(0) * size };
    let id = c.gs("PagedControlID");
    let list = find_near(vm, c, &id)?;
    let e = args(&wc("PagePropertiesChangingEventArgs"), &[("StartRowIndex", Value::I4(to)), ("MaximumRows", Value::I4(size))]);
    raise(vm, &list, "PagePropertiesChanging", e)?;
    set_tracked(&list, "StartRowIndexValue", Value::I4(to));
    set_tracked(&list, "MaximumRowsValue", Value::I4(size));
    raise(vm, &list, "PagePropertiesChanged", event_args())?;
    set_tracked(c, "StartRowIndex", Value::I4(to));
    rebind(&list);
    Ok(())
}

// ---- Entry points ----

/// Rebuilds rows after view state is loaded, so that posted values and events find their controls.
pub fn recreate(vm: &mut Vm, c: &Value) -> R<()> {
    let sh = short(c);
    if sh == "DataPager" { if c.has("TotalRowCount") { build_pager(vm, c)?; } return Ok(()); }
    if !c.has("ItemCount") { return Ok(()); }
    let n = c.gi("ItemCount") as usize;
    c.setf("$$made", Value::Bool(true));
    match sh.as_str() {
        "Repeater" | "DataList" => build_items(vm, c, &sh, None, n),
        "GridView" | "DataGrid" => build_grid(vm, c, None, n),
        "DetailsView" | "FormView" => build_record(vm, c, None, n > 0),
        "ListView" => { build_list(vm, c, None, n)?; Ok(()) }
        _ => Ok(()),
    }
}

pub fn method(vm: &mut Vm, c: &Value, sh: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    if let Some(r) = sources::method(vm, c, sh, name, a) { return Some(r); }
    let nil = |r: R<()>| Some(r.map(|_| Value::Null));
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let bound = matches!(sh, "Repeater" | "DataList" | "GridView" | "DataGrid" | "DetailsView" | "FormView" | "ListView") || c.is_a("System.Web.UI.WebControls.ListControl");
    match name {
        "DataBind" if bound => nil((|| {
            // The control's own expressions (such as DataSource='<%# ... %>') run first.
            tree::evaluate_bindings(vm, c)?;
            raise(vm, c, "DataBinding", event_args())?;
            c.setf("$$made", Value::Bool(true));
            if c.is_a("System.Web.UI.WebControls.ListControl") { bind_list(vm, c)?; } else {
                match sh {
                    "Repeater" | "DataList" => {
                        if bound_by_id(c) || !c.get("DataSource").is_null() {
                            let r = fetch(vm, c, Select { sort: String::new(), start: 0, max: 0 })?;
                            let names = key_names(c);
                            if !names.is_empty() { let k = keys_of(vm, &r.items, &names)?; set_tracked(c, "KeyValues", k); }
                            let n = r.items.len();
                            set_tracked(c, "ItemCount", Value::I4(n as i32));
                            build_items(vm, c, sh, Some(r.items), n)?;
                        }
                    }
                    "GridView" | "DataGrid" => bind_grid(vm, c)?,
                    "DetailsView" | "FormView" => bind_record(vm, c)?,
                    _ => bind_list_view(vm, c)?,
                }
            }
            c.setf("$$rebind", Value::Bool(false));
            set_tracked(c, "DataBound", Value::Bool(true));
            raise(vm, c, "DataBound", event_args())
        })()),
        "RaisePostBackEvent" if matches!(sh, "GridView" | "DetailsView" | "FormView") => {
            let t = arg(0).to_display_string();
            let (cmd, v) = t.split_once('$').unwrap_or((&t, ""));
            nil(command(vm, c, sh, c, cmd, Value::str(v), &Value::Null).map(|_| ()))
        }
        "SetActiveView" => { let i = kids(c).iter().filter(|k| short(k) == "View").position(|k| k.same(&a[0])); nil(match i { Some(i) => activate(vm, c, i as i32), None => throw("System.Web.HttpException", "The view is not part of this MultiView.") }) }
        "GetActiveView" => Some(Ok(kids(c).into_iter().filter(|k| short(k) == "View").nth(c.f("$$active").as_i32().max(0) as usize).unwrap_or(Value::Null))),
        "SaveControlState" if sh == "MultiView" => Some(Ok(c.f("$$active"))),
        "SaveViewState" if sh == "MultiView" => { let own = tree::save_own(c); Some(Ok(Value::list(vec![own, c.f("$$active")]))) }
        "LoadViewState" if sh == "MultiView" => { let p = arg(0).items(); tree::load_own(vm, c, &p[0]); c.setf("$$active", p[1].clone()); show_view(c); Some(Ok(Value::Null)) }
        "UpdateRow" => nil(command(vm, c, sh, c, "Update", arg(0), &Value::Null).map(|_| ())),
        "DeleteRow" => nil(command(vm, c, sh, c, "Delete", arg(0), &Value::Null).map(|_| ())),
        "UpdateItem" => nil(command(vm, c, sh, c, "Update", Value::str(""), &Value::Null).map(|_| ())),
        "InsertItem" => nil(command(vm, c, sh, c, "Insert", Value::str(""), &Value::Null).map(|_| ())),
        "Sort" if bound => nil((|| { set_tracked(c, "SortExpression", arg(0)); set_tracked(c, "SortDirection", Value::I4(arg(1).as_i32())); rebind(c); Ok(()) })()),
        "ChangeMode" => nil((|| { set_tracked(c, "ModeValue", Value::I4(arg(0).as_i32())); rebind(c); Ok(()) })()),
        "SetPageProperties" => nil((|| { set_tracked(c, if sh == "ListView" { "StartRowIndexValue" } else { "StartRowIndex" }, arg(0)); set_tracked(c, if sh == "ListView" { "MaximumRowsValue" } else { "MaximumRows" }, arg(1)); rebind(c); Ok(()) })()),
        _ => None,
    }
}

fn data_keys(c: &Value) -> Vec<Value> {
    let names = key_names(c);
    let old = matches!(short(c).as_str(), "DataList" | "DataGrid");
    c.get("KeyValues").items().iter().map(|k| {
        let vals = k.items();
        if old { return vals.first().cloned().unwrap_or(Value::Null); }
        let d = dictionary();
        for (n, v) in names.iter().zip(&vals) { d.map(|m| m.set(Value::str(n.as_str()), v.clone())); }
        args(&wc("DataKey"), &[("Value", vals.first().cloned().unwrap_or(Value::Null)), ("Values", d)])
    }).collect()
}

pub fn get(vm: &mut Vm, c: &Value, sh: &str, name: &str) -> Option<R<Value>> {
    let ok = |v: Value| Some(Ok(v));
    let coll = |ty: &str, items: Vec<Value>| { let v = Value::managed(&wc(ty)); v.setf("$items", Value::list(items)); v };
    let rows = || c.f("$$rows").items();
    match (sh, name) {
        ("MultiView", "ActiveViewIndex") => return ok(if c.f("$$active").is_null() { c.get(name) } else { c.f("$$active") }),
        ("MultiView", "Views") => return ok(props::collection(vm, c, "Views")),
        ("Repeater" | "DataList", "Items") => return ok(coll(if sh == "Repeater" { "RepeaterItemCollection" } else { "DataListItemCollection" }, c.f("$$items").items())),
        ("GridView", "Rows") => return ok(coll("GridViewRowCollection", rows())),
        ("DataGrid", "Items") => return ok(coll("DataGridItemCollection", rows())),
        ("DetailsView", "Rows") => return ok(coll("DetailsViewRowCollection", rows())),
        ("ListView", "Items") => return ok(coll("ListViewItemCollection", rows())),
        ("GridView" | "DataList" | "DataGrid" | "ListView", "DataKeys") => return ok(coll(if matches!(sh, "DataList" | "DataGrid") { "DataKeyCollection" } else { "DataKeyArray" }, data_keys(c))),
        ("DetailsView" | "FormView", "DataKey") => return ok(data_keys(c).into_iter().next().unwrap_or(Value::Null)),
        ("DetailsView" | "FormView", "CurrentMode") => return ok(Value::I4(mode_of(c))),
        ("FormView", "Row") => return ok(c.f("$$row")),
        ("DetailsView" | "FormView", "PageCount" | "DataItemCount") => return ok(Value::I4(c.gi("DataItemCountValue"))),
        ("DetailsView" | "FormView", "SelectedValue") => return ok(data_keys(c).first().map(|k| k.get("Value")).unwrap_or(Value::Null)),
        ("GridView" | "DataGrid", "PageCount") => return ok(Value::I4(c.gi("PageCountValue"))),
        ("GridView", "HeaderRow") => return ok(c.f("$$headerRow")),
        ("GridView", "FooterRow") => return ok(c.f("$$footerRow")),
        ("GridView", "SelectedRow") | ("DataGrid" | "DataList", "SelectedItem") => { let l = if sh == "DataList" { c.f("$$items").items() } else { rows() }; return ok(l.get(c.gi("SelectedIndex") as usize).cloned().unwrap_or(Value::Null)); }
        ("GridView" | "ListView", "SelectedDataKey") => return ok(data_keys(c).get(c.gi("SelectedIndex") as usize).cloned().unwrap_or(Value::Null)),
        ("GridView" | "ListView", "SelectedValue") => return ok(data_keys(c).get(c.gi("SelectedIndex") as usize).map(|k| k.get("Value")).unwrap_or(Value::Null)),
        ("DataGrid", "SelectedIndex") | ("DataList", "SelectedIndex") => return ok(c.get(name)),
        ("DataPager", "StartRowIndex" | "TotalRowCount" | "MaximumRows") => return ok(Value::I4(c.gi(name))),
        ("TableRow" | "GridViewRow" | "DetailsViewRow" | "FormViewRow" | "DataGridItem" | "TableHeaderRow" | "TableFooterRow" | "DetailsViewPagerRow", "Cells") | ("Table", "Rows") | ("HtmlTable", "Rows") | ("HtmlTableRow", "Cells") => return ok(props::collection(vm, c, name)),
        ("FileUpload", _) | ("HtmlInputFile", "PostedFile") => {
            let f = super::services::files(Some(&unique_id(c)));
            let first = f.first().cloned().unwrap_or(Value::Null);
            return match name {
                "HasFile" | "HasFiles" => ok(Value::Bool(!f.is_empty())),
                "PostedFile" => ok(first),
                "PostedFiles" => ok(Value::list(f)),
                "FileName" => ok(Value::Str(first.gs("FileName").rsplit(['\\', '/']).next().unwrap_or("").into())),
                "FileBytes" => ok(if first.is_null() { Value::array("System.Byte", vec![]) } else { first.f("$bytes") }),
                _ => None,
            };
        }
        _ => {}
    }
    None
}

pub fn set(vm: &mut Vm, c: &Value, sh: &str, name: &str, v: &Value) -> R<bool> {
    match (sh, name) {
        ("MultiView", "ActiveViewIndex") => { if c.f("$$active").is_null() { c.set(name, v.clone()); } else { activate(vm, c, v.as_i32())?; } }
        ("DataList", "SelectedIndex" | "EditItemIndex") | ("DataGrid", "SelectedIndex" | "EditItemIndex" | "CurrentPageIndex") => set_tracked(c, name, v.clone()),
        ("GridView" | "ListView", "EditIndex" | "PageIndex") => { set_tracked(c, name, v.clone()); if bound_by_id(c) && c.gb("DataBound") { rebind(c); } }
        ("DetailsView" | "FormView", "PageIndex") => { set_tracked(c, name, v.clone()); if bound_by_id(c) && c.gb("DataBound") { rebind(c); } }
        (_, "DataSource") => c.set(name, v.clone()),
        (_, "DataSourceID") if c.gb("DataBound") => { set_tracked(c, name, v.clone()); rebind(c); }
        _ => return Ok(false),
    }
    Ok(true)
}

// ---- MultiView ----

fn show_view(c: &Value) {
    let n = c.f("$$active").as_i32();
    for (i, v) in kids(c).iter().filter(|k| short(k) == "View").enumerate() { v.set("Visible", Value::Bool(i as i32 == n)); }
}

fn activate(vm: &mut Vm, c: &Value, n: i32) -> R<()> {
    let views: Vec<Value> = kids(c).into_iter().filter(|k| short(k) == "View").collect();
    let old = c.f("$$active").as_i32();
    if n >= views.len() as i32 { return throw("System.ArgumentOutOfRangeException", format!("ActiveViewIndex is being set to '{}'. It must be smaller than the current number of View controls '{}'.", n, views.len())); }
    if old == n { return Ok(()); }
    c.setf("$$active", Value::I4(n));
    show_view(c);
    if let Some(v) = views.get(old.max(0) as usize).filter(|_| old >= 0) { raise(vm, v, "Deactivate", event_args())?; }
    if n >= 0 { raise(vm, &views[n as usize], "Activate", event_args())?; }
    raise(vm, c, "ActiveViewChanged", event_args())
}

// ---- Commands ----

fn row_of(vm: &Vm, c: &Value, source: &Value) -> Value {
    let mut n = source.clone();
    let mut hit = Value::Null;
    while !n.is_null() && !n.same(c) {
        if matches!(short(&n).as_str(), "GridViewRow" | "DataGridItem" | "DataListItem" | "RepeaterItem" | "ListViewDataItem" | "ListViewItem" | "DetailsViewRow" | "FormViewRow" | "DataPagerFieldItem") { hit = n.clone(); }
        n = n.f("$$parent");
    }
    let _ = vm;
    hit
}

pub fn bubble_event(vm: &mut Vm, c: &Value, sh: &str, source: &Value, e: &Value) -> R<Option<bool>> {
    let cmd = e.gs("CommandName");
    let arg = e.get("CommandArgument");
    match sh {
        "MultiView" => {
            let cur = c.f("$$active").as_i32();
            match cmd.to_ascii_lowercase().as_str() {
                "nextview" => { let n = kids(c).iter().filter(|k| short(k) == "View").count() as i32; activate(vm, c, if cur + 1 < n { cur + 1 } else { -1 })?; }
                "prevview" => activate(vm, c, cur - 1)?,
                "switchviewbyid" => { let i = kids(c).iter().filter(|k| short(k) == "View").position(|k| k.gs("ID") == arg.to_display_string()); match i { Some(i) => activate(vm, c, i as i32)?, None => return throw("System.Web.HttpException", format!("CommandArgument '{}' is not the ID of a View.", arg.to_display_string())) } }
                "switchviewbyindex" => activate(vm, c, arg.to_display_string().parse().unwrap_or(-1))?,
                _ => return Ok(Some(false)),
            }
            Ok(Some(true))
        }
        "DataPager" => { let h = row_of(vm, c, source); pager_command(vm, c, &h, &cmd)?; Ok(Some(true)) }
        "Repeater" | "DataList" | "DataGrid" | "GridView" | "ListView" | "DetailsView" | "FormView" => {
            let item = row_of(vm, c, source);
            command(vm, c, sh, source, &cmd, arg, &item).map(Some)
        }
        _ => Ok(None),
    }
}

/// Changes raised before an action; returns false when a handler cancelled it.
fn ask(vm: &mut Vm, c: &Value, event: &str, e: &Value) -> R<bool> {
    let handled = tree::has_event(c, event);
    raise(vm, c, event, e.clone())?;
    if !handled && !bound_by_id(c) && !matches!(event, "SelectedIndexChanging" | "ItemCreated" | "PagePropertiesChanging") {
        return throw("System.Web.HttpException", format!("The {} '{}' fired event {} which wasn't handled.", short(c), c.gs("ID"), event));
    }
    Ok(!e.gb("Cancel"))
}

fn values_of_row(vm: &mut Vm, c: &Value, row: &Value) -> R<Value> {
    let out = dictionary();
    let mut cells = Vec::new();
    tree::walk(row, &mut |k| if !k.f("$$field").is_null() && !k.f("$$isHeader").as_bool() { cells.push(k.clone()) });
    for cell in cells {
        let f = cell.f("$$field");
        let k = kids(&cell).into_iter().next().unwrap_or(Value::Null);
        match (short(&f).as_str(), short(&k).as_str()) {
            ("BoundField", "TextBox") => { let t = k.gs("Text"); let v = if t.is_empty() && f.gb("ConvertEmptyStringToNull") { Value::Null } else { Value::str(t) }; out.map(|m| m.set(f.get("DataField"), v)); }
            ("CheckBoxField", "CheckBox") if k.gb("Enabled") => { out.map(|m| m.set(f.get("DataField"), k.get("Checked"))); }
            ("TemplateField", _) => extract_values(vm, &cell, &out)?,
            _ => {}
        }
    }
    if matches!(short(c).as_str(), "FormView" | "ListView") { extract_values(vm, row, &out)?; }
    Ok(out)
}

fn command(vm: &mut Vm, c: &Value, sh: &str, src: &Value, cmd: &str, arg: Value, item: &Value) -> R<bool> {
    let old = matches!(sh, "DataGrid" | "DataList" | "Repeater");
    let (event, ty) = match sh { "GridView" => ("RowCommand", "GridViewCommandEventArgs"), "DetailsView" => ("ItemCommand", "DetailsViewCommandEventArgs"), "FormView" => ("ItemCommand", "FormViewCommandEventArgs"), "ListView" => ("ItemCommand", "ListViewCommandEventArgs"), "DataGrid" => ("ItemCommand", "DataGridCommandEventArgs"), "DataList" => ("ItemCommand", "DataListCommandEventArgs"), _ => ("ItemCommand", "RepeaterCommandEventArgs") };
    let e = args(&wc(ty), &[("CommandName", Value::str(cmd)), ("CommandArgument", arg.clone()), ("CommandSource", src.clone()), ("Item", item.clone())]);
    raise(vm, c, event, e.clone())?;
    if e.gb("Handled") { return Ok(true); }
    let text = arg.to_display_string();
    let row_index = if sh != "ListView" && matches!(cmd.to_ascii_lowercase().as_str(), "page" | "sort") { -1 } else if item.is_null() { text.parse::<i32>().unwrap_or(-1) } else { item.f("$$display").as_i32() };
    let lower = cmd.to_ascii_lowercase();
    if old {
        let own = match (sh, lower.as_str()) {
            ("DataList" | "DataGrid", "select") => { set_tracked(c, "SelectedIndex", Value::I4(row_index)); raise(vm, c, "SelectedIndexChanged", event_args())?; return Ok(true); }
            (_, "edit") => "EditCommand", (_, "update") => "UpdateCommand", (_, "cancel") => "CancelCommand", (_, "delete") => "DeleteCommand",
            ("DataGrid", "page") => {
                let cur = c.gi("CurrentPageIndex");
                let to = match text.as_str() { "Next" => cur + 1, "Prev" => cur - 1, n => n.parse::<i32>().unwrap_or(1) - 1 };
                raise(vm, c, "PageIndexChanged", args(&wc("DataGridPageChangedEventArgs"), &[("NewPageIndex", Value::I4(to)), ("CommandSource", src.clone())]))?;
                return Ok(true);
            }
            ("DataGrid", "sort") => { raise(vm, c, "SortCommand", args(&wc("DataGridSortCommandEventArgs"), &[("SortExpression", arg), ("CommandSource", src.clone())]))?; return Ok(true); }
            _ => return Ok(true),
        };
        if sh != "Repeater" { raise(vm, c, own, e)?; }
        return Ok(true);
    }
    let record = matches!(sh, "DetailsView" | "FormView");
    let kind = |n: &str| wc(&format!("{}{}EventArgs", match sh { "GridView" => "GridView", "ListView" => "ListView", "DetailsView" => "DetailsView", _ => "FormView" }, n));
    let evname = |n: &str| if sh == "GridView" { format!("Row{}", n) } else { format!("Item{}", n) };
    let row = |c: &Value| if record { c.clone() } else { c.f("$$rows").items().get(row_index as usize).cloned().unwrap_or(Value::Null) };
    let keys = |c: &Value| data_keys(c).get(if record { 0 } else { row_index as usize }).map(|k| k.get("Values")).unwrap_or_else(dictionary);
    match lower.as_str() {
        "select" if !record => {
            let e = args(&kind("Select"), &[("NewSelectedIndex", Value::I4(row_index))]);
            if !ask(vm, c, "SelectedIndexChanging", &e)? { return Ok(true); }
            set_tracked(c, "SelectedIndex", Value::I4(e.gi("NewSelectedIndex")));
            raise(vm, c, "SelectedIndexChanged", event_args())?;
            if sh == "ListView" { rebind(c); }
        }
        "edit" => {
            if record { change_mode(vm, c, EDIT, false)?; } else {
                let e = args(&kind("Edit"), &[("NewEditIndex", Value::I4(row_index))]);
                if !ask(vm, c, &evname("Editing"), &e)? { return Ok(true); }
                if bound_by_id(c) { set_tracked(c, "EditIndex", Value::I4(e.gi("NewEditIndex"))); }
                rebind_if(c);
            }
        }
        "new" if record => change_mode(vm, c, INSERT, false)?,
        "cancel" => {
            if record { let d = c.gi("DefaultMode"); change_mode(vm, c, d, true)?; } else {
                let e = args(&if sh == "ListView" { wc("ListViewCancelEventArgs") } else { wc("GridViewCancelEditEventArgs") }, &[("RowIndex", Value::I4(row_index)), ("ItemIndex", Value::I4(row_index))]);
                if !ask(vm, c, if sh == "ListView" { "ItemCanceling" } else { "RowCancelingEdit" }, &e)? { return Ok(true); }
                if bound_by_id(c) { set_tracked(c, "EditIndex", Value::I4(-1)); }
                rebind_if(c);
            }
        }
        "update" => {
            if vm.web.validated && !vm.web.validators.iter().all(|v| v.gb("IsValid")) { return Ok(true); }
            let (k, r) = (keys(c), row(c));
            let new = values_of_row(vm, c, &r)?;
            let before = c.get("EditValues");
            let before = if before.is_null() { dictionary() } else { before };
            let e = args(&kind("Update"), &[("RowIndex", Value::I4(row_index)), ("ItemIndex", Value::I4(row_index)), ("Keys", k.clone()), ("NewValues", new.clone()), ("OldValues", before.clone())]);
            if !ask(vm, c, &evname("Updating"), &e)? { return Ok(true); }
            if !bound_by_id(c) { return Ok(true); }
            let ds = source(vm, c)?;
            let (n, err) = split(vm, |vm| sources::change(vm, &ds, "Update", &k, &new, &before))?;
            let e = args(&kind("Updated"), &[("AffectedRows", Value::I4(n)), ("Keys", k), ("NewValues", new), ("OldValues", before), ("Exception", err.clone())]);
            raise(vm, c, &evname("Updated"), e.clone())?;
            rethrow(vm, &err, &e)?;
            if !e.gb("KeepInEditMode") { if record { let d = c.gi("DefaultMode"); change_mode(vm, c, d, false)?; } else { set_tracked(c, "EditIndex", Value::I4(-1)); } }
            rebind(c);
        }
        "insert" => {
            if vm.web.validated && !vm.web.validators.iter().all(|v| v.gb("IsValid")) { return Ok(true); }
            let r = if sh == "ListView" && !item.is_null() { item.clone() } else { row(c) };
            let new = values_of_row(vm, c, &r)?;
            let e = args(&kind("Insert"), &[("Values", new.clone()), ("CommandArgument", arg), ("Item", r)]);
            if !ask(vm, c, "ItemInserting", &e)? { return Ok(true); }
            if !bound_by_id(c) { return Ok(true); }
            let ds = source(vm, c)?;
            let (n, err) = split(vm, |vm| sources::change(vm, &ds, "Insert", &dictionary(), &new, &dictionary()))?;
            let e = args(&kind("Inserted"), &[("AffectedRows", Value::I4(n)), ("Values", new), ("Exception", err.clone())]);
            raise(vm, c, "ItemInserted", e.clone())?;
            rethrow(vm, &err, &e)?;
            if record && !e.gb("KeepInInsertMode") { let d = c.gi("DefaultMode"); change_mode(vm, c, d, false)?; }
            rebind(c);
        }
        "delete" => {
            let k = keys(c);
            let r = row(c);
            let vals = values_of_row(vm, c, &r)?;
            let e = args(&kind("Delete"), &[("RowIndex", Value::I4(row_index)), ("ItemIndex", Value::I4(row_index)), ("Keys", k.clone()), ("Values", vals.clone())]);
            if !ask(vm, c, &evname("Deleting"), &e)? { return Ok(true); }
            if !bound_by_id(c) { return Ok(true); }
            let ds = source(vm, c)?;
            let (n, err) = split(vm, |vm| sources::change(vm, &ds, "Delete", &k, &vals, &vals))?;
            let e = args(&kind("Deleted"), &[("AffectedRows", Value::I4(n)), ("Keys", k), ("Values", vals), ("Exception", err.clone())]);
            raise(vm, c, &evname("Deleted"), e.clone())?;
            rethrow(vm, &err, &e)?;
            if !record { set_tracked(c, "EditIndex", Value::I4(-1)); }
            rebind(c);
        }
        "sort" if !record => {
            let same = c.gs("SortExpression") == text;
            let dir = if same && c.gi("SortDirection") == 0 { 1 } else { 0 };
            let e = args(&kind("Sort"), &[("SortExpression", Value::str(text)), ("SortDirection", Value::I4(dir))]);
            if !ask(vm, c, "Sorting", &e)? { return Ok(true); }
            if bound_by_id(c) {
                set_tracked(c, "SortExpression", e.get("SortExpression"));
                set_tracked(c, "SortDirection", Value::I4(e.gi("SortDirection")));
                if sh == "ListView" { set_tracked(c, "StartRowIndexValue", Value::I4(0)); }
                if sh == "GridView" { set_tracked(c, "PageIndex", Value::I4(0)); set_tracked(c, "EditIndex", Value::I4(-1)); }
                rebind(c);
            }
            raise(vm, c, "Sorted", event_args())?;
        }
        "page" => {
            let cur = c.gi("PageIndex");
            let count = if record { c.gi("DataItemCountValue") } else { c.gi("PageCountValue") };
            let to = match text.as_str() { "Next" => cur + 1, "Prev" => cur - 1, "First" => 0, "Last" => count - 1, n => n.parse::<i32>().unwrap_or(1) - 1 };
            let e = args(&wc(match sh { "GridView" => "GridViewPageEventArgs", "DetailsView" => "DetailsViewPageEventArgs", _ => "FormViewPageEventArgs" }), &[("NewPageIndex", Value::I4(to))]);
            if !ask(vm, c, "PageIndexChanging", &e)? { return Ok(true); }
            if bound_by_id(c) {
                set_tracked(c, "PageIndex", Value::I4(e.gi("NewPageIndex")));
                if sh == "GridView" { set_tracked(c, "EditIndex", Value::I4(-1)); }
                rebind(c);
            }
            raise(vm, c, "PageIndexChanged", event_args())?;
        }
        _ => {}
    }
    Ok(true)
}

fn rebind_if(c: &Value) {
    if bound_by_id(c) { rebind(c); }
}

/// Runs a data change and turns a managed exception into the `Exception` property of the event arguments.
fn split(vm: &mut Vm, f: impl FnOnce(&mut Vm) -> R<i32>) -> R<(i32, Value)> {
    match f(vm) {
        Ok(n) => Ok((n, Value::Null)),
        Err(e) if e.starts_with(crate::vm::EX) => Ok((0, vm.exception_value(&e))),
        Err(e) => Err(e),
    }
}

fn rethrow(vm: &mut Vm, err: &Value, e: &Value) -> R<()> {
    if !err.is_null() && !e.gb("ExceptionHandled") { return Err(vm.raise(err.clone())); }
    Ok(())
}

fn change_mode(vm: &mut Vm, c: &Value, mode: i32, cancel: bool) -> R<()> {
    let e = args(&wc(&format!("{}ModeEventArgs", short(c))), &[("NewMode", Value::I4(mode)), ("CancelingEdit", Value::Bool(cancel))]);
    if !ask(vm, c, "ModeChanging", &e)? { return Ok(()); }
    if bound_by_id(c) { set_tracked(c, "ModeValue", Value::I4(e.gi("NewMode"))); rebind(c); }
    raise(vm, c, "ModeChanged", event_args())
}

// ---- Rendering ----

fn merge(vm: &mut Vm, c: &Value, style: &str, to: &Value) {
    let s = c.f(&format!("${}", style));
    if !s.is_null() { render::copy_style(vm, &s, to, true); }
}

pub fn render(vm: &mut Vm, c: &Value, sh: &str, w: &Value) -> R<bool> {
    match sh {
        "Repeater" | "ListView" => render::children(vm, c, w)?,
        "DataPager" => { attr(w, "id", client_id(c)); open(w, "span"); render::children(vm, c, w)?; close(w); }
        "GridView" | "DataGrid" | "DetailsView" | "FormView" => {
            let Some(table) = kids(c).into_iter().next() else { if sh != "FormView" && sh != "DataGrid" { raw(w, "<div>\r\n\r\n</div>"); } return Ok(true); };
            let rows = kids(&table);
            let wrap = matches!(sh, "GridView" | "DetailsView");
            if sh == "FormView" && !c.gb("RenderOuterTable") { for r in &rows { for cell in kids(r) { render::children(vm, &cell, w)?; } } return Ok(true); }
            for r in &rows { prepare_row(vm, c, sh, r); }
            if rows.is_empty() { if wrap { raw(w, "<div>\r\n\r\n</div>"); } return Ok(true); }
            if wrap { raw(w, "<div>\r\n"); }
            hook(vm, c, "AddAttributesToRender", vec![w.clone()])?;
            open(w, "table");
            render::caption(c, w);
            for r in &rows { render::control(vm, r, w)?; }
            close(w);
            if wrap { raw(w, "\r\n</div>"); }
        }
        "DataList" => data_list(vm, c, w)?,
        "Table" if c.f("$$plain").as_bool() => { open(w, "table"); render::children(vm, c, w)?; close(w); }
        "LinkButton" | "Button" | "ImageButton" if !c.f("$$container").is_null() => {
            let g = c.f("$$container");
            let r = script::post_ref(vm, &unique_id(&g), &format!("{}${}", c.gs("CommandName"), c.gs("CommandArgument")));
            add_style(w, c);
            // Table text color does not reach links, so the framework copies it: three levels up, six for a pager.
            let mut p = c.f("$$parent");
            for _ in 0..if c.gs("CommandName") == "Page" { 6 } else { 3 } {
                if p.is_null() { break; }
                let from = if short(&p) == "Table" && p.f("$$parent").same(&g) { g.clone() } else { p.clone() };
                let col = if from.has("ForeColor") { from.gs("ForeColor") } else { String::new() };
                if !col.is_empty() { if !c.has("ForeColor") { sty(w, "color", col); } break; }
                p = p.f("$$parent");
            }
            if sh == "LinkButton" { attr(w, "href", format!("javascript:{}", r)); open(w, "a"); raw(w, &c.gs("Text")); close(w); }
            else if sh == "Button" { attr(w, "type", "button"); attr(w, "value", c.gs("Text")); attr(w, "onclick", format!("javascript:{}", r)); open(w, "input"); close(w); }
            else { attr(w, "type", "image"); let u = super::services::control_url(vm, c, &c.gs("ImageUrl")); attr(w, "src", u); attr(w, "alt", c.gs("AlternateText")); attr(w, "onclick", format!("javascript:{};return false;", r)); open(w, "input"); close(w); }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn prepare_row(vm: &mut Vm, c: &Value, sh: &str, r: &Value) {
    let old = sh == "DataGrid";
    let kind = r.gi(if old { "ItemType" } else { "RowType" });
    let n = r.f("$$display").as_i32();
    // The style that was set last wins, so the most specific style is merged first.
    let mut styles: Vec<&str> = Vec::new();
    match (old, kind) {
        (_, 0) => styles.push("HeaderStyle"),
        (_, 1) => styles.push("FooterStyle"),
        (false, 4) | (true, 7) => styles.push("PagerStyle"),
        (false, 5) => styles.push("EmptyDataRowStyle"),
        (true, _) => { if n >= 0 { if n == c.gi("EditItemIndex") { styles.push("EditItemStyle"); } if n == c.gi("SelectedIndex") { styles.push("SelectedItemStyle"); } if n % 2 == 1 { styles.push("AlternatingItemStyle"); } styles.push("ItemStyle"); } }
        _ => {
            if sh == "GridView" { if n == c.gi("EditIndex") { styles.push("EditRowStyle"); } if n == c.gi("SelectedIndex") { styles.push("SelectedRowStyle"); } if n % 2 == 1 { styles.push("AlternatingRowStyle"); } styles.push("RowStyle"); }
            else { match r.gi("RowState") { 4 => styles.push("EditRowStyle"), 8 => { styles.push("InsertRowStyle"); styles.push("EditRowStyle"); } _ => {} } if r.gi("RowIndex") % 2 == 1 && r.has("RowIndex") { styles.push("AlternatingRowStyle"); } styles.push("RowStyle"); if sh == "DetailsView" && r.gi("RowState") == 0 && kids(r).len() == 1 { styles.insert(0, "CommandRowStyle"); } }
        }
    }
    for s in styles { merge(vm, c, s, r); }
    for cell in kids(r) {
        let f = cell.f("$$field");
        if f.is_null() { continue; }
        let cs = f.f("$ControlStyle");
        if !cs.is_null() && !cell.f("$$isHeader").as_bool() { for k in kids(&cell) { if k.is_a("System.Web.UI.WebControls.WebControl") { render::copy_style(vm, &cs, &k, true); } } }
        let s = if kind == 0 || cell.f("$$isHeader").as_bool() { "HeaderStyle" } else if kind == 1 { "FooterStyle" } else { "ItemStyle" };
        merge(vm, &f, s, &cell);
        if cell.f("$$isHeader").as_bool() { merge(vm, c, "FieldHeaderStyle", &cell); }
    }
}

fn data_list(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let flow = c.gi("RepeatLayout") == 1;
    let all = kids(c);
    let of = |k: i32| all.iter().find(|i| i.gi("ItemType") == k).cloned();
    let items: Vec<Value> = all.iter().filter(|i| (2..=5).contains(&i.gi("ItemType"))).cloned().collect();
    let seps: Vec<Value> = all.iter().filter(|i| i.gi("ItemType") == 6).cloned().collect();
    for i in &items {
        let n = i.gi("ItemIndex");
        if n == c.gi("EditItemIndex") { merge(vm, c, "EditItemStyle", i); }
        if n == c.gi("SelectedIndex") { merge(vm, c, "SelectedItemStyle", i); }
        if n % 2 == 1 { merge(vm, c, "AlternatingItemStyle", i); }
        merge(vm, c, "ItemStyle", i);
    }
    hook(vm, c, "AddAttributesToRender", vec![w.clone()])?;
    if flow { let id = client_id(c); let _ = render::text; with_clear(w); attr(w, "id", id); add_style(w, c); }
    open(w, if flow { "span" } else { "table" });
    let cols = c.gi("RepeatColumns");
    let horiz = c.gi("RepeatDirection") == 0;
    let n_cols = if cols > 0 { cols } else if horiz { items.len() as i32 } else { 1 };
    let edge = |vm: &mut Vm, i: Option<Value>, show: bool, style: &str| -> R<()> {
        let Some(i) = i.filter(|_| show) else { return Ok(()) };
        merge(vm, c, style, &i);
        if flow { add_style(w, &i); open(w, "span"); render::children(vm, &i, w)?; close(w); if !horiz || cols > 0 { raw(w, "<br />"); } return Ok(()); }
        open(w, "tr");
        if n_cols > 1 { attr(w, "colspan", n_cols.to_string()); }
        add_style(w, &i);
        open(w, "td");
        render::children(vm, &i, w)?;
        close(w);
        close(w);
        Ok(())
    };
    edge(vm, of(0), c.gb("ShowHeader"), "HeaderStyle")?;
    repeat(vm, w, items.len(), cols, horiz, flow as i32, &mut |vm, i| {
        if flow { add_style(w, &items[i]); open(w, "span"); }
        render::children(vm, &items[i], w)?;
        if flow { close(w); }
        if let Some(s) = seps.get(i).filter(|_| i + 1 < items.len()) { render::children(vm, s, w)?; }
        Ok(())
    }, &mut |i| add_style(w, &items[i]))?;
    edge(vm, of(1), c.gb("ShowFooter"), "FooterStyle")?;
    close(w);
    Ok(())
}

fn with_clear(w: &Value) {
    if let Value::Obj(o) = w { if let crate::value::ObjData::Writer(d) = &mut *o.lock().unwrap() { d.attrs.clear(); d.styles.clear(); } }
}
