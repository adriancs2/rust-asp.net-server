//! HTML output of the standard and HTML server controls, and the HtmlTextWriter behind it.
use std::sync::Arc;

use super::expr::{Scope, E, S};
use super::props::{self, css_name, item_text, list_items};
use super::script::{self, post_link, post_options};
use super::services::{control_url, map_path};
use super::tree::{self, args, client_id, find_near, hook, kids, raise, short, unique_id, wc, R};
use super::types;
use crate::format::{self, TICKS_PER_DAY};
use crate::value::{ObjData, Value, WriterData};
use crate::vm::Vm;

/// A piece of markup between code blocks.
pub enum Segment {
    Child(usize),
    Expr(Arc<E>, bool),
}

// ---- Writer ----

pub fn new_writer() -> Value {
    Value::obj(ObjData::Writer(Box::new(WriterData::default())))
}

pub fn with<T>(w: &Value, f: impl FnOnce(&mut WriterData) -> T) -> Option<T> {
    if let Value::Obj(o) = w {
        if let ObjData::Writer(d) = &mut *o.lock().unwrap() {
            let r = f(d);
            if let Some(ObjData::StringBuilder(b)) = d.sink.clone().as_ref().map(|s| s.lock().unwrap()).as_deref_mut() { b.push_str(&std::mem::take(&mut d.buf)); }
            return Some(r);
        }
    }
    None
}

pub fn text(w: &Value) -> String {
    with(w, |d| match &d.sink { Some(s) => Value::Obj(s.clone()).to_display_string(), None => d.buf.clone() }).unwrap_or_default()
}

pub fn raw(w: &Value, s: &str) {
    with(w, |d| d.buf.push_str(s));
}

pub fn attr(w: &Value, n: &str, v: impl AsRef<str>) {
    with(w, |d| {
        let v = v.as_ref().to_string();
        match d.attrs.iter_mut().find(|a| a.0 == n) { Some(a) => a.1 = v, None => d.attrs.push((n.into(), v)) }
    });
}

pub fn sty(w: &Value, n: &str, v: impl AsRef<str>) {
    with(w, |d| {
        let v = v.as_ref().to_string();
        match d.styles.iter_mut().find(|a| a.0 == n) { Some(a) => a.1 = v, None => d.styles.push((n.into(), v)) }
    });
}

pub fn open(w: &Value, tag: &str) {
    with(w, |d| {
        d.buf.push('<');
        d.buf.push_str(tag);
        let styles: String = std::mem::take(&mut d.styles).iter().map(|(k, v)| format!("{}:{};", k, v)).collect();
        for (k, v) in std::mem::take(&mut d.attrs) {
            if k != "style" || styles.is_empty() { d.buf.push_str(&format!(" {}=\"{}\"", k, ea(&v))); }
        }
        if !styles.is_empty() { d.buf.push_str(&format!(" style=\"{}\"", ea(&styles))); }
        if matches!(tag, "input" | "img" | "br" | "hr" | "meta" | "link" | "area" | "source" | "track" | "col" | "base") {
            d.buf.push_str(" />");
            d.stack.push(String::new());
        } else {
            d.buf.push('>');
            d.stack.push(tag.into());
        }
    });
}

pub fn close(w: &Value) {
    with(w, |d| if let Some(t) = d.stack.pop().filter(|t| !t.is_empty()) { d.buf.push_str(&format!("</{}>", t)); });
}

pub fn eh(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '&' => o.push_str("&amp;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            '\u{a0}'..='\u{ff}' => o.push_str(&format!("&#{};", c as u32)),
            c => o.push(c),
        }
    }
    o
}

pub fn ea(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('\'', "&#39;").replace('<', "&lt;")
}

fn enum_or_text(v: &Value, ty: &str) -> String {
    match v {
        Value::Str(s) => s.clone().to_string(),
        v => types::enum_name(ty, v.as_i64()).unwrap_or("").to_lowercase(),
    }
}

pub fn writer_method(vm: &mut Vm, name: &str, a: &[Value]) -> Option<R<Value>> {
    let w = a.first().cloned().unwrap_or(Value::Null);
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    const TAG: &str = "System.Web.UI.HtmlTextWriterTag";
    const ATTR: &str = "System.Web.UI.HtmlTextWriterAttribute";
    match name {
        ".ctor" => return Some(Ok(match a.get(1) { Some(x @ Value::Obj(o)) if matches!(&*o.lock().unwrap(), ObjData::Writer(_)) => x.clone(), Some(Value::Obj(o)) if matches!(&*o.lock().unwrap(), ObjData::StringBuilder(_)) => Value::obj(ObjData::Writer(Box::new(WriterData { sink: Some(o.clone()), ..Default::default() }))), _ => new_writer() })),
        "Write" | "WriteLine" => {
            let t = if a.len() == 4 && matches!(&a[1], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { .. })) {
                crate::bcl::text_part(&a[1], a[2].as_i32() as usize, a[3].as_i32() as usize)
            } else if a.len() == 2 && matches!(&a[1], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { elem_type, .. } if elem_type == "System.Char")) {
                crate::bcl::text_part(&a[1], 0, usize::MAX / 2)
            } else if a.len() > 2 {
                let rest = if a.len() == 3 && !a[2].is_managed() && matches!(&a[2], Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { .. })) { a[2].items() } else { a[2..].to_vec() };
                match vm.string_format(&s(1), &rest) { Ok(t) => t, Err(e) => return Some(Err(e)) }
            } else if a.len() == 2 && !a[1].is_null() {
                match vm.to_s(&a[1]) { Ok(t) => t, Err(e) => return Some(Err(e)) }
            } else { String::new() };
            raw(&w, &t);
            if name == "WriteLine" { raw(&w, "\r\n"); }
        }
        "WriteEncodedText" => raw(&w, &eh(&s(1))),
        "WriteBreak" => raw(&w, "<br />"),
        "WriteBeginTag" => raw(&w, &format!("<{}", s(1))),
        "WriteFullBeginTag" => raw(&w, &format!("<{}>", s(1))),
        "WriteEndTag" => raw(&w, &format!("</{}>", s(1))),
        "WriteAttribute" => raw(&w, &format!(" {}=\"{}\"", s(1), if a.get(3).map(|v| v.as_bool()).unwrap_or(false) { ea(&s(2)) } else { s(2) })),
        "WriteStyleAttribute" => raw(&w, &format!("{}:{};", s(1), s(2))),
        "AddAttribute" => attr(&w, &enum_or_text(&a[1], ATTR), s(2)),
        "AddStyleAttribute" => { let n = match &a[1] { Value::Str(t) => t.clone(), v => css_name(v.as_i32()).into() }; sty(&w, &n, s(2)) }
        "RenderBeginTag" => open(&w, &enum_or_text(&a[1], TAG)),
        "RenderEndTag" => close(&w),
        "ToString" | "get_InnerWriter" => return Some(Ok(if name == "ToString" { Value::str(text(&w)) } else { w })),
        "GetStringBuilder" => return Some(Ok(with(&w, |d| d.sink.clone()).flatten().map(Value::Obj).unwrap_or(w))),
        "Flush" | "Close" | "Dispose" | "set_Indent" | "set_NewLine" => {}
        "get_Indent" => return Some(Ok(Value::I4(0))),
        "get_NewLine" => return Some(Ok(Value::str("\r\n"))),
        _ => return None,
    }
    Some(Ok(Value::Null))
}

// ---- Generic rendering ----

