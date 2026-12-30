//! Data source controls: Object, Sql, Xml and SiteMap, with their parameters.
use std::sync::Arc;

use super::props::{collection, set_value};
use super::tree::{self, args, find_near, raise, short, R};
use super::{nav, services};
use crate::bcl;
use crate::obj;
use crate::value::{ObjData, OrdMap, Value};
use crate::vm::{throw, Vm};

pub fn dictionary() -> Value {
    Value::obj(ObjData::Map(Box::new(OrdMap { ignore_case: true, untyped: true, ..Default::default() })))
}

pub struct Select {
    pub sort: String,
    pub start: i32,
    pub max: i32,
}

pub struct Rows {
    pub items: Vec<Value>,
    /// Total number of rows, when the source paged the result itself.
    pub total: Option<i32>,
    /// Column names and types, when the source is a table.
    pub columns: Vec<(String, String)>,
}

fn type_code(n: i32) -> Option<&'static str> {
    Some(match n {
        3 => "System.Boolean",
        4 => "System.Char",
        7 | 9 => "System.Int32",
        11 => "System.Int64",
        13 | 14 => "System.Double",
        15 => "System.Decimal",
        16 => "System.DateTime",
        18 => "System.String",
        _ => return None,
    })
}

/// Parameter.GetValue
fn parameter(vm: &mut Vm, ds: &Value, p: &Value) -> R<Value> {
    let text = |t: Option<String>| t.map(Value::str).unwrap_or(Value::Null);
    let mut v = match short(p).as_str() {
        "ControlParameter" => {
            let id = p.gs("ControlID");
            let c = find_near(vm, ds, &id)?;
            if c.is_null() {
                return throw("System.InvalidOperationException", format!("Could not find control '{}' in ControlParameter '{}'.", id, p.gs("Name")));
            }
            let prop = p.gs("PropertyName");
            let prop = if prop.is_empty() { match short(&c).as_str() { "TextBox" | "Label" => "Text", "CheckBox" => "Checked", "Calendar" => "SelectedDate", _ => "SelectedValue" }.to_string() } else { prop };
            vm.data_eval(&c, &prop, None)?
        }
        "QueryStringParameter" => text(obj::nv_get(&vm.web.query, &p.gs("QueryStringField"))),
        "FormParameter" => text(obj::nv_get(&vm.web.form, &p.gs("FormField"))),
        "CookieParameter" => text(rusthttp::Request::cookie(&p.gs("CookieName"))),
        "SessionParameter" => { let s = services::intrinsic(vm, "Session")?; s.map(|m| m.get(&p.get("SessionField"))).flatten().unwrap_or(Value::Null) }
        "ProfileParameter" => return super::unimplemented("System.Web.UI.WebControls.ProfileParameter", "Evaluate"),
        _ => Value::Null,
    };
    if p.gb("ConvertEmptyStringToNull") && v.is_str() && v.to_display_string().is_empty() {
        v = Value::Null;
    }
    if v.is_null() && !p.gs("DefaultValue").is_empty() {
        v = p.get("DefaultValue");
    }
    match type_code(p.gi("Type")) {
        Some(t) if !v.is_null() => vm.convert(&v, t),
        _ => Ok(v),
    }
}

pub fn parameters(vm: &mut Vm, ds: &Value, name: &str) -> R<Vec<(String, Value)>> {
    let mut out = Vec::new();
    for p in ds.f(&format!("${}", name)).items() {
        let v = parameter(vm, ds, &p)?;
        out.push((p.gs("Name"), v));
    }
    Ok(out)
}

/// The parameter types that markup declared, used to convert posted text.
fn declared(ds: &Value, name: &str, key: &str) -> Option<&'static str> {
    ds.f(&format!("${}", name)).items().iter().find(|p| p.gs("Name").eq_ignore_ascii_case(key)).and_then(|p| type_code(p.gi("Type")))
}

// ---- ObjectDataSource ----

fn status(ret: Value, affected: i32) -> Value {
    args("System.Web.UI.WebControls.ObjectDataSourceStatusEventArgs", &[("ReturnValue", ret), ("AffectedRows", Value::I4(affected)), ("OutputParameters", dictionary())])
}

