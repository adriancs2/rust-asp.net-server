// Partial rendering for UpdatePanel, UpdateProgress and Timer. It implements the parts of the ASP.NET AJAX
// client API that server controls call.
(function () {
    var Sys = window.Sys = window.Sys || {};
    Sys.WebForms = Sys.WebForms || {};
    Sys.UI = Sys.UI || {};
    var inits = [], loaded = false;
    window.$get = function (id) { return document.getElementById(id); };
    window.$create = function (type, props, events, refs, element) { return new type(props, element); };
    Sys.Application = {
        add_init: function (f) { if (loaded) f(); else inits.push(f); },
        add_load: function (f) { this.add_init(f); }
    };
    document.addEventListener("DOMContentLoaded", function () { loaded = true; inits.forEach(function (f) { f(); }); });

    var handlers = { beginRequest: [], endRequest: [], pageLoaded: [] };
    function fire(name, args) { handlers[name].slice().forEach(function (f) { f(manager, args || {}); }); }
    var state, clicked = null, controller = null, manager = {
        get_isInAsyncPostBack: function () { return !!controller; },
        abortPostBack: function () { if (controller) controller.abort(); }
    };
    Object.keys(handlers).forEach(function (n) {
        manager["add_" + n] = function (f) { handlers[n].push(f); };
        manager["remove_" + n] = function (f) { handlers[n] = handlers[n].filter(function (x) { return x !== f; }); };
    });

    function isAsync(id) {
        if (!id || state.sync.indexOf(id) >= 0) return false;
        if (state.async.indexOf(id) >= 0) return true;
        var e = document.getElementsByName(id)[0] || document.getElementById(id.replace(/^ctl\d+\$/, "").replace(/\$/g, "_")) || document.activeElement;
        return state.panels.some(function (p) { var box = document.getElementById(p.client); return box && e && box.contains(e); });
    }
    // Delta format: length|type|id|content|
    function parse(text) {
        var out = [], i = 0;
        while (i < text.length) {
            var a = text.indexOf("|", i), len = parseInt(text.substring(i, a), 10), b = text.indexOf("|", a + 1), c = text.indexOf("|", b + 1);
            if (a < 0 || isNaN(len)) throw new Error("The server response could not be parsed.");
            out.push({ type: text.substring(a + 1, b), id: text.substring(b + 1, c), content: text.substr(c + 1, len) });
            i = c + len + 2;
        }
        return out;
    }
    function apply(parts, form) {
        var scripts = [];
        parts.forEach(function (p) {
            if (p.type === "updatePanel") { var e = document.getElementById(p.id); if (e) e.innerHTML = p.content; }
            else if (p.type === "hiddenField") {
                var h = document.getElementById(p.id);
                if (!h) { h = document.createElement("input"); h.type = "hidden"; h.id = h.name = p.id; form.append(h); }
                h.value = p.content;
            }
            else if (p.type === "scriptStartupBlock") scripts.push(p.content);
            else if (p.type === "pageTitle" && p.content) document.title = p.content;
            else if (p.type === "pageRedirect") location.href = p.content;
        });
        scripts.forEach(function (s) { var e = document.createElement("script"); e.textContent = s; document.body.append(e); e.remove(); });
    }
    function send(source) {
        var form = document.getElementById(state.form), body = new URLSearchParams(new FormData(form));
        body.append("__ASYNCPOST", "true");
        // Names the panel around the source, as ScriptManager expects: panel|source
        var target = source ? source.name : form.__EVENTTARGET.value, element = source || document.getElementsByName(target)[0] || document.getElementById(target.replace(/^ctl\d+\$/, "").replace(/\$/g, "_"));
        var inside = state.panels.filter(function (p) { var box = document.getElementById(p.client); return box && element && box.contains(element); })[0];
        body.append(state.manager, (inside && inside.children ? inside.id : state.manager) + "|" + target);
        if (source && source.name) body.append(source.name, source.value);
        if (controller) controller.abort();
        controller = new AbortController();
        fire("beginRequest");
        fetch(form.action, { method: "POST", body: body, signal: controller.signal, headers: { "X-MicrosoftAjax": "Delta=true", "Cache-Control": "no-cache" } })
            .then(function (r) { if (!r.ok) throw new Error("The server returned status " + r.status + "."); return r.text(); })
            .then(function (text) {
                apply(parse(text), form);
                controller = null;
                fire("endRequest");
                fire("pageLoaded");
            })
            .catch(function (error) {
                if (error.name === "AbortError") return;
                controller = null;
                fire("endRequest", { get_error: function () { return error; } });
                console.error(error);
            });
    }
    Sys.WebForms.PageRequestManager = {
        getInstance: function () { return manager; },
        _initialize: function (id, form, panels, asyncIds, syncIds) {
            var evens = function (l) { return l.filter(function (x, i) { return i % 2 === 0; }); };
            state = {
                manager: id, form: form, async: evens(asyncIds), sync: evens(syncIds),
                panels: evens(panels).map(function (p, i) { return { children: p[0] === "t", id: p.substring(1), client: panels[i * 2 + 1] }; })
            };
            document.addEventListener("click", function (e) { clicked = e.target.closest("input[type=submit],input[type=image],button"); }, true);
            document.getElementById(form).addEventListener("submit", function (e) {
                if (e.defaultPrevented) return;
                var source = e.submitter || clicked;
                if (source && isAsync(source.name)) { e.preventDefault(); send(source); }
            });
            var full = window.__doPostBack;
            window.__doPostBack = function (target, argument) {
                var f = document.getElementById(form);
                f.__EVENTTARGET.value = target;
                f.__EVENTARGUMENT.value = argument;
                if (isAsync(target)) send(null); else full(target, argument);
            };
        }
    };
    Sys.UI._UpdateProgress = function (p, element) {
        var timer;
        manager.add_beginRequest(function () { timer = setTimeout(function () { element.style.display = "block"; element.style.visibility = "visible"; }, p.displayAfter); });
        manager.add_endRequest(function () { clearTimeout(timer); if (p.dynamicLayout) element.style.display = "none"; else element.style.visibility = "hidden"; });
    };
    var timers = {};
    Sys.UI._Timer = function (p) { clearInterval(timers[p.uniqueID]); if (p.enabled) timers[p.uniqueID] = setInterval(function () { __doPostBack(p.uniqueID, ""); }, p.interval); };
})();