pub fn control(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    if types::prop(&c.ftype(), "Visible").is_some() && !c.gb("Visible") {
        return Ok(());
    }
    hook(vm, c, "Render", vec![w.clone()]).map(|_| ())
}

pub fn children(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let Some(code) = c.f("$$code").as_native::<(Vec<S>, Vec<Segment>)>() else {
        for k in kids(c) { control(vm, &k, w)?; }
        return Ok(());
    };
    let list = kids(c);
    let mut scope = Scope { this: c.f("$$tc"), container: c.f("$$nc"), vars: vec![], ..Default::default() };
    let mut emit = |vm: &mut Vm, i: usize, s: &mut Scope| -> R<()> {
        match &code.1[i] {
            Segment::Child(k) => if let Some(k) = list.get(*k) { control(vm, k, w)?; },
            Segment::Expr(e, enc) => { let v = vm.eval(e, s)?; let ty = vm.type_name(&v); let html = *enc && (ty == "System.Web.HtmlString" || vm.is_type(&ty, "System.Web.IHtmlString")); let v = if html { vm.call_method(&v, "ToHtmlString", vec![])? } else { v }; let t = if v.is_null() { String::new() } else { vm.to_s(&v)? }; raw(w, &if *enc && !html { eh(&t) } else { t }); }
        }
        Ok(())
    };
    for st in &code.0 {
        // Variables declared at the top level stay in scope for later blocks.
        if vm.exec(st, &mut scope, &mut emit)? == super::expr::Flow::Return { break; }
    }
    Ok(())
}

pub fn tag_of(c: &Value) -> String {
    if c.has("TagName") { return c.gs("TagName"); }
    if c.has("TagKey") { return enum_or_text(&c.get("TagKey"), "System.Web.UI.HtmlTextWriterTag"); }
    match short(c).as_str() {
        "Label" if !c.gs("AssociatedControlID").is_empty() => "label".into(),
        "TextBox" if c.gi("TextMode") == 1 => "textarea".into(),
        "BulletedList" => if matches!(c.gi("BulletStyle"), 1..=5) { "ol".into() } else { "ul".into() },
        _ => { let t = c.gs("TagName"); if t.is_empty() { let n = types::enum_name("System.Web.UI.HtmlTextWriterTag", c.get("TagKey").as_i64()).unwrap_or("Span").to_lowercase(); if n == "unknown" { "span".into() } else { n } } else { t } }
    }
}

/// The tag of a control whose class may override TagKey or TagName.
fn real_tag(vm: &mut Vm, c: &Value) -> R<String> {
    let ty = vm.type_name(c);
    if vm.is_user_type(&ty) {
        if vm.resolve_virtual(&ty, "get_TagKey", 0, None).is_some() {
            let k = vm.call_method(c, "get_TagKey", vec![])?.as_i64();
            if k != 0 { return Ok(types::enum_name("System.Web.UI.HtmlTextWriterTag", k).unwrap_or("Span").to_lowercase()); }
        }
        if vm.resolve_virtual(&ty, "get_TagName", 0, None).is_some() { return Ok(vm.call_method(c, "get_TagName", vec![])?.to_display_string()); }
    }
    Ok(tag_of(c))
}

const BORDER: [&str; 10] = ["", "none", "dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset"];

/// The CSS properties of a style object (or of a control, whose style properties are stored on itself).
pub fn css(s: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // Only assigned values count: BaseValidator's red default belongs to the legacy rendering mode.
    let own = |p: &str| if s.has(p) { s.gs(p) } else { String::new() };
    let mut add = |k: &str, v: String| if !v.is_empty() { out.push((k.into(), v)) };
    for (p, k) in [("ForeColor", "color"), ("BackColor", "background-color"), ("BorderColor", "border-color")] { add(k, own(p)); }
    let bs = s.gi("BorderStyle");
    add("border-width", own("BorderWidth"));
    if bs > 0 { add("border-style", BORDER[bs as usize].into()); } else if !own("BorderWidth").is_empty() && own("BorderWidth") != "0px" { add("border-style", "solid".into()); }
    let f = s.f("$Font");
    if !f.is_null() {
        add("font-family", f.get("Names").items().iter().map(|n| n.to_display_string()).collect::<Vec<_>>().join(","));
        add("font-size", match f.gs("Size").as_str() { "Smaller" => "smaller".into(), "Larger" => "larger".into(), "XXSmall" => "xx-small".into(), "XSmall" => "x-small".into(), "XLarge" => "x-large".into(), "XXLarge" => "xx-large".into(), o => o.to_lowercase() });
        if f.gb("Bold") { add("font-weight", "bold".into()); }
        if f.gb("Italic") { add("font-style", "italic".into()); }
        let d: Vec<&str> = [("Underline", "underline"), ("Overline", "overline"), ("Strikeout", "line-through")].iter().filter(|x| f.gb(x.0)).map(|x| x.1).collect();
        add("text-decoration", d.join(" "));
    }
    add("height", own("Height"));
    add("width", own("Width"));
    out
}

const HALIGN: [&str; 5] = ["", "left", "center", "right", "justify"];
const VALIGN: [&str; 4] = ["", "top", "middle", "bottom"];

/// Adds a style to the pending tag. Later styles win, as Style.MergeWith arranges.
pub fn add_style(w: &Value, s: &Value) {
    if s.is_null() { return; }
    let c = s.gs("CssClass");
    if !c.is_empty() { attr(w, "class", c); }
    for (k, v) in css(s) { sty(w, &k, v); }
    let h = s.gi("HorizontalAlign");
    if s.has("HorizontalAlign") && h > 0 { attr(w, "align", HALIGN[h as usize]); }
    let v = s.gi("VerticalAlign");
    if s.has("VerticalAlign") && v > 0 { attr(w, "valign", VALIGN[v as usize]); }
    if s.has("Wrap") && !s.gb("Wrap") && (s.is_a("System.Web.UI.WebControls.TableItemStyle") || s.is_a("System.Web.UI.WebControls.TableCell")) { sty(w, "white-space", "nowrap"); }
}

pub fn copy_style(vm: &mut Vm, from: &Value, to: &Value, merge: bool) {
    for p in ["CssClass", "ForeColor", "BackColor", "BorderColor", "BorderWidth", "BorderStyle", "Height", "Width", "HorizontalAlign", "VerticalAlign", "Wrap"] {
        if from.has(p) && !(merge && to.has(p)) { tree::set_tracked(to, p, from.get(p)); }
    }
    let f = from.f("$Font");
    if !f.is_null() {
        let t = props::collection(vm, to, "Font");
        for p in ["Names", "Size", "Bold", "Italic", "Underline", "Overline", "Strikeout"] { if f.has(p) && !(merge && t.has(p)) { t.set(p, f.get(p)); } }
    }
}

fn supports_disabled(c: &Value) -> bool {
    matches!(tag_of(c).as_str(), "input" | "select" | "textarea" | "button")
}

/// Inline elements with a border or a size become inline blocks.
fn inline_block(c: &Value, w: &Value) {
    if c.gi("BorderStyle") > 0 || ["BorderWidth", "Height", "Width"].iter().any(|p| c.has(p) && !c.gs(p).is_empty()) { sty(w, "display", "inline-block"); }
}

fn disabled_class(c: &Value, w: &Value) {
    let k = c.gs("CssClass");
    attr(w, "class", if k.is_empty() { "aspNetDisabled".into() } else { format!("aspNetDisabled {}", k) });
}