/// Calls a method whose parameter names match the given values.
fn call_named(vm: &mut Vm, ds: &Value, target: &Value, method: &str, given: &[(String, Value)]) -> R<Value> {
    let raw_ty = ds.gs("TypeName");
    let (ty, asm_hint) = raw_ty.split_once(',').map(|(t, a)| (t.trim(), a.trim())).unwrap_or((raw_ty.trim(), ""));
    if !asm_hint.is_empty() {
        let _ = vm.ensure_assembly(asm_hint);
    }
    let found = vm.type_to_asm.get(ty).copied().and_then(|asm_id| {
        let asm = &vm.assemblies[asm_id];
        let ti = *asm.type_by_name.get(ty)?;
        let td = &asm.type_defs[ti];
        (td.method_list..td.method_end).map(|m| m - 1).find(|&m| {
            let md = &asm.method_defs[m];
            md.name == method && md.sig.param_count == given.len() && md.param_names.iter().all(|p| given.iter().any(|g| g.0.eq_ignore_ascii_case(p)))
        }).map(|m| (asm_id, m))
    });
    let Some((asm_id, m)) = found else {
        let names: Vec<&str> = given.iter().map(|g| g.0.as_str()).collect();
        return throw("System.InvalidOperationException", format!("ObjectDataSource '{}' could not find a non-generic method '{}' that has parameters: {}.", ds.gs("ID"), method, names.join(", ")));
    };
    let md = vm.assemblies[asm_id].method_defs[m].clone();
    let mut all = if md.sig.has_this { vec![target.clone()] } else { vec![] };
    for (p, t) in md.param_names.iter().zip(&md.sig.param_types) {
        let v = given.iter().find(|g| g.0.eq_ignore_ascii_case(p)).map(|g| g.1.clone()).unwrap_or(Value::Null);
        all.push(if v.is_null() && t == "System.String" { Value::Null } else if vm.is_instance(&v, t) { v } else { vm.convert(&v, t)? });
    }
    let r = vm.exec_method_def(asm_id, m, all)?.unwrap_or(Value::Null);
    Ok(vm.coerce(r, &md.sig.ret_type))
}

fn object(vm: &mut Vm, ds: &Value) -> R<Value> {
    let raw_ty = ds.gs("TypeName");
    let (ty, asm_hint) = raw_ty.split_once(',').map(|(t, a)| (t.trim(), a.trim())).unwrap_or((raw_ty.trim(), ""));
    if !asm_hint.is_empty() {
        let _ = vm.ensure_assembly(asm_hint);
    }
    if !vm.is_user_type(ty) {
        return throw("System.InvalidOperationException", format!("The type specified in the TypeName property of ObjectDataSource '{}' could not be found.", ds.gs("ID")));
    }
    let e = args("System.Web.UI.WebControls.ObjectDataSourceEventArgs", &[]);
    raise(vm, ds, "ObjectCreating", e.clone())?;
    let given = e.get("ObjectInstance");
    if given.is_null() { vm.new_object(ty, vec![]) } else { Ok(given) }
}

fn object_select(vm: &mut Vm, ds: &Value, s: &Select) -> R<Rows> {
    let target = object(vm, ds)?;
    let base = parameters(vm, ds, "SelectParameters")?;
    let mut given = base.clone();
    let paging = ds.gb("EnablePaging");
    if paging {
        given.push((ds.gs("StartRowIndexParameterName"), Value::I4(s.start)));
        given.push((ds.gs("MaximumRowsParameterName"), Value::I4(s.max)));
    }
    let sort = ds.gs("SortParameterName");
    if !sort.is_empty() {
        given.push((sort, Value::str(s.sort.as_str())));
    }
    let input = dictionary();
    for (k, v) in &given { input.map(|m| m.set(Value::str(k.as_str()), v.clone())); }
    let e = args("System.Web.UI.WebControls.ObjectDataSourceSelectingEventArgs", &[("InputParameters", input.clone())]);
    raise(vm, ds, "Selecting", e.clone())?;
    if e.gb("Cancel") {
        return Ok(Rows { items: vec![], total: None, columns: vec![] });
    }
    let given: Vec<(String, Value)> = input.map(|m| m.pairs()).unwrap_or_default().into_iter().map(|(k, v)| (k.to_display_string(), v)).collect();
    let r = call_named(vm, ds, &target, &ds.gs("SelectMethod"), &given)?;
    raise(vm, ds, "Selected", status(r.clone(), -1))?;
    let total = if paging && !ds.gs("SelectCountMethod").is_empty() { Some(call_named(vm, ds, &target, &ds.gs("SelectCountMethod"), &base)?.as_i32()) } else { None };
    let columns = bcl::columns_of(&r);
    let single = r.is_managed() && bcl::table_rows(&r).is_none() && r.f_opt("$items").is_none();
    let items = if single { vec![r] } else { vm.iterate(&r)? };
    Ok(Rows { items, total, columns })
}

