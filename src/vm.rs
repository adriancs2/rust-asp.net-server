use std::cmp::Ordering;
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::jit::{try_compile_method, CompiledMethod};
use crate::metadata::{strip_args, Assembly, MethodDef, MethodSig};
use crate::shims::dispatch_external;
use crate::name;
use crate::text::{subst, subst_all, Name, NameMap, Statics, Targs, Text, STRUCT};
use crate::value::{ObjData, RefTarget, Value, ObjRef};
use crate::webforms::types;

/// Prefix of an error that represents a managed exception: `__MANAGED_EX__:Type|message`.
pub const EX: &str = "__MANAGED_EX__:";
/// Raised by Response.End and Response.Redirect. Managed code cannot catch it.
pub const ABORT: &str = "__ABORT__";

/// The application is a classic Web Forms site. Set before the first assembly loads.
pub static CLASSIC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn throw<T>(type_name: &str, msg: impl AsRef<str>) -> Result<T, String> {
    Err(format!("{}{}|{}", EX, type_name, msg.as_ref()))
}

/// Remembers the latest framework calls. A watcher prints them once when no new call has come for five seconds.
fn recent_call(line: String) {
    use std::collections::VecDeque;
    use std::sync::{atomic::AtomicU64, atomic::Ordering::Relaxed, Mutex, Once};
    static RECENT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
    static COUNT: AtomicU64 = AtomicU64::new(0);
    static WATCH: Once = Once::new();
    COUNT.fetch_add(1, Relaxed);
    {
        let mut r = RECENT.lock().unwrap();
        if r.len() == 25 { r.pop_front(); }
        r.push_back(line);
    }
    WATCH.call_once(|| {
        std::thread::spawn(|| {
            let mut seen = 0;
            let mut told = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
                let now = COUNT.load(Relaxed);
                if now == seen && told != now {
                    told = now;
                    eprintln!("NO NEW CALL for 5 s after {} calls:", now);
                    for l in RECENT.lock().unwrap().iter() { eprintln!("  CALL {}", l); }
                }
                seen = now;
            }
        });
    });
}

type HostFn = dyn Fn(&mut Vm, Vec<Value>) -> Result<Option<Value>, String> + Send + Sync;
/// A delegate whose body is Rust code: lambdas of interpreted markup and `dynamic` call sites.
pub struct Closure(Box<HostFn>);
/// The assembly number of such a delegate. Its method token holds the parameter count.
pub const HOST: usize = u32::MAX as usize;

pub fn host_delegate(params: usize, f: impl Fn(&mut Vm, Vec<Value>) -> Result<Option<Value>, String> + Send + Sync + 'static) -> Value {
    Value::obj(ObjData::Delegate { asm_id: HOST as u32, method_token: params as u32, target: Box::new(Value::native(Arc::new(Closure(Box::new(f))))), type_args: Targs::default(), method_args: Targs::default(), declared: Name::default() })
}

pub struct Frame {
    pub method: &'static crate::sites::Method,
    pub code: &'static crate::exec::Code,
    /// The next instruction, while another frame runs
    pub pc: usize,
    /// Where the arguments start on the stack of values. The local variables follow them.
    pub base: usize,
    /// The end of the evaluation stack, while another frame runs
    pub sp: usize,
    /// No value of this frame is ever at or above this place.
    pub limit: usize,
    pub type_args: Targs,
    pub method_type_args: Targs,
    pub trying: Option<Box<crate::exec::Trying>>,
}

pub struct Vm {
    pub asm: Arc<Assembly>,
    pub assemblies: Vec<Arc<Assembly>>,
    pub asm_by_name: HashMap<String, usize>,
    pub failed_assemblies: HashSet<String>,
    pub type_to_asm: NameMap<usize>,
    pub bin_dirs: Vec<PathBuf>,
    pub app_root: PathBuf,
    pub statics: Statics,
    pub initialized_types: HashSet<(Name, Targs)>,
    pub http_items: HashMap<String, Value>,
    pub request_completed: bool,
    pub last_exception: Option<(String, Value)>,
    pub call_stack: Vec<Frame>,
    pub jit_enabled: bool,
    pub jit_cache: HashMap<(usize, usize), Option<Arc<CompiledMethod>>>,
    pub jit_handles: Vec<Value>,
    pub jit_hits: u64,
    pub steps: u64,
    /// The values of all frames: arguments, local variables and evaluation stacks
    pub vals: Vec<Value>,
    /// Empty argument lists that wait for the next call into the framework
    pub spare: Vec<Vec<Value>>,
    /// The managed thread that has the turn, and the locks that threads hold: owner and depth by object.
    pub thread: crate::threads::Current,
    pub locks: HashMap<usize, (u64, u32)>,
    pub pulses: HashMap<usize, u64>,
    /// Classic Web Forms mode: null references, bad casts and bad indexes raise the .NET exceptions.
    pub strict: bool,
    /// Coverage mode: a missing shim is recorded and returns null instead of failing the request.
    pub soft: bool,
    pub missing: HashMap<String, u32>,
    /// Prints the managed call chain of every error (RUST_ASPNET_TRACE=1).
    pub trace_errors: bool,
    /// Prints the last calls into the framework when one of them does not return (RUST_ASPNET_TRACE=2).
    pub trace_calls: bool,
    /// External members that ran, with call and failure counts (filled in coverage mode).
    pub trace: Option<HashMap<(String, String), (u32, u32)>>,
    /// Rows of the MemberRef table that executed (filled in coverage mode).
    pub ran_refs: HashSet<usize>,
    pub web: crate::webforms::WebState,
    pub method_infos: HashMap<(usize, u32), Value>,
    /// Other reflection objects by a key that names them
    pub infos: HashMap<String, Value>,
    pub bin_preloaded: bool,
    pub bases: NameMap<Name>,
    /// Generic arguments that a type passes to its base class: `class A<T> : B<T, int>` -> ["!0", "System.Int32"].
    base_args: NameMap<Vec<Name>>,
    /// Classes made from script files (Razor views): class name -> virtual path. They have no metadata of their own.
    script_types: HashMap<String, String>,
    interfaces: NameMap<Vec<Name>>,
    generic_interfaces: NameMap<Vec<Name>>,
    /// (class, method, parameters, generic parameters, explicit implementations count, parameter types) -> method
    virtual_cache: HashMap<(Name, Name, u16, i16, bool, Option<Targs>), Option<(usize, usize)>>,
    /// What `quick` remembers: answers about types, types by handle, and type names as strings
    pub type_answers: HashMap<(Name, Name, Name), Value>,
    /// The names of texts that are types, by address. The table keeps the texts, so an address stays theirs.
    pub text_names: HashMap<usize, (Text, Name)>,
    /// Properties, methods and fields of types that reflection has listed
    pub members: HashMap<(u8, String, i32), Vec<Value>>,
    pub type_handles: HashMap<i64, Value>,
    /// The same for types with open parameters, by the arguments of the running frame
    pub open_handles: HashMap<(i64, Targs, Targs), Value>,
    pub type_texts: HashMap<Name, Value>,
    /// Answers of `find_type`
    pub markup_types: std::cell::RefCell<HashMap<Name, Option<String>>>,
    /// HttpContext.Current
    pub context: Value,
    /// Answers of `targs_up`
    targs_cache: HashMap<(Name, Targs, Name), Targs>,
    /// Answers of `is_named`
    is_types: std::sync::Mutex<HashMap<(Name, Name), bool>>,
    pub sites: crate::sites::Sites,
    /// Names that no assembly defines, so that nobody searches the folders for them again.
    no_such_type: HashSet<String>,
    /// Calls, own time and total time by method (RUST_ASPNET_PROFILE=1). Reported after each request.
    pub profile: Option<HashMap<String, (u32, f64, f64)>>,
    pub profile_child: f64,
}

