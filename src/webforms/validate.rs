//! Server-side validation, matching the rules of the BaseValidator family.
use super::render;
use super::tree::{args, client_id, find_near, short, R};
use crate::format;
use crate::value::Value;
use crate::vm::{throw, Vm};

/// Page.Validate. `None` validates every group.
pub fn validate(vm: &mut Vm, group: Option<&str>) -> R<()> {
    vm.web.validated = true;
    for v in vm.web.validators.clone() {
        if group.map(|g| v.gs("ValidationGroup") == g).unwrap_or(true) {
            super::hook(vm, &v, "Validate", vec![])?;
        }
    }
    let first = vm.web.validators.iter().find(|v| !v.gb("IsValid") && v.gb("SetFocusOnError")).cloned();
    if let Some(v) = first {
        let t = find_near(vm, &v, &v.gs("ControlToValidate"))?;
        let s = &mut vm.web.scripts;
        s.last_focus = true;
        s.focus_script = true;
        s.startup.retain(|x| x.0 != "focus");
        s.startup.push(("focus".into(), format!("WebForm_AutoFocus('{}');", client_id(&t))));
    }
    Ok(())
}

/// The value of the validated control, from its [ValidationProperty].
pub fn control_value(vm: &mut Vm, from: &Value, id: &str) -> R<Option<String>> {
    if id.is_empty() {
        return Ok(None);
    }
    let c = find_near(vm, from, id)?;
    if c.is_null() {
        return throw("System.Web.HttpException", format!("Unable to find control id '{}' referenced by the 'ControlToValidate' property of '{}'.", id, from.gs("ID")));
    }
    let prop = match short(&c).as_str() {
        "TextBox" => "Text",
        "DropDownList" | "ListBox" | "RadioButtonList" => "SelectedItem",
        "FileUpload" => "FileBytes",
        s if s.starts_with("Html") => "Value",
        _ => "Text",
    };
    let v = vm.get_member(&c, prop)?;
    Ok(Some(if prop == "SelectedItem" { if v.is_null() { String::new() } else { super::props::item_text(&v, "Value") } } else { v.to_display_string() }))
}

fn typed(vm: &mut Vm, text: &str, ty: i32) -> Option<Value> {
    let name = match ty { 0 => return Some(Value::str(text)), 1 => "System.Int32", 2 => "System.Double", 3 => return format::parse_date(text).map(Value::date), _ => "System.Decimal" };
    vm.parse_as(text, name).ok()
}

fn is_valid(vm: &mut Vm, c: &Value, sh: &str) -> R<bool> {
    let raw = control_value(vm, c, &c.gs("ControlToValidate"))?;
    let v = raw.clone().unwrap_or_default();
    let ty = c.gi("Type");
    Ok(match sh {
        "RequiredFieldValidator" => v.trim() != c.gs("InitialValue").trim(),
        "RegularExpressionValidator" => {
            if v.trim().is_empty() { return Ok(true); }
            let p = format!("^(?:{})$", c.gs("ValidationExpression"));
            crate::netregex::Re::cached(&p, 0).map(|r| r.is_match(&v)).unwrap_or(false)
        }
        "RangeValidator" => {
            if v.trim().is_empty() { return Ok(true); }
            let (lo, hi) = (typed(vm, &c.gs("MinimumValue"), ty), typed(vm, &c.gs("MaximumValue"), ty));
            match (typed(vm, &v, ty), lo, hi) { (Some(x), Some(l), Some(h)) => x.compare(&l).is_ge() && x.compare(&h).is_le(), _ => false }
        }
        "CompareValidator" => {
            if v.trim().is_empty() { return Ok(true); }
            let op = c.gi("Operator");
            let Some(x) = typed(vm, &v, ty) else { return Ok(false) };
            if op == 6 { return Ok(true); }
            let other = match control_value(vm, c, &c.gs("ControlToCompare"))? { Some(o) => o, None => c.gs("ValueToCompare") };
            // A value that does not convert is the job of another validator.
            let Some(y) = typed(vm, &other, ty) else { return Ok(true) };
            let o = x.compare(&y);
            match op { 0 => o.is_eq(), 1 => o.is_ne(), 2 => o.is_gt(), 3 => o.is_ge(), 4 => o.is_lt(), _ => o.is_le() }
        }
        "CustomValidator" => {
            if raw.is_some() && v.trim().is_empty() && !c.gb("ValidateEmptyText") { return Ok(true); }
            let e = args(&super::tree::wc("ServerValidateEventArgs"), &[("Value", Value::str(v)), ("IsValid", Value::Bool(true))]);
            super::raise(vm, c, "ServerValidate", e.clone())?;
            e.gb("IsValid")
        }
        _ => super::hook(vm, c, "EvaluateIsValid", vec![])?.as_bool(),
    })
}

