//! Caches of the interpreter: what a metadata token means, which method a call reaches and how a frame starts.
//! Everything here is made once per token and lives as long as the process. What an assembly that loads later could
//! change is only kept together with the number of loaded assemblies (`epoch`).
use std::cell::Cell;
use std::sync::{Arc, OnceLock};

use rustc_hash::FxHashMap;

use crate::metadata::{MemberRef, MethodBody, MethodDef, MethodSig};
use crate::name;
use crate::text::{Name, Targs, STRUCT};
use crate::value::{ObjData, Value};
use crate::vm::Vm;

/// A method: assembly number and 0-based row of its MethodDef table.
pub type Target = (usize, usize);

/// A small value that only the thread with the turn reads and writes.
pub struct Turn<T: Copy>(Cell<T>);
// SAFETY: managed code runs one thread at a time (see threads.rs), and the lock that passes the turn on also orders
// the memory. Values are copied in and out, so nobody holds a reference into the cell.
unsafe impl<T: Copy> Sync for Turn<T> {}
unsafe impl<T: Copy> Send for Turn<T> {}
impl<T: Copy> Turn<T> {
    pub fn new(v: T) -> Self { Turn(Cell::new(v)) }
    pub fn get(&self) -> T { self.0.get() }
    pub fn set(&self, v: T) { self.0.set(v) }
}

enum Callee { Def(Arc<MethodDef>), Ref(Arc<MemberRef>) }

/// What the parameter and return types of a call into the framework ask for.
#[derive(Default)]
pub struct SigNeeds {
    /// Parameters that arrive as numbers but are Boolean, Char, StringComparison or SqlDbType
    pub convert: Vec<(usize, Name)>,
    /// `out` parameters that may receive an object
    pub outs: Vec<(usize, Name)>,
    pub ret: Name,
    pub ret_coerce: bool,
    pub ret_object: bool,
    /// Parameters whose type is a generic argument of the class: position and number of the argument
    pub class_params: Vec<(usize, usize)>,
}

impl SigNeeds {
    pub fn of(sig: &MethodSig) -> SigNeeds {
        let mut n = SigNeeds { ret: sig.ret_type, ..Default::default() };
        for (i, t) in sig.param_types.iter().enumerate() {
            if let Some(a) = t.strip_prefix('!').and_then(|a| a.parse().ok()) { n.class_params.push((i, a)); }
            if matches!(t.as_str(), "System.Data.SqlDbType" | "System.Boolean" | "System.Char" | "System.StringComparison") { n.convert.push((i, *t)); }
            if let Some(r) = t.strip_suffix('&') { if r == "System.Object" || r.starts_with('!') { n.outs.push((i, Name::new(r))); } }
        }
        n.ret_coerce = matches!(sig.ret_type.as_str(), "System.Boolean" | "System.Char");
        n.ret_object = sig.ret_type == "System.Object" || sig.ret_type.starts_with('!');
        n
    }
}

/// A framework member with a direct implementation. None: the general dispatch has to answer.
pub type Quick = fn(&mut Vm, &CallSite, &[Value]) -> Option<crate::bcl::Ret>;

/// The same without an argument list: the arguments stay on the stack of values from the given place on. The answer is
/// what the evaluation stack holds afterwards. None: nothing has happened yet, and the general way has to answer.
pub type Fast = fn(&mut Vm, &CallSite, usize) -> Option<Value>;

/// A generic argument list of a call: for the arguments of the running frame, the closed list.
type Closed = Turn<Option<(Targs, Targs, Targs)>>;

