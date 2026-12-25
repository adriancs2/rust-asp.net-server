use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::jit::{try_compile_method, CompiledMethod};
use crate::metadata::{strip_args, Assembly, EhClause, MethodDef, MethodSig};
use crate::shims::dispatch_external;
use crate::value::{ObjData, RefTarget, Value};
use crate::webforms::types;

/// Prefix of an error that represents a managed exception: `__MANAGED_EX__:Type|message`.
pub const EX: &str = "__MANAGED_EX__:";
/// Raised by Response.End and Response.Redirect. Managed code cannot catch it.
pub const ABORT: &str = "__ABORT__";

pub fn throw<T>(type_name: &str, msg: impl AsRef<str>) -> Result<T, String> {
    Err(format!("{}{}|{}", EX, type_name, msg.as_ref()))
}

pub struct Frame {
    pub asm_id: usize,
    pub has_this: bool,
    pub args: Vec<Value>,
    pub locals: Vec<Value>,
}

pub struct Vm {
    pub asm: Arc<Assembly>,
    pub assemblies: Vec<Arc<Assembly>>,
    pub asm_by_name: HashMap<String, usize>,
    pub failed_assemblies: HashSet<String>,
    pub type_to_asm: HashMap<String, usize>,
    pub bin_dirs: Vec<PathBuf>,
    pub app_root: PathBuf,
    pub statics: HashMap<(String, String), Value>,
    pub initialized_types: HashSet<String>,
    pub http_items: HashMap<String, Value>,
    pub request_completed: bool,
    pub last_exception: Option<(String, Value)>,
    pub call_stack: Vec<Frame>,
    pub jit_enabled: bool,
    pub jit_cache: HashMap<(usize, usize), Option<Arc<CompiledMethod>>>,
    pub jit_handles: Vec<Value>,
    pub jit_hits: u64,
    /// Classic Web Forms mode: null references, bad casts and bad indexes raise the .NET exceptions.
    pub strict: bool,
    /// Coverage mode: a missing shim is recorded and returns null instead of failing the request.
    pub soft: bool,
    pub missing: HashMap<String, u32>,
    /// Prints the managed call chain of every error (RUST_ASPNET_TRACE=1).
    pub trace_errors: bool,
    /// External members that ran, with call and failure counts (filled in coverage mode).
    pub trace: Option<HashMap<(String, String), (u32, u32)>>,
    /// Rows of the MemberRef table that executed (filled in coverage mode).
    pub ran_refs: HashSet<usize>,
    pub web: crate::webforms::WebState,
    bases: HashMap<String, String>,
    structs: HashSet<String>,
    interfaces: HashMap<String, Vec<String>>,
    virtual_cache: HashMap<String, Option<(usize, usize)>>,
}

enum Then {
    Goto(usize),
    Catch(usize, Value),
    Raise(String),
}

struct Pending {
    finals: Vec<usize>,
    then: Then,
}

impl Vm {
    pub fn new(asm: Arc<Assembly>, app_root: PathBuf) -> Self {
        let mut asm_by_name = HashMap::new();
        if !asm.name.is_empty() {
            asm_by_name.insert(asm.name.to_ascii_lowercase(), 0);
        }
        let mut bin_dirs = Vec::new();
        let bin = app_root.join("bin");
        if bin.is_dir() {
            bin_dirs.push(bin);
        }
        let mut vm = Vm {
            asm: Arc::clone(&asm),
            assemblies: vec![asm],
            asm_by_name,
            failed_assemblies: HashSet::new(),
            type_to_asm: HashMap::new(),
            bin_dirs,
            app_root,
            statics: HashMap::new(),
            initialized_types: HashSet::new(),
            http_items: HashMap::new(),
            request_completed: false,
            last_exception: None,
            call_stack: Vec::new(),
            jit_enabled: false,
            jit_cache: HashMap::new(),
            jit_handles: Vec::new(),
            jit_hits: 0,
            strict: false,
            soft: false,
            missing: HashMap::new(),
            trace_errors: std::env::var_os("RUST_ASPNET_TRACE").is_some(),
            trace: None,
            ran_refs: HashSet::new(),
            web: Default::default(),
            bases: HashMap::new(),
            structs: HashSet::new(),
            interfaces: HashMap::new(),
            virtual_cache: HashMap::new(),
        };
        vm.register_assembly_types(0);
        vm
    }

    pub fn add_probe_dir(&mut self, dir: PathBuf) {
        if dir.is_dir() && !self.bin_dirs.iter().any(|d| d == &dir) {
            self.bin_dirs.push(dir);
        }
    }

    pub fn cur_asm_id(&self) -> usize {
        self.call_stack.last().map(|f| f.asm_id).unwrap_or(0)
    }

    pub fn cur_asm(&self) -> &Arc<Assembly> {
        &self.assemblies[self.cur_asm_id()]
    }

    pub fn find_method(&self, type_name: &str, method_name: &str) -> Option<(usize, usize)> {
        let &asm_id = self.type_to_asm.get(type_name)?;
        let m_idx = self.assemblies[asm_id].find_method(type_name, method_name)?;
        Some((asm_id, m_idx))
    }

    /// True for framework and natively-shimmed libraries that should keep using Rust shims
    /// instead of executing their .NET DLL bytecode.
    fn is_shimmed_assembly(lower: &str) -> bool {
        lower == "mscorlib"
            || lower == "netstandard"
            || lower == "system"
            || lower.starts_with("system.")
            || lower.starts_with("microsoft.")
            || lower == "newtonsoft.json"
    }

    fn register_assembly_types(&mut self, asm_id: usize) {
        let asm = Arc::clone(&self.assemblies[asm_id]);
        let mut base_asm_refs = Vec::new();
        for td in &asm.type_defs {
            let row = td.extends >> 2;
            let tok = [0x0200_0000u32, 0x0100_0000, 0x1B00_0000, 0][(td.extends & 3) as usize] | row;
            let (base_name, base_asm) = asm.resolve_type_token_with_asm(tok);
            self.type_to_asm.entry(td.full_name.clone()).or_insert(asm_id);
            self.bases.insert(td.full_name.clone(), base_name.clone());
            if base_name == "System.ValueType" {
                self.structs.insert(td.full_name.clone());
            }
            if !base_asm.is_empty() && !Self::is_shimmed_assembly(&base_asm.to_ascii_lowercase()) {
                base_asm_refs.push(base_asm);
            }
        }
        for (ty, ifaces) in &asm.interfaces {
            self.interfaces.entry(ty.clone()).or_default().extend(ifaces.iter().cloned());
        }
        self.virtual_cache.clear();
        // Ensure direct non-shimmed base-class assemblies are loaded so inheritance chains are complete.
        for dep in base_asm_refs {
            let _ = self.ensure_assembly(&dep);
        }
    }