// ---- SqlDataSource (SQLite) ----

fn sql_open(vm: &mut Vm, ds: &Value) -> R<rusqlite::Connection> {
    let provider = ds.gs("ProviderName");
    if provider != "System.Data.SQLite" {
        return super::unimplemented("System.Web.UI.WebControls.SqlDataSource", &format!("provider {}", if provider.is_empty() { "System.Data.SqlClient" } else { &provider }));
    }
    let cs = ds.gs("ConnectionString");
    let file = cs.split(';').filter_map(|p| p.split_once('=')).find(|p| p.0.trim().eq_ignore_ascii_case("data source")).map(|p| p.1.trim().to_string()).unwrap_or_default();
    let _ = vm;
    rusqlite::Connection::open(&file).map_err(|e| format!("{}System.Data.SQLite.SQLiteException|{}", crate::vm::EX, e))
}

fn sql_value(v: &Value) -> rusqlite::types::Value {
    use rusqlite::types::Value as S;
    match v {
        Value::Null => S::Null,
        Value::Bool(_) | Value::I4(_) | Value::I8(_) | Value::Enum(..) => S::Integer(v.as_i64()),
        Value::R8(f) => S::Real(*f),
        Value::Dec(d) => S::Real(d.to_f64()),
        v => match v.ticks() { Some(t) => S::Text(crate::format::date(t, "yyyy-MM-dd HH:mm:ss")), None => S::Text(v.to_display_string()) },
    }
}

fn sql_error<T>(e: rusqlite::Error) -> R<T> {
    throw("System.Data.SQLite.SQLiteException", e.to_string())
}

fn bind(st: &mut rusqlite::Statement, given: &[(String, Value)]) -> R<()> {
    for i in 1..=st.parameter_count() {
        let name = st.parameter_name(i).unwrap_or("").trim_start_matches(['@', ':', '$']).to_string();
        let v = given.iter().find(|g| g.0.trim_start_matches('@').eq_ignore_ascii_case(&name)).map(|g| sql_value(&g.1)).unwrap_or(rusqlite::types::Value::Null);
        st.raw_bind_parameter(i, v).or_else(sql_error)?;
    }
    Ok(())
}