fn expandos(c: &Value, w: &Value, skip: &[&str]) {
    for (k, v) in c.f("$Attributes").map(|m| m.pairs()).unwrap_or_default() {
        let k = k.to_display_string();
        if !skip.contains(&k.as_str()) { attr(w, &k, v.to_display_string()); }
    }
    for (k, v) in c.f("$Style").map(|m| m.pairs()).unwrap_or_default() { sty(w, &k.to_display_string(), v.to_display_string()); }
}

/// WebControl.AddAttributesToRender
fn base_attributes(c: &Value, w: &Value) {
    if !c.gs("ID").is_empty() { attr(w, "id", client_id(c)); }
    if !c.gs("AccessKey").is_empty() { attr(w, "accesskey", c.gs("AccessKey")); }
    if c.gi("TabIndex") != 0 { attr(w, "tabindex", c.gs("TabIndex")); }
    if !c.gs("ToolTip").is_empty() { attr(w, "title", c.gs("ToolTip")); }
    add_style(w, c);
    if !tree::enabled(c) {
        if supports_disabled(c) { attr(w, "disabled", "disabled"); }
        disabled_class(c, w);
    }
    expandos(c, w, &[]);
}

pub fn attributes(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let sh = short(c);
    let uid = unique_id(c);
    let on = tree::enabled(c);
    let group = c.gs("ValidationGroup");
    match sh.as_str() {
        "Label" => { inline_block(c, w); let t = c.gs("AssociatedControlID"); if !t.is_empty() { let f = find_near(vm, c, &t)?; if f.is_null() { return crate::vm::throw("System.Web.HttpException", format!("Unable to find control with id '{}' that is associated with the Label '{}'.", t, c.gs("ID"))); } attr(w, "for", client_id(&f)); } }
        "TextBox" => {
            attr(w, "name", &uid);
            let mode = c.gi("TextMode");
            if mode == 1 {
                attr(w, "rows", if c.gi("Rows") > 0 { c.gs("Rows") } else { "2".into() });
                attr(w, "cols", if c.gi("Columns") > 0 { c.gs("Columns") } else { "20".into() });
                if !c.gb("Wrap") { attr(w, "wrap", "off"); }
            } else {
                attr(w, "type", match types::enum_name(&wc("TextBoxMode"), mode as i64).unwrap_or("") { "SingleLine" => "text".into(), "DateTimeLocal" => "datetime-local".to_string(), n => n.to_lowercase() });
                if c.gi("MaxLength") > 0 { attr(w, "maxlength", c.gs("MaxLength")); }
                if c.gi("Columns") > 0 { attr(w, "size", c.gs("Columns")); }
                if mode != 2 && !c.gs("Text").is_empty() { attr(w, "value", c.gs("Text")); }
            }
            if c.gb("ReadOnly") { attr(w, "readonly", "readonly"); }
            if c.gb("AutoPostBack") { attr(w, "onchange", script::auto_post(vm, c)); if mode != 1 { attr(w, "onkeypress", "if (WebForm_TextBoxKeyHandler(event) == false) return false;"); vm.web.scripts.web_forms = true; } }
        }
        "Button" => {
            let submit = c.gb("UseSubmitBehavior");
            attr(w, "type", if submit { "submit" } else { "button" });
            attr(w, "name", &uid);
            attr(w, "value", c.gs("Text"));
            let mut click = c.gs("OnClientClick");
            if !click.is_empty() && !click.trim_end().ends_with(';') { click.push(';'); }
            let opt = post_options(vm, c, "", !submit)?;
            if let Some(o) = opt { click = if click.is_empty() { format!("javascript:{}", o) } else { format!("{}{}", click, o) }; } else if !submit { click.push_str(&format!("javascript:{}", script::post_ref(vm, &uid, ""))); }
            if !click.is_empty() && on { attr(w, "onclick", click); }
        }
        "LinkButton" => {
            inline_block(c, w);
            if !c.gs("OnClientClick").is_empty() { attr(w, "onclick", c.gs("OnClientClick")); }
            if on { let h = match post_options(vm, c, "", true)? { Some(o) => format!("javascript:{}", o), None => post_link(vm, &uid, "") }; attr(w, "href", h); }
        }
        "HyperLink" => {
            inline_block(c, w);
            if on && !c.gs("NavigateUrl").is_empty() { attr(w, "href", control_url(vm, c, &c.gs("NavigateUrl"))); }
            if !c.gs("Target").is_empty() { attr(w, "target", c.gs("Target")); }
        }
        "Image" | "ImageButton" | "ImageMap" => {
            if sh == "ImageButton" {
                attr(w, "type", "image");
                attr(w, "name", &uid);
                let mut click = c.gs("OnClientClick");
                if let Some(o) = post_options(vm, c, "", false)? { click = format!("{}{}", if click.is_empty() { "javascript:" } else { &click }, o); }
                if !click.is_empty() { attr(w, "onclick", click); }
            }
            let src = c.gs("ImageUrl");
            if !src.is_empty() || sh != "ImageButton" { attr(w, "src", control_url(vm, c, &src)); }
            if !c.gs("DescriptionUrl").is_empty() { attr(w, "longdesc", control_url(vm, c, &c.gs("DescriptionUrl"))); }
            if !c.gs("AlternateText").is_empty() || c.gb("GenerateEmptyAlternateText") { attr(w, "alt", c.gs("AlternateText")); }
            let al = c.gi("ImageAlign");
            if al > 0 { attr(w, "align", types::enum_name(&wc("ImageAlign"), al as i64).unwrap_or("").to_lowercase()); }
            if sh == "ImageMap" && !c.f("$HotSpots").items().is_empty() { attr(w, "usemap", format!("#ImageMap{}", client_id(c))); }
        }
        "Panel" => {
            let d = c.gs("DefaultButton");
            if !d.is_empty() { let b = find_near(vm, c, &d)?; attr(w, "onkeypress", format!("javascript:return WebForm_FireDefaultButton(event, '{}')", client_id(&b))); }
            let h = c.gi("HorizontalAlign");
            let dir = c.gi("Direction");
            if dir > 0 { attr(w, "dir", ["", "ltr", "rtl"][dir as usize]); }
            let sb = c.gi("ScrollBars");
            base_attributes(c, w);
            with(w, |x| x.attrs.retain(|a| a.0 != "align"));
            if h > 0 { sty(w, "text-align", HALIGN[h as usize]); }
            match sb { 1 => sty(w, "overflow-x", "scroll"), 2 => sty(w, "overflow-y", "scroll"), 3 => sty(w, "overflow", "scroll"), 4 => sty(w, "overflow", "auto"), _ => {} }
            if !c.gb("Wrap") { sty(w, "white-space", "nowrap"); }
            return Ok(());
        }
        "DropDownList" | "ListBox" => {
            attr(w, "name", &uid);
            if sh == "ListBox" { attr(w, "size", c.gs("Rows")); if c.gi("SelectionMode") == 1 { attr(w, "multiple", "multiple"); } }
            if c.gb("AutoPostBack") { attr(w, "onchange", script::auto_post(vm, c)); }
        }
        "FileUpload" => { attr(w, "type", "file"); attr(w, "name", &uid); if c.gb("AllowMultiple") { attr(w, "multiple", "multiple"); } }
        "BulletedList" => {
            let b = c.gi("BulletStyle");
            if b > 0 { sty(w, "list-style-type", ["", "decimal", "lower-alpha", "upper-alpha", "lower-roman", "upper-roman", "disc", "circle", "square", ""][b as usize]); }
            if c.gi("FirstBulletNumber") != 1 && (1..=5).contains(&b) { attr(w, "start", c.gs("FirstBulletNumber")); }
        }
        "Table" | "GridView" | "DataGrid" | "DetailsView" | "FormView" | "DataList" | "Wizard" | "CreateUserWizard" => table_attributes(c, w),
        "TableCell" | "TableHeaderCell" | "DataControlFieldCell" | "DataControlFieldHeaderCell" => {
            for (p, a) in [("ColumnSpan", "colspan"), ("RowSpan", "rowspan")] { if c.gi(p) > 0 { attr(w, a, c.gs(p)); } }
            if sh.contains("Header") { let s = c.gi("Scope"); if s > 0 { attr(w, "scope", ["", "row", "column"][s as usize]); } if c.f("$$scope").is_str() { attr(w, "scope", c.f("$$scope").to_display_string()); } if !c.gs("AbbreviatedText").is_empty() { attr(w, "abbr", c.gs("AbbreviatedText")); } }
        }
        _ => {}
    }
    let _ = group;
    base_attributes(c, w);
    Ok(())
}