pub fn method(vm: &mut Vm, c: &Value, sh: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    if sh == "Page" {
        return Some(match name {
            "Validate" => validate(vm, a.first().map(|g| g.to_display_string()).as_deref()).map(|_| Value::Null),
            "GetValidators" => { let g = a[0].to_display_string(); let l = vm.web.validators.iter().filter(|v| v.gs("ValidationGroup") == g).cloned().collect(); let r = Value::managed("System.Web.UI.ValidatorCollection"); r.setf("$items", Value::list(l)); Ok(r) }
            _ => return None,
        });
    }
    if !c.is_a("System.Web.UI.WebControls.BaseValidator") || name != "Validate" {
        return None;
    }
    if !super::tree::visible(c) || !super::tree::enabled(c) {
        c.set("IsValid", Value::Bool(true));
        return Some(Ok(Value::Null));
    }
    Some(is_valid(vm, c, sh).map(|ok| { c.set("IsValid", Value::Bool(ok)); Value::Null }))
}

/// Client-side attributes in the order that ASP.NET registers them.
pub fn expandos(vm: &mut Vm, c: &Value) -> R<Vec<(String, String)>> {
    let mut out: Vec<(&str, String)> = Vec::new();
    let sh = short(c);
    let target = c.gs("ControlToValidate");
    let id_of = |vm: &mut Vm, id: &str| -> R<String> { Ok(client_id(&find_near(vm, c, id)?)) };
    if !target.is_empty() { out.push(("controltovalidate", id_of(vm, &target)?)); }
    if c.gb("SetFocusOnError") { out.push(("focusOnError", "t".into())); }
    if !c.gs("ErrorMessage").is_empty() { out.push(("errormessage", c.gs("ErrorMessage"))); }
    match c.gi("Display") { 2 => out.push(("display", "Dynamic".into())), 0 => out.push(("display", "None".into())), _ => {} }
    if !c.gb("IsValid") { out.push(("isvalid", "False".into())); }
    if !super::tree::enabled(c) { out.push(("enabled", "False".into())); }
    if !c.gs("ValidationGroup").is_empty() { out.push(("validationGroup", c.gs("ValidationGroup"))); }
    let kind = ["String", "Integer", "Double", "Date", "Currency"][c.gi("Type").clamp(0, 4) as usize];
    if matches!(sh.as_str(), "RangeValidator" | "CompareValidator") && kind != "String" {
        out.push(("type", kind.into()));
        if kind == "Date" { for (k, v) in [("dateorder", "mdy"), ("cutoffyear", "2049"), ("century", "2000")] { out.push((k, v.into())); } }
        if kind == "Double" || kind == "Currency" { out.push(("decimalchar", ".".into())); if kind == "Currency" { out.push(("groupchar", ",".into())); out.push(("digits", "2".into())); out.push(("groupsize", "3".into())); } }
    }
    match sh.as_str() {
        "RequiredFieldValidator" => { out.push(("evaluationfunction", "RequiredFieldValidatorEvaluateIsValid".into())); out.push(("initialvalue", c.gs("InitialValue"))); }
        "RegularExpressionValidator" => { out.push(("evaluationfunction", "RegularExpressionValidatorEvaluateIsValid".into())); out.push(("validationexpression", c.gs("ValidationExpression"))); }
        "RangeValidator" => { out.push(("evaluationfunction", "RangeValidatorEvaluateIsValid".into())); out.push(("maximumvalue", c.gs("MaximumValue"))); out.push(("minimumvalue", c.gs("MinimumValue"))); }
        "CompareValidator" => {
            out.push(("evaluationfunction", "CompareValidatorEvaluateIsValid".into()));
            let other = c.gs("ControlToCompare");
            if !other.is_empty() { let id = id_of(vm, &other)?; out.push(("controltocompare", id.clone())); out.push(("controlhookup", id)); }
            if !c.gs("ValueToCompare").is_empty() { out.push(("valuetocompare", c.gs("ValueToCompare"))); }
            let op = c.gi("Operator");
            if op != 0 { out.push(("operator", ["Equal", "NotEqual", "GreaterThan", "GreaterThanEqual", "LessThan", "LessThanEqual", "DataTypeCheck"][op as usize].into())); }
        }
        "CustomValidator" => {
            out.push(("evaluationfunction", "CustomValidatorEvaluateIsValid".into()));
            if !c.gs("ClientValidationFunction").is_empty() { out.push(("clientvalidationfunction", c.gs("ClientValidationFunction"))); }
            if c.gb("ValidateEmptyText") { out.push(("validateemptytext", "true".into())); }
        }
        _ => {}
    }
    let _ = render::eh;
    Ok(out.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}