fn sql_select(vm: &mut Vm, ds: &Value, s: &Select) -> R<Rows> {
    let given = parameters(vm, ds, "SelectParameters")?;
    let none = Rows { items: vec![], total: None, columns: vec![] };
    if ds.gb("CancelSelectOnNullParameter") && given.iter().any(|g| g.1.is_null()) {
        return Ok(none);
    }
    let e = args("System.Web.UI.WebControls.SqlDataSourceSelectingEventArgs", &[]);
    raise(vm, ds, "Selecting", e.clone())?;
    if e.gb("Cancel") {
        return Ok(none);
    }
    let table = {
        let db = sql_open(vm, ds)?;
        let mut st = db.prepare(&ds.gs("SelectCommand")).or_else(sql_error)?;
        bind(&mut st, &given)?;
        let columns: Vec<(String, String)> = st
            .columns()
            .iter()
            .map(|c| {
                let t = match c.decl_type().map(|t| t.to_ascii_uppercase()).as_deref() {
                    Some("INTEGER" | "BIGINT") => "System.Int64",
                    Some("INT") => "System.Int32",
                    Some("REAL" | "DOUBLE" | "FLOAT") => "System.Double",
                    Some("BOOLEAN") => "System.Boolean",
                    _ => "System.String",
                };
                (c.name().to_string(), t.to_string())
            })
            .collect();
        let n = columns.len();
        let t = bcl::new_table("", columns);
        let mut rows = st.raw_query();
        while let Some(r) = rows.next().or_else(sql_error)? {
            let mut vals = Vec::new();
            for i in 0..n {
                vals.push(match r.get_ref(i).or_else(sql_error)? {
                    rusqlite::types::ValueRef::Null => Value::Null,
                    rusqlite::types::ValueRef::Integer(v) => Value::I8(v),
                    rusqlite::types::ValueRef::Real(v) => Value::R8(v),
                    rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => Value::str(String::from_utf8_lossy(b).into_owned()),
                });
            }
            bcl::add_row(&t, vals);
        }
        t
    };
    raise(vm, ds, "Selected", args("System.Web.UI.WebControls.SqlDataSourceStatusEventArgs", &[("AffectedRows", Value::I4(table.f("$rows").items().len() as i32))]))?;
    let columns = bcl::columns_of(&table);
    let view = args("System.Data.DataView", &[("Table", table), ("Sort", Value::str(s.sort.as_str()))]);
    bcl::refresh_view(&view);
    Ok(Rows { items: bcl::table_rows(&view).unwrap_or_default(), total: None, columns })
}

// ---- Select ----

fn compare_by(vm: &mut Vm, items: Vec<Value>, order: &str) -> R<Vec<Value>> {
    let mut items = items;
    // The last key sorts first, because every pass is stable.
    let keys: Vec<(String, bool)> = order.split(',').map(|k| k.trim()).filter(|k| !k.is_empty()).map(|k| { let (n, d) = k.split_once(char::is_whitespace).unwrap_or((k, "")); (n.to_string(), d.trim().to_ascii_lowercase().starts_with("desc")) }).collect();
    for (name, desc) in keys.into_iter().rev() {
        let mut keyed = Vec::new();
        for i in items { let k = vm.data_eval(&i, &name, None)?; keyed.push((k, i)); }
        keyed.sort_by(|a, b| if desc { b.0.compare(&a.0) } else { a.0.compare(&b.0) });
        items = keyed.into_iter().map(|k| k.1).collect();
    }
    Ok(items)
}