pub fn table_attributes(c: &Value, w: &Value) {
    let (cs, cp, g) = (c.gi("CellSpacing"), c.gi("CellPadding"), c.gi("GridLines"));
    if cs >= 0 { attr(w, "cellspacing", cs.to_string()); }
    if cp >= 0 { attr(w, "cellpadding", cp.to_string()); }
    if g > 0 { attr(w, "rules", ["", "rows", "cols", "all"][g as usize]); attr(w, "border", if c.gs("BorderWidth").is_empty() { "1".into() } else { c.gs("BorderWidth").trim_end_matches("px").to_string() }); }
    if cs == 0 { sty(w, "border-collapse", "collapse"); }
}

pub fn begin_tag(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    hook(vm, c, "AddAttributesToRender", vec![w.clone()])?;
    let tag = real_tag(vm, c)?;
    open(w, &tag);
    Ok(())
}

pub fn contents(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let sh = short(c);
    match sh.as_str() {
        "Label" | "LinkButton" | "TableCell" | "TableHeaderCell" | "DataControlFieldCell" | "DataControlFieldHeaderCell" => if kids(c).is_empty() { raw(w, &c.gs("Text")); } else { children(vm, c, w)?; },
        "HyperLink" => {
            if !c.gs("ImageUrl").is_empty() {
                attr(w, "src", control_url(vm, c, &c.gs("ImageUrl")));
                if !c.gs("ToolTip").is_empty() { attr(w, "title", c.gs("ToolTip")); }
                attr(w, "alt", c.gs("Text"));
                open(w, "img");
                close(w);
            } else if kids(c).is_empty() { raw(w, &c.gs("Text")); } else { children(vm, c, w)?; }
        }
        "TextBox" => if c.gi("TextMode") == 1 { raw(w, "\r\n"); raw(w, &eh(&c.gs("Text"))); },
        "DropDownList" | "ListBox" => options(vm, c, w),
        "Panel" => {
            let g = c.gs("GroupingText");
            if !g.is_empty() { raw(w, "<fieldset><legend>"); raw(w, &g); raw(w, "</legend>"); }
            children(vm, c, w)?;
            if !g.is_empty() { raw(w, "</fieldset>"); }
        }
        "BulletedList" => bullets(vm, c, w)?,
        _ => children(vm, c, w)?,
    }
    Ok(())
}

fn options(vm: &mut Vm, c: &Value, w: &Value) {
    let _ = vm;
    for i in list_items(c).iter().filter(|i| i.gb("Enabled")) {
        if i.gb("Selected") { attr(w, "selected", "selected"); }
        attr(w, "value", item_text(i, "Value"));
        expandos(i, w, &[]);
        open(w, "option");
        raw(w, &eh(&item_text(i, "Text")));
        close(w);
    }
}

fn bullets(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let uid = unique_id(c);
    for (n, i) in list_items(c).iter().enumerate().filter(|x| x.1.gb("Enabled")) {
        expandos(i, w, &[]);
        open(w, "li");
        let t = eh(&item_text(i, "Text"));
        match c.gi("DisplayMode") {
            0 => raw(w, &t),
            m => {
                if tree::enabled(c) { let h = if m == 1 { control_url(vm, c, &item_text(i, "Value")) } else { match post_options(vm, c, &n.to_string(), true)? { Some(o) => format!("javascript:{}", o), None => post_link(vm, &uid, &n.to_string()) } }; attr(w, "href", h); }
                if !c.gs("Target").is_empty() && m == 1 { attr(w, "target", c.gs("Target")); }
                open(w, "a");
                raw(w, &t);
                close(w);
            }
        }
        close(w);
    }
    Ok(())
}

pub fn pre_render(vm: &mut Vm, c: &Value, sh: &str) -> R<()> {
    match sh {
        "Panel" if !c.gs("DefaultButton").is_empty() => vm.web.scripts.web_forms_late = true,
        "HtmlTitle" => {}
        "FileUpload" | "HtmlInputFile" => { let f = vm.web.form_control.clone(); f.set("Enctype", Value::str("multipart/form-data")); }
        "AdRotator" => ad_prepare(vm, c)?,
        _ => {}
    }
    if c.is_a("System.Web.UI.WebControls.BaseDataBoundControl") || matches!(sh, "Repeater" | "DataList" | "DataGrid" | "ListView") {
        super::data::ensure_bound(vm, c)?;
    }
    super::nav::pre_render(vm, c, sh)?;
    super::login::pre_render(vm, c, sh)?;
    script::pre_render(vm, c, sh)
}

