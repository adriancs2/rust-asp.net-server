// Client half of the Web Forms postback model for rust-aspnet-server.
function WebForm_PostBackOptions(eventTarget, eventArgument, validation, validationGroup, actionUrl, trackFocus, clientSubmit) {
    Object.assign(this, { eventTarget: eventTarget, eventArgument: eventArgument, validation: validation, validationGroup: validationGroup, actionUrl: actionUrl, trackFocus: trackFocus, clientSubmit: clientSubmit });
}
function WebForm_DoPostBackWithOptions(o) {
    var ok = true;
    if (o.validation && typeof Page_ClientValidate === "function") ok = Page_ClientValidate(o.validationGroup);
    if (!ok) { if (window.event) window.event.preventDefault(); return false; }
    if (o.actionUrl) theForm.action = o.actionUrl;
    if (o.clientSubmit) __doPostBack(o.eventTarget, o.eventArgument);
}
function WebForm_FireDefaultButton(event, target) {
    if (event.key === "Enter" && !/^(textarea|button|a)$/i.test(event.target.tagName) && event.target.type !== "submit") {
        var button = document.getElementById(target);
        if (button) { button.click(); event.preventDefault(); return false; }
    }
    return true;
}
function WebForm_TextBoxKeyHandler(event) {
    if (event.key === "Enter") { event.target.blur(); event.preventDefault(); return false; }
    return true;
}
function WebForm_AutoFocus(id) { var e = document.getElementById(id); if (e) e.focus(); }

// TreeView: expands and collapses in the browser and records the state for the next postback.
function TreeView_ToggleNode(data, index, node, lineType, children) {
    var image = node.querySelector("img"), open = children.style.display === "none";
    children.style.display = open ? "block" : "none";
    if (image) {
        var glyphs = image.src.indexOf("arrow") < 0 ? ["plus.gif", "minus.gif"] : ["arrow.gif", "arrowdown.gif"];
        image.src = image.src.replace(glyphs[open ? 0 : 1], glyphs[open ? 1 : 0]);
        image.alt = image.title = (open ? "Collapse " : "Expand ") + image.alt.replace(/^(Expand|Collapse) /, "");
    }
    var id = node.id.replace(/n\d+$/, ""), state = document.getElementById(id + "_ExpandState");
    if (state) state.value = state.value.substring(0, index) + (open ? "e" : "c") + state.value.substring(index + 1);
}
function TreeView_SelectNode(data, node, id) { var f = document.getElementById(id.replace(/[tn]\d+$/, "") + "_SelectedNode"); if (f) f.value = id; }

// Menu with table rendering
function Menu_Show(row, on) {
    var items = document.getElementById(row.id + "Items");
    if (!items) return;
    clearTimeout(items.hideTimer);
    if (on) {
        var r = row.getBoundingClientRect();
        items.style.cssText += ";display:block;visibility:visible;left:" + (r.right + scrollX) + "px;top:" + (r.top + scrollY) + "px";
    } else items.hideTimer = setTimeout(function () { items.style.display = "none"; }, 300);
}
function Menu_HoverStatic(row) { Menu_Show(row, true); }
function Menu_HoverDynamic(row) { var box = row.closest("div[id$=Items]"); if (box) clearTimeout(box.hideTimer); Menu_Show(row, true); }
function Menu_Unhover(row) { Menu_Show(row, false); var box = row.closest("div[id$=Items]"); if (box) box.hideTimer = setTimeout(function () { box.style.display = "none"; }, 300); }
function Menu_Key() { }
function PopOut_Up() { }
function PopOut_Down() { }
function PopOut_Stop() { }

// Menu with list rendering
var Sys = window.Sys || {};
Sys.WebForms = Sys.WebForms || {};
Sys.WebForms.Menu = function (options) {
    var root = document.getElementById(options.element);
    if (!root) return;
    root.querySelector("ul.level1").style.display = "flow-root";
    root.querySelectorAll("li").forEach(function (li) {
        var sub = li.querySelector(":scope > ul");
        li.style.position = "relative";
        if (options.orientation === "horizontal" && li.parentNode.classList.contains("level1")) li.style.float = "left";
        if (!sub) return;
        sub.classList.add("dynamic");
        sub.style.cssText += ";display:none;position:absolute;z-index:5";
        if (options.orientation !== "horizontal" || !li.parentNode.classList.contains("level1")) { sub.style.left = "100%"; sub.style.top = "0"; }
        var show = function (on) { sub.style.display = on ? "block" : "none"; };
        li.addEventListener("mouseenter", function () { show(true); });
        li.addEventListener("mouseleave", function () { show(false); });
        li.addEventListener("focusin", function () { show(true); });
        li.addEventListener("focusout", function (e) { if (!li.contains(e.relatedTarget)) show(false); });
    });
    root.querySelectorAll("a").forEach(function (a) { a.classList.add(a.closest("ul").classList.contains("level1") ? "static" : "dynamic"); });
};