/// LinqDataSource over a property of the context type, with Where, OrderBy and any QueryExtender.
fn linq_select(vm: &mut Vm, ds: &Value, s: &Select) -> R<Rows> {
    let (ty, table) = (ds.gs("ContextTypeName"), ds.gs("TableName"));
    if !ds.gs("Select").is_empty() || !ds.gs("GroupBy").is_empty() { return super::unimplemented("System.Web.UI.WebControls.LinqDataSource", "Select/GroupBy projection"); }
    let getter = format!("get_{}", table);
    let Some((asm_id, m)) = vm.find_method(&ty, &getter) else { return throw("System.InvalidOperationException", format!("Could not find a property or field called '{}' on the data context type '{}' of LinqDataSource '{}'.", table, ty, ds.gs("ID"))) };
    let target = if vm.assemblies[asm_id].method_defs[m].flags & 0x10 != 0 { vec![] } else { vec![vm.new_object(&ty, vec![])?] };
    let source = vm.exec_method_def(asm_id, m, target)?.unwrap_or(Value::Null);
    let mut items = vm.iterate(&source)?;
    let filter = ds.gs("Where");
    if !filter.is_empty() {
        let given = parameters(vm, ds, "WhereParameters")?;
        let e = super::expr::parse_expr(&filter.replace('@', "__p_"))?;
        let vars: Vec<(String, Value)> = given.into_iter().map(|(k, v)| (format!("__p_{}", k), v)).collect();
        let mut kept = Vec::new();
        for i in items {
            let mut scope = super::expr::Scope { this: i.clone(), container: Value::Null, vars: vars.clone(), ..Default::default() };
            if vm.eval(&e, &mut scope)?.as_bool() { kept.push(i); }
        }
        items = kept;
    }
    let mut extenders = Vec::new();
    let id = ds.gs("ID");
    tree::walk(&vm.web.page.clone(), &mut |c| if short(c) == "QueryExtender" && c.gs("TargetControlID") == id { extenders.push(c.clone()) });
    let mut order = ds.gs("OrderBy");
    for q in extenders {
        for x in q.f("$Expressions").items() {
            let mut vals = Vec::new();
            for p in x.f("$Parameters").items() { vals.push((p.gs("Name"), parameter(vm, &q, &p)?)); }
            match short(&x).as_str() {
                "SearchExpression" => {
                    // Case matters unless ComparisonType is assigned, because the query uses String.Contains.
                    let ic = x.has("ComparisonType") && x.gi("ComparisonType") % 2 == 1;
                    let fold = |t: String| if ic { t.to_lowercase() } else { t };
                    let Some(text) = vals.first().map(|v| fold(v.1.to_display_string())).filter(|t| !t.is_empty()) else { continue };
                    let mut kept = Vec::new();
                    for i in items {
                        let mut hit = false;
                        for f in x.gs("DataFields").split(',') { let t = fold(vm.data_eval(&i, f.trim(), None)?.to_display_string()); hit |= match x.gi("SearchType") { 0 => t.contains(&text), 1 => t.starts_with(&text), _ => t.ends_with(&text) }; }
                        if hit { kept.push(i); }
                    }
                    items = kept;
                }
                "RangeExpression" => {
                    let (lo, hi) = (vals.first().map(|v| v.1.clone()).unwrap_or(Value::Null), vals.get(1).map(|v| v.1.clone()).unwrap_or(Value::Null));
                    let (a, b) = (x.gi("MinType"), x.gi("MaxType"));
                    let mut kept = Vec::new();
                    for i in items {
                        let v = vm.data_eval(&i, &x.gs("DataField"), None)?;
                        let above = match a { 0 => true, 1 => v.compare(&lo).is_gt(), _ => v.compare(&lo).is_ge() };
                        let below = match b { 0 => true, 1 => v.compare(&hi).is_lt(), _ => v.compare(&hi).is_le() };
                        if above && below { kept.push(i); }
                    }
                    items = kept;
                }
                "PropertyExpression" => {
                    let mut kept = Vec::new();
                    for i in items {
                        let mut hit = true;
                        for (n, v) in &vals { if !v.is_null() { let x = vm.data_eval(&i, n, None)?; hit &= x.equals(v); } }
                        if hit { kept.push(i); }
                    }
                    items = kept;
                }
                "OrderByExpression" => { order = format!("{}{}", x.gs("DataField"), if x.gi("Direction") == 1 { " desc" } else { "" }); for t in x.f("$ThenByExpressions").items() { order.push_str(&format!(", {}{}", t.gs("DataField"), if t.gi("Direction") == 1 { " desc" } else { "" })); } }
                other => return super::unimplemented(&format!("System.Web.UI.WebControls.Expressions.{}", other), "GetQueryable"),
            }
        }
    }
    items = compare_by(vm, items, if s.sort.is_empty() { &order } else { &s.sort })?;
    let total = items.len() as i32;
    if s.max > 0 { items = items.into_iter().skip(s.start.max(0) as usize).take(s.max as usize).collect(); }
    Ok(Rows { items, total: Some(total), columns: vec![] })
}

pub fn xml_nodes(vm: &mut Vm, ds: &Value) -> R<Vec<Arc<crate::xml::Xml>>> {
    let text = if ds.gs("DataFile").is_empty() { ds.gs("Data") } else {
        let f = services::map_path(vm, &ds.gs("DataFile"));
        std::fs::read_to_string(&f).map_err(|e| format!("{}System.IO.FileNotFoundException|{}: {}", crate::vm::EX, f, e))?
    };
    let doc = crate::xml::parse(&text)?;
    let path = ds.gs("XPath");
    if path.is_empty() {
        return Ok(vec![doc]);
    }
    // The path starts above the document element.
    Ok(Arc::new(crate::xml::Xml { name: "#document".into(), children: vec![doc], ..Default::default() }).select(&path))
}