pub fn render(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let sh = short(c);
    if c.is_a("System.Web.UI.WebControls.BaseValidator") { return validator(vm, c, w); }
    if super::data::render(vm, c, &sh, w)? || super::nav::render(vm, c, &sh, w)? || super::login::render(vm, c, &sh, w)? || script::render(vm, c, &sh, w)? { return Ok(()); }
    match sh.as_str() {
        "LiteralControl" | "DataBoundLiteralControl" => raw(w, &c.gs("Text")),
        "Literal" | "Localize" => { if kids(c).is_empty() { let t = c.gs("Text"); raw(w, &if c.gi("Mode") == 2 { eh(&t) } else { t }); } else { children(vm, c, w)?; } }
        "MultiView" => { let i = c.f("$$active").as_i32(); if !c.f("$$active").is_null() && i >= 0 { if let Some(v) = kids(c).into_iter().filter(|k| short(k) == "View").nth(i as usize) { children(vm, &v, w)?; } } }
        "HiddenField" => { attr(w, "type", "hidden"); attr(w, "name", unique_id(c)); if !c.gs("ID").is_empty() { attr(w, "id", client_id(c)); } if !c.gs("Value").is_empty() { attr(w, "value", c.gs("Value")); } open(w, "input"); close(w); }
        "CheckBox" | "RadioButton" => checkbox(vm, c, w)?,
        "CheckBoxList" | "RadioButtonList" => choice_list(vm, c, &sh, w)?,
        "Table" => table(vm, c, w)?,
        "Calendar" => calendar(vm, c, w)?,
        "ImageMap" => image_map(vm, c, w)?,
        "AdRotator" => {
            let ad = c.f("$$ad");
            if !c.gs("ID").is_empty() { attr(w, "id", client_id(c)); }
            add_style(w, c);
            if !ad.gs("NavigateUrl").is_empty() { attr(w, "href", ad.gs("NavigateUrl")); }
            if !c.gs("Target").is_empty() { attr(w, "target", c.gs("Target")); }
            open(w, "a");
            attr(w, "src", ad.gs("ImageUrl"));
            if !ad.gs("AlternateText").is_empty() { attr(w, "alt", ad.gs("AlternateText")); }
            open(w, "img");
            close(w);
            close(w);
        }
        "Xml" => {
            let read = |vm: &mut Vm, p: &str| -> R<Arc<crate::xml::Xml>> { let f = map_path(vm, p); crate::xml::parse(&std::fs::read_to_string(&f).map_err(|e| format!("{}: {}", f, e))?) };
            let doc = if c.gs("DocumentSource").is_empty() { crate::xml::parse(&c.gs("DocumentContent"))? } else { read(vm, &c.gs("DocumentSource"))? };
            if c.gs("TransformSource").is_empty() { raw(w, &doc.value()); } else { let x = read(vm, &c.gs("TransformSource"))?; raw(w, &crate::xml::transform(&doc, &x)?); }
        }
        "Substitution" => {
            let owner = c.f("$$tc");
            let ty = vm.type_name(&owner);
            let m = c.gs("MethodName");
            let (asm_id, i) = vm.resolve_virtual(&ty, &m, 1, None).ok_or(format!("Substitution method '{}' was not found", m))?;
            let r = vm.exec_method_def(asm_id, i, vec![Value::obj(ObjData::HttpContextMarker)])?.unwrap_or(Value::Null);
            raw(w, &r.to_display_string());
        }
        s if s.starts_with("Html") && c.is_a("System.Web.UI.HtmlControls.HtmlControl") => html(vm, c, s, w)?,
        _ if c.is_a("System.Web.UI.WebControls.WebControl") => {
            hook(vm, c, "RenderBeginTag", vec![w.clone()])?;
            hook(vm, c, "RenderContents", vec![w.clone()])?;
            hook(vm, c, "RenderEndTag", vec![w.clone()])?;
        }
        _ => { hook(vm, c, "RenderChildren", vec![w.clone()])?; }
    }
    Ok(())
}

// ---- Check boxes and lists ----

pub fn group_name(c: &Value) -> String {
    let g = if short(c) == "RadioButton" { c.gs("GroupName") } else { c.gs("Name") };
    if g.is_empty() { return unique_id(c); }
    let u = unique_id(c);
    match u.rfind('$') { Some(i) => format!("{}${}", &u[..i], g), None => g }
}

pub fn radio_value(c: &Value) -> String {
    let v = c.f("$Attributes").map(|m| m.get(&Value::str("value"))).flatten();
    match v { Some(v) => v.to_display_string(), None if !c.gs("ID").is_empty() => c.gs("ID"), None => unique_id(c) }
}

struct Box_<'a> { id: String, kind: &'a str, name: String, value: Option<String>, checked: bool, disabled: bool, click: Option<String>, text: String, left: bool, extra: Vec<(String, String)>, access: String, tab: i32 }

fn input_box(w: &Value, b: Box_) {
    let label = |w: &Value| if !b.text.is_empty() { attr(w, "for", &b.id); open(w, "label"); raw(w, &b.text); close(w); };
    if b.left { label(w); }
    attr(w, "id", &b.id);
    attr(w, "type", b.kind);
    attr(w, "name", &b.name);
    if let Some(v) = &b.value { attr(w, "value", v); }
    if b.checked { attr(w, "checked", "checked"); }
    if b.disabled { attr(w, "disabled", "disabled"); }
    if let Some(c) = &b.click { attr(w, "onclick", c); }
    if !b.access.is_empty() { attr(w, "accesskey", &b.access); }
    if b.tab != 0 { attr(w, "tabindex", b.tab.to_string()); }
    for (k, v) in &b.extra { attr(w, k, v); }
    open(w, "input");
    close(w);
    if !b.left { label(w); }
}

fn checkbox(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let radio = short(c) == "RadioButton";
    let on = tree::enabled(c);
    add_style(w, c);
    if !on { disabled_class(c, w); }
    if !c.gs("ToolTip").is_empty() { attr(w, "title", c.gs("ToolTip")); }
    expandos(c, w, &["value", "onclick"]);
    let span = with(w, |d| !d.attrs.is_empty() || !d.styles.is_empty()).unwrap_or(false);
    if span { open(w, "span"); }
    let own = c.f("$Attributes").map(|m| m.get(&Value::str("onclick"))).flatten().map(|v| v.to_display_string());
    let click = if c.gb("AutoPostBack") { Some(format!("{}{}", own.unwrap_or_default(), script::auto_post(vm, c))) } else { own };
    let name = if radio { group_name(c) } else { unique_id(c) };
    input_box(w, Box_ { id: client_id(c), kind: if radio { "radio" } else { "checkbox" }, name, value: radio.then(|| radio_value(c)), checked: c.gb("Checked"), disabled: !on, click, text: c.gs("Text"), left: c.gi("TextAlign") == 1, extra: vec![], access: c.gs("AccessKey"), tab: c.gi("TabIndex") });
    if span { close(w); }
    Ok(())
}

/// RepeatInfo: arranges `n` items in a table, a flow or a list.
pub fn repeat(vm: &mut Vm, w: &Value, n: usize, columns: i32, horizontal: bool, layout: i32, item: &mut dyn FnMut(&mut Vm, usize) -> R<()>, cell: &mut dyn FnMut(usize)) -> R<()> {
    let n_cols = if columns > 0 { columns as usize } else if horizontal { n.max(1) } else { 1 };
    match layout {
        2 | 3 => { for i in 0..n { open(w, "li"); item(vm, i)?; close(w); } }
        1 => {
            let rows = n.div_ceil(n_cols);
            for r in 0..rows {
                for k in 0..n_cols { let i = if horizontal { r * n_cols + k } else { r + k * rows }; if i < n { item(vm, i)?; } }
                if r + 1 < rows { raw(w, "<br />"); }
            }
        }
        _ => {
            let rows = n.div_ceil(n_cols);
            for r in 0..rows {
                open(w, "tr");
                for k in 0..n_cols {
                    let i = if horizontal { r * n_cols + k } else { r + k * rows };
                    if i < n { cell(i); open(w, "td"); item(vm, i)?; } else { open(w, "td"); }
                    close(w);
                }
                close(w);
            }
        }
    }
    Ok(())
}

fn choice_list(vm: &mut Vm, c: &Value, sh: &str, w: &Value) -> R<()> {
    let items: Vec<Value> = list_items(c);
    if items.is_empty() { return Ok(()); }
    let layout = c.gi("RepeatLayout");
    let on = tree::enabled(c);
    if layout == 0 { for (p, a) in [("CellSpacing", "cellspacing"), ("CellPadding", "cellpadding")] { if c.gi(p) >= 0 { attr(w, a, c.gs(p)); } } }
    base_attributes(c, w);
    open(w, ["table", "span", "ul", "ol"][layout as usize]);
    let (id, uid) = (client_id(c), unique_id(c));
    let radio = sh == "RadioButtonList";
    let auto = c.gb("AutoPostBack");
    let left = c.gi("TextAlign") == 1;
    repeat(vm, w, items.len(), c.gi("RepeatColumns"), c.gi("RepeatDirection") == 0, layout, &mut |vm, i| {
        let it = &items[i];
        let live = on && it.gb("Enabled");
        if !live { attr(w, "class", "aspNetDisabled"); }
        expandos(it, w, &[]);
        let span = with(w, |d| !d.attrs.is_empty() || !d.styles.is_empty()).unwrap_or(false);
        if span { open(w, "span"); }
        let name = if radio { uid.clone() } else { format!("{}${}", uid, i) };
        let click = if auto { let r = script::post_ref(vm, &if radio { format!("{}${}", uid, i) } else { name.clone() }, ""); Some(script::delayed(&r)) } else { None };
        input_box(w, Box_ { id: format!("{}_{}", id, i), kind: if radio { "radio" } else { "checkbox" }, name, value: Some(item_text(it, "Value")), checked: it.gb("Selected"), disabled: !live, click, text: eh(&item_text(it, "Text")), left, extra: vec![], access: String::new(), tab: 0 });
        if span { close(w); }
        Ok(())
    }, &mut |_| {})?;
    close(w);
    Ok(())
}