    /// Dynamically loads a dependency DLL by simple assembly name from `bin_dirs` on first use.
    pub fn ensure_assembly(&mut self, asm_name: &str) -> Option<usize> {
        let name = asm_name.split(',').next().unwrap_or("").trim();
        if name.is_empty() {
            return None;
        }
        let lower = name.to_ascii_lowercase();
        if let Some(&id) = self.asm_by_name.get(&lower) {
            return Some(id);
        }
        if Self::is_shimmed_assembly(&lower) || self.failed_assemblies.contains(&lower) {
            return None;
        }
        let target_file = format!("{}.dll", lower);
        let mut found_path: Option<PathBuf> = None;
        for dir in &self.bin_dirs {
            let direct = dir.join(format!("{}.dll", name));
            if direct.is_file() {
                found_path = Some(direct);
                break;
            }
            if let Ok(rd) = std::fs::read_dir(dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                            if fname.to_ascii_lowercase() == target_file {
                                found_path = Some(p);
                                break;
                            }
                        }
                    }
                }
            }
            if found_path.is_some() {
                break;
            }
        }
        let Some(path) = found_path else {
            self.failed_assemblies.insert(lower);
            return None;
        };
        match Assembly::load(&path) {
            Ok(dep) => {
                let asm_id = self.assemblies.len();
                println!(
                    "Dynamically loaded dependency: {} ({} types, {} methods) from {}",
                    dep.name,
                    dep.type_defs.len(),
                    dep.method_defs.len(),
                    path.display()
                );
                let real_lower = dep.name.to_ascii_lowercase();
                self.assemblies.push(Arc::new(dep));
                self.asm_by_name.insert(lower, asm_id);
                if !real_lower.is_empty() {
                    self.asm_by_name.insert(real_lower, asm_id);
                }
                self.register_assembly_types(asm_id);
                Some(asm_id)
            }
            Err(_) => {
                self.failed_assemblies.insert(lower);
                None
            }
        }
    }

    pub fn compile_all_eligible_jit(&mut self) -> Vec<Arc<CompiledMethod>> {
        let mut compiled = Vec::new();
        for asm_id in 0..self.assemblies.len() {
            let asm = Arc::clone(&self.assemblies[asm_id]);
            for m_idx in 0..asm.method_defs.len() {
                let md = &asm.method_defs[m_idx];
                if let Ok(cm) = try_compile_method(&asm, md) {
                    let arc = Arc::new(cm);
                    self.jit_cache.insert((asm_id, m_idx), Some(Arc::clone(&arc)));
                    compiled.push(arc);
                } else {
                    self.jit_cache.insert((asm_id, m_idx), None);
                }
            }
        }
        compiled
    }

    // ---- Types ----

    pub fn base_of(&self, ty: &str) -> Option<String> {
        self.bases.get(ty).cloned().or_else(|| types::get(ty).map(|t| t.base.clone())).filter(|b| !b.is_empty())
    }

    pub fn is_user_type(&self, ty: &str) -> bool {
        self.bases.contains_key(ty)
    }

    /// The nearest framework class of a user type: `ClassASPNET.GridPage` -> `System.Web.UI.Page`.
    pub fn framework_base(&self, ty: &str) -> String {
        let mut cur = ty.to_string();
        while let Some(b) = self.bases.get(&cur) {
            cur = b.clone();
        }
        cur
    }

    pub fn is_type(&self, ty: &str, target: &str) -> bool {
        let target = strip_args(target);
        let mut cur = ty.to_string();
        loop {
            if cur == target || target == "System.Object" {
                return true;
            }
            if let Some(list) = self.interfaces.get(&cur) {
                if list.iter().any(|i| strip_args(i) == target || self.is_type(i, target)) {
                    return true;
                }
            }
            match self.bases.get(&cur) {
                Some(b) if !b.is_empty() => cur = b.clone(),
                Some(_) => return false,
                None => return types::is_a(&cur, target),
            }
        }
    }

    pub fn is_enum(&self, ty: &str) -> bool {
        self.bases.get(ty).map(|b| b == "System.Enum").unwrap_or_else(|| types::is_enum(ty))
    }

    pub fn enum_members(&self, ty: &str) -> Vec<(String, i64)> {
        if let Some(&asm_id) = self.type_to_asm.get(ty) {
            let asm = &self.assemblies[asm_id];
            if let Some(&i) = asm.type_by_name.get(ty) {
                let td = &asm.type_defs[i];
                return (td.field_list..td.field_end)
                    .filter_map(|f| asm.constants.get(&(f - 1)).map(|v| (asm.field_defs[f - 1].name.clone(), *v)))
                    .collect();
            }
        }
        types::get(ty).map(|t| t.members.clone()).unwrap_or_default()
    }

    pub fn enum_text(&self, ty: &str, v: i64) -> String {
        let members = self.enum_members(ty);
        if let Some(m) = members.iter().find(|m| m.1 == v) {
            return m.0.clone();
        }
        let (mut rest, mut names) = (v, Vec::new());
        for m in members.iter().rev().filter(|m| m.1 != 0) {
            if rest & m.1 == m.1 {
                names.push(m.0.clone());
                rest &= !m.1;
            }
        }
        if rest != 0 || names.is_empty() {
            return v.to_string();
        }
        names.reverse();
        names.join(", ")
    }

    pub fn default_of(&self, ty: &str) -> Value {
        match ty {
            "System.Boolean" => Value::Bool(false),
            "System.Char" => Value::Char(0),
            "System.Int64" | "System.UInt64" => Value::I8(0),
            "System.Double" | "System.Single" => Value::R8(0.0),
            "System.Decimal" => Value::Dec(crate::decimal::Decimal::new(0, 0)),
            "System.DateTime" => Value::obj(ObjData::DateTime(0)),
            "System.TimeSpan" => Value::obj(ObjData::TimeSpan(0)),
            "System.Drawing.Color" | "System.Web.UI.WebControls.Unit" | "System.Web.UI.WebControls.FontUnit" => Value::str(""),
            "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16" | "System.Int32" | "System.UInt32" => Value::I4(0),
            t if self.structs.contains(t) => Value::managed(t),
            t if self.is_enum(t) => Value::I4(0),
            _ => Value::Null,
        }
    }

    /// Converts an evaluation-stack value to its boxed form for a static type.
    pub fn coerce(&self, v: Value, ty: &str) -> Value {
        let v = if let Value::Zero(_) = v { v.unzero() } else { v };
        match (&v, ty) {
            (Value::Null, "System.Boolean" | "System.Int32" | "System.Char" | "System.Int64" | "System.Double" | "System.DateTime" | "System.Decimal") => self.default_of(ty),
            (Value::I4(_) | Value::I8(_), "System.Boolean") => Value::Bool(v.as_bool()),
            (Value::I4(_), "System.Char") => Value::Char(v.as_i32() as u16),
            (Value::I4(n), "System.UInt32") => Value::I8(*n as u32 as i64),
            (Value::Bool(_) | Value::Char(_) | Value::Enum(..), "System.Int32") => Value::I4(v.as_i32()),
            (Value::I4(_) | Value::Enum(..), "System.Int64") => Value::I8(v.as_i64()),
            (Value::I4(_) | Value::I8(_), "System.Double" | "System.Single") => Value::R8(v.as_f64()),
            (Value::I4(_) | Value::I8(_), t) if self.is_enum(t) => Value::Enum(ty.into(), v.as_i64()),
            _ => v,
        }
    }

    pub fn type_name(&self, v: &Value) -> String {
        match v {
            Value::Null | Value::Ref(_) => "System.Object".into(),
            Value::Bool(_) => "System.Boolean".into(),
            Value::I4(_) => "System.Int32".into(),
            Value::I8(_) => "System.Int64".into(),
            Value::R8(_) => "System.Double".into(),
            Value::Str(_) => "System.String".into(),
            Value::Char(_) => "System.Char".into(),
            Value::Dec(_) => "System.Decimal".into(),
            Value::Enum(t, _) => t.to_string(),
            Value::Zero(t) => t.to_string(),
            Value::Obj(o) => match &*o.lock().unwrap() {
                ObjData::Managed { type_name, .. } => type_name.clone(),
                ObjData::Array { elem_type, .. } => format!("{}[]", elem_type.split('|').next().unwrap_or("")),
                ObjData::List(_) => "System.Collections.Generic.List`1".into(),
                ObjData::Map(_) | ObjData::Dict(_) => "System.Collections.Generic.Dictionary`2".into(),
                ObjData::DateTime(_) => "System.DateTime".into(),
                ObjData::TimeSpan(_) => "System.TimeSpan".into(),
                ObjData::StringBuilder(_) => "System.Text.StringBuilder".into(),
                ObjData::Writer(_) => "System.Web.UI.HtmlTextWriter".into(),
                ObjData::Exception { type_name, .. } => type_name.clone(),
                ObjData::HttpContextMarker => "System.Web.HttpContext".into(),
                ObjData::HttpRequestMarker => "System.Web.HttpRequest".into(),
                ObjData::HttpResponseMarker => "System.Web.HttpResponse".into(),
                ObjData::HttpItemsMarker => "System.Collections.IDictionary".into(),
                ObjData::HttpApplicationMarker => "System.Web.HttpApplication".into(),
                ObjData::HttpCookieCollectionMarker { .. } => "System.Web.HttpCookieCollection".into(),
                ObjData::NameValueMarker(_) => "System.Collections.Specialized.NameValueCollection".into(),
                ObjData::HttpCookie { .. } => "System.Web.HttpCookie".into(),
                ObjData::Uri(_) => "System.Uri".into(),
                ObjData::Delegate { .. } | ObjData::Multicast(_) => "System.Delegate".into(),
                ObjData::Enumerator { .. } => "System.Collections.IEnumerator".into(),
                ObjData::Encoding(_) => "System.Text.Encoding".into(),
                _ => "System.Object".into(),
            },
        }
    }

    pub fn is_instance(&self, v: &Value, target: &str) -> bool {
        let t = strip_args(target);
        if t == "System.Object" || t.starts_with('!') || t.is_empty() {
            return true;
        }
        match v {
            Value::Null => false,
            Value::Str(_) => matches!(t, "System.String" | "System.Collections.IEnumerable" | "System.IComparable" | "System.IConvertible"),
            Value::Obj(o) => {
                let g = o.lock().unwrap();
                let any = |list: &[&str]| list.iter().any(|x| t.ends_with(x));
                match &*g {
                    ObjData::Managed { type_name, .. } => {
                        let n = type_name.clone();
                        drop(g);
                        self.is_type(&n, t)
                    }
                    ObjData::List(_) => any(&["List`1", "IList", "ICollection", "IEnumerable", "IEnumerable`1", "ICollection`1", "ArrayList", "Queue`1", "Stack`1"]),
                    ObjData::Array { .. } => t.ends_with("[]") || any(&["System.Array", "IList", "IList`1", "ICollection", "IEnumerable", "IEnumerable`1"]),
                    ObjData::Map(_) | ObjData::Dict(_) => any(&["Dictionary`2", "IDictionary", "Hashtable", "ICollection", "IEnumerable", "IEnumerable`1", "HashSet`1", "OrderedDictionary"]),
                    ObjData::DateTime(_) => t == "System.DateTime",
                    ObjData::TimeSpan(_) => t == "System.TimeSpan",
                    ObjData::Exception { type_name, .. } => types::is_a(type_name, t),
                    ObjData::FileInfo { is_dir, .. } => match t {
                        "System.IO.DirectoryInfo" => *is_dir,
                        "System.IO.FileInfo" => !*is_dir,
                        _ => true,
                    },
                    _ => !self.is_user_type(t) && !matches!(t, "System.String" | "System.Int32" | "System.Boolean"),
                }
            }
            Value::I4(_) => matches!(t, "System.Int32" | "System.Byte" | "System.Int16" | "System.SByte" | "System.UInt16" | "System.IComparable" | "System.IFormattable"),
            Value::I8(_) => matches!(t, "System.Int64" | "System.UInt32" | "System.UInt64"),
            _ => self.type_name(v) == t,
        }
    }

    /// The ParseChildren setting of a class: Some(true) when child tags are properties.
    pub fn parse_children(&self, ty: &str) -> Option<bool> {
        let mut cur = ty.to_string();
        while let Some(&asm_id) = self.type_to_asm.get(&cur) {
            let asm = &self.assemblies[asm_id];
            if let Some(&i) = asm.type_by_name.get(&cur) {
                let parent = ((i as u32 + 1) << 5) | 3;
                if let Some(a) = asm.custom_attrs.iter().find(|a| a.0 == parent && a.1 == "System.Web.UI.ParseChildrenAttribute") {
                    return Some(a.2.get(2) == Some(&1));
                }
            }
            cur = self.bases.get(&cur)?.clone();
        }
        types::get(&cur).map(|t| t.flags.contains('p'))
    }

    // ---- Members ----

    /// Finds a method on a user type or its user-defined bases. An explicit interface implementation matches too.
    pub fn resolve_virtual(&mut self, ty: &str, name: &str, argc: usize, params: Option<&[String]>) -> Option<(usize, usize)> {
        if !self.bases.contains_key(ty) {
            return None;
        }
        let key = format!("{}:{}:{}:{}", ty, name, argc, params.map(|p| p.join(",")).unwrap_or_default());
        if let Some(r) = self.virtual_cache.get(&key) {
            return *r;
        }
        let mut cur = ty.to_string();
        let mut found = None;
        while let Some(&asm_id) = self.type_to_asm.get(&cur) {
            let asm = &self.assemblies[asm_id];
            let Some(&ti) = asm.type_by_name.get(&cur) else { break };
            let td = &asm.type_defs[ti];
            let mut candidates: Vec<usize> = Vec::new();
            for pass in 0..2 {
                for m in td.method_list..td.method_end {
                    let md = &asm.method_defs[m - 1];
                    let same = if pass == 0 { md.name == name } else { md.name.rsplit('.').next() == Some(name) && md.name.contains('.') && !md.name.starts_with('.') };
                    if same && md.sig.param_count == argc {
                        candidates.push(m - 1);
                    }
                }
                if !candidates.is_empty() {
                    break;
                }
            }
            if !candidates.is_empty() {
                let exact = params.and_then(|p| candidates.iter().find(|&&c| asm.method_defs[c].sig.param_types == p));
                found = Some((asm_id, *exact.unwrap_or(&candidates[0])));
                break;
            }
            cur = self.bases.get(&cur).cloned().unwrap_or_default();
        }
        self.virtual_cache.insert(key, found);
        found
    }

    /// Calls a method by name on any object, preferring overrides in the application's own classes.
    pub fn call_method(&mut self, target: &Value, name: &str, args: Vec<Value>) -> Result<Value, String> {
        let ty = self.type_name(target);
        let mut all = vec![target.clone()];
        let argc = args.len();
        all.extend(args);
        if let Some((asm_id, m)) = self.resolve_virtual(&ty, name, argc, None) {
            let ret = self.assemblies[asm_id].method_defs[m].sig.ret_type.clone();
            if self.assemblies[asm_id].method_defs[m].flags & 0x10 != 0 {
                all.remove(0);
            }
            let v = self.exec_method_def(asm_id, m, all)?.unwrap_or(Value::Null);
            return Ok(self.coerce(v, &ret));
        }
        let class = self.framework_base(&ty);
        Ok(self.external(&class, name, all, None)?.unwrap_or(Value::Null))
    }

    /// Reads a property or field by name, as data binding does.
    pub fn get_member(&mut self, target: &Value, name: &str) -> Result<Value, String> {
        let ty = self.type_name(target);
        let mut cur = ty.clone();
        while self.is_user_type(&cur) {
            if let Some((asm_id, m)) = self.resolve_virtual(&cur, &format!("get_{}", name), 0, None) {
                let ret = self.assemblies[asm_id].method_defs[m].sig.ret_type.clone();
                let v = self.exec_method_def(asm_id, m, vec![target.clone()])?.unwrap_or(Value::Null);
                let real = ret.strip_prefix('!').and_then(|n| n.parse::<usize>().ok()).and_then(|n| target.f("$$targs").items().get(n).map(|t| t.to_display_string()));
                return Ok(self.coerce(v, real.as_deref().unwrap_or(&ret)));
            }
            if let Some(&asm_id) = self.type_to_asm.get(&cur) {
                let asm = &self.assemblies[asm_id];
                let td = &asm.type_defs[asm.type_by_name[&cur]];
                if let Some(fd) = (td.field_list..td.field_end).map(|f| &asm.field_defs[f - 1]).find(|f| f.name == name) {
                    let ft = fd.type_name.clone();
                    let is_static = fd.flags & 0x10 != 0;
                    if is_static {
                        self.ensure_cctor(&cur)?;
                        return Ok(self.statics.get(&(cur, name.to_string())).cloned().unwrap_or_else(|| self.default_of(&ft)));
                    }
                    if let Value::Obj(o) = target {
                        if let ObjData::Managed { fields, .. } = &*o.lock().unwrap() {
                            return Ok(self.coerce(fields.get(name).cloned().unwrap_or(Value::Null), &ft));
                        }
                    }
                }
            }
            cur = self.bases.get(&cur).cloned().unwrap_or_default();
        }
        Ok(self.external(&cur, &format!("get_{}", name), vec![target.clone()], None)?.unwrap_or(Value::Null))
    }

    pub fn set_member(&mut self, target: &Value, name: &str, value: Value) -> Result<(), String> {
        self.call_method(target, &format!("set_{}", name), vec![value]).map(|_| ())
    }

    pub fn new_object(&mut self, ty: &str, args: Vec<Value>) -> Result<Value, String> {
        if self.is_user_type(ty) {
            let obj = self.allocate(ty);
            if let Some((asm_id, m)) = self.resolve_virtual(ty, ".ctor", args.len(), None) {
                let mut all = vec![obj.clone()];
                all.extend(args);
                self.exec_method_def(asm_id, m, all)?;
            }
            return Ok(obj);
        }
        let mut all = vec![Value::Null];
        all.extend(args);
        Ok(self.external(ty, ".ctor", all, None)?.unwrap_or_else(|| Value::managed(ty)))
    }

    fn allocate(&self, ty: &str) -> Value {
        let base = self.framework_base(ty);
        let mut fields = HashMap::new();
        if types::get(&base).is_some() {
            fields.insert("$type".into(), Value::Str(base));
        }
        Value::obj(ObjData::Managed { type_name: ty.into(), fields })
    }

    /// Object.ToString() with overrides and .NET number and date formats.
    pub fn to_s(&mut self, v: &Value) -> Result<String, String> {
        Ok(match v {
            Value::Enum(t, n) => self.enum_text(t, *n),
            Value::Ref(_) => {
                let v = self.read_maybe_ref(v)?;
                return self.to_s(&v);
            }
            Value::Obj(o) => {
                if let Some(s) = crate::format::value(v, "") {
                    return Ok(s);
                }
                let ty = match &*o.lock().unwrap() {
                    ObjData::Managed { type_name, .. } => type_name.clone(),
                    ObjData::Writer(w) => return Ok(w.buf.clone()),
                    ObjData::List(_) => return Ok("System.Collections.Generic.List`1[System.Object]".into()),
                    ObjData::Array { elem_type, .. } => return Ok(format!("{}[]", elem_type)),
                    _ => String::new(),
                };
                if ty.is_empty() {
                    return Ok(v.to_display_string());
                }
                if let Some((asm_id, m)) = self.resolve_virtual(&ty, "ToString", 0, None) {
                    return Ok(self.exec_method_def(asm_id, m, vec![v.clone()])?.unwrap_or(Value::Null).to_display_string());
                }
                let class = self.framework_base(&ty);
                match self.external(&class, "ToString", vec![v.clone()], None)? {
                    Some(Value::Str(s)) => s,
                    _ => ty,
                }
            }
            _ => v.to_display_string(),
        })
    }

    pub fn ensure_cctor(&mut self, type_name: &str) -> Result<(), String> {
        if self.initialized_types.contains(type_name) {
            return Ok(());
        }
        self.initialized_types.insert(type_name.to_string());
        if let Some((asm_id, m_idx)) = self.find_method(type_name, ".cctor") {
            let _ = self.exec_method_def(asm_id, m_idx, vec![])?;
        }
        Ok(())
    }

    // ---- References ----

    pub fn read_maybe_ref(&self, val: &Value) -> Result<Value, String> {
        match val {
            Value::Ref(target) => self.read_ref(target),
            other => Ok(other.clone()),
        }
    }

    pub fn read_ref(&self, target: &RefTarget) -> Result<Value, String> {
        Ok(match target {
            RefTarget::Local(d, i) => self.call_stack.get(*d).and_then(|f| f.locals.get(*i)).cloned().unwrap_or(Value::Null),
            RefTarget::Arg(d, i) => self.call_stack.get(*d).and_then(|f| f.args.get(*i)).cloned().unwrap_or(Value::Null),
            RefTarget::StaticField(t, f) => self.statics.get(&(t.clone(), f.clone())).cloned().unwrap_or(Value::Null),
            RefTarget::InstanceField(o, f) => match &*o.lock().unwrap() {
                ObjData::Managed { fields, .. } => fields.get(f).cloned().unwrap_or(Value::Null),
                _ => Value::Null,
            },
            RefTarget::ArrayElem(o, i) => match &*o.lock().unwrap() {
                ObjData::Array { items, .. } => items.get(*i).cloned().unwrap_or(Value::Null),
                _ => Value::Null,
            },
        })
    }

    pub fn write_ref(&mut self, val: &Value, new_val: Value) -> Result<(), String> {
        let Value::Ref(target) = val else { return Ok(()) };
        match target {
            RefTarget::Local(d, i) => {
                if let Some(slot) = self.call_stack.get_mut(*d).and_then(|f| f.locals.get_mut(*i)) {
                    *slot = new_val;
                }
            }
            RefTarget::Arg(d, i) => {
                let inner = self.call_stack.get(*d).and_then(|f| f.args.get(*i)).cloned();
                if let Some(slot) = self.call_stack.get_mut(*d).and_then(|f| f.args.get_mut(*i)) {
                    if let Some(r @ Value::Ref(_)) = inner {
                        return self.write_ref(&r, new_val);
                    }
                    *slot = new_val;
                }
            }
            RefTarget::StaticField(t, f) => {
                self.statics.insert((t.clone(), f.clone()), new_val);
            }
            RefTarget::InstanceField(o, f) => {
                if let ObjData::Managed { fields, .. } = &mut *o.lock().unwrap() {
                    fields.insert(f.clone(), new_val);
                }
            }
            RefTarget::ArrayElem(o, i) => {
                if let ObjData::Array { items, .. } = &mut *o.lock().unwrap() {
                    if let Some(slot) = items.get_mut(*i) {
                        *slot = new_val;
                    }
                }
            }
        }
        Ok(())
    }

    // ---- Calls ----

    pub fn invoke_delegate(&mut self, del: &Value, call_args: Vec<Value>) -> Result<Option<Value>, String> {
        let Value::Obj(o) = del else { return throw("System.NullReferenceException", "Object reference not set to an instance of an object.") };
        let (asm_id, tok, target) = match &*o.lock().unwrap() {
            ObjData::Delegate { asm_id, method_token, target } => (*asm_id, *method_token, (**target).clone()),
            ObjData::Multicast(list) => (0, 0, Value::list(list.clone())),
            _ => return Err("Expected delegate object".into()),
        };
        if tok == 0 {
            let mut last = None;
            for d in list_items(&target) {
                last = self.invoke_delegate(&d, call_args.clone())?;
            }
            return Ok(last);
        }
        let tok = self.unwrap_method_spec_in(asm_id, tok);
        let row = (tok & 0x00FF_FFFF) as usize;
        let mut args = call_args;
        match tok >> 24 {
            0x06 => {
                let md = self.assemblies[asm_id].method_defs[row - 1].clone();
                // A closed static delegate carries its first argument in the target.
                if md.sig.has_this || md.sig.param_count == args.len() + 1 {
                    args.insert(0, target);
                }
                let r = self.exec_method_def(asm_id, row - 1, args)?;
                Ok(r.map(|v| self.coerce(v, &md.sig.ret_type)))
            }
            0x0A => {
                let mr = self.assemblies[asm_id].member_refs[row - 1].clone();
                if !mr.class_assembly.is_empty() {
                    let _ = self.ensure_assembly(&mr.class_assembly);
                }
                if mr.sig.has_this {
                    args.insert(0, target);
                }
                if self.is_user_type(&mr.class_name) {
                    if let Some((t_asm, t_m)) = self.resolve_virtual(&mr.class_name, &mr.name, mr.sig.param_count, Some(&mr.sig.param_types)) {
                        let r = self.exec_method_def(t_asm, t_m, args)?;
                        return Ok(r.map(|v| self.coerce(v, &mr.sig.ret_type)));
                    }
                }
                self.external(&mr.class_name, &mr.name, args, Some(&mr.sig))
            }
            _ => Err(format!("Unsupported delegate token 0x{:08X}", tok)),
        }
    }

    pub fn invoke_by_name(&mut self, type_name: &str, method_name: &str, args: Vec<Value>) -> Result<Option<Value>, String> {
        self.ensure_cctor(type_name)?;
        let (asm_id, m_idx) = self
            .find_method(type_name, method_name)
            .ok_or_else(|| format!("Method not found: {}::{}", type_name, method_name))?;
        self.exec_method_def(asm_id, m_idx, args)
    }

    pub fn external(&mut self, class: &str, name: &str, mut args: Vec<Value>, sig: Option<&MethodSig>) -> Result<Option<Value>, String> {
        for a in args.iter_mut() {
            if let Value::Zero(_) = a {
                *a = a.unzero();
            }
        }
        if name == "Invoke" {
            if let Some(Value::Obj(o)) = args.first() {
                let is_delegate = matches!(&*o.lock().unwrap(), ObjData::Delegate { .. } | ObjData::Multicast(_));
                if is_delegate {
                    let d = args.remove(0);
                    return self.invoke_delegate(&d, args);
                }
            }
        }
        if let Some(s) = sig {
            self.web.ret_hint = s.ret_type.clone();
            let offset = args.len().saturating_sub(s.param_types.len());
            for (i, t) in s.param_types.iter().enumerate() {
                if matches!(t.as_str(), "System.Boolean" | "System.Char") {
                    args[offset + i] = self.coerce(std::mem::replace(&mut args[offset + i], Value::Null), t);
                }
            }
        }
        let result = match crate::bcl::dispatch(self, class, name, &args) {
            Some(r) => r,
            None => match crate::webforms::dispatch(self, class, name, &args) {
                Some(r) => r,
                None => dispatch_external(self, class, name, args),
            },
        };
        if let Some(trace) = self.trace.as_mut() {
            let e = trace.entry((class.to_string(), name.to_string())).or_insert((0, 0));
            e.0 += 1;
            if matches!(&result, Err(m) if m.starts_with("Unimplemented external method")) {
                e.1 += 1;
            }
        }
        match result {
            Err(m) if m.starts_with("Unimplemented external method") => {
                *self.missing.entry(format!("{}::{}", class, name)).or_insert(0) += 1;
                if self.soft {
                    Ok(Some(sig.map(|s| self.default_of(&s.ret_type)).unwrap_or(Value::Null)))
                } else {
                    Err(m)
                }
            }
            Ok(Some(v)) => Ok(Some(match sig {
                Some(s) if matches!(s.ret_type.as_str(), "System.Boolean" | "System.Char") => self.coerce(v, &s.ret_type),
                Some(s) if s.ret_type == "System.Object" => v.zero(),
                // On the evaluation stack an enum is a plain integer.
                Some(_) => match v { Value::Enum(_, n) => Value::I4(n as i32), v => v },
                _ => v,
            })),
            r => r,
        }
    }

    pub fn exec_method_def(&mut self, asm_id: usize, m_idx: usize, args: Vec<Value>) -> Result<Option<Value>, String> {
        let md = self.assemblies[asm_id].method_defs[m_idx].clone();
        if md.name != ".cctor" {
            self.ensure_cctor(&md.owner_type)?;
        }

        // Native x86-64 JIT fast path when enabled
        if self.jit_enabled {
            let entry = if let Some(cached) = self.jit_cache.get(&(asm_id, m_idx)) {
                cached.clone()
            } else {
                let compiled = try_compile_method(&self.assemblies[asm_id], &md).ok().map(Arc::new);
                self.jit_cache.insert((asm_id, m_idx), compiled.clone());
                compiled
            };
            if let Some(cm) = entry {
                return Ok(self.run_jit(&cm, &args));
            }
        }

        let Some(body) = md.body.clone() else { return Err(format!("Method {}::{} has no IL body", md.owner_type, md.name)) };
        if self.call_stack.len() > 400 {
            return Err(format!("Stack overflow in {}::{}", md.owner_type, md.name));
        }
        let locals = body.local_types.iter().map(|t| self.default_of(t)).collect();
        self.call_stack.push(Frame { asm_id, has_this: md.sig.has_this, args, locals });
        let res = self.exec_loop(&md, &body.code, &body.eh_clauses);
        self.call_stack.pop();
        if let (Err(e), true) = (&res, self.trace_errors) {
            eprintln!("    at {}::{} ({})", md.owner_type, md.name, e);
            self.trace_errors = self.trace_errors && self.call_stack.len() < 390;
        }
        res
    }

    fn run_jit(&mut self, cm: &CompiledMethod, args: &[Value]) -> Option<Value> {
        self.jit_hits += 1;
        let mut raw_args: Vec<i64> = Vec::with_capacity(args.len());
        let saved_handles = self.jit_handles.len();
        for a in args {
            if cm.uses_handles && matches!(a, Value::Str(_)) {
                raw_args.push(self.jit_handles.len() as i64);
                self.jit_handles.push(a.clone());
            } else {
                raw_args.push(a.as_i64());
            }
        }
        let mut raw_locals = vec![0i64; cm.local_count.max(1)];
        let func = cm.as_fn();
        let vm_ptr: *mut Vm = self;
        let ret = unsafe { func(vm_ptr, raw_args.as_ptr(), raw_locals.as_mut_ptr()) };
        self.jit_handles.truncate(saved_handles);
        if cm.returns_void { None } else { Some(Value::I4(ret as i32)) }
    }

    /// Turns an error into the exception object that a catch block receives.
    pub fn exception_value(&mut self, err: &str) -> Value {
        if let Some((e, v)) = self.last_exception.take() {
            if e == err {
                return v;
            }
        }
        let (t, m) = err.strip_prefix(EX).map(|r| r.split_once('|').unwrap_or(("System.Exception", r))).unwrap_or(("System.NotImplementedException", err));
        let mut fields = HashMap::new();
        fields.insert("_message".to_string(), Value::str(m));
        Value::obj(ObjData::Managed { type_name: t.into(), fields })
    }

    fn unwind(&mut self, err: String, at: usize, eh: &[EhClause]) -> Result<Pending, String> {
        let mut finals = Vec::new();
        if err != ABORT {
            let ty = err.strip_prefix(EX).map(|r| r.split('|').next().unwrap_or("")).unwrap_or("System.NotImplementedException").to_string();
            for c in eh.iter().filter(|c| at >= c.try_offset && at < c.try_offset + c.try_length) {
                if c.flags == 0 {
                    let target = self.resolve_type_and_load(c.class_token);
                    if target.is_empty() || matches!(target.as_str(), "System.Exception" | "System.Object") || self.is_type(&ty, &target) {
                        let v = self.exception_value(&err);
                        return Ok(Pending { finals, then: Then::Catch(c.handler_offset, v) });
                    }
                } else if c.flags & 6 != 0 {
                    finals.push(c.handler_offset);
                }
            }
        } else {
            finals = eh.iter().filter(|c| c.flags & 6 != 0 && at >= c.try_offset && at < c.try_offset + c.try_length).map(|c| c.handler_offset).collect();
        }
        if finals.is_empty() { Err(err) } else { Ok(Pending { finals, then: Then::Raise(err) }) }
    }

    fn exec_loop(&mut self, md: &MethodDef, code: &[u8], eh: &[EhClause]) -> Result<Option<Value>, String> {
        let mut stack: Vec<Value> = Vec::with_capacity(16);
        let mut pending: Vec<Pending> = Vec::new();
        let mut caught: Vec<Value> = Vec::new();
        let mut constrained: Option<String> = None;
        let mut pc: usize = 0;
        while pc < code.len() {
            let at = pc;
            let step = self.step(md, code, &mut pc, &mut stack, &mut constrained);
            if let (Err(e), true) = (&step, self.trace_errors) {
                eprintln!("    IL_{:04X} in {}::{}: {}", at, md.owner_type, md.name, e);
            }
            let mut next = match step {
                Ok(Step::Next) => continue,
                Ok(Step::Return(v)) => return Ok(v),
                Ok(Step::Leave(target)) => {
                    stack.clear();
                    let finals = eh
                        .iter()
                        .filter(|c| c.flags == 2 && at >= c.try_offset && at < c.try_offset + c.try_length && !(target >= c.try_offset && target < c.try_offset + c.try_length))
                        .map(|c| c.handler_offset)
                        .collect();
                    Pending { finals, then: Then::Goto(target) }
                }
                Ok(Step::EndFinally) => match pending.pop() {
                    Some(p) => p,
                    None => continue,
                },
                Ok(Step::Rethrow) => {
                    let ex = caught.last().cloned().unwrap_or(Value::Null);
                    let err = self.raise(ex);
                    self.unwind(err, at, eh)?
                }
                Err(err) => {
                    let p = self.unwind(err, at, eh)?;
                    stack.clear();
                    p
                }
            };
            if next.finals.is_empty() {
                match next.then {
                    Then::Goto(t) => pc = t,
                    Then::Catch(t, v) => {
                        caught.push(v.clone());
                        stack.push(v);
                        pc = t;
                    }
                    Then::Raise(e) => return Err(e),
                }
            } else {
                pc = next.finals.remove(0);
                pending.push(next);
            }
        }
        Ok(None)
    }

    pub fn raise(&mut self, ex: Value) -> String {
        if ex.is_null() {
            return format!("{}System.NullReferenceException|Object reference not set to an instance of an object.", EX);
        }
        let ty = self.type_name(&ex);
        let msg = self.external("System.Exception", "get_Message", vec![ex.clone()], None).ok().flatten().unwrap_or(Value::Null);
        let err = format!("{}{}|{}", EX, ty, msg.to_display_string());
        self.last_exception = Some((err.clone(), ex));
        err
    }

    fn step(&mut self, md: &MethodDef, code: &[u8], pc: &mut usize, stack: &mut Vec<Value>, constrained: &mut Option<String>) -> Result<Step, String> {
        let op = code[*pc];
        *pc += 1;
        let depth = self.call_stack.len() - 1;
        macro_rules! pop { () => { stack.pop().ok_or("CIL stack underflow")? }; }
        macro_rules! u8v { () => {{ let i = code[*pc] as usize; *pc += 1; i }}; }
        macro_rules! branch { ($short:expr, $cond:expr) => {{
            let d = if $short { let d = code[*pc] as i8 as isize; *pc += 1; d } else { read_i32(code, pc) as isize };
            if $cond { *pc = (*pc as isize + d) as usize; }
        }}; }
        macro_rules! binary { ($f:expr) => {{ let b = pop!(); let a = pop!(); stack.push(arith(a, b, $f)?); }}; }
        match op {
            0x00 | 0x01 => {}
            0x02..=0x05 => { let v = self.get_arg(op as usize - 2); stack.push(v); }
            0x06..=0x09 => { let v = self.get_loc(op as usize - 6); stack.push(v); }
            0x0A..=0x0D => { let v = pop!(); self.set_loc(op as usize - 0x0A, v); }
            0x0E => { let i = u8v!(); let v = self.get_arg(i); stack.push(v); }
            0x0F => { let i = u8v!(); stack.push(Value::Ref(RefTarget::Arg(depth, i))); }
            0x10 => { let i = u8v!(); let v = pop!(); self.set_arg(i, v); }
            0x11 => { let i = u8v!(); let v = self.get_loc(i); stack.push(v); }
            0x12 => { let i = u8v!(); stack.push(Value::Ref(RefTarget::Local(depth, i))); }
            0x13 => { let i = u8v!(); let v = pop!(); self.set_loc(i, v); }
            0x14 => stack.push(Value::Null),
            0x15..=0x1E => stack.push(Value::I4(op as i32 - 0x16)),
            0x1F => { let v = code[*pc] as i8 as i32; *pc += 1; stack.push(Value::I4(v)); }
            0x20 => stack.push(Value::I4(read_i32(code, pc))),
            0x21 => stack.push(Value::I8(i64::from_le_bytes(read_8(code, pc)))),
            0x22 => stack.push(Value::R8(f32::from_le_bytes(read_4(code, pc)) as f64)),
            0x23 => stack.push(Value::R8(f64::from_le_bytes(read_8(code, pc)))),
            0x25 => { let v = stack.last().cloned().ok_or("dup on empty stack")?; stack.push(v); }
            0x26 => { let _ = pop!(); }
            0x28 | 0x6F => {
                let tok = read_u32(code, pc);
                self.do_call(tok, op == 0x6F, constrained.take(), stack)?;
            }
            0x2A => {
                return Ok(Step::Return(if md.sig.returns_void { None } else { Some(stack.pop().unwrap_or(Value::Null)) }));
            }
            0x2B | 0x38 => branch!(op == 0x2B, true),
            0x2C | 0x39 => { let v = pop!(); branch!(op == 0x2C, !truthy(&v)); }
            0x2D | 0x3A => { let v = pop!(); branch!(op == 0x2D, truthy(&v)); }
            0x2E..=0x37 | 0x3B..=0x44 => {
                let short = op <= 0x37;
                let kind = if short { op - 0x2E } else { op - 0x3B };
                let b = pop!();
                let a = pop!();
                let yes = match kind {
                    0 => eq_val(&a, &b),
                    1 => ord(&a, &b).is_ge(),
                    2 => ord(&a, &b).is_gt(),
                    3 => ord(&a, &b).is_le(),
                    4 => ord(&a, &b).is_lt(),
                    5 => !eq_val(&a, &b),
                    6 => ord_un(&a, &b).is_ge(),
                    7 => ord_un(&a, &b).is_gt(),
                    8 => ord_un(&a, &b).is_le(),
                    _ => ord_un(&a, &b).is_lt(),
                };
                branch!(short, yes);
            }
            0x45 => {
                let count = read_u32(code, pc) as usize;
                let targets: Vec<i32> = (0..count).map(|_| read_i32(code, pc)).collect();
                let v = pop!().as_i32();
                if v >= 0 && (v as usize) < count {
                    *pc = (*pc as isize + targets[v as usize] as isize) as usize;
                }
            }
            0x46..=0x50 => { let addr = pop!(); let v = self.read_maybe_ref(&addr)?; stack.push(v); }
            0x51..=0x57 | 0xDF => { let val = pop!(); let addr = pop!(); self.write_ref(&addr, val)?; }
            0x58 | 0xD6 | 0xD7 => binary!('+'),
            0x59 | 0xDA | 0xDB => binary!('-'),
            0x5A | 0xD8 | 0xD9 => binary!('*'),
            0x5B | 0x5C => binary!('/'),
            0x5D | 0x5E => binary!('%'),
            0x5F => binary!('&'),
            0x60 => binary!('|'),
            0x61 => binary!('^'),
            0x62 | 0x63 | 0x64 => {
                let n = pop!().as_i32() as u32;
                let a = pop!();
                stack.push(match (a, op) {
                    (Value::I8(a), 0x62) => Value::I8(a.wrapping_shl(n)),
                    (Value::I8(a), 0x63) => Value::I8(a.wrapping_shr(n)),
                    (Value::I8(a), _) => Value::I8((a as u64).wrapping_shr(n) as i64),
                    (a, 0x62) => Value::I4(a.as_i32().wrapping_shl(n)),
                    (a, 0x63) => Value::I4(a.as_i32().wrapping_shr(n)),
                    (a, _) => Value::I4((a.as_i32() as u32).wrapping_shr(n) as i32),
                });
            }
            0x65 => { let v = match pop!() { Value::R8(a) => Value::R8(-a), Value::I8(a) => Value::I8(a.wrapping_neg()), a => Value::I4(a.as_i32().wrapping_neg()) }; stack.push(v); }
            0x66 => { let v = match pop!() { Value::I8(a) => Value::I8(!a), a => Value::I4(!a.as_i32()) }; stack.push(v); }
            0x67 | 0x82 | 0xB3 => { let a = pop!(); stack.push(Value::I4(a.as_i64() as i8 as i32)); }
            0x68 | 0x83 | 0xB5 => { let a = pop!(); stack.push(Value::I4(a.as_i64() as i16 as i32)); }
            0x69 | 0x84 | 0xB7 | 0x6D | 0x88 | 0xB8 | 0xD3 | 0xD4 | 0xD5 | 0xE0 | 0x8A | 0x8B => { let a = pop!(); stack.push(if matches!(op, 0xD3 | 0xE0) && matches!(a, Value::Ref(_)) { a } else { Value::I4(a.as_i64() as i32) }); }
            0x6A | 0x85 | 0xB9 | 0xBA => { let a = pop!(); stack.push(Value::I8(a.as_i64())); }
            0x6E | 0x89 => { let a = pop!(); stack.push(Value::I8(if let Value::I8(_) | Value::R8(_) = a { a.as_i64() } else { a.as_i32() as u32 as i64 })); }
            0x6B | 0x6C => { let a = pop!(); stack.push(Value::R8(if op == 0x6B { a.as_f64() as f32 as f64 } else { a.as_f64() })); }
            0x76 => { let a = pop!(); stack.push(Value::R8(if let Value::I8(n) = a { n as u64 as f64 } else { a.as_i32() as u32 as f64 })); }
            0xD1 | 0x87 | 0xB6 => { let a = pop!(); stack.push(Value::I4(a.as_i64() as u16 as i32)); }
            0xD2 | 0x86 | 0xB4 => { let a = pop!(); stack.push(Value::I4(a.as_i64() as u8 as i32)); }
            0x71 => { let _ = read_u32(code, pc); let addr = pop!(); let v = self.read_maybe_ref(&addr)?; let v = self.copy_struct(v); stack.push(v); }
            0x81 => { let _ = read_u32(code, pc); let v = pop!(); let addr = pop!(); if let (Value::Obj(dst), Value::Obj(src)) = (&addr, &v) { copy_fields(src, dst); } else { self.write_ref(&addr, v)?; } }
            0x72 => { let tok = read_u32(code, pc); stack.push(Value::Str(self.cur_asm().read_user_string(tok))); }
            0x73 => { let tok = read_u32(code, pc); self.do_newobj(tok, stack)?; }
            0x74 | 0x75 => {
                let tok = read_u32(code, pc);
                let target = self.resolve_type_and_load(tok);
                let val = pop!();
                if val.is_null() || self.is_instance(&val, &target) {
                    stack.push(val);
                } else if op == 0x75 {
                    stack.push(Value::Null);
                } else if self.strict {
                    return throw("System.InvalidCastException", format!("Unable to cast object of type '{}' to type '{}'.", self.type_name(&val), target));
                } else {
                    stack.push(val);
                }
            }
            0x79 => { let _ = read_u32(code, pc); }
            0x7A => { let ex = pop!(); return Err(self.raise(ex)); }
            0x7B | 0x7C => {
                let tok = read_u32(code, pc);
                let (_, fname, ftype) = self.resolve_field(tok);
                let obj = pop!();
                let obj = self.read_maybe_ref(&obj)?;
                let Value::Obj(o) = obj else {
                    if self.strict {
                        return throw("System.NullReferenceException", "Object reference not set to an instance of an object.");
                    }
                    stack.push(Value::Null);
                    return Ok(Step::Next);
                };
                let stored = match &*o.lock().unwrap() { ObjData::Managed { fields, .. } => fields.get(&fname).cloned(), _ => None };
                if op == 0x7B {
                    let v = stored.unwrap_or_else(|| self.default_of(&ftype));
                    let v = self.copy_struct(v);
                    stack.push(v);
                } else {
                    if stored.is_none() {
                        let d = self.default_of(&ftype);
                        if let ObjData::Managed { fields, .. } = &mut *o.lock().unwrap() { fields.insert(fname.clone(), d); }
                    }
                    stack.push(Value::Ref(RefTarget::InstanceField(o, fname)));
                }
            }
            0x7D => {
                let tok = read_u32(code, pc);
                let (_, fname, _) = self.resolve_field(tok);
                let val = pop!();
                let obj = pop!();
                match self.read_maybe_ref(&obj)? {
                    Value::Obj(o) => if let ObjData::Managed { fields, .. } = &mut *o.lock().unwrap() { fields.insert(fname, val); },
                    _ if self.strict => return throw("System.NullReferenceException", "Object reference not set to an instance of an object."),
                    _ => {}
                }
            }
            0x7E | 0x7F => {
                let tok = read_u32(code, pc);
                let (tname, fname, ftype) = self.resolve_field_and_load(tok);
                if op == 0x7E && !self.is_user_type(&tname) {
                    if let Some(v) = crate::bcl::static_field(&tname, &fname) {
                        stack.push(v);
                        return Ok(Step::Next);
                    }
                }
                self.ensure_cctor(&tname)?;
                let key = (tname.clone(), fname.clone());
                if !self.statics.contains_key(&key) {
                    let d = self.default_of(&ftype);
                    self.statics.insert(key.clone(), d);
                }
                if op == 0x7E { let v = self.statics[&key].clone(); let v = self.copy_struct(v); stack.push(v); } else { stack.push(Value::Ref(RefTarget::StaticField(tname, fname))); }
            }
            0x80 => { let tok = read_u32(code, pc); let (t, f, _) = self.resolve_field_and_load(tok); let v = pop!(); self.statics.insert((t, f), v); }
            0x8C => {
                let tok = read_u32(code, pc);
                let ty = self.resolve_type_and_load(tok);
                let v = pop!();
                let v = if v.is_null() && ty == "System.Nullable`1" { v } else { let t = self.nullable_arg(tok).unwrap_or(ty); let v = self.coerce(v, &t); self.copy_struct(v).zero() };
                stack.push(v);
            }
            0xA5 => {
                let tok = read_u32(code, pc);
                let ty = self.resolve_type_and_load(tok);
                let v = pop!().unzero();
                if self.strict && ty != "System.Nullable`1" {
                    let value_type = self.structs.contains(&ty) || matches!(ty.as_str(), "System.Int32" | "System.Boolean" | "System.DateTime" | "System.Decimal" | "System.Double" | "System.Int64" | "System.Char");
                    if v.is_null() && value_type {
                        return throw("System.NullReferenceException", "Object reference not set to an instance of an object.");
                    }
                    let enum_ok = matches!((&v, self.is_enum(&ty)), (Value::I4(_) | Value::Enum(..), true));
                    if !v.is_null() && !enum_ok && !self.is_instance(&v, &ty) && !(ty == "System.Int32" && matches!(v, Value::Enum(..))) {
                        return throw("System.InvalidCastException", "Specified cast is not valid.");
                    }
                }
                let v = match v { Value::Enum(_, n) => Value::I4(n as i32), v => v };
                let v = self.copy_struct(v);
                stack.push(v);
            }
            0x8D => {
                let tok = read_u32(code, pc);
                let et = self.resolve_type_and_load(tok);
                let len = pop!().as_i32().max(0) as usize;
                let items = if self.structs.contains(&et) { (0..len).map(|_| Value::managed(&et)).collect() } else { vec![self.default_of(&et); len] };
                stack.push(Value::obj(ObjData::Array { elem_type: et, items }));
            }
            0x8E => {
                let arr = pop!();
                if self.strict && arr.is_null() {
                    return throw("System.NullReferenceException", "Object reference not set to an instance of an object.");
                }
                stack.push(Value::I4(list_items_len(&arr) as i32));
            }
            0x8F => { let _ = read_u32(code, pc); let i = pop!().as_i32() as usize; let arr = pop!(); if self.strict && i >= list_items_len(&arr) { return throw("System.IndexOutOfRangeException", "Index was outside the bounds of the array."); } if let Value::Obj(o) = arr { stack.push(Value::Ref(RefTarget::ArrayElem(o, i))); } else { stack.push(Value::Null); } }
            0x90..=0x9A | 0xA3 => {
                if op == 0xA3 { let _ = read_u32(code, pc); }
                let idx = pop!().as_i32();
                let arr = pop!();
                let v = match &arr {
                    Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Array { items, .. } => items.get(idx as usize).cloned(), _ => None },
                    _ => None,
                };
                if v.is_none() && self.strict {
                    return if arr.is_null() { throw("System.NullReferenceException", "Object reference not set to an instance of an object.") } else { throw("System.IndexOutOfRangeException", "Index was outside the bounds of the array.") };
                }
                let v = self.copy_struct(v.unwrap_or(Value::Null));
                stack.push(if op == 0x9A { v.zero() } else { v });
            }
            0x9B..=0xA2 | 0xA4 => {
                if op == 0xA4 { let _ = read_u32(code, pc); }
                let val = pop!().unzero();
                let idx = pop!().as_i32() as usize;
                if let Value::Obj(o) = pop!() {
                    let mut g = o.lock().unwrap();
                    if let ObjData::Array { items, elem_type } = &mut *g {
                        let val = match (elem_type.as_str(), &val) {
                            ("System.Char", Value::I4(n)) => Value::Char(*n as u16),
                            ("System.Boolean", Value::I4(n)) => Value::Bool(*n != 0),
                            _ => val,
                        };
                        if idx < items.len() {
                            items[idx] = val;
                        } else if self.strict {
                            return throw("System.IndexOutOfRangeException", "Index was outside the bounds of the array.");
                        }
                    }
                }
            }
            0xD0 => { let tok = read_u32(code, pc); let asm_id = self.cur_asm_id(); stack.push(Value::I8((((asm_id as u64) << 32) | (tok as u64)) as i64)); }
            0xDD => { let d = read_i32(code, pc) as isize; return Ok(Step::Leave((*pc as isize + d) as usize)); }
            0xDE => { let d = code[*pc] as i8 as isize; *pc += 1; return Ok(Step::Leave((*pc as isize + d) as usize)); }
            0xDC => return Ok(Step::EndFinally),
            0xFE => {
                let op2 = code[*pc];
                *pc += 1;
                match op2 {
                    0x01 => { let b = pop!(); let a = pop!(); stack.push(Value::I4(eq_val(&a, &b) as i32)); }
                    0x02 => { let b = pop!(); let a = pop!(); stack.push(Value::I4(ord(&a, &b).is_gt() as i32)); }
                    0x03 => { let b = pop!(); let a = pop!(); stack.push(Value::I4(if b.is_null() { !a.is_null() } else { ord_un(&a, &b).is_gt() } as i32)); }
                    0x04 => { let b = pop!(); let a = pop!(); stack.push(Value::I4(ord(&a, &b).is_lt() as i32)); }
                    0x05 => { let b = pop!(); let a = pop!(); stack.push(Value::I4(ord_un(&a, &b).is_lt() as i32)); }
                    0x06 => { let tok = read_u32(code, pc); let asm_id = self.cur_asm_id(); stack.push(Value::I8((((asm_id as u64) << 32) | (tok as u64)) as i64)); }
                    0x07 => {
                        // ldvirtftn: resolve the override now, so the delegate calls the right method
                        let cur_asm = self.cur_asm_id();
                        let tok = self.unwrap_method_spec_in(cur_asm, read_u32(code, pc));
                        let obj = pop!();
                        let row = (tok & 0x00FF_FFFF) as usize;
                        let mut out_asm = cur_asm;
                        let mut out_tok = tok;
                        match tok >> 24 {
                            0x06 => {
                                let m = self.assemblies[cur_asm].method_defs[row - 1].clone();
                                let ty = self.type_name(&obj);
                                if let Some((a, i)) = self.resolve_virtual(&ty, &m.name, m.sig.param_count, Some(&m.sig.param_types)) {
                                    out_asm = a;
                                    out_tok = 0x0600_0000 | (i as u32 + 1);
                                }
                            }
                            0x0A => {
                                let mr = self.assemblies[cur_asm].member_refs[row - 1].clone();
                                if !mr.class_assembly.is_empty() {
                                    let _ = self.ensure_assembly(&mr.class_assembly);
                                }
                                let ty = self.type_name(&obj);
                                if let Some((a, i)) = self.resolve_virtual(&ty, &mr.name, mr.sig.param_count, Some(&mr.sig.param_types)) {
                                    out_asm = a;
                                    out_tok = 0x0600_0000 | (i as u32 + 1);
                                }
                            }
                            _ => {}
                        }
                        stack.push(Value::I8((((out_asm as u64) << 32) | (out_tok as u64)) as i64));
                    }
                    0x09 => { let i = read_u16(code, pc); let v = self.get_arg(i); stack.push(v); }
                    0x0A => { let i = read_u16(code, pc); stack.push(Value::Ref(RefTarget::Arg(depth, i))); }
                    0x0B => { let i = read_u16(code, pc); let v = pop!(); self.set_arg(i, v); }
                    0x0C => { let i = read_u16(code, pc); let v = self.get_loc(i); stack.push(v); }
                    0x0D => { let i = read_u16(code, pc); stack.push(Value::Ref(RefTarget::Local(depth, i))); }
                    0x0E => { let i = read_u16(code, pc); let v = pop!(); self.set_loc(i, v); }
                    0x13 | 0x14 | 0x1E => {}
                    0x12 => *pc += 1,
                    0x15 => { let tok = read_u32(code, pc); let addr = pop!(); let ty = self.resolve_type_and_load(tok); let d = self.default_of(&ty); self.write_ref(&addr, d)?; }
                    0x16 => { let tok = read_u32(code, pc); *constrained = Some(self.resolve_type_and_load(tok)); }
                    0x1A => return Ok(Step::Rethrow),
                    _ => return Err(format!("Unsupported 0xFE 0x{:02X} in {}::{} at pc={}", op2, md.owner_type, md.name, pc)),
                }
            }
            _ => return Err(format!("Unsupported opcode 0x{:02X} in {}::{} at pc={}", op, md.owner_type, md.name, pc)),
        }
        Ok(Step::Next)
    }

    /// Loading a user-defined struct yields a copy.
    fn copy_struct(&self, v: Value) -> Value {
        if self.structs.is_empty() {
            return v;
        }
        if let Value::Obj(o) = &v {
            if let ObjData::Managed { type_name, fields } = &*o.lock().unwrap() {
                if self.structs.contains(type_name) {
                    return Value::obj(ObjData::Managed { type_name: type_name.clone(), fields: fields.clone() });
                }
            }
        }
        v
    }

    fn resolve_type_and_load(&mut self, tok: u32) -> String {
        let (ty, dep) = self.cur_asm().resolve_type_token_with_asm(tok);
        if !dep.is_empty() {
            let _ = self.ensure_assembly(&dep);
        }
        ty
    }

    fn token_type(&self, tok: u32) -> String {
        self.cur_asm().resolve_type_token(tok)
    }

    fn nullable_arg(&self, tok: u32) -> Option<String> {
        if tok >> 24 != 0x1B || self.token_type(tok) != "System.Nullable`1" {
            return None;
        }
        self.cur_asm().type_spec_args.get((tok & 0x00FF_FFFF) as usize - 1)?.first().cloned()
    }

    fn do_call(&mut self, token: u32, virt: bool, constrained: Option<String>, stack: &mut Vec<Value>) -> Result<(), String> {
        let cur_asm = self.cur_asm_id();
        let spec_args = if token >> 24 == 0x2B { self.assemblies[cur_asm].method_specs[(token & 0x00FF_FFFF) as usize - 1].type_args.clone() } else { Vec::new() };
        let tok = self.unwrap_method_spec_in(cur_asm, token);
        let row = (tok & 0x00FF_FFFF) as usize;
        let (class, name, sig, def, class_args) = match tok >> 24 {
            0x06 => {
                let md = self.assemblies[cur_asm].method_defs[row - 1].clone();
                (md.owner_type.clone(), md.name.clone(), md.sig.clone(), Some((cur_asm, row - 1)), Vec::new())
            }
            0x0A => {
                let mr = self.assemblies[cur_asm].member_refs[row - 1].clone();
                if self.trace.is_some() && cur_asm == 0 {
                    self.ran_refs.insert(row);
                }
                if !mr.class_assembly.is_empty() {
                    let _ = self.ensure_assembly(&mr.class_assembly);
                }
                (mr.class_name.clone(), mr.name.clone(), mr.sig.clone(), None, mr.class_args.clone())
            }
            _ => return Err(format!("Unsupported call token 0x{:08X}", tok)),
        };
        let argc = sig.param_count + sig.has_this as usize;
        if stack.len() < argc {
            return Err(format!("CIL stack underflow: need {}, have {}", argc, stack.len()));
        }
        let mut args = stack.split_off(stack.len() - argc);
        let mut target_def = def;
        if sig.has_this {
            if let Some(t) = &constrained {
                let v = self.read_maybe_ref(&args[0])?;
                args[0] = self.coerce(v, t);
            }
            if virt {
                let this = self.read_maybe_ref(&args[0])?;
                if this.is_null() && self.strict && !name.starts_with("get_HasValue") {
                    if self.trace_errors {
                        eprintln!("    null target for {}::{}", class, name);
                    }
                    return throw("System.NullReferenceException", "Object reference not set to an instance of an object.");
                }
                let is_virtual = def.map(|(a, d)| self.assemblies[a].method_defs[d].flags & 0x40 != 0).unwrap_or(true);
                if is_virtual {
                    let ty = self.type_name(&this);
                    if let Some(m) = self.resolve_virtual(&ty, &name, sig.param_count, Some(&sig.param_types)) {
                        target_def = Some(m);
                    } else if let Some((a, d)) = def {
                        if self.assemblies[a].method_defs[d].body.is_none() {
                            target_def = None;
                        }
                    }
                }
            }
        }
        if target_def.is_none() && def.is_none() && self.is_user_type(&class) {
            target_def = self.resolve_virtual(&class, &name, sig.param_count, Some(&sig.param_types));
        }
        let ret = match target_def {
            Some((a, m)) if self.assemblies[a].method_defs[m].body.is_some() => {
                // If a struct local was allocated before its dependency DLL was loaded, materialize it before .ctor runs.
                if name == ".ctor" && sig.has_this && self.structs.contains(&class) && matches!(args.first(), Some(Value::Ref(_))) {
                    if self.read_maybe_ref(&args[0])?.is_null() {
                        let inst = self.allocate(&class);
                        self.write_ref(&args[0], inst)?;
                    }
                }
                self.exec_method_def(a, m, args)?
            }
            _ => {
                if sig.has_this && !(class == "System.Nullable`1" && name == ".ctor") && class != "System.Runtime.CompilerServices.TaskAwaiter" {
                    args[0] = self.read_maybe_ref(&args[0])?;
                }
                self.web.type_args = if spec_args.is_empty() { class_args.clone() } else { spec_args };
                for (i, t) in sig.param_types.iter().enumerate() {
                    if let Some(real) = t.strip_prefix('!').and_then(|n| n.parse::<usize>().ok()).and_then(|n| class_args.get(n)) {
                        let k = args.len() - sig.param_types.len() + i;
                        args[k] = self.coerce(args[k].clone(), real);
                    }
                }
                self.external(&class, &name, args, Some(&sig))?
            }
        };
        if !sig.returns_void {
            stack.push(ret.unwrap_or(Value::Null));
        }
        Ok(())
    }

    fn do_newobj(&mut self, token: u32, stack: &mut Vec<Value>) -> Result<(), String> {
        let cur_asm = self.cur_asm_id();
        let tok = self.unwrap_method_spec_in(cur_asm, token);
        let row = (tok & 0x00FF_FFFF) as usize;
        let (class, sig, def, class_args) = match tok >> 24 {
            0x06 => {
                let md = self.assemblies[cur_asm].method_defs[row - 1].clone();
                (md.owner_type.clone(), md.sig.clone(), Some((cur_asm, row - 1)), Vec::new())
            }
            0x0A => {
                let mr = self.assemblies[cur_asm].member_refs[row - 1].clone();
                if self.trace.is_some() && cur_asm == 0 {
                    self.ran_refs.insert(row);
                }
                if !mr.class_assembly.is_empty() {
                    let _ = self.ensure_assembly(&mr.class_assembly);
                }
                let def = self.resolve_virtual(&mr.class_name, ".ctor", mr.sig.param_count, Some(&mr.sig.param_types));
                (mr.class_name.clone(), mr.sig.clone(), def, mr.class_args.clone())
            }
            _ => return Err(format!("Unsupported newobj token 0x{:08X}", tok)),
        };
        let n = sig.param_count;
        if stack.len() < n {
            return Err("CIL stack underflow in newobj".into());
        }
        let mut args = stack.split_off(stack.len() - n);
        if sig.param_types.len() == 2 && sig.param_types[1] == "System.IntPtr" {
            let packed = args[1].as_i64() as u64;
            let del_asm = (packed >> 32) as usize;
            let del_tok = (packed & 0xFFFF_FFFF) as u32;
            stack.push(Value::obj(ObjData::Delegate { asm_id: del_asm, method_token: del_tok, target: Box::new(args[0].clone()) }));
            return Ok(());
        }
        if let Some((a, m)) = def {
            let obj = self.allocate(&class);
            if !class_args.is_empty() {
                obj.setf("$$targs", Value::list(class_args.iter().map(|a| Value::str(a.as_str())).collect()));
            }
            args.insert(0, obj.clone());
            self.exec_method_def(a, m, args)?;
            stack.push(obj);
        } else {
            args.insert(0, Value::Null);
            self.web.type_args = class_args;
            let ret = self.external(&class, ".ctor", args, Some(&sig))?;
            stack.push(ret.filter(|v| !v.is_null() || class == "System.Nullable`1").unwrap_or_else(|| Value::managed(&class)));
        }
        Ok(())
    }

    fn unwrap_method_spec_in(&self, asm_id: usize, tok: u32) -> u32 {
        if (tok >> 24) == 0x2B {
            let row = (tok & 0x00FF_FFFF) as usize;
            self.assemblies[asm_id].method_specs.get(row.saturating_sub(1)).map(|ms| ms.method_token).unwrap_or(tok)
        } else {
            tok
        }
    }

    fn resolve_field(&self, tok: u32) -> (String, String, String) {
        let asm = self.cur_asm();
        let row = (tok & 0x00FF_FFFF) as usize;
        match tok >> 24 {
            0x04 => asm.field_defs.get(row.saturating_sub(1)).map(|f| (f.owner_type.clone(), f.name.clone(), f.type_name.clone())).unwrap_or_default(),
            0x0A => asm.member_refs.get(row.saturating_sub(1)).map(|m| (m.class_name.clone(), m.name.clone(), m.sig.ret_type.clone())).unwrap_or_default(),
            _ => Default::default(),
        }
    }

    fn resolve_field_and_load(&mut self, tok: u32) -> (String, String, String) {
        let row = (tok & 0x00FF_FFFF) as usize;
        if tok >> 24 == 0x0A {
            if let Some(m) = self.cur_asm().member_refs.get(row.saturating_sub(1)).cloned() {
                if !m.class_assembly.is_empty() {
                    let _ = self.ensure_assembly(&m.class_assembly);
                }
                return (m.class_name.clone(), m.name.clone(), m.sig.ret_type.clone());
            }
        }
        self.resolve_field(tok)
    }

    fn get_arg(&self, i: usize) -> Value {
        let Some(f) = self.call_stack.last() else { return Value::Null };
        let v = f.args.get(i).cloned().unwrap_or(Value::Null);
        if i == 0 && f.has_this { v } else { self.copy_struct(v) }
    }

    fn set_arg(&mut self, i: usize, v: Value) {
        if let Some(slot) = self.call_stack.last_mut().and_then(|f| f.args.get_mut(i)) {
            *slot = v;
        }
    }

    fn get_loc(&self, i: usize) -> Value {
        let v = self.call_stack.last().and_then(|f| f.locals.get(i)).cloned().unwrap_or(Value::Null);
        self.copy_struct(v)
    }

    fn set_loc(&mut self, i: usize, v: Value) {
        if let Some(slot) = self.call_stack.last_mut().and_then(|f| f.locals.get_mut(i)) {
            *slot = v;
        }
    }
}