fn parameter_text(vm: &mut Vm, ds: &Value) -> R<String> {
    let mut v = parameters(vm, ds, if short(ds) == "LinqDataSource" { "WhereParameters" } else { "SelectParameters" })?;
    let id = ds.gs("ID");
    let mut more = Vec::new();
    tree::walk(&vm.web.page.clone(), &mut |c| if short(c) == "QueryExtender" && c.gs("TargetControlID") == id { more.push(c.clone()) });
    for q in more { for x in q.f("$Expressions").items() { for p in x.f("$Parameters").items() { v.push((p.gs("Name"), parameter(vm, &q, &p)?)); } } }
    Ok(v.iter().map(|(k, v)| format!("{}={}", k, super::state::to_json(v))).collect::<Vec<_>>().join("&"))
}

pub fn select(vm: &mut Vm, ds: &Value, s: &Select) -> R<Rows> {
    if ds.has("LastParameters") {
        let now = parameter_text(vm, ds)?;
        if ds.gs("LastParameters") != now {
            tree::set_tracked(ds, "LastParameters", Value::str(now));
            ds.setf("$$paramsChanged", Value::Bool(true));
        }
    }
    match short(ds).as_str() {
        "ObjectDataSource" => object_select(vm, ds, s),
        "SqlDataSource" => sql_select(vm, ds, s),
        "LinqDataSource" => linq_select(vm, ds, s),
        "XmlDataSource" => {
            let nodes = xml_nodes(vm, ds)?;
            let columns = nodes.first().map(|n| n.attrs.iter().map(|a| (a.0.clone(), "System.String".to_string())).collect()).unwrap_or_default();
            Ok(Rows { items: nodes.into_iter().map(bcl::xml_value).collect(), total: None, columns })
        }
        "SiteMapDataSource" => Ok(Rows { items: nav::source_nodes(vm, ds)?, total: None, columns: vec![] }),
        other => super::unimplemented(&format!("System.Web.UI.WebControls.{}", other), "Select"),
    }
}

/// Reads a DataSource value that code assigned.
pub fn plain(vm: &mut Vm, v: &Value) -> R<Rows> {
    if v.is_null() {
        return Ok(Rows { items: vec![], total: None, columns: vec![] });
    }
    if v.is_a("System.Web.UI.IDataSource") {
        return select(vm, v, &Select { sort: String::new(), start: 0, max: 0 });
    }
    let v = if v.ftype() == "System.Data.DataSet" { v.f("$tables").items().into_iter().next().unwrap_or(Value::Null) } else { v.clone() };
    Ok(Rows { columns: bcl::columns_of(&v), items: vm.iterate(&v)?, total: None })
}

// ---- Insert, Update, Delete ----