// ---- Table ----

fn table(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    begin_tag(vm, c, w)?;
    caption(c, w);
    let mut section = 1;
    let rows = kids(c);
    let sections = rows.iter().any(|r| r.gi("TableSection") != 1);
    for r in &rows {
        let s = r.gi("TableSection");
        if sections && (s != section || section == 1 && r.same(&rows[0])) {
            if !r.same(&rows[0]) { close(w); }
            open(w, ["thead", "tbody", "tfoot"][s as usize]);
            section = s;
        }
        control(vm, r, w)?;
    }
    if sections && !rows.is_empty() { close(w); }
    close(w);
    Ok(())
}

pub fn caption(c: &Value, w: &Value) {
    if !c.gs("Caption").is_empty() {
        let a = c.gi("CaptionAlign");
        if a > 0 { attr(w, "align", ["", "top", "bottom", "left", "right"][a as usize]); }
        open(w, "caption");
        raw(w, &c.gs("Caption"));
        close(w);
    }
}

// ---- Validators ----

fn validator(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let on = tree::enabled(c);
    let up = c.gb("EnableClientScript");
    let show = on && !c.gb("IsValid");
    let d = c.gi("Display");
    let tags = up || d != 0 && show;
    if tags {
        if up { script::validator(vm, c)?; }
        attr(w, "id", client_id(c));
        base_attributes(c, w);
        if up { if d == 0 || !show && d == 2 { sty(w, "display", "none"); } else if !show { sty(w, "visibility", "hidden"); } }
        open(w, "span");
        if d != 0 { if kids(c).is_empty() { let t = c.gs("Text"); raw(w, &if t.trim().is_empty() { c.gs("ErrorMessage") } else { t }); } else { children(vm, c, w)?; } }
        close(w);
    } else if d == 1 {
        raw(w, "&nbsp;");
    }
    Ok(())
}

pub fn summary(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let g = c.gs("ValidationGroup");
    let errors: Vec<String> = if tree::enabled(c) { vm.web.validators.iter().filter(|v| v.gs("ValidationGroup") == g && !v.gb("IsValid") && !v.gs("ErrorMessage").is_empty()).map(|v| v.gs("ErrorMessage")).collect() } else { vec![] };
    let up = c.gb("EnableClientScript") && tree::enabled(c);
    let show = c.gb("ShowSummary") && !errors.is_empty();
    if up { script::validation_summary(vm, c); }
    if !up && !show { return Ok(()); }
    if up { attr(w, "id", client_id(c)); }
    base_attributes(c, w);
    if !show { sty(w, "display", "none"); }
    open(w, "div");
    if show {
        let h = c.gs("HeaderText");
        let (hs, start, pre, post, end) = match c.gi("DisplayMode") { 0 => ("<br />", "", "", "<br />", ""), 1 => ("", "<ul>", "<li>", "</li>", "</ul>"), _ => (" ", "", "", " ", "<br />") };
        if !h.is_empty() { raw(w, &h); raw(w, hs); }
        raw(w, start);
        for e in errors { raw(w, pre); raw(w, &e); raw(w, post); }
        raw(w, end);
    }
    close(w);
    Ok(())
}

// ---- Images ----

fn image_map(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    begin_tag(vm, c, w)?;
    close(w);
    let spots = c.f("$HotSpots").items();
    if spots.is_empty() { return Ok(()); }
    let name = format!("ImageMap{}", client_id(c));
    attr(w, "name", &name);
    attr(w, "id", &name);
    open(w, "map");
    let uid = unique_id(c);
    for (i, s) in spots.iter().enumerate() {
        let (shape, coords) = match short(s).as_str() {
            "RectangleHotSpot" => ("rect", format!("{},{},{},{}", s.gs("Left"), s.gs("Top"), s.gs("Right"), s.gs("Bottom"))),
            "CircleHotSpot" => ("circle", format!("{},{},{}", s.gs("X"), s.gs("Y"), s.gs("Radius"))),
            _ => ("poly", s.gs("Coordinates")),
        };
        attr(w, "shape", shape);
        attr(w, "coords", coords);
        let mode = if s.gi("HotSpotMode") == 0 { c.gi("HotSpotMode") } else { s.gi("HotSpotMode") };
        match mode {
            2 => { let h = post_link(vm, &uid, &i.to_string()); attr(w, "href", h); }
            3 => attr(w, "nohref", "nohref"),
            _ => { attr(w, "href", control_url(vm, c, &s.gs("NavigateUrl"))); let t = if s.gs("Target").is_empty() { c.gs("Target") } else { s.gs("Target") }; if !t.is_empty() { attr(w, "target", t); } }
        }
        attr(w, "title", s.gs("AlternateText"));
        attr(w, "alt", s.gs("AlternateText"));
        open(w, "area");
        close(w);
    }
    close(w);
    Ok(())
}

fn ad_prepare(vm: &mut Vm, c: &Value) -> R<()> {
    let f = map_path(vm, &c.gs("AdvertisementFile"));
    let doc = crate::xml::parse(&std::fs::read_to_string(&f).map_err(|e| format!("{}System.Web.HttpException|{}: {}", crate::vm::EX, f, e))?)?;
    let key = c.gs("KeywordFilter");
    let get = |a: &crate::xml::Xml, n: &str| a.elements().find(|e| e.name == n).map(|e| e.value()).unwrap_or_default();
    let ads: Vec<_> = doc.elements().filter(|a| key.is_empty() || get(a, "Keyword") == key).cloned().collect();
    if ads.is_empty() { return Ok(()); }
    // Impressions weight the random choice
    let total: u32 = ads.iter().map(|a| get(a, "Impressions").parse::<u32>().unwrap_or(1).max(1)).sum();
    let mut pick = rand::random::<u32>() % total;
    let ad = ads.iter().find(|a| { let n = get(a, "Impressions").parse::<u32>().unwrap_or(1).max(1); if pick < n { true } else { pick -= n; false } }).unwrap();
    let url = |vm: &mut Vm, u: String| Value::str(super::services::resolve_url(vm, &u));
    let (nav, img) = (url(vm, get(ad, "NavigateUrl")), url(vm, get(ad, "ImageUrl")));
    let e = args(&wc("AdCreatedEventArgs"), &[("NavigateUrl", nav), ("ImageUrl", img), ("AlternateText", Value::str(get(ad, "AlternateText")))]);
    raise(vm, c, "AdCreated", e.clone())?;
    c.setf("$$ad", e);
    Ok(())
}

// ---- Calendar ----

const EPOCH: i64 = 730_119; // days from 0001-01-01 to 2000-01-01

fn day_number(t: i64) -> i64 {
    t / TICKS_PER_DAY - EPOCH
}