/// A method token of a call instruction.
pub struct CallSite {
    callee: Callee,
    pub asm: usize,
    pub def: Option<Target>,
    pub class: Name,
    pub name: Name,
    /// Generic arguments of the method and of the class as written. Open ones refer to the running method.
    pub spec_args: Targs,
    pub class_args: Targs,
    pub spec_open: bool,
    pub class_open: bool,
    /// The class belongs to the calling assembly.
    pub local: bool,
    pub is_virtual: bool,
    pub gen_arity: usize,
    pub argc: usize,
    pub has_this: bool,
    pub returns_void: bool,
    /// A constructor of a structure of the application, called on a variable
    pub struct_ctor: Turn<bool>,
    /// Row of the token in its table
    pub row: usize,
    pub needs: SigNeeds,
    pub quick: Option<Quick>,
    pub fast: Option<Fast>,
    /// The call read this field of an object of this class the last time.
    pub getter: Turn<Option<(Name, &'static Field)>>,
    class_closed: Closed,
    spec_closed: Closed,
    /// Class, its arguments and the owner of the method -> the arguments of the owner: the latest answer
    up: Turn<Option<(Name, Targs, Name, Targs)>>,
    /// Class of the receiver -> the method that runs: the latest answer, and all of them.
    last: Turn<Option<(Name, usize, Option<&'static Method>)>>,
    seen: std::sync::Mutex<FxHashMap<Name, (usize, Option<&'static Method>)>>,
    /// The method of a call that does not depend on the receiver.
    direct: Turn<Option<(usize, Option<&'static Method>)>>,
    /// The class that `newobj` makes
    pub made: Turn<Option<(usize, &'static Class)>>,
}

impl Method {
    /// Arguments and local variables
    pub fn slots(&self) -> usize { self.argc + self.locals.len() }
}

impl CallSite {
    pub fn sig(&self) -> &MethodSig { match &self.callee { Callee::Def(d) => &d.sig, Callee::Ref(r) => &r.sig } }
}

/// How objects of a class start.
pub struct Class {
    pub name: Name,
    /// The framework class behind it, for classes that derive from one with properties
    pub typed: Option<Value>,
    pub is_struct: bool,
    pub fields: usize,
}

/// The start value of a local variable.
pub enum Local {
    Same(Value),
    /// A structure of the application: every variable gets an object of its own.
    Struct(Name, Targs),
    Fresh(Name),
    /// The type depends on the arguments of the frame, or its assembly may still load.
    Open(Name, Turn<Option<(Targs, Targs, usize, &'static Local)>>),
}

/// Methods that need no frame of their own.
pub enum Shape {
    Normal,
    Empty,
    Constant(Value),
    Getter(&'static Field),
    /// `if (this.field) ...; return;`: nothing happens while the field is false or null.
    Guard(&'static Field),
    Setter(&'static Field),
}

/// A method that has run before.
pub struct Method {
    pub def: Arc<MethodDef>,
    pub target: Target,
    pub body: Option<Arc<MethodBody>>,
    pub argc: usize,
    pub generic_owner: bool,
    pub native: Option<fn(&mut Vm, &[Value]) -> Result<Option<Value>, String>>,
    pub locals: Vec<Local>,
    pub code: OnceLock<crate::exec::Code>,
    /// The static constructor of a class without generic arguments has run (or is running).
    pub ready: Turn<bool>,
    /// The same for a generic class: the arguments of the latest call
    ready_for: Turn<Option<Targs>>,
}

/// A field token.
pub struct Field {
    pub class: Name,
    pub name: Name,
    pub ty: Name,
    pub class_args: Targs,
    pub generic: bool,
    /// Loading the field may have to copy a structure.
    pub copies: bool,
    /// Where the field was in the last object
    pub hint: Turn<u32>,
    /// Number of the static field in `Vm::statics`, once its class is ready and has no generic arguments
    pub slot: Turn<Option<usize>>,
}

/// A type token.
pub struct TypeSite {
    pub name: Name,
    pub open: bool,
    pub tok: u32,
    /// Class of a value -> whether it is an instance: the latest answer
    last: Turn<Option<(Name, Targs, bool)>>,
}

#[derive(Default)]
pub struct Sites {
    calls: FxHashMap<(usize, u32), &'static CallSite>,
    methods: FxHashMap<Target, &'static Method>,
    fields: FxHashMap<(usize, u32), &'static Field>,
    types: FxHashMap<(usize, u32), &'static TypeSite>,
    classes: FxHashMap<Name, (usize, &'static Class)>,
    strings: FxHashMap<(usize, u32), Value>,
    locals: std::sync::Mutex<FxHashMap<(Name, usize), &'static Local>>,
}

/// Keeps something for the rest of the process. The number of tokens limits how much that can be.
fn forever<T>(v: T) -> &'static T { Box::leak(Box::new(v)) }

impl Vm {
    pub fn call_site(&mut self, asm: usize, token: u32) -> Result<&'static CallSite, String> {
        if let Some(s) = self.sites.calls.get(&(asm, token)) { return Ok(s); }
        let spec_args = if token >> 24 == 0x2B { Targs::new(&self.assemblies[asm].method_specs[(token & 0x00FF_FFFF) as usize - 1].type_args) } else { Targs::default() };
        let tok = self.unwrap_method_spec_in(asm, token);
        let row = (tok & 0x00FF_FFFF) as usize;
        let (callee, def, local, is_virtual) = match tok >> 24 {
            0x06 => {
                let d = self.assemblies[asm].method_defs[row - 1].clone();
                let v = d.flags & 0x40 != 0;
                (Callee::Def(d), Some((asm, row - 1)), true, v)
            }
            0x0A => {
                let r = self.assemblies[asm].member_refs[row - 1].clone();
                if !r.class_assembly.is_empty() { let _ = self.ensure_assembly(&r.class_assembly); }
                let local = r.class_assembly.is_empty();
                (Callee::Ref(r), None, local, true)
            }
            _ => return Err(format!("Unsupported call token 0x{:08X}", tok)),
        };
        let (class, name, class_args) = match &callee { Callee::Def(d) => (d.owner_type, d.name, Targs::default()), Callee::Ref(r) => (r.class_name, r.name, Targs::new(&r.class_args)) };
        let sig = match &callee { Callee::Def(d) => &d.sig, Callee::Ref(r) => &r.sig };
        let (has_this, returns_void) = (sig.has_this, sig.returns_void);
        let (needs, argc, gen_arity) = (SigNeeds::of(sig), sig.param_count + sig.has_this as usize, sig.generic_param_count.max(spec_args.len()));
        let site = forever(CallSite {
            callee, asm, def, class, name, spec_args, class_args, local, is_virtual, gen_arity, argc, has_this, returns_void, row, needs,
            struct_ctor: Turn::new(has_this && name == name!(".ctor") && class.has(STRUCT)),
            spec_open: spec_args.iter().any(|a| a.is_open()),
            class_open: class_args.iter().any(|a| a.is_open()),
            quick: if self.strict { crate::quick::find(&class, &name, argc) } else { None },
            fast: if self.strict { crate::quick::fast(&class, &name, argc) } else { None },
            getter: Turn::new(None),
            class_closed: Turn::new(None),
            spec_closed: Turn::new(None),
            up: Turn::new(None),
            last: Turn::new(None),
            seen: Default::default(),
            direct: Turn::new(None),
            made: Turn::new(None),
        });
        self.sites.calls.insert((asm, token), site);
        Ok(site)
    }

    fn epoch(&self) -> usize { self.assemblies.len() }

    /// Generic arguments of the class and of the method of a call from the running frame.
    #[inline]
    pub fn site_class_args(&self, s: &CallSite) -> Targs { if s.class_open { self.close_with(&s.class_args, &s.class_closed) } else { s.class_args } }
    #[inline]
    pub fn site_spec_args(&self, s: &CallSite) -> Targs { if s.spec_open { self.close_with(&s.spec_args, &s.spec_closed) } else { s.spec_args } }

    fn close_with(&self, open: &Targs, known: &Closed) -> Targs {
        let (t, m) = self.call_stack.last().map(|f| (f.type_args, f.method_type_args)).unwrap_or_default();
        if let Some((a, b, c)) = known.get() { if a == t && b == m { return c; } }
        let c = self.close(open);
        known.set(Some((t, m, c)));
        c
    }

    /// `targs_up` for a call. The arguments are never empty when the answer may still change.
    pub fn site_targs_up(&mut self, s: &CallSite, ty: Name, targs: Targs, owner: Name) -> Targs {
        if ty == owner { return targs; }
        if let Some((a, b, c, up)) = s.up.get() { if a == ty && b == targs && c == owner { return up; } }
        let up = self.targs_up(ty, targs, owner);
        if !up.is_empty() { s.up.set(Some((ty, targs, owner, up))); }
        up
    }

    /// The method that a virtual call reaches on an object of class `ty`. None: the class has no such method.
    pub fn virtual_method(&mut self, site: &'static CallSite, ty: Name) -> Option<&'static Method> {
        let epoch = self.epoch();
        // A method that was found stays; one that was missing may arrive with another assembly.
        if let Some((t, e, m)) = site.last.get() { if t == ty && (m.is_some() || e == epoch) { return m; } }
        let known = site.seen.lock().unwrap().get(&ty).copied().filter(|k| k.1.is_some() || k.0 == epoch).map(|k| k.1);
        let found = known.unwrap_or_else(|| {
            let t = self.find_virtual(site, ty);
            t.map(|t| self.method(t))
        });
        if known.is_none() { site.seen.lock().unwrap().insert(ty, (epoch, found)); }
        site.last.set(Some((ty, epoch, found)));
        found
    }

    fn find_virtual(&mut self, site: &CallSite, ty: Name) -> Option<Target> {
        let (name, sig, arity) = (site.name, site.sig(), Some(site.gen_arity));
        // `ICollection<JToken>.Add(!0)` means Add(JToken).
        let want: Vec<Name> = if site.class_open || site.class_args.is_empty() { sig.param_types.clone() } else {
            sig.param_types.iter().map(|t| if t.is_open() && !t.contains("!!") { crate::text::subst(*t, site.class_args, Targs::default()) } else { *t }).collect()
        };
        let mut found = None;
        let explicit = self.is_interface(&site.class);
        if site.class != ty && explicit { found = self.resolve_virtual_gen(&ty, &format!("{}.{}", site.class, name), sig.param_count, Some(&want), arity); }
        if found.is_none() && site.local { found = self.find_method_in_asm(site.asm, &ty, &name, sig.param_count, Some(&want), arity, explicit); }
        if found.is_none() { found = self.resolve_member(&ty, &name, sig.param_count, Some(&want), arity, explicit); }
        found
    }

    /// The method that the token itself names in another assembly or in this one.
    pub fn direct_method(&mut self, site: &'static CallSite) -> Option<&'static Method> {
        let epoch = self.epoch();
        if let Some((e, m)) = site.direct.get() { if m.is_some() || e == epoch { return m; } }
        let found = site.def.or_else(|| self.direct_target(site)).map(|t| self.method(t));
        // The assembly of the class may have come with the search.
        if site.has_this && site.name == name!(".ctor") && site.class.has(STRUCT) { site.struct_ctor.set(true); }
        site.direct.set(Some((self.epoch(), found)));
        found
    }

    pub fn direct_target(&mut self, site: &CallSite) -> Option<Target> {
        if !self.is_user_type(&site.class) { return None; }
        let (name, sig, arity) = (site.name, site.sig(), Some(site.gen_arity).filter(|_| site.name != ".ctor"));
        // Two assemblies may define a class of the same name; the reference says which one it means.
        let owner = match &site.callee { Callee::Ref(r) if !r.class_assembly.is_empty() => self.ensure_assembly(&r.class_assembly), _ => Some(site.asm).filter(|_| site.local) };
        let mut found = None;
        if let Some(o) = owner { found = self.find_method_in_asm(o, &site.class, &name, sig.param_count, Some(&sig.param_types), arity, true); }
        found.or_else(|| self.resolve_virtual_gen(&site.class, &name, sig.param_count, Some(&sig.param_types), arity))
    }

    pub fn method(&mut self, t: Target) -> &'static Method {
        if let Some(m) = self.sites.methods.get(&t) { return m; }
        let def = self.assemblies[t.0].method_defs[t.1].clone();
        let body = def.body();
        let locals = body.iter().flat_map(|b| &b.local_types).map(|t| {
            // The assembly of an unknown type may still load.
            if t.is_open() || !t.starts_with("System.") && !self.is_user_type(&t.plain()) { return Local::Open(*t, Turn::new(None)); }
            self.local(*t)
        }).collect();
        let m = forever(Method {
            target: t, body, locals,
            argc: def.sig.param_count + def.sig.has_this as usize,
            generic_owner: def.owner_type.contains('`'),
            native: crate::di::native(&def.owner_type, &def.name),
            code: OnceLock::new(),
            ready: Turn::new(def.name == ".cctor"),
            ready_for: Turn::new(None),
            def,
        });
        self.sites.methods.insert(t, m);
        m
    }

    pub fn method_ready(&mut self, m: &Method, type_args: Targs) -> Result<(), String> {
        if m.ready.get() { return Ok(()); }
        if !m.generic_owner { m.ready.set(true); }
        else if m.ready_for.get() == Some(type_args) { return Ok(()); }
        else { m.ready_for.set(Some(type_args)); }
        self.ensure_cctor_generic(m.def.owner_type, type_args)
    }

    /// How a variable of a closed type starts.
    fn local(&self, t: Name) -> Local {
        if t.plain().has(STRUCT) { return Local::Struct(t.plain(), Targs::of(&crate::metadata::generic_args(&t))); }
        match self.default_of(&t) { Value::Obj(_) => Local::Fresh(t), v => Local::Same(v) }
    }

    /// `local`, made once per type and number of loaded assemblies.
    fn known_local(&self, t: Name) -> &'static Local {
        let key = (t, self.epoch());
        if let Some(l) = self.sites.locals.lock().unwrap().get(&key) { return l; }
        let l = forever(self.local(t));
        self.sites.locals.lock().unwrap().insert(key, l);
        l
    }

    /// The start value of a local variable in the frame on top of the stack.
    pub fn start_local(&self, l: &Local) -> Value {
        match l {
            Local::Same(v) => v.clone(),
            Local::Struct(name, targs) => {
                let mut fields = crate::text::Fields::with_capacity(4);
                fields.append(name!("$struct"), Value::Bool(true));
                Value::obj(ObjData::Managed { type_name: *name, targs: *targs, fields })
            }
            Local::Fresh(t) => self.default_of(t),
            Local::Open(t, known) => {
                let (ta, ma) = self.call_stack.last().map(|f| (f.type_args, f.method_type_args)).unwrap_or_default();
                if let Some((a, b, e, l)) = known.get() { if a == ta && b == ma && e == self.epoch() { return self.start_local(l); } }
                let l = self.known_local(self.subst_name(*t));
                known.set(Some((ta, ma, self.epoch(), l)));
                self.start_local(l)
            }
        }
    }

    /// Whether a value of this static type can be a structure that loading has to copy.
    pub fn may_copy(&self, ty: Name) -> bool {
        let t = ty.plain();
        t.is_open() || t.has(STRUCT) || !t.starts_with("System.") && !self.is_user_type(&t)
    }

    pub fn field_site(&mut self, asm: usize, tok: u32) -> &'static Field {
        if let Some(f) = self.sites.fields.get(&(asm, tok)) { return f; }
        let row = ((tok & 0x00FF_FFFF) as usize).saturating_sub(1);
        let (class, name, ty, class_args) = match tok >> 24 {
            0x0A => match self.assemblies[asm].member_refs.get(row).cloned() {
                Some(m) => {
                    if !m.class_assembly.is_empty() { let _ = self.ensure_assembly(&m.class_assembly); }
                    (m.class_name, m.name, m.sig.ret_type, Targs::new(&m.class_args))
                }
                None => Default::default(),
            },
            _ => self.assemblies[asm].field_defs.get(row).map(|f| (f.owner_type, f.name, f.type_name, Targs::default())).unwrap_or_default(),
        };
        let generic = !class_args.is_empty() || tok >> 24 != 0x0A && class.contains('`');
        let f = forever(Field { copies: self.may_copy(ty), class, name, ty, class_args, generic, hint: Turn::new(0), slot: Turn::new(None) });
        self.sites.fields.insert((asm, tok), f);
        f
    }

    /// Generic arguments of the class that holds a static field.
    pub fn field_args(&self, f: &Field) -> Targs {
        if !f.generic { return Targs::default(); }
        if !f.class_args.is_empty() { return self.close(&f.class_args); }
        self.call_stack.last().map(|fr| fr.type_args).unwrap_or_default()
    }

    /// The value of a field that nothing has assigned.
    pub fn field_default(&self, f: &Field) -> Value { self.start_local(self.known_local(self.subst_name(f.ty))) }

    pub fn type_site(&mut self, asm: usize, tok: u32) -> &'static TypeSite {
        if let Some(t) = self.sites.types.get(&(asm, tok)) { return t; }
        let (name, dep) = self.assemblies[asm].resolve_type_token_with_asm(tok);
        if !dep.is_empty() { let _ = self.ensure_assembly(&dep); }
        let t = forever(TypeSite { open: name.starts_with('!'), name, tok, last: Turn::new(None) });
        self.sites.types.insert((asm, tok), t);
        t
    }

    /// isinst and castclass for an object. None: the general test has to decide.
    pub fn quick_instance(&self, site: &TypeSite, v: &Value) -> Option<bool> {
        let Value::Obj(o) = v else { return None };
        let (ty, targs) = match &*o.lock().unwrap() { ObjData::Managed { type_name, targs, .. } => (*type_name, *targs), _ => return None };
        // `is_instance` knows what an ordered sequence can be.
        if ty == name!("System.Linq.IOrderedEnumerable`1") { return None; }
        if let Some((t, a, yes)) = site.last.get() { if t == ty && a == targs { return Some(yes); } }
        let yes = if site.tok >> 24 != 0x1B { site.name.is_empty() || self.is_named(ty, site.name) } else {
            let target = self.full_type(site.tok, if site.open { self.subst_name(site.name).plain() } else { site.name });
            let yes = self.is_instance(v, &target);
            // Inside a generic method the token means another type each time.
            if site.open || self.cur_asm().type_spec_args.get((site.tok & 0x00FF_FFFF) as usize - 1).is_some_and(|a| a.iter().any(|t| t.is_open())) { return Some(yes); }
            yes
        };
        site.last.set(Some((ty, targs, yes)));
        Some(yes)
    }

    pub fn class(&mut self, ty: Name) -> &'static Class {
        let epoch = self.epoch();
        if let Some((e, c)) = self.sites.classes.get(&ty) { if *e == epoch || self.bases.has(ty) { return c; } }
        let base = self.framework_base(&ty);
        // The instance fields of the class and its bases: most objects assign them all.
        let (mut fields, mut cur) = (0, ty);
        while let Some(&a) = self.type_to_asm.at(cur) {
            let asm = &self.assemblies[a];
            let Some(&t) = asm.type_by_name.at(cur) else { break };
            let td = &asm.type_defs[t];
            fields += (td.field_list..td.field_end).filter(|f| asm.field_defs[f - 1].flags & 0x10 == 0).count();
            cur = self.bases.at(cur).copied().unwrap_or_default().plain();
        }
        let typed = crate::webforms::types::get(&base).map(|_| Value::str(base));
        let is_struct = ty.has(STRUCT);
        let c = forever(Class { name: ty, fields: fields + typed.is_some() as usize + is_struct as usize, typed, is_struct });
        self.sites.classes.insert(ty, (epoch, c));
        c
    }

    pub fn literal(&mut self, asm: usize, tok: u32) -> Value {
        if let Some(v) = self.sites.strings.get(&(asm, tok)) { return v.clone(); }
        let v = Value::str(self.assemblies[asm].read_user_string(tok));
        self.sites.strings.insert((asm, tok), v.clone());
        v
    }
}

/// The class of an object that can have methods in IL.
pub fn class_of(v: &Value) -> Option<Name> {
    match v {
        Value::Obj(o) => match &*o.lock().unwrap() {
            ObjData::Managed { type_name, .. } => Some(*type_name),
            // Only classes of the application have methods in IL.
            ObjData::Exception { type_name, .. } => Some(Name::new(type_name)),
            _ => None,
        },
        Value::Enum(t, _) => Some(*t),
        _ => None,
    }
}

/// Whether the constructor call only reaches System.Object.
pub fn is_object_ctor(site: &CallSite) -> bool { site.name == name!(".ctor") && site.class == name!("System.Object") }
