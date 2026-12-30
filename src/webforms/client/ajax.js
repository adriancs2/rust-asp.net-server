// The parts of the ASP.NET AJAX client API that server controls and libraries call: types, components, DOM events and
// partial rendering for UpdatePanel, UpdateProgress and Timer.
(function () {
    var Sys = window.Sys = window.Sys || {};
    Sys.WebForms = Sys.WebForms || {};
    Sys.UI = Sys.UI || {};
    // ---- Types: the members that scripts call on functions ----
    var types = {}, F = Function.prototype;
    window.Type = Function;
    function own(o, members) { Object.keys(members).forEach(function (n) { if (!(n in o)) Object.defineProperty(o, n, { value: members[n], writable: true, configurable: true }); }); }
    own(F, {
        registerClass: function (name, base, first) {
            this.__typeName = name; this.__baseType = base || null; this.__interfaces = first ? Array.prototype.slice.call(arguments, 2) : []; this.__class = true;
            this.prototype.constructor = this;
            if (base) Object.setPrototypeOf(this.prototype, base.prototype);
            types[name] = this;
            return this;
        },
        registerInterface: function (name) { this.__typeName = name; this.__interface = true; types[name] = this; return this; },
        registerEnum: function (name, flags) {
            var values = this.prototype;
            Object.keys(values).forEach(function (k) { this[k] = values[k]; }, this);
            this.__typeName = name; this.__enum = true; this.__flags = !!flags;
            this.parse = function (t, ignoreCase) {
                var out = 0;
                String(t).split(flags ? "," : "\u0000").forEach(function (p) {
                    var k = Object.keys(values).filter(function (k) { return k === p.trim() || ignoreCase && k.toLowerCase() === p.trim().toLowerCase(); })[0];
                    if (k === undefined) throw new Error("'" + t + "' is not a valid value for enum " + name + ".");
                    out |= values[k];
                });
                return out;
            };
            this.toString = function (v) { if (v === undefined) return name; return Object.keys(values).filter(function (k) { return values[k] === v; })[0] || ""; };
            types[name] = this;
        },
        initializeBase: function (instance, args) { if (this.__baseType) this.__baseType.apply(instance, args || []); return instance; },
        callBaseMethod: function (instance, name, args) { var m = this.getBaseMethod(instance, name); if (m) return args ? m.apply(instance, args) : m.apply(instance); },
        getBaseMethod: function (instance, name) { var m = this.__baseType && this.__baseType.prototype[name]; return typeof m === "function" ? m : null; },
        getBaseType: function () { return this.__baseType || null; },
        getName: function () { return this.__typeName || this.name || ""; },
        getInterfaces: function () { var all = [], t = this; while (t) { (t.__interfaces || []).forEach(function (i) { if (all.indexOf(i) < 0) all.push(i); }); t = t.__baseType; } return all; },
        inheritsFrom: function (parent) { var t = this.__baseType; while (t) { if (t === parent) return true; t = t.__baseType; } return false; },
        implementsInterface: function (i) { return this.getInterfaces().indexOf(i) >= 0; },
        isImplementedBy: function (o) { return o != null && !!o.constructor.implementsInterface && o.constructor.implementsInterface(this); },
        isInstanceOfType: function (o) { return o != null && (o instanceof this || Object(o) instanceof this || o.constructor === this || this.isImplementedBy(o)); },
        resolveInheritance: function () { }
    });
    own(Function, {
        createDelegate: function (instance, method) { return function () { return method.apply(instance, arguments); }; },
        createCallback: function (method, context) { return function () { return method.apply(this, Array.prototype.slice.call(arguments).concat([context])); }; },
        emptyFunction: function () { },
        parse: function (name) { return types[name] || String(name).split(".").reduce(function (o, k) { return o && o[k]; }, window) || null; },
        isNamespace: function (o) { return !!o && !!o.__namespace; },
        registerNamespace: function (path) {
            path.split(".").reduce(function (o, k) { var n = o[k] = o[k] || {}; if (!n.__namespace) n.__namespace = true; return n; }, window);
        }
    });
    own(Object, { getType: function (o) { return o.constructor; }, getTypeName: function (o) { return o.constructor.getName(); } });
    own(String, {
        isNullOrEmpty: function (s) { return !s; },
        format: function (text) { var a = arguments; return String(text).replace(/\{\{|\}\}|\{(\d+)(?::([^}]*))?\}/g, function (m, i) { if (m === "{{") return "{"; if (m === "}}") return "}"; var v = a[+i + 1]; return v == null ? "" : String(v); }); }
    });
    own(Array, {
        add: function (l, x) { l.push(x); }, addRange: function (l, x) { l.push.apply(l, x); }, clear: function (l) { l.length = 0; }, clone: function (l) { return l.slice(); },
        contains: function (l, x) { return l.indexOf(x) >= 0; }, indexOf: function (l, x, from) { return l.indexOf(x, from); }, forEach: function (l, f, me) { Array.prototype.forEach.call(l, f, me); },
        insert: function (l, i, x) { l.splice(i, 0, x); }, dequeue: function (l) { return l.shift(); }, enqueue: function (l, x) { l.push(x); }, removeAt: function (l, i) { l.splice(i, 1); },
        remove: function (l, x) { var i = l.indexOf(x); if (i >= 0) l.splice(i, 1); return i >= 0; }
    });
    own(Error, { create: function (message, info) { var e = new Error(message); Object.assign(e, info || {}); return e; } });

    Sys.__namespace = Sys.UI.__namespace = Sys.WebForms.__namespace = true;
    (function () {
        var ua = navigator.userAgent, b = Sys.Browser = { InternetExplorer: {}, Firefox: {}, Safari: {}, Opera: {}, agent: null, hasDebuggerStatement: true, name: navigator.appName, version: parseFloat(navigator.appVersion) };
        var m = /AppleWebKit\/(\d+(?:\.\d+)?)/.exec(ua);
        if (m) { b.agent = b.Safari; b.name = "Safari"; b.version = parseFloat(m[1]); } else if ((m = /Firefox\/(\d+\.\d+)/.exec(ua))) { b.agent = b.Firefox; b.name = "Firefox"; b.version = parseFloat(m[1]); }
    })();
    (Sys.IDisposable = function () { }).registerInterface("Sys.IDisposable");
    (Sys.EventArgs = function () { }).registerClass("Sys.EventArgs");
    Sys.EventArgs.Empty = new Sys.EventArgs();
    Sys.CancelEventArgs = function () { this._cancel = false; };
    Sys.CancelEventArgs.prototype = { get_cancel: function () { return this._cancel; }, set_cancel: function (v) { this._cancel = v; } };
    Sys.CancelEventArgs.registerClass("Sys.CancelEventArgs", Sys.EventArgs);
    Sys.EventHandlerList = function () { this._list = {}; };
    Sys.EventHandlerList.prototype = {
        addHandler: function (id, f) { (this._list[id] = this._list[id] || []).push(f); },
        removeHandler: function (id, f) { if (this._list[id]) Array.remove(this._list[id], f); },
        getHandler: function (id) { var l = this._list[id]; return l && l.length ? function (sender, args) { l.slice().forEach(function (f) { f(sender, args); }); } : null; }
    };
    Sys.EventHandlerList.registerClass("Sys.EventHandlerList");
    Sys.StringBuilder = function (t) { this._parts = t == null ? [] : [String(t)]; };
    Sys.StringBuilder.prototype = {
        append: function (t) { this._parts.push(t == null ? "" : String(t)); return this; }, appendLine: function (t) { return this.append(t).append("\r\n"); }, clear: function () { this._parts = []; },
        isEmpty: function () { return !this._parts.join(""); }, toString: function (separator) { return this._parts.join(separator || ""); }
    };
    Sys.StringBuilder.registerClass("Sys.StringBuilder");
    Sys.Serialization = { __namespace: true };
    (Sys.Serialization.JavaScriptSerializer = function () { }).registerClass("Sys.Serialization.JavaScriptSerializer");
    Sys.Serialization.JavaScriptSerializer.serialize = function (o) {
        return JSON.stringify(o, function (k, v) { return this[k] instanceof Date ? "\u0001Date(" + this[k].getTime() + ")\u0001" : v; }).replace(/\\u0001Date\((-?\d+)\)\\u0001/g, "\\/Date($1)\\/");
    };
    Sys.Serialization.JavaScriptSerializer.deserialize = function (text) {
        if (!text) throw new Error("Cannot deserialize. The data does not correspond to valid JSON.");
        return JSON.parse(text, function (k, v) { var m = typeof v === "string" && /^\/Date\((-?\d+)(?:[-+]\d{4})?\)\/$/.exec(v); return m ? new Date(+m[1]) : v; });
    };

    // ---- Components, controls and DOM events ----
    Sys.Component = function () { if (Sys.Application._parts) Sys.Application._parts.push(this); };
    Sys.Component.prototype = {
        _id: null, _initialized: false, _updating: false,
        get_events: function () { return this._events || (this._events = new Sys.EventHandlerList()); },
        get_id: function () { return this._id; }, set_id: function (v) { this._id = v; },
        get_isInitialized: function () { return this._initialized; }, get_isUpdating: function () { return this._updating; },
        add_disposing: function (f) { this.get_events().addHandler("disposing", f); }, remove_disposing: function (f) { this.get_events().removeHandler("disposing", f); },
        add_propertyChanged: function (f) { this.get_events().addHandler("propertyChanged", f); }, remove_propertyChanged: function (f) { this.get_events().removeHandler("propertyChanged", f); },
        raisePropertyChanged: function (name) { var h = this.get_events().getHandler("propertyChanged"); if (h) h(this, { get_propertyName: function () { return name; } }); },
        beginUpdate: function () { this._updating = true; }, endUpdate: function () { this._updating = false; if (!this._initialized) this.initialize(); this.updated(); }, updated: function () { },
        initialize: function () { this._initialized = true; },
        dispose: function () { var h = this.get_events().getHandler("disposing"); if (h) h(this, Sys.EventArgs.Empty); this._events = null; Sys.Application.removeComponent(this); }
    };
    Sys.Component.registerClass("Sys.Component", null, Sys.IDisposable);
    (Sys.UI.VisibilityMode = function () { }).prototype = { hide: 0, collapse: 1 };
    Sys.UI.VisibilityMode.registerEnum("Sys.UI.VisibilityMode");
    Sys.UI.Control = function (element) { Sys.UI.Control.initializeBase(this); this._element = element; if (element) element.control = this; };
    Sys.UI.Control.prototype = {
        get_element: function () { return this._element; },
        get_id: function () { return this._element ? this._element.id : ""; }, set_id: function () { throw new Error("The id of a control is the id of its element."); },
        get_visible: function () { return Sys.UI.DomElement.getVisible(this._element); }, set_visible: function (v) { Sys.UI.DomElement.setVisible(this._element, v); },
        addCssClass: function (c) { Sys.UI.DomElement.addCssClass(this._element, c); }, removeCssClass: function (c) { Sys.UI.DomElement.removeCssClass(this._element, c); }, toggleCssClass: function (c) { Sys.UI.DomElement.toggleCssClass(this._element, c); },
        onBubbleEvent: function () { return false; }, raiseBubbleEvent: function (source, args) { var e = this._element && this._element.parentNode; while (e) { if (e.control && e.control.onBubbleEvent(source, args)) return; e = e.parentNode; } },
        dispose: function () { Sys.UI.Control.callBaseMethod(this, "dispose"); if (this._element) { this._element.control = undefined; this._element = null; } }
    };
    Sys.UI.Control.registerClass("Sys.UI.Control", Sys.Component);
    Sys.UI.Behavior = function (element) { Sys.UI.Behavior.initializeBase(this); this._element = element; (element._behaviors = element._behaviors || []).push(this); };
    Sys.UI.Behavior.prototype = {
        _name: null, get_element: function () { return this._element; }, get_name: function () { return this._name || this.constructor.getName().split(".").pop(); }, set_name: function (v) { this._name = v; },
        get_id: function () { return this._id || (this._element.id ? this._element.id + "$" + this.get_name() : ""); },
        dispose: function () { Sys.UI.Behavior.callBaseMethod(this, "dispose"); if (this._element) { Array.remove(this._element._behaviors || [], this); this._element = null; } }
    };
    Sys.UI.Behavior.registerClass("Sys.UI.Behavior", Sys.Component);
    Sys.UI.Point = function (x, y) { this.x = x; this.y = y; };
    Sys.UI.Point.registerClass("Sys.UI.Point");
    Sys.UI.Bounds = function (x, y, width, height) { this.x = x; this.y = y; this.width = width; this.height = height; };
    Sys.UI.Bounds.registerClass("Sys.UI.Bounds");
    Sys.UI.DomElement = {
        getElementById: function (id, within) { return within ? within.querySelector("#" + CSS.escape(id)) : document.getElementById(id); },
        addCssClass: function (e, c) { e.classList.add.apply(e.classList, c.split(/\s+/).filter(Boolean)); }, removeCssClass: function (e, c) { e.classList.remove.apply(e.classList, c.split(/\s+/).filter(Boolean)); },
        containsCssClass: function (e, c) { return e.classList.contains(c); }, toggleCssClass: function (e, c) { e.classList.toggle(c); },
        getLocation: function (e) { var r = e.getBoundingClientRect(); return new Sys.UI.Point(Math.round(r.left + window.pageXOffset), Math.round(r.top + window.pageYOffset)); },
        getBounds: function (e) { var p = this.getLocation(e); return new Sys.UI.Bounds(p.x, p.y, e.offsetWidth || 0, e.offsetHeight || 0); },
        setLocation: function (e, x, y) { e.style.position = "absolute"; e.style.left = x + "px"; e.style.top = y + "px"; },
        getVisible: function (e) { var s = this._getCurrentStyle(e); return !s || s.visibility !== "hidden" && s.display !== "none"; }, setVisible: function (e, v) { e.style.visibility = v ? "visible" : "hidden"; if (v) { if (e.style.display === "none") e.style.display = ""; } },
        _getCurrentStyle: function (e) { return e && e.nodeType === 1 ? window.getComputedStyle(e, null) : null; }
    };
    Sys.UI.DomEvent = function (e) {
        this.rawEvent = e; this.type = e.type; this.target = e.target; this.button = e.button; this.altKey = e.altKey; this.ctrlKey = e.ctrlKey; this.shiftKey = e.shiftKey; this.keyCode = this.charCode = e.keyCode || e.charCode;
        this.clientX = e.clientX; this.clientY = e.clientY; this.screenX = e.screenX; this.screenY = e.screenY; this.offsetX = e.offsetX; this.offsetY = e.offsetY;
    };
    Sys.UI.DomEvent.prototype = { preventDefault: function () { this.rawEvent.preventDefault(); }, stopPropagation: function () { this.rawEvent.stopPropagation(); } };
    Sys.UI.DomEvent.registerClass("Sys.UI.DomEvent");
    window.$addHandler = Sys.UI.DomEvent.addHandler = function (e, name, f) { var w = function (raw) { return f.call(e, new Sys.UI.DomEvent(raw || window.event)); }; (e._handlers = e._handlers || []).push({ name: name, f: f, w: w }); e.addEventListener(name, w, false); };
    window.$addHandlers = Sys.UI.DomEvent.addHandlers = function (e, events, owner) { Object.keys(events).forEach(function (n) { window.$addHandler(e, n, owner ? Function.createDelegate(owner, events[n]) : events[n]); }); };
    window.$removeHandler = Sys.UI.DomEvent.removeHandler = function (e, name, f) { (e._handlers || []).slice().forEach(function (h) { if (h.name === name && h.f === f) { e.removeEventListener(name, h.w, false); Array.remove(e._handlers, h); } }); };
    window.$clearHandlers = Sys.UI.DomEvent.clearHandlers = function (e) { (e._handlers || []).forEach(function (h) { e.removeEventListener(h.name, h.w, false); }); e._handlers = null; };

    var inits = [], loads = [], unloads = [], loaded = false;
    window.$get = function (id, within) { return Sys.UI.DomElement.getElementById(id, within); };
    window.$find = function (id, within) { return Sys.Application.findComponent(id, within); };
    window.$create = function (type, props, events, refs, element) {
        if (type.__plain) return new type(props, element);
        var c = element ? new type(element) : new type();
        c.beginUpdate();
        Object.keys(props || {}).forEach(function (k) { if (typeof c["set_" + k] === "function") c["set_" + k](props[k]); else c[k] = props[k]; });
        Object.keys(events || {}).forEach(function (k) { c["add_" + k](events[k]); });
        if (c.get_id()) Sys.Application.addComponent(c);
        Object.keys(refs || {}).forEach(function (k) { c["set_" + k](window.$find(refs[k])); });
        c.endUpdate();
        return c;
    };
    function raiseLoad(partial) { var e = { get_isPartialLoad: function () { return partial; }, get_components: function () { return Sys.Application.getComponents(); } }; if (typeof window.pageLoad === "function") window.pageLoad(Sys.Application, e); loads.slice().forEach(function (f) { f(Sys.Application, e); }); }
    Sys.Application = {
        _parts: [], _components: {},
        add_init: function (f) { if (loaded) f(Sys.Application, Sys.EventArgs.Empty); else inits.push(f); }, remove_init: function (f) { Array.remove(inits, f); },
        add_load: function (f) { loads.push(f); if (loaded) f(Sys.Application, { get_isPartialLoad: function () { return false; }, get_components: function () { return []; } }); }, remove_load: function (f) { Array.remove(loads, f); },
        add_unload: function (f) { unloads.push(f); }, remove_unload: function (f) { Array.remove(unloads, f); },
        initialize: function () { }, notifyScriptLoaded: function () { }, get_isInitialized: function () { return loaded; }, get_isCreatingComponents: function () { return false; },
        addComponent: function (c) { this._components[c.get_id()] = c; }, removeComponent: function (c) { var id = c.get_id && c.get_id(); if (id && this._components[id] === c) delete this._components[id]; Array.remove(this._parts, c); },
        findComponent: function (id, within) { if (within) return within[id] || null; return this._components[id] || null; },
        getComponents: function () { var all = this._components; return Object.keys(all).map(function (k) { return all[k]; }); }
    };
    document.addEventListener("DOMContentLoaded", function () { loaded = true; inits.forEach(function (f) { f(Sys.Application, Sys.EventArgs.Empty); }); raiseLoad(false); });
    window.addEventListener("pagehide", function () { unloads.forEach(function (f) { f(Sys.Application, Sys.EventArgs.Empty); }); });

    var handlers = { initializeRequest: [], beginRequest: [], pageLoading: [], pageLoaded: [], endRequest: [] };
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
                raiseLoad(true);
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
    (Sys.UI._UpdateProgress = function (p, element) {
        var timer;
        manager.add_beginRequest(function () { timer = setTimeout(function () { element.style.display = "block"; element.style.visibility = "visible"; }, p.displayAfter); });
        manager.add_endRequest(function () { clearTimeout(timer); if (p.dynamicLayout) element.style.display = "none"; else element.style.visibility = "hidden"; });
    }).__plain = true;
    var timers = {};
    (Sys.UI._Timer = function (p) { clearInterval(timers[p.uniqueID]); if (p.enabled) timers[p.uniqueID] = setInterval(function () { __doPostBack(p.uniqueID, ""); }, p.interval); }).__plain = true;
})();
