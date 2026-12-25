// Client-side validation for rust-aspnet-server. The server always validates again.
function ValidatorGetValue(id) {
    var c = document.getElementById(id);
    if (!c) return "";
    if (typeof c.value === "string" && c.type !== "radio" && c.type !== "checkbox") return c.value;
    var on = c.querySelector("input:checked");
    return on ? on.value : "";
}
function ValidatorConvert(text, type) {
    var s = text.trim(), n;
    switch (type) {
        case "Integer": return /^[-+]?\d+$/.test(s) ? parseInt(s, 10) : null;
        case "Double": n = s.replace(/,/g, ""); return n !== "" && !isNaN(n) ? parseFloat(n) : null;
        case "Currency": n = s.replace(/[$,]/g, ""); return n !== "" && !isNaN(n) ? parseFloat(n) : null;
        case "Date": {
            var m = /^(\d{1,2})[\/.-](\d{1,2})[\/.-](\d{2,4})$/.exec(s), y = /^(\d{4})-(\d{1,2})-(\d{1,2})$/.exec(s);
            var p = m ? [+m[3], +m[1], +m[2]] : y ? [+y[1], +y[2], +y[3]] : null;
            if (!p) return null;
            if (p[0] < 100) p[0] += p[0] < 50 ? 2000 : 1900;
            var d = new Date(p[0], p[1] - 1, p[2]);
            return d.getMonth() === p[1] - 1 && d.getDate() === p[2] ? d.getTime() : null;
        }
        default: return text;
    }
}
function ValidatorCompare(a, b, op, type) {
    var x = ValidatorConvert(a, type), y;
    if (x === null) return false;
    if (op === "DataTypeCheck") return true;
    if ((y = ValidatorConvert(b, type)) === null) return true;
    switch (op) {
        case "NotEqual": return x !== y;
        case "GreaterThan": return x > y;
        case "GreaterThanEqual": return x >= y;
        case "LessThan": return x < y;
        case "LessThanEqual": return x <= y;
        default: return x === y;
    }
}
function RequiredFieldValidatorEvaluateIsValid(v) { return ValidatorGetValue(v.controltovalidate).trim() !== v.initialvalue.trim(); }
function RegularExpressionValidatorEvaluateIsValid(v) { var s = ValidatorGetValue(v.controltovalidate); return s.trim() === "" || new RegExp("^(?:" + v.validationexpression + ")$").test(s); }
function RangeValidatorEvaluateIsValid(v) { var s = ValidatorGetValue(v.controltovalidate); return s.trim() === "" || ValidatorCompare(s, v.minimumvalue, "GreaterThanEqual", v.type) && ValidatorCompare(s, v.maximumvalue, "LessThanEqual", v.type); }
function CompareValidatorEvaluateIsValid(v) { var s = ValidatorGetValue(v.controltovalidate); return s.trim() === "" || ValidatorCompare(s, v.controltocompare ? ValidatorGetValue(v.controltocompare) : v.valuetocompare || "", v.operator || "Equal", v.type); }
function CustomValidatorEvaluateIsValid(v) {
    var s = v.controltovalidate ? ValidatorGetValue(v.controltovalidate) : "", args = { Value: s, IsValid: true };
    if (v.controltovalidate && s.trim() === "" && !v.validateemptytext) return true;
    if (typeof window[v.clientvalidationfunction] === "function") window[v.clientvalidationfunction](v, args);
    return args.IsValid;
}
function ValidatorUpdateDisplay(v) {
    if (v.display === "None") return;
    if (v.display === "Dynamic") v.style.display = v.isvalid ? "none" : "inline"; else v.style.visibility = v.isvalid ? "hidden" : "visible";
}
function ValidatorValidate(v, group) {
    v.isvalid = true;
    if (v.enabled !== "False" && (group === undefined || group === null || (v.validationGroup || "") === group)) v.isvalid = window[v.evaluationfunction](v);
    ValidatorUpdateDisplay(v);
}
function Page_ClientValidate(group) {
    var all = window.Page_Validators || [];
    all.forEach(function (v) { ValidatorValidate(v, group); });
    window.Page_IsValid = all.every(function (v) { return v.isvalid; });
    ValidationSummaryOnSubmit(group);
    if (!Page_IsValid) { var first = all.find(function (v) { return !v.isvalid && v.focusOnError; }); if (first) document.getElementById(first.controltovalidate).focus(); }
    window.Page_BlockSubmit = !Page_IsValid;
    return Page_IsValid;
}
function ValidationSummaryOnSubmit(group) {
    (window.Page_ValidationSummaries || []).forEach(function (s) {
        if ((s.validationGroup || "") !== (group || "")) return;
        var bad = Page_Validators.filter(function (v) { return !v.isvalid && v.errormessage; });
        s.style.display = "none";
        s.replaceChildren();
        if (!bad.length) return;
        if (s.showsummary !== "False") {
            s.append(s.headertext || "");
            var list = s.displaymode ? s : s.appendChild(document.createElement("ul"));
            bad.forEach(function (v) { var li = document.createElement(s.displaymode ? "span" : "li"); li.textContent = v.errormessage + (s.displaymode ? " " : ""); list.append(li); });
            s.style.display = "";
        }
        if (s.showmessagebox === "True") alert([s.headertext || ""].concat(bad.map(function (v) { return "- " + v.errormessage; })).join("\n"));
    });
}
function ValidatorCommonOnSubmit() { var ok = !window.Page_BlockSubmit; window.Page_BlockSubmit = false; return ok; }
function ValidatorOnLoad() {
    Page_Validators.forEach(function (v) {
        v.isvalid = v.isvalid !== "False";
        var c = document.getElementById(v.controltovalidate);
        if (c) c.addEventListener("change", function () { ValidatorValidate(v); });
    });
    window.Page_ValidationActive = true;
}