/// Runs a change. `keys` and `values` are dictionaries. Returns the number of affected rows.
pub fn change(vm: &mut Vm, ds: &Value, op: &str, keys: &Value, values: &Value, old: &Value) -> R<i32> {
    let pairs = |d: &Value| -> Vec<(String, Value)> { d.map(|m| m.pairs()).unwrap_or_default().into_iter().map(|(k, v)| (k.to_display_string(), v)).collect() };
    let plist = format!("{}Parameters", op);
    let (before, after) = match op { "Insert" => ("Inserting", "Inserted"), "Update" => ("Updating", "Updated"), _ => ("Deleting", "Deleted") };
    let mut given: Vec<(String, Value)> = parameters(vm, ds, &plist)?;
    let mut put = |k: String, v: Value| match given.iter_mut().find(|g| g.0.eq_ignore_ascii_case(&k)) { Some(g) => { if !v.is_null() { g.1 = v; } } None => given.push((k, v)) };
    if op != "Delete" { for (k, v) in pairs(values) { put(k, v); } }
    for (k, v) in pairs(keys) { put(k, v); }
    for g in given.iter_mut() {
        if let (Some(t), true) = (declared(ds, &plist, &g.0), g.1.is_str()) { g.1 = vm.convert(&g.1, t)?; }
    }
    let _ = old;
    match short(ds).as_str() {
        "SqlDataSource" => {
            let e = args("System.Web.UI.WebControls.SqlDataSourceCommandEventArgs", &[]);
            raise(vm, ds, before, e.clone())?;
            if e.gb("Cancel") { return Ok(0); }
            let sql = ds.gs(&format!("{}Command", op));
            if sql.is_empty() { return throw("System.NotSupportedException", format!("{} is not supported by data source '{}' unless {}Command is specified.", ["Inserting", "Updating", "Deleting"][match op { "Insert" => 0, "Update" => 1, _ => 2 }], ds.gs("ID"), op)); }
            let n = {
                let db = sql_open(vm, ds)?;
                let mut st = db.prepare(&sql).or_else(sql_error)?;
                bind(&mut st, &given)?;
                st.raw_execute().or_else(sql_error)? as i32
            };
            raise(vm, ds, after, args("System.Web.UI.WebControls.SqlDataSourceStatusEventArgs", &[("AffectedRows", Value::I4(n))]))?;
            changed(vm, ds);
            Ok(n)
        }
        "ObjectDataSource" => {
            let target = object(vm, ds)?;
            let item_type = ds.gs("DataObjectTypeName");
            let input = dictionary();
            let call: Vec<(String, Value)> = if item_type.is_empty() { given } else {
                let item = vm.new_object(&item_type, vec![])?;
                for (k, v) in &given { set_value(vm, &item, k, v.clone())?; }
                // The method has one parameter of the item type, whatever its name.
                let raw_ty = ds.gs("TypeName");
                let ty_only = raw_ty.split(',').next().unwrap_or("").trim();
                let m = vm.find_method(ty_only, &ds.gs(&format!("{}Method", op)));
                let name = m.and_then(|(a, m)| vm.assemblies[a].method_defs[m].param_names.first().cloned()).unwrap_or_default();
                vec![(name.to_string(), item)]
            };
            for (k, v) in &call { input.map(|m| m.set(Value::str(k.as_str()), v.clone())); }
            let e = args("System.Web.UI.WebControls.ObjectDataSourceMethodEventArgs", &[("InputParameters", input)]);
            raise(vm, ds, before, e.clone())?;
            if e.gb("Cancel") { return Ok(0); }
            let method = ds.gs(&format!("{}Method", op));
            if method.is_empty() { return throw("System.NotSupportedException", format!("{} is not supported by ObjectDataSource '{}' unless the {}Method is specified.", op, ds.gs("ID"), op)); }
            let r = call_named(vm, ds, &target, &method, &call)?;
            raise(vm, ds, after, status(r, -1))?;
            changed(vm, ds);
            Ok(-1)
        }
        other => super::unimplemented(&format!("System.Web.UI.WebControls.{}", other), op),
    }
}

/// Tells every control bound to a data source that its data is out of date.
pub fn changed(vm: &mut Vm, ds: &Value) {
    let id = ds.gs("ID");
    tree::walk(&vm.web.page.clone(), &mut |c| if c.has("DataSourceID") && c.gs("DataSourceID") == id { c.setf("$$rebind", Value::Bool(true)); });
}

/// Page.LoadComplete: data sources compare their parameter values with the previous request.
pub fn update_parameters(vm: &mut Vm, page: &Value) -> R<()> {
    let mut list = Vec::new();
    tree::walk(page, &mut |c| if matches!(short(c).as_str(), "SqlDataSource" | "ObjectDataSource" | "LinqDataSource") { list.push(c.clone()) });
    for ds in list {
        let now = parameter_text(vm, &ds)?;
        if now.is_empty() { continue; }
        if ds.has("LastParameters") && ds.gs("LastParameters") != now { changed(vm, &ds); }
        tree::set_tracked(&ds, "LastParameters", Value::str(now));
    }
    Ok(())
}

pub fn method(vm: &mut Vm, c: &Value, sh: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    if !matches!(sh, "LinqDataSource" | "SqlDataSource" | "ObjectDataSource" | "XmlDataSource" | "SiteMapDataSource") { return None; }
    let d = dictionary();
    Some(match name {
        "Insert" | "Update" | "Delete" => change(vm, c, name, &d, &d, &d).map(Value::I4),
        "Select" => select(vm, c, &Select { sort: String::new(), start: 0, max: 0 }).map(|r| Value::list(r.items)),
        "DataBind" => { changed(vm, c); Ok(Value::Null) }
        "GetView" | "GetViewNames" => return None,
        _ => { let _ = (collection, a); return None; }
    })
}