enum Step {
    Next,
    Return(Option<Value>),
    Leave(usize),
    EndFinally,
    Rethrow,
}

fn copy_fields(src: &Arc<std::sync::Mutex<ObjData>>, dst: &Arc<std::sync::Mutex<ObjData>>) {
    if Arc::ptr_eq(src, dst) {
        return;
    }
    let copy = match &*src.lock().unwrap() {
        ObjData::Managed { fields, .. } => fields.clone(),
        _ => return,
    };
    if let ObjData::Managed { fields, .. } = &mut *dst.lock().unwrap() {
        *fields = copy;
    }
}

pub fn list_items(v: &Value) -> Vec<Value> {
    match v {
        Value::Obj(o) => match &*o.lock().unwrap() {
            ObjData::List(i) | ObjData::Array { items: i, .. } | ObjData::Tuple(i) => i.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn list_items_len(v: &Value) -> usize {
    match v {
        Value::Obj(o) => match &*o.lock().unwrap() {
            ObjData::List(i) | ObjData::Array { items: i, .. } => i.len(),
            _ => 0,
        },
        _ => 0,
    }
}

pub fn arith(a: Value, b: Value, op: char) -> Result<Value, String> {
    if matches!(a, Value::R8(_)) || matches!(b, Value::R8(_)) {
        let (x, y) = (a.as_f64(), b.as_f64());
        return Ok(Value::R8(match op { '+' => x + y, '-' => x - y, '*' => x * y, '/' => x / y, _ => x % y }));
    }
    let wide = matches!(a, Value::I8(_)) || matches!(b, Value::I8(_));
    let (x, y) = (a.as_i64(), b.as_i64());
    if matches!(op, '/' | '%') && y == 0 {
        return throw("System.DivideByZeroException", "Attempted to divide by zero.");
    }
    let r = match op {
        '+' => x.wrapping_add(y),
        '-' => x.wrapping_sub(y),
        '*' => x.wrapping_mul(y),
        '/' => x.wrapping_div(y),
        '%' => x.wrapping_rem(y),
        '&' => x & y,
        '|' => x | y,
        _ => x ^ y,
    };
    Ok(if wide { Value::I8(r) } else { Value::I4(r as i32) })
}

fn ord(a: &Value, b: &Value) -> Ordering {
    if matches!(a, Value::R8(_)) || matches!(b, Value::R8(_)) {
        return a.as_f64().partial_cmp(&b.as_f64()).unwrap_or(Ordering::Equal);
    }
    a.as_i64().cmp(&b.as_i64())
}

fn ord_un(a: &Value, b: &Value) -> Ordering {
    if matches!(a, Value::R8(_)) || matches!(b, Value::R8(_)) {
        return ord(a, b);
    }
    (a.as_i64() as u64).cmp(&(b.as_i64() as u64))
}

/// brtrue: a boxed value is a non-null reference, whatever it contains.
fn truthy(v: &Value) -> bool {
    matches!(v, Value::Zero(_) | Value::Enum(..)) || v.as_bool()
}

fn eq_val(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Null, o) | (o, Value::Null) => matches!(o, Value::I4(0) | Value::I8(0)),
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Obj(x), Value::Obj(y)) => Arc::ptr_eq(x, y),
        (Value::Obj(_), _) | (_, Value::Obj(_)) => false,
        (Value::R8(_), _) | (_, Value::R8(_)) => a.as_f64() == b.as_f64(),
        _ => a.as_i64() == b.as_i64(),
    }
}

fn read_4(code: &[u8], pc: &mut usize) -> [u8; 4] {
    *pc += 4;
    code[*pc - 4..*pc].try_into().unwrap()
}

fn read_8(code: &[u8], pc: &mut usize) -> [u8; 8] {
    *pc += 8;
    code[*pc - 8..*pc].try_into().unwrap()
}

fn read_u16(code: &[u8], pc: &mut usize) -> usize {
    *pc += 2;
    u16::from_le_bytes([code[*pc - 2], code[*pc - 1]]) as usize
}

fn read_u32(code: &[u8], pc: &mut usize) -> u32 {
    u32::from_le_bytes(read_4(code, pc))
}

fn read_i32(code: &[u8], pc: &mut usize) -> i32 {
    i32::from_le_bytes(read_4(code, pc))
}