impl Vm {
    pub fn new(asm: Arc<Assembly>, app_root: PathBuf) -> Self {
        let mut asm_by_name = HashMap::default();
        if !asm.name.is_empty() {
            asm_by_name.insert(asm.name.to_ascii_lowercase(), 0);
        }
        let mut bin_dirs = Vec::new();
        let bin = app_root.join("bin");
        if bin.is_dir() {
            bin_dirs.push(bin.clone());
            if let Ok(rd) = std::fs::read_dir(&bin) {
                for e in rd.flatten() {
                    // The compiler is a program of its own: ASP.NET never looks for assemblies there.
                    if e.path().is_dir() && !e.file_name().eq_ignore_ascii_case("roslyn") {
                        bin_dirs.push(e.path());
                    }
                }
            }
        }
        let mut vm = Vm {
            asm: Arc::clone(&asm),
            assemblies: vec![asm],
            asm_by_name,
            failed_assemblies: HashSet::default(),
            type_to_asm: Default::default(),
            bin_dirs,
            app_root,
            statics: Default::default(),
            initialized_types: HashSet::default(),
            thread: Default::default(),
            locks: HashMap::default(),
            pulses: HashMap::default(),
            http_items: HashMap::default(),
            request_completed: false,
            last_exception: None,
            call_stack: Vec::new(),
            jit_enabled: false,
            jit_cache: HashMap::default(),
            jit_handles: Vec::new(),
            jit_hits: 0,
            steps: 0,
            vals: Vec::new(),
            spare: Vec::new(),
            strict: false,
            // RUST_ASPNET_SOFT=1 lists many missing members in one run. Results are then unreliable.
            soft: std::env::var_os("RUST_ASPNET_SOFT").is_some(),
            missing: HashMap::default(),
            trace_errors: std::env::var_os("RUST_ASPNET_TRACE").is_some(),
            trace_calls: std::env::var("RUST_ASPNET_TRACE").map(|v| v == "2").unwrap_or(false),
            trace: None,
            ran_refs: HashSet::default(),
            web: Default::default(),
            method_infos: HashMap::default(),
            infos: HashMap::default(),
            bin_preloaded: false,
            bases: Default::default(),
            base_args: Default::default(),
            script_types: HashMap::default(),
            interfaces: Default::default(),
            generic_interfaces: Default::default(),
            virtual_cache: HashMap::default(),
            is_types: Default::default(),
            targs_cache: HashMap::default(),
            type_answers: HashMap::default(),
            text_names: HashMap::default(),
            members: HashMap::default(),
            type_handles: HashMap::default(),
            open_handles: HashMap::default(),
            type_texts: HashMap::default(),
            markup_types: Default::default(),
            context: Value::obj(ObjData::HttpContextMarker),
            sites: Default::default(),
            no_such_type: HashSet::default(),
            profile: std::env::var_os("RUST_ASPNET_PROFILE").map(|_| Default::default()),
            profile_child: 0.0,
        };
        vm.register_assembly_types(0);
        vm
    }

    pub fn add_probe_dir(&mut self, dir: PathBuf) {
        if dir.is_dir() && !self.bin_dirs.iter().any(|d| d == &dir) {
            self.bin_dirs.push(dir);
        }
    }

    pub fn method_info(&mut self, asm_id: usize, tok: u32, is_ctor: bool, owner: &str, name: &str) -> Value {
        self.method_infos
            .entry((asm_id, tok))
            .or_insert_with(|| {
                let ty = if is_ctor { "System.Reflection.ConstructorInfo" } else { "System.Reflection.MethodInfo" };
                Value::managed(ty)
                    .with("$asmId", Value::I4(asm_id as i32))
                    .with("$tok", Value::I4(tok as i32))
                    .with("$owner", Value::str(owner))
                    .with("$name", Value::str(name))
            })
            .clone()
    }

    /// Nothing counts or reports the calls.
    #[inline]
    pub fn unobserved(&self) -> bool { self.trace.is_none() && self.profile.is_none() && !self.trace_calls }

    pub fn cur_asm_id(&self) -> usize {
        self.call_stack.last().map(|f| f.method.target.0).unwrap_or(0)
    }

    pub fn cur_asm(&self) -> &Arc<Assembly> {
        &self.assemblies[self.cur_asm_id()]
    }

    pub fn find_method(&self, type_name: &str, method_name: &str) -> Option<(usize, usize)> {
        let &asm_id = self.type_to_asm.get(type_name)?;
        let m_idx = self.assemblies[asm_id].find_method(type_name, method_name)?;
        Some((asm_id, m_idx))
    }

    /// True for core .NET Framework and natively-shimmed libraries that should keep using Rust shims
    /// instead of executing their .NET DLL bytecode. Pure-C# NuGet packages in `bin/` (such as
    /// `Microsoft.Extensions.*`) are allowed to load dynamically.
    fn is_shimmed_assembly(lower: &str) -> bool {
        // A classic site brings its own Json.NET, which it extends with its own classes.
        if lower == "newtonsoft.json" { return !CLASSIC.load(std::sync::atomic::Ordering::Relaxed); }
        matches!(
            lower,
            "mscorlib"
                | "netstandard"
                | "system"
                | "system.core"
                | "system.web"
                | "system.web.extensions"
                | "system.web.services"
                | "system.web.applicationservices"
                | "system.web.dynamicdata"
                | "system.web.entity"
                | "system.data"
                | "system.data.datasetextensions"
                | "system.data.linq"
                | "system.data.sqlite"
                | "system.xml"
                | "system.xml.linq"
                | "system.configuration"
                | "system.drawing"
                | "system.componentmodel.dataannotations"
                | "system.enterpriseservices"
                | "system.runtime.serialization"
                | "system.security"
                | "system.net.http"
                | "system.memory"
                | "system.buffers"
                | "system.numerics.vectors"
                | "system.runtime.compilerservices.unsafe"
                | "system.text.json"
                | "system.diagnostics.diagnosticsource"
                | "microsoft.csharp"
                | "microsoft.visualbasic"
        )
    }

    fn register_assembly_types(&mut self, asm_id: usize) {
        let asm = Arc::clone(&self.assemblies[asm_id]);
        let mut base_asm_refs = Vec::new();
        for td in &asm.type_defs {
            let row = td.extends >> 2;
            let tok = [0x0200_0000u32, 0x0100_0000, 0x1B00_0000, 0][(td.extends & 3) as usize] | row;
            let (base_name, base_asm) = asm.resolve_type_token_with_asm(tok);
            self.type_to_asm.entry(td.full_name.clone().to_string()).or_insert(asm_id);
            self.bases.insert(td.full_name.clone().to_string(), base_name.clone().into());
            if tok >> 24 == 0x1B {
                if let Some(a) = asm.type_spec_args.get((row as usize).wrapping_sub(1)).filter(|a| !a.is_empty()) {
                    self.base_args.insert(td.full_name.clone(), a.clone());
                }
            }
            if base_name == "System.ValueType" {
                td.full_name.mark(STRUCT);
            }
            if !base_asm.is_empty() && !Self::is_shimmed_assembly(&base_asm.to_ascii_lowercase()) {
                base_asm_refs.push(base_asm);
            }
        }
        for (ty, ifaces) in asm.generic_interfaces.iter() { self.generic_interfaces.entry(*ty).or_default().extend(ifaces); }
        for (ty, ifaces) in asm.interfaces.iter() { self.interfaces.entry(*ty).or_default().extend(ifaces); }
        self.forget_sites();
        self.no_such_type.clear();
        // Ensure direct non-shimmed base-class assemblies are loaded so inheritance chains are complete.
        for dep in base_asm_refs {
            let _ = self.ensure_assembly(&dep);
        }
    }