fn first_of_month(t: i64) -> i64 {
    let (y, m, ..) = crate::datetime::ticks_to_ymdhms(t);
    format::ymd_to_ticks(y, m as i64, 1)
}

fn add_months(t: i64, n: i64) -> i64 {
    let (y, m, ..) = crate::datetime::ticks_to_ymdhms(t);
    let k = y * 12 + m as i64 - 1 + n;
    format::ymd_to_ticks(k.div_euclid(12), k.rem_euclid(12) + 1, 1)
}

fn visible_month(vm: &mut Vm, c: &Value) -> i64 {
    let v = c.get("VisibleDate").ticks().unwrap_or(0);
    first_of_month(if v > 0 { v } else { props::get(vm, c, "TodaysDate").and_then(|r| r.ok()).and_then(|v| v.ticks()).unwrap_or(0) })
}

pub fn calendar_event(vm: &mut Vm, c: &Value, a: &str) -> R<()> {
    let day = |n: i64| (n + EPOCH) * TICKS_PER_DAY;
    if let Some(n) = a.strip_prefix('V') {
        let old = visible_month(vm, c);
        let new = day(n.parse().unwrap_or(0));
        tree::set_tracked(c, "VisibleDate", Value::date(new));
        return raise(vm, c, "VisibleMonthChanged", args(&wc("MonthChangedEventArgs"), &[("NewDate", Value::date(new)), ("PreviousDate", Value::date(old))]));
    }
    let (first, count) = match a.strip_prefix('R') { Some(r) => { let n: i64 = r.parse().unwrap_or(0); (n / 100, n % 100) } None => (a.parse().unwrap_or(0), 1) };
    let now: Vec<i64> = (0..count.max(1)).map(|i| day(first + i)).collect();
    let sel = props::collection(vm, c, "SelectedDates");
    let old: Vec<i64> = sel.items().iter().filter_map(|v| v.ticks()).collect();
    if old != now {
        sel.edit_items(|i| *i = now.iter().map(|t| Value::date(*t)).collect());
        raise(vm, c, "SelectionChanged", tree::event_args())?;
    }
    Ok(())
}

fn calendar(vm: &mut Vm, c: &Value, w: &Value) -> R<()> {
    let month = visible_month(vm, c);
    let (_, mo, ..) = crate::datetime::ticks_to_ymdhms(month);
    let today = props::get(vm, c, "TodaysDate").unwrap()?.ticks().unwrap_or(0);
    let selected: Vec<i64> = c.f("$SelectedDates").items().iter().filter_map(|v| v.ticks()).collect();
    let mode = c.gi("SelectionMode");
    let on = tree::enabled(c) && mode > 0;
    let weeks = mode >= 2;
    let span = if weeks { "8" } else { "7" };
    let uid = unique_id(c);
    let color = if c.gs("ForeColor").is_empty() { "Black".to_string() } else { c.gs("ForeColor") };
    let link = |vm: &mut Vm, arg: &str, text: &str, title: &str, color: &str| { let h = post_link(vm, &uid, arg); format!("<a href=\"{}\" style=\"color:{}\" title=\"{}\">{}</a>", h, color, title, text) };
    let title_of = |t: i64| format!("{} {}", format::MONTHS[crate::datetime::ticks_to_ymdhms(t).1 as usize - 1], crate::datetime::ticks_to_ymdhms(t).2);
    if !c.gs("ID").is_empty() { attr(w, "id", client_id(c)); }
    let grid = c.gb("ShowGridLines");
    attr(w, "cellspacing", c.gs("CellSpacing"));
    attr(w, "cellpadding", c.gs("CellPadding"));
    if grid { attr(w, "rules", "all"); }
    attr(w, "title", if c.gs("ToolTip").is_empty() { "Calendar".into() } else { c.gs("ToolTip") });
    sty(w, "border-width", "1px");
    sty(w, "border-style", "solid");
    add_style(w, c);
    sty(w, "border-collapse", "collapse");
    expandos(c, w, &[]);
    open(w, "table");
    caption(c, w);
    if c.gb("ShowTitle") {
        let ts = c.f("$TitleStyle");
        open(w, "tr");
        attr(w, "colspan", span);
        let bg = ts.gs("BackColor");
        sty(w, "background-color", if bg.is_empty() { "Silver" } else { &bg });
        open(w, "td");
        add_style(w, c);
        for p in ["border-width", "border-style", "border-color", "height", "width"] { with(w, |d| d.styles.retain(|s| s.0 != p)); }
        attr(w, "cellspacing", "0");
        add_style(w, &ts);
        with(w, |d| d.styles.retain(|s| s.0 != "background-color"));
        sty(w, "width", "100%");
        sty(w, "border-collapse", "collapse");
        open(w, "table");
        open(w, "tr");
        let np = c.gi("NextPrevFormat");
        let nav = c.gb("ShowNextPrevMonth");
        let name = |t: i64| { let m = format::MONTHS[crate::datetime::ticks_to_ymdhms(t).1 as usize - 1]; if np == 1 { m[..3].to_string() } else { m.to_string() } };
        let nps = c.f("$NextPrevStyle");
        let ncolor = if nps.gs("ForeColor").is_empty() { if ts.gs("ForeColor").is_empty() { color.clone() } else { ts.gs("ForeColor") } } else { nps.gs("ForeColor") };
        if nav {
            let p = add_months(month, -1);
            let t = if np == 0 { c.gs("PrevMonthText") } else { name(p) };
            add_style(w, &nps);
            sty(w, "width", "15%");
            open(w, "td");
            let l = link(vm, &format!("V{}", day_number(p)), &t, "Go to the previous month", &ncolor);
            raw(w, &l);
            close(w);
        }
        attr(w, "align", "center");
        sty(w, "width", "70%");
        open(w, "td");
        raw(w, &format::date(month, if c.gi("TitleFormat") == 0 { "MMMM" } else { "MMMM yyyy" }));
        close(w);
        if nav {
            let n = add_months(month, 1);
            let t = if np == 0 { c.gs("NextMonthText") } else { name(n) };
            add_style(w, &nps);
            attr(w, "align", "right");
            sty(w, "width", "15%");
            open(w, "td");
            let l = link(vm, &format!("V{}", day_number(n)), &t, "Go to the next month", &ncolor);
            raw(w, &l);
            close(w);
        }
        close(w);
        close(w);
        close(w);
        close(w);
    }
    let fd = c.gi("FirstDayOfWeek");
    let first_day = if fd == 7 { 0 } else { fd as i64 };
    let sel_style = c.f("$SelectorStyle");
    if c.gb("ShowDayHeader") {
        open(w, "tr");
        if weeks {
            attr(w, "align", "center");
            add_style(w, &sel_style);
            open(w, "td");
            if mode == 3 && on { let (y, m, ..) = crate::datetime::ticks_to_ymdhms(month); let n = format::days_in_month(y, m as i64); let l = link(vm, &format!("R{}{:02}", day_number(month), n), &c.gs("SelectMonthText"), "Select the whole month", &color); raw(w, &l); }
            close(w);
        }
        for i in 0..7 {
            let d = format::DAYS[((first_day + i) % 7) as usize];
            attr(w, "align", "center");
            attr(w, "abbr", d);
            attr(w, "scope", "col");
            add_style(w, &c.f("$DayHeaderStyle"));
            open(w, "th");
            raw(w, match c.gi("DayNameFormat") { 0 => d, 2 => &d[..1], 3 => &d[..2], 4 => &d[..1], _ => &d[..3] });
            close(w);
        }
        close(w);
    }
    let back = (format::day_of_week(month) as i64 - first_day).rem_euclid(7);
    // A month that starts on the first column still shows a week of the previous month.
    let start = month - (if back == 0 { 7 } else { back }) * TICKS_PER_DAY;
    let width = if weeks { "12%" } else { "14%" };
    for week in 0..6 {
        let ws = start + week * 7 * TICKS_PER_DAY;
        open(w, "tr");
        if weeks {
            attr(w, "align", "center");
            add_style(w, &sel_style);
            sty(w, "width", width);
            open(w, "td");
            if on { let l = link(vm, &format!("R{}07", day_number(ws)), &c.gs("SelectWeekText"), &format!("Select week {}", week + 1), &color); raw(w, &l); }
            close(w);
        }
        for i in 0..7 {
            let t = ws + i * TICKS_PER_DAY;
            let (_, m, d, ..) = crate::datetime::ticks_to_ymdhms(t);
            let dow = format::day_of_week(t);
            let day = args(&wc("CalendarDay"), &[("Date", Value::date(t)), ("IsOtherMonth", Value::Bool(m != mo)), ("IsToday", Value::Bool(t == today)), ("IsSelected", Value::Bool(selected.contains(&t))), ("IsWeekend", Value::Bool(dow == 0 || dow == 6)), ("IsSelectable", Value::Bool(on)), ("DayNumberText", Value::str(d.to_string()))]);
            let cell = tree::new_control(&wc("TableCell"));
            let apply = |vm: &mut Vm, p: &str, on: bool| if on { let s = c.f(&format!("${}", p)); if !s.is_null() { copy_style(vm, &s, &cell, false); } };
            apply(vm, "DayStyle", true);
            apply(vm, "WeekendDayStyle", day.gb("IsWeekend"));
            apply(vm, "OtherMonthDayStyle", m != mo);
            apply(vm, "TodayDayStyle", t == today);
            if day.gb("IsSelected") { cell.set("BackColor", Value::str("Silver")); cell.set("ForeColor", Value::str("White")); }
            apply(vm, "SelectedDayStyle", day.gb("IsSelected"));
            if day.gb("IsSelected") && !c.f("$SelectedDayStyle").is_null() && !c.f("$SelectedDayStyle").has("BackColor") { let s = c.f("$SelectedDayStyle"); if !s.gs("CssClass").is_empty() { cell.setf("$$keep", Value::Bool(true)); } }
            cell.set("Width", Value::str(width));
            if !cell.has("HorizontalAlign") { cell.set("HorizontalAlign", Value::I4(2)); }
            tree::add_child(vm, &cell, &tree::literal(d.to_string()), None)?;
            raise(vm, c, "DayRender", args(&wc("DayRenderEventArgs"), &[("Cell", cell.clone()), ("Day", day.clone())]))?;
            let ks = kids(&cell);
            if day.gb("IsSelectable") {
                if let Some(l) = ks.first().filter(|k| short(k) == "LiteralControl") {
                    let col = if cell.gs("ForeColor").is_empty() { color.clone() } else { cell.gs("ForeColor") };
                    let h = link(vm, &day_number(t).to_string(), &l.gs("Text"), &title_of(t), &col);
                    l.set("Text", Value::str(h));
                }
            }
            control(vm, &cell, w)?;
        }
        close(w);
    }
    close(w);
    Ok(())
}

// ---- HTML server controls ----

fn html(vm: &mut Vm, c: &Value, sh: &str, w: &Value) -> R<()> {
    let uid = unique_id(c);
    let tag = match sh { "HtmlForm" => return script::form(vm, c, w), "HtmlHead" => "head".into(), s if s.starts_with("HtmlInput") => "input".to_string(), "HtmlSelect" => "select".into(), "HtmlMeta" => "meta".into(), "HtmlLink" => "link".into(), _ => { let t = c.gs("TagName"); if t.is_empty() { "span".into() } else { t } } };
    let input = tag == "input";
    if input || matches!(sh, "HtmlSelect" | "HtmlTextArea") { attr(w, "name", if sh == "HtmlInputRadioButton" { group_name(c) } else { uid.clone() }); }
    if input && !c.gs("Type").is_empty() { attr(w, "type", c.gs("Type")); }
    if !c.gs("ID").is_empty() { attr(w, "id", client_id(c)); }
    let mut own: Vec<(String, Value)> = match c { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Managed { fields, .. } => fields.iter().filter(|(k, _)| k.starts_with('$') && !k.starts_with("$$")).map(|(k, v)| (k[1..].to_string(), v.clone())).collect(), _ => vec![] }, _ => vec![] };
    own.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, v) in own {
        c.note(&k, &crate::obj::READS);
        // Settings of the control itself (ViewStateMode, ClientIDMode, SkinID) are not markup.
        if types::prop("System.Web.UI.Control", &k).is_some() || sh == "HtmlHead" { continue; }
        let l = match k.as_str() { "HttpEquiv" => "http-equiv".to_string(), o => o.to_lowercase() };
        if matches!(k.as_str(), "ID" | "TagName" | "Type" | "Visible" | "InnerHtml" | "InnerText" | "Items" | "Text" | "Controls" | "Rows" | "Cells" | "CausesValidation" | "ValidationGroup" | "EnableViewState") && !(k == "Rows" && matches!(v, Value::I4(_))) || k == "Name" && sh == "HtmlInputRadioButton" { continue; }
        match v {
            Value::Bool(true) => attr(w, &l, &l),
            Value::I4(n) => attr(w, &l, n.to_string()),
            Value::Str(s) => attr(w, &l, if matches!(l.as_str(), "src" | "href") { control_url(vm, c, &s) } else { s.to_string() }),
            _ => {}
        }
    }
    let clicks = tree::has_event(c, "ServerClick");
    match sh {
        "HtmlAnchor" if clicks => { let h = post_link(vm, &uid, ""); attr(w, "href", h); }
        "HtmlInputButton" | "HtmlButton" if clicks => { let h = script::post_ref(vm, &uid, ""); attr(w, "onclick", h); }
        "HtmlInputCheckBox" | "HtmlInputPassword" if sh == "HtmlInputPassword" => { with(w, |d| d.attrs.retain(|a| a.0 != "value")); }
        _ => {}
    }
    expandos(c, w, &[]);
    open(w, &tag);
    match sh {
        "HtmlSelect" => options(vm, c, w),
        "HtmlTitle" => { let t = vm.web.page.gs("Title"); if t.is_empty() { children(vm, c, w)?; } else { raw(w, &t); } }
        "HtmlHead" => {
            let has_title = kids(c).iter().any(|k| short(k) == "HtmlTitle");
            children(vm, c, w)?;
            if !has_title { raw(w, &format!("<title>{}</title>", vm.web.page.gs("Title"))); }
            let css = vm.web.scripts.head_css.clone();
            for s in css.iter().filter(|s| !s.starts_with("tree:")) { raw(w, &format!("<style type=\"text/css\">\r\n{}\r\n</style>", s)); }
            // Generated class rules share one style element.
            let rules: Vec<&str> = css.iter().filter_map(|s| s.strip_prefix("tree:")).collect();
            if !rules.is_empty() { raw(w, &format!("<style type=\"text/css\">\r\n{}\r\n</style>", rules.join("\r\n"))); }
        }
        _ => children(vm, c, w)?,
    }
    close(w);
    Ok(())
}