    /// Ensures a type by full name (with optional `, AssemblyName`) is loaded, probing `bin_dirs` if needed.
    pub fn ensure_type(&mut self, raw_name: &str) -> bool {
        // A constructed type (`X<A,B>`) loads through its definition.
        let raw_name = crate::metadata::strip_args(raw_name.trim());
        let (ty, asm_hint) = raw_name
            .split_once(',')
            .map(|(t, a)| (t.trim(), a.trim()))
            .unwrap_or((raw_name.trim(), ""));
        if ty.is_empty() {
            return false;
        }
        if !asm_hint.is_empty() {
            let _ = self.ensure_assembly(asm_hint);
        }
        if self.is_user_type(ty) {
            return true;
        }
        if self.no_such_type.contains(ty) { return false; }
        // Try DLLs whose name matches the top namespace prefix first (fast path, e.g. DotNetNuke.*).
        let prefix = ty.split('.').next().unwrap_or("").to_ascii_lowercase();
        let mut candidates: Vec<(bool, String)> = Vec::new();
        for dir in self.bin_dirs.clone() {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if !entry.file_type().is_ok_and(|t| t.is_dir()) && p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("dll")).unwrap_or(false) {
                        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                            let low = stem.to_ascii_lowercase();
                            if !self.asm_by_name.contains_key(&low)
                                && !self.failed_assemblies.contains(&low)
                                && !Self::is_shimmed_assembly(&low)
                            {
                                let matches_prefix = !prefix.is_empty() && low.starts_with(&prefix);
                                candidates.push((matches_prefix, stem.to_string()));
                            }
                        }
                    }
                }
            }
        }
        // Sort matching prefix first
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (_, stem) in candidates {
            let _ = self.ensure_assembly(&stem);
            if self.is_user_type(ty) {
                return true;
            }
        }
        self.no_such_type.insert(ty.to_string());
        false
    }

    /// Loads all non-shimmed managed DLLs from `bin_dirs` once (mimicking ASP.NET's `bin\` preload
    /// so `AppDomain.GetAssemblies()` / `BuildManager.GetReferencedAssemblies()` discover `IDnnStartup` types).
    pub fn ensure_bin_assemblies(&mut self) {
        if self.bin_preloaded {
            return;
        }
        self.bin_preloaded = true;
        let mut stems = Vec::new();
        for dir in self.bin_dirs.clone() {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if !entry.file_type().is_ok_and(|t| t.is_dir()) && p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("dll")).unwrap_or(false) {
                        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                            stems.push(stem.to_string());
                        }
                    }
                }
            }
        }
        for stem in stems {
            let _ = self.ensure_assembly(&stem);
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

    pub fn base_of(&self, ty: &str) -> Option<Name> {
        self.bases.get(ty).copied().or_else(|| types::get(ty).map(|t| Name::new(&t.base))).filter(|b| !b.is_empty())
    }

    /// The base class with the arguments that `full` gives it.
    pub fn base_full(&self, full: &str) -> Option<String> {
        let plain = strip_args(full);
        let b = self.base_of(plain)?;
        Some(match self.base_args.get(plain) {
            Some(a) if !b.contains('<') => { let have = crate::metadata::generic_args(full); format!("{}<{}>", b, a.iter().map(|t| subst_params(t, &have, &[])).collect::<Vec<_>>().join(",")) }
            _ => b.to_string(),
        })
    }

    pub fn add_script_type(&mut self, name: &str, base: &str, base_args: Vec<String>, vpath: &str) {
        self.bases.insert(name, base.into());
        self.base_args.insert(name, base_args.into_iter().map(Name::from).collect());
        self.script_types.insert(name.into(), vpath.into());
        self.forget_sites();
    }

    /// Everything that was derived from the loaded assemblies.
    fn forget_sites(&mut self) {
        self.virtual_cache.clear();
        self.is_types.lock().unwrap().clear();
        self.targs_cache.clear();
        self.markup_types.borrow_mut().clear();
        self.type_answers.clear();
        self.type_handles.clear();
        self.open_handles.clear();
        self.members.clear();
    }

    /// The spelling of a class name that markup may write in another case.
    pub fn declared_name(&self, n: &str) -> Option<String> {
        if self.is_user_type(n) { return Some(n.into()); }
        self.bases.iter().map(|b| b.0).find(|k| k.eq_ignore_ascii_case(n)).map(|k| k.to_string())
    }

    pub fn is_user_type(&self, ty: &str) -> bool {
        self.bases.contains_key(ty)
    }

    /// The nearest framework class of a user type: `ClassASPNET.GridPage` -> `System.Web.UI.Page`.
    pub fn framework_base(&self, ty: &str) -> Name {
        let mut cur = Name::new(ty);
        while let Some(b) = self.bases.at(cur) { cur = *b; }
        cur
    }

    pub fn is_type(&self, ty: &str, target: &str) -> bool {
        self.is_named(Name::new(ty), Name::new(target))
    }

    /// Whether the class `ty` is, derives from or implements `target`; generic arguments do not count.
    pub fn is_named(&self, ty: Name, target: Name) -> bool {
        let (ty, target) = (ty.plain(), target.plain());
        if ty == target || target == "System.Object" { return true; }
        if let Some(yes) = self.is_types.lock().unwrap().get(&(ty, target)) { return *yes; }
        let yes = self.derives(ty, target);
        self.is_types.lock().unwrap().insert((ty, target), yes);
        yes
    }

    fn derives(&self, ty: Name, target: Name) -> bool {
        let mut cur = ty;
        loop {
            if cur == target { return true; }
            if let Some(list) = self.interfaces.at(cur) {
                if list.iter().any(|i| i.plain() == target || self.is_named(*i, target)) { return true; }
            }
            match self.bases.at(cur) {
                Some(b) if !b.is_empty() => cur = b.plain(),
                Some(_) => return false,
                None => return types::is_a(&cur, &target) || cur == "System.Threading.Tasks.Task`1" && target == "System.Threading.Tasks.Task",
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
                    .filter_map(|f| asm.constants.get(&(f - 1)).map(|v| (asm.field_defs[f - 1].name.to_string(), *v)))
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
            "System.DateTime" => Value::obj(ObjData::DateTime(0, 0)),
            "System.TimeSpan" => Value::obj(ObjData::TimeSpan(0)),
            // Empty views
            "System.Memory`1" | "System.ReadOnlyMemory`1" | "System.Span`1" | "System.ReadOnlySpan`1" => Value::str(""),
            "System.Drawing.Color" | "System.Web.UI.WebControls.Unit" | "System.Web.UI.WebControls.FontUnit" => Value::str(""),
            "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16" | "System.Int32" | "System.UInt32" => Value::I4(0),
            t if Name::find(strip_args(t)).is_some_and(|n| n.has(STRUCT)) => {
                let v = Value::managed(strip_args(t));
                v.setf("$struct", Value::Bool(true));
                v.set_targs(Targs::of(&crate::metadata::generic_args(t)));
                v
            }
            t if self.is_enum(t) => Value::I4(0),
            _ => Value::Null,
        }
    }

    /// Converts an evaluation-stack value to its boxed form for a static type.
    pub fn coerce(&self, v: Value, ty: &str) -> Value {
        // As an object, a boxed zero stays boxed: without the box it would look like null.
        if ty == "System.Object" && matches!(v, Value::Zero(_)) { return v; }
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

    pub fn type_name(&self, v: &Value) -> Name {
        match v {
            Value::Null | Value::Ref(_) => name!("System.Object"),
            Value::Bool(_) => name!("System.Boolean"),
            Value::I4(_) => name!("System.Int32"),
            Value::I8(_) => name!("System.Int64"),
            Value::R8(_) => name!("System.Double"),
            Value::Str(_) => name!("System.String"),
            Value::Char(_) => name!("System.Char"),
            Value::Dec(_) => name!("System.Decimal"),
            Value::Enum(t, _) => *t,
            Value::Zero(t) => Name::new(t),
            Value::Obj(o) => match &*o.lock().unwrap() {
                ObjData::Managed { type_name, .. } => *type_name,
                ObjData::Array { elem_type, .. } => Name::from(format!("{}[]", elem_type.split('|').next().unwrap_or(""))),
                ObjData::List(_) => name!("System.Collections.Generic.List`1"),
                ObjData::Map(_) | ObjData::Dict(_) => name!("System.Collections.Generic.Dictionary`2"),
                ObjData::DateTime(..) => name!("System.DateTime"),
                ObjData::TimeSpan(_) => name!("System.TimeSpan"),
                ObjData::StringBuilder(_) => name!("System.Text.StringBuilder"),
                ObjData::Writer(_) => name!("System.Web.UI.HtmlTextWriter"),
                ObjData::Exception { type_name, .. } => Name::new(type_name),
                ObjData::HttpContextMarker => name!("System.Web.HttpContext"),
                ObjData::HttpRequestMarker => name!("System.Web.HttpRequest"),
                ObjData::HttpResponseMarker => name!("System.Web.HttpResponse"),
                ObjData::HttpItemsMarker => name!("System.Collections.IDictionary"),
                ObjData::HttpApplicationMarker => name!("System.Web.HttpApplication"),
                ObjData::HttpCookieCollectionMarker { .. } => name!("System.Web.HttpCookieCollection"),
                ObjData::NameValueMarker(_) => name!("System.Collections.Specialized.NameValueCollection"),
                ObjData::HttpCookie { .. } => name!("System.Web.HttpCookie"),
                ObjData::Uri(_) => name!("System.Uri"),
                ObjData::Delegate { .. } | ObjData::Multicast(_) => name!("System.Delegate"),
                ObjData::Enumerator { .. } => name!("System.Collections.IEnumerator"),
                ObjData::Encoding(_) => name!("System.Text.Encoding"),
                _ => name!("System.Object"),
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
            Value::Str(s) if t == "System.Guid" => crate::netfx::guid_text(s).is_some(),
            Value::Str(_) => matches!(t, "System.String" | "System.Type" | "System.Reflection.MemberInfo" | "System.Reflection.TypeInfo" | "System.Reflection.ICustomAttributeProvider" | "System.Collections.IEnumerable" | "System.IComparable" | "System.IConvertible"),
            Value::Obj(o) => {
                let g = o.lock().unwrap();
                let any = |list: &[&str]| list.iter().any(|x| t.ends_with(x));
                match &*g {
                    ObjData::Managed { type_name, .. } => {
                        let n = type_name.clone();
                        drop(g);
                        if n == "System.Linq.IOrderedEnumerable`1" { return any(&["IOrderedEnumerable`1", "IOrderedQueryable`1", "Linq.IQueryable`1", "Linq.IQueryable", ".IEnumerable`1", ".IEnumerable"]); }
                        self.is_type(&n, t) && (!target.contains('<') || self.fits_arguments(v, &n, target))
                    }
                    // One representation serves every sequential collection.
                    ObjData::List(_) => matches!(t, "System.Linq.IQueryable`1" | "System.Linq.IQueryable" | "System.Linq.IOrderedQueryable`1" | "System.Linq.IOrderedEnumerable`1") || t.starts_with("System.Collections.") && !["Dictionary", "Hashtable", "Set`1", "SortedList"].iter().any(|x| t.contains(x)),
                    ObjData::Delegate { declared, .. } if !declared.is_empty() => {
                        let d = declared.clone();
                        drop(g);
                        self.delegate_is(&d, target)
                    }
                    ObjData::Multicast(l) if !l.is_empty() => { let first = l[0].clone(); drop(g); self.is_instance(&first, target) }
                    ObjData::Delegate { .. } | ObjData::Multicast(_) => !self.is_user_type(t) && t != "System.String" || self.bases.get(t).map(|b| b == "System.MulticastDelegate").unwrap_or(false),
                    ObjData::Array { .. } => t.ends_with("[]") || any(&["System.Array", "IList", "IList`1", "ICollection", "IEnumerable", "IEnumerable`1"]),
                    ObjData::Map(_) | ObjData::Dict(_) => any(&["Dictionary`2", "IDictionary", "Hashtable", "ICollection", "IEnumerable", "IEnumerable`1", "ICollection`1", "IReadOnlyCollection`1", "Set`1", "OrderedDictionary", "ListDictionary", "HybridDictionary", "SortedList", "SortedList`2"]),
                    ObjData::Uri(_) => t == "System.Uri",
                    ObjData::DateTime(..) => t == "System.DateTime",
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
            // Every boxed primitive and enum
            _ if matches!(t, "System.IConvertible" | "System.IComparable" | "System.IFormattable" | "System.ValueType") => true,
            Value::I4(_) => t == "System.Int32",
            Value::I8(_) => matches!(t, "System.Int64" | "System.UInt32" | "System.UInt64"),
            Value::Enum(own, _) if t == "System.Enum" => !small_integer(own),
            _ => self.type_name(v) == t,
        }
    }

    /// For an object whose class has the generic type `target`: whether the arguments can match as well.
    /// Only arguments that have nothing to do with each other are refused.
    fn fits_arguments(&self, v: &Value, ty: &str, target: &str) -> bool {
        let want = crate::metadata::generic_args(target);
        let mut forms = Vec::new();
        self.generic_forms(ty, v.targs().strings(), strip_args(target), &mut forms, 0);
        let close = |x: &String, y: &String| x == y || x.contains('!') || y.contains('!') || self.is_type(x, strip_args(y)) || self.is_type(y, strip_args(x));
        forms.is_empty() || forms.iter().any(|f| f.len() != want.len() || f.iter().zip(&want).all(|(x, y)| close(x, y)))
    }

    /// Collects the argument lists with which `ty<have>` derives from or implements `name`.
    fn generic_forms(&self, ty: &str, have: Vec<String>, name: &str, out: &mut Vec<Vec<String>>, depth: u8) {
        let (mut cur, mut have) = (strip_args(ty).to_string(), have);
        while depth < 12 {
            if cur == name && !have.is_empty() { out.push(have.clone()); }
            for i in self.generic_interfaces.get(&cur).into_iter().flatten() {
                let args = crate::metadata::generic_args(i).iter().map(|t| subst_params(t, &have, &[])).collect();
                self.generic_forms(i, args, name, out, depth + 1);
            }
            let next = self.base_args.get(&cur).map(|a| a.iter().map(|t| subst_params(t, &have, &[])).collect()).unwrap_or_default();
            match self.bases.get(&cur) { Some(b) if !b.is_empty() => cur = strip_args(b).to_string(), _ => return }
            have = next;
        }
    }

    /// Whether a delegate of type `have` can be used as `want`. Only the result of a function may be more specific.
    fn delegate_is(&self, have: &str, want: &str) -> bool {
        if matches!(want, "System.Delegate" | "System.MulticastDelegate" | "System.ICloneable" | "System.Runtime.Serialization.ISerializable") { return true; }
        if strip_args(have) != strip_args(want) { return false; }
        let (a, b) = (crate::metadata::generic_args(have), crate::metadata::generic_args(want));
        if a.len() != b.len() { return true; }
        let func = have.starts_with("System.Func`");
        a.iter().zip(&b).enumerate().all(|(i, (x, y))| x == y || y.starts_with('!') || x.starts_with('!') || func && i + 1 == a.len() && self.is_type(strip_args(x), strip_args(y)) && generic_same(x, y))
    }

    /// The ParseChildren setting of a class: Some(true) when child tags are properties.
    pub fn parse_children(&self, ty: &str) -> Option<bool> {
        let mut cur = Name::new(ty);
        while let Some(&asm_id) = self.type_to_asm.at(cur) {
            let asm = &self.assemblies[asm_id];
            if let Some(&i) = asm.type_by_name.at(cur) {
                let parent = ((i as u32 + 1) << 5) | 3;
                if let Some(a) = asm.custom_attrs.iter().find(|a| a.0 == parent && a.1 == "System.Web.UI.ParseChildrenAttribute") {
                    // (bool), (bool, default property) or (type of the children)
                    return Some(if a.3.first().map(|p| p == "System.Boolean").unwrap_or(false) { a.2.get(2) == Some(&1) } else { a.2.windows(20).any(|w| w == b"ChildrenAsProperties") && a.2.last() == Some(&1) });
                }
            }
            cur = *self.bases.at(cur)?;
        }
        types::get(&cur).map(|t| t.flags.contains('p'))
    }

    // ---- Members ----

    /// Finds a method on a type specifically within `asm_id` (prevents collisions on compiler-generated types like `<>f__AnonymousType*`).
    pub fn find_method_in_asm(&self, asm_id: usize, ty: &str, name: &str, argc: usize, params: Option<&[Name]>, gen_arity: Option<usize>, explicit: bool) -> Option<(usize, usize)> {
        let asm = self.assemblies.get(asm_id)?;
        let candidates = overloads(asm, *asm.type_by_name.get(ty)?, name, argc, gen_arity, explicit);
        let exact = params.and_then(|p| fitting(asm, &candidates, p));
        if let Some(m) = exact { return Some((asm_id, m)); }
        // Not the right overload: the search along the base classes decides, unless the name of the class is ambiguous.
        if params.is_some() && self.type_to_asm.get(ty) == Some(&asm_id) { return None; }
        candidates.into_iter().find(|&c| may_fit(&asm.method_defs[c].sig.param_types, params)).map(|c| (asm_id, c))
    }

    /// Finds a method on a user type or its user-defined bases. An explicit interface implementation matches too.
    pub fn resolve_virtual(&mut self, ty: &str, name: &str, argc: usize, params: Option<&[Name]>) -> Option<(usize, usize)> {
        self.resolve_virtual_gen(ty, name, argc, params, None)
    }

    pub fn resolve_virtual_gen(&mut self, ty: &str, name: &str, argc: usize, params: Option<&[Name]>, gen_arity: Option<usize>) -> Option<(usize, usize)> {
        self.resolve_member(ty, name, argc, params, gen_arity, true)
    }

    /// Whether a call through this class can reach an explicit implementation: only a call through an interface can.
    pub fn is_interface(&self, ty: &str) -> bool {
        match self.type_to_asm.get(ty).and_then(|&a| Some((a, *self.assemblies[a].type_by_name.get(ty)?))) {
            Some((a, t)) => self.assemblies[a].type_defs[t].flags & 0x20 != 0,
            None => { let mut c = ty.rsplit(['.', '+']).next().unwrap_or("").chars(); c.next() == Some('I') && c.next().map(|c| c.is_uppercase()).unwrap_or(false) }
        }
    }

    /// `explicit`: methods named `Interface.Method` count as well.
    pub fn resolve_member(&mut self, ty: &str, name: &str, argc: usize, params: Option<&[Name]>, gen_arity: Option<usize>, explicit: bool) -> Option<(usize, usize)> {
        let ty = Name::find(ty)?;
        if !self.bases.has(ty) {
            return None;
        }
        let key = (ty, Name::new(name), argc as u16, gen_arity.map(|g| g as i16).unwrap_or(-1), explicit, params.map(Targs::new));
        if let Some(r) = self.virtual_cache.get(&key) {
            return *r;
        }
        let mut cur = ty;
        while self.script_types.contains_key(cur.as_str()) {
            cur = *self.bases.at(cur)?;
        }
        let mut found = None;
        while let Some(&asm_id) = self.type_to_asm.at(cur) {
            let asm = &self.assemblies[asm_id];
            let Some(&ti) = asm.type_by_name.at(cur) else { break };
            let candidates = overloads(asm, ti, name, argc, gen_arity, explicit);
            if !candidates.is_empty() {
                // An override of a generic base writes the real type where the call has a generic parameter.
                if let Some(m) = params.and_then(|p| fitting(asm, &candidates, p)) { found = Some((asm_id, m)); break; }
                // Another overload: a base class can still declare the right one. The first candidate counts when
                // nothing fits better.
                if found.is_none() { found = candidates.iter().find(|&&c| may_fit(&asm.method_defs[c].sig.param_types, params)).map(|c| (asm_id, *c)); }
                if params.is_none() { break; }
            }
            cur = self.bases.at(cur).copied().unwrap_or_default();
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
                let real = ret.strip_prefix('!').and_then(|n| n.parse::<usize>().ok()).and_then(|n| target.targs().get(n).copied());
                return Ok(self.coerce(v, &real.unwrap_or(ret)));
            }
            if let Some(&asm_id) = self.type_to_asm.get(&cur) {
                let asm = &self.assemblies[asm_id];
                let td = &asm.type_defs[asm.type_by_name[&cur]];
                if let Some(fd) = (td.field_list..td.field_end).map(|f| &asm.field_defs[f - 1]).find(|f| f.name == name) {
                    let ft = fd.type_name.clone();
                    let is_static = fd.flags & 0x10 != 0;
                    if is_static {
                        self.ensure_cctor(&cur)?;
                        return Ok(self.statics.get(&(Name::new(&cur), Name::new(name))).cloned().unwrap_or_else(|| self.default_of(&ft)));
                    }
                    if let Value::Obj(o) = target {
                        if let ObjData::Managed { fields, .. } = &*o.lock().unwrap() {
                            return Ok(self.coerce(fields.get(name).cloned().unwrap_or(Value::Null), &ft));
                        }
                    }
                }
            }
            cur = self.bases.get(&cur).cloned().unwrap_or_default().to_string().into();
        }
        Ok(self.external(&cur, &format!("get_{}", name), vec![target.clone()], None)?.unwrap_or(Value::Null))
    }

    pub fn set_member(&mut self, target: &Value, name: &str, value: Value) -> Result<(), String> {
        self.call_method(target, &format!("set_{}", name), vec![value]).map(|_| ())
    }

    pub fn new_object(&mut self, ty: &str, args: Vec<Value>) -> Result<Value, String> {
        let base = strip_args(ty);
        if self.is_user_type(base) {
            let targs = Targs::of(&crate::metadata::generic_args(ty));
            let obj = self.allocate(base.into());
            obj.set_targs(targs);
            if let Some((asm_id, m)) = self.resolve_virtual(base, ".ctor", args.len(), None) {
                let mut all = vec![obj.clone()];
                all.extend(args);
                self.exec_method_def_generic(asm_id, m, all, targs, Targs::default())?;
            }
            return Ok(obj);
        }
        let mut all = vec![Value::Null];
        all.extend(args);
        Ok(self.external(base, ".ctor", all, None)?.unwrap_or_else(|| Value::managed(base)))
    }

    /// Creates a control, page, module or handler. A class without a parameterless constructor comes from
    /// HttpRuntime.WebObjectActivator, where the application installs its dependency injection.
    pub fn activate(&mut self, ty: &str) -> Result<Value, String> {
        if let Some(&id) = self.type_to_asm.get(ty) {
            let asm = &self.assemblies[id];
            let td = &asm.type_defs[asm.type_by_name[ty]];
            let ctors: Vec<usize> = (td.method_list..td.method_end).map(|m| &asm.method_defs[m - 1]).filter(|m| m.name == ".ctor").map(|m| m.sig.param_count).collect();
            if ctors.iter().any(|c| *c > 0) {
                let key = (Name::new("System.Web.HttpRuntime"), Name::new("WebObjectActivator"));
                match self.statics.get(&key).cloned().filter(|v| !v.is_null()) {
                    // It also decides for a class that has both kinds of constructors.
                    Some(services) => { let v = self.call_method(&services, "GetService", vec![Value::str(ty)])?; if !v.is_null() || !ctors.contains(&0) { return Ok(v); } }
                    None if ctors.contains(&0) => {}
                    None => return throw("System.MissingMethodException", format!("No parameterless constructor defined for type '{}'.", ty)),
                }
            }
        }
        self.new_object(ty, vec![])
    }

    /// An object whose constructor has not run.
    pub fn new_object_raw(&mut self, ty: &str) -> Value {
        self.allocate(Name::new(ty))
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
                if matches!(&*o.lock().unwrap(), ObjData::Writer(_)) { return Ok(crate::webforms::render::text(v)); }
                let ty = match &*o.lock().unwrap() {
                    ObjData::Managed { type_name, .. } => type_name.clone(),
                    ObjData::List(_) => return Ok("System.Collections.Generic.List`1[System.Object]".into()),
                    ObjData::Array { elem_type, .. } => return Ok(format!("{}[]", elem_type)),
                    _ => String::new().into(),
                };
                if ty.is_empty() {
                    return Ok(v.to_display_string());
                }
                if let Some((asm_id, m)) = self.resolve_virtual(&ty, "ToString", 0, None) {
                    return Ok(self.exec_method_def(asm_id, m, vec![v.clone()])?.unwrap_or(Value::Null).to_display_string());
                }
                let class = self.framework_base(&ty);
                match self.external(&class, "ToString", vec![v.clone()], None)? {
                    Some(Value::Str(s)) => s.to_string(),
                    _ => ty.to_string(),
                }
            }
            _ => v.to_display_string(),
        })
    }

    pub fn ensure_cctor(&mut self, type_name: &str) -> Result<(), String> {
        self.ensure_cctor_generic(Name::new(type_name), Targs::default())
    }

    pub fn ensure_cctor_generic(&mut self, ty: Name, targs: Targs) -> Result<(), String> {
        if !self.initialized_types.insert((ty, targs)) { return Ok(()); }
        if let Some((asm_id, m_idx)) = self.find_method(&ty.plain(), ".cctor") {
            self.thread.hold += 1;
            let r = self.exec_method_def_generic(asm_id, m_idx, vec![], targs, Targs::default());
            self.thread.hold -= 1;
            r?;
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

    /// Where a variable of a frame is on the stack of values.
    fn place(&self, target: &RefTarget) -> Option<usize> {
        match target {
            RefTarget::Local(d, i) => self.call_stack.get(*d).map(|f| f.base + f.method.argc + i),
            RefTarget::Arg(d, i) => self.call_stack.get(*d).map(|f| f.base + i),
            _ => None,
        }
    }

    pub fn read_ref(&self, target: &RefTarget) -> Result<Value, String> {
        let v = match target {
            RefTarget::Local(..) | RefTarget::Arg(..) => self.place(target).and_then(|n| self.vals.get(n)).cloned().unwrap_or(Value::Null),
            RefTarget::StaticField(t, f) => self.statics.get(&(*t, *f)).cloned().unwrap_or(Value::Null),
            RefTarget::InstanceField(o, f) => match &*o.lock().unwrap() {
                ObjData::Managed { fields, .. } => fields.near(*f, 0).map(|x| x.1.clone()).unwrap_or(Value::Null),
                _ => Value::Null,
            },
            RefTarget::ArrayElem(o, i) => match &*o.lock().unwrap() {
                ObjData::Array { items, .. } => items.get(*i).cloned().unwrap_or(Value::Null),
                _ => Value::Null,
            },
        };
        if let Value::Ref(inner) = v {
            self.read_ref(&inner)
        } else {
            Ok(v)
        }
    }

    pub fn write_ref(&mut self, val: &Value, new_val: Value) -> Result<(), String> {
        let Value::Ref(target) = val else { return Ok(()) };
        // What was there is dropped at the end, when no lock is held any more.
        let _old = match target {
            RefTarget::Local(..) | RefTarget::Arg(..) => {
                let Some(slot) = self.place(target).and_then(|n| self.vals.get_mut(n)) else { return Ok(()) };
                if let (Value::Ref(_), RefTarget::Arg(..)) = (&*slot, target) { let r = slot.clone(); return self.write_ref(&r, new_val); }
                std::mem::replace(slot, new_val)
            }
            RefTarget::StaticField(t, f) => self.statics.insert((*t, *f), new_val).unwrap_or(Value::Null),
            RefTarget::InstanceField(o, f) => match &mut *o.lock().unwrap() {
                ObjData::Managed { fields, .. } => fields.insert(*f, new_val).unwrap_or(Value::Null),
                _ => return Ok(()),
            },
            RefTarget::ArrayElem(o, i) => match &mut *o.lock().unwrap() {
                ObjData::Array { items, .. } => match items.get_mut(*i) { Some(slot) => std::mem::replace(slot, new_val), None => return Ok(()) },
                _ => return Ok(()),
            },
        };
        Ok(())
    }

    // ---- Calls ----

    pub fn invoke_delegate(&mut self, del: &Value, call_args: Vec<Value>) -> Result<Option<Value>, String> {
        let Value::Obj(o) = del else { return throw("System.NullReferenceException", "Object reference not set to an instance of an object.") };
        let (asm_id, tok, target, del_targs, spec_args) = match &*o.lock().unwrap() {
            ObjData::Delegate { asm_id, method_token, target, type_args, method_args, .. } => (*asm_id as usize, *method_token, (**target).clone(), *type_args, *method_args),
            ObjData::Multicast(list) => (0, 0, Value::list(list.clone()), Targs::default(), Targs::default()),
            _ => return Err("Expected delegate object".into()),
        };
        if asm_id == HOST {
            let f = target.as_native::<Closure>().ok_or("Expected a closure")?;
            return (f.0)(self, call_args);
        }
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
                let r = self.exec_method_def_generic(asm_id, row - 1, args, del_targs, spec_args)?;
                Ok(r.map(|v| self.coerce(v, &md.sig.ret_type)))
            }
            0x0A => {
                let mr = self.assemblies[asm_id].member_refs[row - 1].clone();
                if !mr.class_assembly.is_empty() {
                    let _ = self.ensure_assembly(&mr.class_assembly);
                }
                if mr.sig.has_this || mr.sig.param_count == args.len() + 1 {
                    args.insert(0, target);
                }
                let targs = if !del_targs.is_empty() { del_targs } else { Targs::new(&mr.class_args) };
                if self.is_user_type(&mr.class_name) {
                    let gen_arity = Some(mr.sig.generic_param_count.max(spec_args.len()));
                    if let Some((t_asm, t_m)) = self.resolve_virtual_gen(&mr.class_name, &mr.name, mr.sig.param_count, Some(&mr.sig.param_types), gen_arity) {
                        let r = self.exec_method_def_generic(t_asm, t_m, args, targs, spec_args)?;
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

    pub fn external(&mut self, class: &str, name: &str, args: Vec<Value>, sig: Option<&MethodSig>) -> Result<Option<Value>, String> {
        let needs = sig.map(crate::sites::SigNeeds::of);
        self.external_with(Name::new(class), Name::new(name), args, sig.zip(needs.as_ref()), None)
    }

    /// Finds the implementation of a framework member by its name.
    pub fn dispatch(&mut self, class: &str, name: &str, args: Vec<Value>) -> crate::bcl::Ret {
        match crate::bcl::dispatch(self, class, name, &args) {
            Some(r) => { self.give_back(args); r }
            None => match crate::webforms::dispatch(self, class, name, &args) {
                Some(r) => r,
                None => dispatch_external(self, class, name, args),
            },
        }
    }

    /// A call into the framework: the signature with what it asks for, and the call site if there is one.
    pub fn external_with(&mut self, class: Name, name: Name, mut args: Vec<Value>, sig: Option<(&MethodSig, &crate::sites::SigNeeds)>, site: Option<&'static crate::sites::CallSite>) -> Result<Option<Value>, String> {
        if self.trace_calls {
            let from = self.call_stack.last().map(|f| self.assemblies[f.method.target.0].name.clone()).unwrap_or_default();
            recent_call(format!("{}::{}/{} from {}", class, name, args.len(), from));
        }
        for a in args.iter_mut() {
            if let Value::Zero(_) = a {
                *a = a.unzero();
            }
        }
        if matches!(name.as_str(), "Invoke" | "BeginInvoke" | "EndInvoke") && matches!(args.first(), Some(Value::Obj(o)) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. } | ObjData::Multicast(_))) {
            let d = args.remove(0);
            return match name.as_str() { "Invoke" => self.invoke_delegate(&d, args), "BeginInvoke" => crate::threads::begin_invoke(self, &d, &args), _ => crate::threads::end_invoke(self, &args[args.len() - 1]) };
        }
        // An abstract Execute reaches this point when the class is a Razor view.
        if !self.script_types.is_empty() && name == "Execute" {
            if let Some(path) = args.first().and_then(|t| self.script_types.get(self.type_name(t).as_str()).cloned()) {
                crate::webforms::razor::execute(self, &args[0].clone(), &path)?;
                return Ok(None);
            }
        }
        let mut outs: Vec<Value> = Vec::new();
        let mut returns_object = false;
        if let Some((s, n)) = sig {
            self.web.ret_hint = s.ret_type;
            if name == name!("GetBytes") && class == "System.BitConverter" || name == name!("Write") && class == "System.IO.BinaryWriter" { self.web.last_param = s.param_types.first().copied().unwrap_or_default(); }
            if name == name!(".ctor") && class == name!("System.DateTime") { self.web.last_param = s.param_types.last().copied().unwrap_or_default(); }
            let offset = args.len().saturating_sub(s.param_types.len());
            for (i, t) in &n.convert {
                let Some(a) = args.get_mut(offset + i) else { continue };
                let v = std::mem::take(a);
                args[offset + i] = if *t == "System.Data.SqlDbType" { Value::Enum(*t, v.as_i64()) } else { self.coerce(v, t) };
            }
            // A value that comes back as an object is boxed, so that 0 and false stay apart from null. `!1` of a
            // Dictionary<string, object> is an object too, also as an out parameter.
            let boxed = |vm: &Vm, t: &Name| *t == "System.Object" || t.starts_with('!') && t.trim_start_matches('!').parse::<usize>().ok().and_then(|n| vm.web.type_args.get(n)).map(|t| *t == "System.Object").unwrap_or(false);
            returns_object = n.ret_object && boxed(self, &s.ret_type);
            outs = n.outs.iter().filter(|o| boxed(self, &o.1)).filter_map(|(i, _)| args.get(offset + i).cloned()).collect();
        }
        let receiver = if self.trace_errors { args.first().map(|a| self.type_name(a)).unwrap_or_default() } else { Name::default() };
        // The static Object.Equals(a, b) asks a.Equals(b), which the application may define.
        if name == name!("Equals") && class == name!("System.Object") && args.len() == 2 && sig.is_some_and(|s| !s.0.has_this) {
            return Ok(Some(Value::Bool(if args[0].is_null() || args[1].is_null() { args[0].is_null() && args[1].is_null() } else { self.same_value(&args[0].clone(), &args[1].clone(), None)? })));
        }
        let base_call = args.len() == 1 && args[0].is_managed();
        let started = self.profile.is_some().then(|| (std::mem::take(&mut self.profile_child), std::time::Instant::now()));
        let result = match site.and_then(|s| s.quick.and_then(|q| q(self, s, &args))) {
            Some(r) => {
                self.give_back(args);
                r
            }
            None => self.dispatch(&class, &name, args),
        };
        if let Some((outer, start)) = started { self.note_time(format!("[{}::{}]", class, name), start, outer); }
        if let Some(trace) = self.trace.as_mut() {
            let e = trace.entry((class.to_string(), name.to_string())).or_insert((0, 0));
            e.0 += 1;
            if matches!(&result, Err(m) if m.starts_with("Unimplemented external method")) {
                e.1 += 1;
            }
        }
        for o in outs.iter().filter(|_| result.is_ok()) {
            let v = self.read_maybe_ref(o)?;
            if v.zero_like() { self.write_ref(o, v.zero())?; }
        }
        match result {
            Err(m) if m.starts_with("Unimplemented external method") => {
                // The message names the member that is missing, which may be deeper than this call.
                let member = m.trim_start_matches("Unimplemented external method: ").to_string();
                // The parameterless constructor of an unknown base class: the object exists already.
                if name == ".ctor" && base_call && member == format!("{}::.ctor", class) { return Ok(None); }
                let n = self.missing.entry(member.clone()).or_insert(0);
                *n += 1;
                if *n == 1 && self.trace_errors {
                    eprintln!("MISSING {} on {}", member, receiver);
                }
                if self.soft {
                    Ok(Some(sig.map(|s| self.default_of(&s.0.ret_type)).unwrap_or(Value::Null)))
                } else {
                    Err(m)
                }
            }
            Ok(Some(v)) => Ok(Some(match sig {
                Some((_, n)) if n.ret_coerce => self.coerce(v, &n.ret),
                Some(_) if returns_object => v.zero(),
                // On the evaluation stack an enum is a plain integer.
                Some(_) => match v { Value::Enum(_, n) => Value::I4(n as i32), v => v },
                _ => v,
            })),
            r => r,
        }
    }

    pub fn note_time(&mut self, key: String, start: std::time::Instant, outer: f64) {
        let total = start.elapsed().as_secs_f64() * 1000.0;
        let own = total - self.profile_child;
        self.profile_child = outer + total;
        if let Some(p) = self.profile.as_mut() { let e = p.entry(key).or_default(); e.0 += 1; e.1 += own; e.2 += total; }
    }

    pub fn report_profile(&mut self, what: &str) {
        let Some(p) = self.profile.as_mut() else { return };
        let all: Vec<_> = std::mem::take(p).into_iter().collect();
        eprintln!("PROFILE {}: {} calls", what, all.iter().map(|e| e.1 .0 as u64).sum::<u64>());
        for (title, by) in [("own ms", 1), ("total ms", 2), ("calls", 0)] {
            let mut list = all.clone();
            let key = |e: &(String, (u32, f64, f64))| match by { 0 => e.1 .0 as f64, 1 => e.1 .1, _ => e.1 .2 };
            list.sort_by(|a, b| key(b).total_cmp(&key(a)));
            eprintln!("  by {}", title);
            for e in list.iter().take(if std::env::var("RUST_ASPNET_PROFILE").is_ok_and(|v| v == "all") { 9999 } else if by == 2 { 90 } else { 30 }) { eprintln!("  {:9.2} {:9.2} {:7} {}", e.1 .1, e.1 .2, e.1 .0, e.0); }
        }
    }

    pub fn exec_method_def(&mut self, asm_id: usize, m_idx: usize, args: Vec<Value>) -> Result<Option<Value>, String> {
        self.exec_method_def_generic(asm_id, m_idx, args, Targs::default(), Targs::default())
    }

    pub fn exec_method_def_generic(&mut self, asm_id: usize, m_idx: usize, args: Vec<Value>, type_args: Targs, method_type_args: Targs) -> Result<Option<Value>, String> {
        let method = self.method((asm_id, m_idx));
        // The object knows its own generic arguments; map them to the class that declares the method.
        let type_args = if !method.generic_owner {
            Targs::default()
        } else if method.def.sig.has_this {
            let own = self.targs_on(args.first().unwrap_or(&Value::Null), method.def.owner_type);
            if own.is_empty() { type_args } else { own }
        } else {
            type_args
        };
        self.method_ready(method, type_args)?;

        // Library methods that generate IL at run time have a native version.
        if let Some(f) = method.native { return f(self, &args); }
        self.enter(method, args, type_args, method_type_args)
    }

    /// Runs the IL of a method that also has a native version.
    pub fn exec_il(&mut self, t: (usize, usize), args: Vec<Value>) -> Result<Option<Value>, String> {
        let method = self.method(t);
        let targs = self.targs_on(args.first().unwrap_or(&Value::Null), method.def.owner_type);
        self.enter(method, args, targs, Targs::default())
    }

    /// Native x86-64 code, if it is switched on and the method can have it.
    pub fn try_jit(&mut self, m: &crate::sites::Method, args: &[Value]) -> Option<Option<Value>> {
        let entry = match self.jit_cache.get(&m.target) {
            Some(c) => c.clone(),
            None => {
                let c = try_compile_method(&self.assemblies[m.target.0], &m.def).ok().map(Arc::new);
                self.jit_cache.insert(m.target, c.clone());
                c
            }
        };
        entry.map(|c| self.run_jit(&c, args))
    }

    /// Replaces generic parameters with the arguments of the running method, also inside other types:
    /// `IEnumerable`1<!!0>` -> `IEnumerable`1<X>`.
    pub fn subst_type(&self, ty: &str) -> String {
        match self.call_stack.last() {
            Some(f) if ty.contains('!') => subst_params(ty, &f.type_args, &f.method_type_args),
            _ => ty.to_string(),
        }
    }

    /// The same for a name.
    pub fn subst_name(&self, ty: Name) -> Name {
        if !ty.is_open() { return ty; }
        match self.call_stack.last() { Some(f) => subst(ty, f.type_args, f.method_type_args), None => ty }
    }

    pub fn close(&self, list: &[Name]) -> Targs {
        match self.call_stack.last() { Some(f) => subst_all(list, f.type_args, f.method_type_args), None => Targs::new(list) }
    }

    /// Follows the base classes of `ty<targs>` up to `owner` and returns the arguments `owner` has there.
    pub fn targs_up(&mut self, ty: Name, targs: Targs, owner: Name) -> Targs {
        let mut cur = ty.plain();
        if cur == owner { return targs; }
        if let Some(t) = self.targs_cache.get(&(cur, targs, owner)) { return *t; }
        let (key, mut have) = ((cur, targs, owner), targs);
        while cur != owner {
            let next = self.base_args.at(cur).map(|a| subst_all(a, have, Targs::default()));
            let Some(b) = self.bases.at(cur) else { have = Targs::default(); break };
            cur = *b;
            have = next.unwrap_or_default();
        }
        self.targs_cache.insert(key, have);
        have
    }

    pub fn targs_on(&mut self, this: &Value, owner: Name) -> Targs {
        let read;
        let this = match this { Value::Ref(_) => { read = self.read_maybe_ref(this).unwrap_or(Value::Null); &read } v => v };
        let Value::Obj(o) = this else { return Targs::default() };
        let (ty, own) = match &*o.lock().unwrap() { ObjData::Managed { type_name, targs, .. } => (*type_name, *targs), _ => return Targs::default() };
        self.targs_up(ty, own, owner)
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
        Value::managed(t).with_raw("_message", Value::str(m))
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

    /// Loading a user-defined struct yields a copy.
    /// `name` with the generic arguments that the type token gives it here.
    pub fn full_type(&self, tok: u32, name: Name) -> Name {
        if tok >> 24 != 0x1B || name.contains('<') { return name; }
        let row = (tok & 0x00FF_FFFF) as usize - 1;
        if let Some(p) = self.cur_asm().type_specs.get(row).filter(|p| p.starts_with('!')) { return self.subst_name(*p); }
        match self.cur_asm().type_spec_args.get(row) {
            Some(a) if !a.is_empty() => Name::from(format!("{}<{}>", name, crate::metadata::join(&self.close(a)))),
            _ => name,
        }
    }

    fn token_type(&self, tok: u32) -> Name {
        self.cur_asm().resolve_type_token(tok)
    }

    pub fn nullable_arg(&self, tok: u32) -> Option<Name> {
        if tok >> 24 != 0x1B || self.token_type(tok) != "System.Nullable`1" {
            return None;
        }
        self.cur_asm().type_spec_args.get((tok & 0x00FF_FFFF) as usize - 1)?.first().copied()
    }

    /// The generic arguments a delegate needs later: those of the class that declares the method
    /// and those of the method, both resolved in the method that creates the delegate.
    pub fn delegate_args(&self, asm_id: usize, tok: u32) -> (Targs, Targs) {
        let own = self.call_stack.last().map(|f| f.type_args).unwrap_or_default();
        let method = if tok >> 24 == 0x2B { self.close(&self.assemblies[asm_id].method_specs[(tok & 0x00FF_FFFF) as usize - 1].type_args) } else { Targs::default() };
        let tok = self.unwrap_method_spec_in(asm_id, tok);
        let class = if tok >> 24 == 0x0A { self.close(&self.assemblies[asm_id].member_refs[(tok & 0x00FF_FFFF) as usize - 1].class_args) } else { Targs::default() };
        (if class.is_empty() { own } else { class }, method)
    }

    pub fn unwrap_method_spec_in(&self, asm_id: usize, tok: u32) -> u32 {
        if (tok >> 24) == 0x2B {
            let row = (tok & 0x00FF_FFFF) as usize;
            self.assemblies[asm_id].method_specs.get(row.saturating_sub(1)).map(|ms| ms.method_token).unwrap_or(tok)
        } else {
            tok
        }
    }

}

/// Integer types that share one representation on the evaluation stack and only differ in a box.
/// Equal parameter types, where a generic parameter on either side stands for any type.
fn same_open(have: &[Name], want: &[Name]) -> bool {
    have.iter().zip(want).all(|(a, b)| a == b || a.is_open() || b.is_open())
}

/// The methods of a class with this name, number of parameters and number of generic parameters.
fn overloads(asm: &Assembly, ti: usize, name: &str, argc: usize, gen_arity: Option<usize>, explicit: bool) -> Vec<usize> {
    let td = &asm.type_defs[ti];
    let list = |hit: &dyn Fn(&MethodDef) -> bool| -> Vec<usize> {
        (td.method_list..td.method_end).map(|m| m - 1).filter(|&m| { let md = &asm.method_defs[m]; md.sig.param_count == argc && gen_arity.map(|g| md.sig.generic_param_count == g).unwrap_or(true) && hit(md) }).collect()
    };
    let name = Name::find(name);
    let own = name.map(|n| list(&|md| md.name == n)).unwrap_or_default();
    if !own.is_empty() || !explicit { return own; }
    // `Interface.Method`
    list(&|md| !md.name.starts_with('.') && md.name.rsplit_once('.').is_some_and(|x| name.is_some_and(|n| x.1 == n)))
}

/// The overload with exactly these parameter types, or one that only differs in generic parameters.
fn fitting(asm: &Assembly, candidates: &[usize], params: &[Name]) -> Option<usize> {
    let types = |c: &&usize| &asm.method_defs[**c].sig.param_types;
    candidates.iter().find(|c| types(c) == params).or_else(|| candidates.iter().find(|c| same_open(types(c), params))).copied()
}

/// Whether a method can be the one that a call means, although its parameter types are written differently: generic
/// parameters are open on one side. An index by number never reaches an indexer by name, though.
fn may_fit(have: &[Name], want: Option<&[Name]>) -> bool {
    let plain = |t: &Name| matches!(t.as_str(), "System.String" | "System.Int32" | "System.Int64" | "System.Boolean" | "System.Double" | "System.Decimal" | "System.DateTime" | "System.Guid");
    want.map(|w| have.iter().zip(w).all(|(a, b)| a == b || a.is_open() || b.is_open() || !(plain(a) && plain(b)))).unwrap_or(true)
}

pub fn small_integer(t: &str) -> bool {
    matches!(t, "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16")
}

/// A boxed Byte, SByte, Int16 or UInt16: a number that remembers its type.
pub fn box_small(v: Value, t: &str) -> Result<Value, Value> {
    match v {
        Value::I4(n) if small_integer(t) => Ok(Value::Enum(t.into(), n as i64)),
        v => Err(v),
    }
}

/// The struct inside a box, as a value of its own.
pub fn unboxed(v: Value) -> Value {
    if let Value::Obj(o) = &v {
        if let ObjData::Managed { type_name, targs, fields } = &*o.lock().unwrap() {
            if fields.has(name!("$boxed")) { let mut fields = fields.clone(); fields.remove("$boxed"); return Value::obj(ObjData::Managed { type_name: *type_name, targs: *targs, fields }); }
        }
    }
    v
}

/// Replaces `!n` with `targs[n]` and `!!n` with `margs[n]` anywhere in a type name.
pub fn subst_params<S: AsRef<str>>(ty: &str, targs: &[S], margs: &[S]) -> String {
    if !ty.contains('!') {
        return ty.to_string();
    }
    let mut out = String::with_capacity(ty.len() + 32);
    let mut rest = ty;
    while let Some(i) = rest.find('!') {
        out.push_str(&rest[..i]);
        let method = rest[i..].starts_with("!!");
        let num = &rest[i + 1 + method as usize..];
        let len = num.bytes().take_while(|b| b.is_ascii_digit()).count();
        let end = i + 1 + method as usize + len;
        let list = if method { margs } else { targs };
        match num[..len].parse::<usize>().ok().and_then(|n| list.get(n)) {
            Some(t) => out.push_str(t.as_ref()),
            None => out.push_str(&rest[i..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

pub fn copy_fields(src: &ObjRef, dst: &ObjRef) {
    if ObjRef::ptr_eq(src, dst) {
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

pub fn list_items_len(v: &Value) -> usize {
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

pub fn ord(a: &Value, b: &Value) -> Ordering {
    if matches!(a, Value::R8(_)) || matches!(b, Value::R8(_)) {
        return a.as_f64().partial_cmp(&b.as_f64()).unwrap_or(Ordering::Equal);
    }
    a.as_i64().cmp(&b.as_i64())
}

pub fn ord_un(a: &Value, b: &Value) -> Ordering {
    if matches!(a, Value::R8(_)) || matches!(b, Value::R8(_)) {
        return ord(a, b);
    }
    (a.as_i64() as u64).cmp(&(b.as_i64() as u64))
}

/// brtrue: a boxed value is a non-null reference, whatever it contains.
pub fn truthy(v: &Value) -> bool {
    matches!(v, Value::Zero(_) | Value::Enum(..)) || v.as_bool()
}

/// Same arguments, or at least one side has none.
fn generic_same(a: &str, b: &str) -> bool {
    let (x, y) = (crate::metadata::generic_args(a), crate::metadata::generic_args(b));
    x.is_empty() || y.is_empty() || x == y
}

pub fn eq_val(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Null, o) | (o, Value::Null) => matches!(o, Value::I4(0) | Value::I8(0)),
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Obj(x), Value::Obj(y)) => ObjRef::ptr_eq(x, y),
        (Value::Obj(_), _) | (_, Value::Obj(_)) => false,
        (Value::R8(_), _) | (_, Value::R8(_)) => a.as_f64() == b.as_f64(),
        _ => a.as_i64() == b.as_i64(),
    }
}

