//! Threads, timers, locks and events for classic sites.
//!
//! Managed code runs one thread at a time: whoever holds the turn. A thread gives the turn away when it sleeps or
//! waits for a lock or event, and a background thread also gives it away whenever a request is waiting. Each thread
//! keeps its own call stack and request state, which are swapped out while another thread has the turn.
use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::bcl::Ret;
use crate::text::Name;
use crate::value::{ObjData, Value, ObjRef};
use crate::vm::Vm;
use crate::webforms::WebState;

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn yes(b: bool) -> Option<Ret> { some(Value::Bool(b)) }
const VOID: Option<Ret> = Some(Ok(None));

// ---- The turn ----

struct Turn { busy: bool, requests: usize }
static TURN: Mutex<Turn> = Mutex::new(Turn { busy: false, requests: 0 });
static CHANGED: Condvar = Condvar::new();
/// Requests that wait for the turn. Background threads look at it between instructions.
static WAITING: AtomicUsize = AtomicUsize::new(0);
/// The interpreter, once requests run through `request`. Only the holder of the turn may use it.
static THE_VM: AtomicPtr<Vm> = AtomicPtr::new(std::ptr::null_mut());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
thread_local! { /** This thread has the turn */ static MINE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// Managed threads that have not ended
static ALIVE: AtomicUsize = AtomicUsize::new(0);

fn acquire(request: bool) {
    let mut t = TURN.lock().unwrap_or_else(|p| p.into_inner());
    if request { t.requests += 1; WAITING.store(t.requests, Release); }
    while t.busy || !request && t.requests > 0 { t = CHANGED.wait(t).unwrap_or_else(|p| p.into_inner()); }
    if request { t.requests -= 1; WAITING.store(t.requests, Release); }
    t.busy = true;
    MINE.with(|m| m.set(true));
}

/// Whether this thread may use managed objects: it has the turn, or no requests are served yet.
pub fn may_run() -> bool { MINE.with(|m| m.get()) || THE_VM.load(Acquire).is_null() }

fn release() {
    MINE.with(|m| m.set(false));
    TURN.lock().unwrap_or_else(|p| p.into_inner()).busy = false;
    CHANGED.notify_all();
}

struct Holder;
impl Drop for Holder { fn drop(&mut self) { release(); } }

/// What belongs to one thread.
#[derive(Default)]
pub struct Current {
    pub id: u64,
    pub background: bool,
    /// Above zero while the thread must keep the turn: a static constructor or lazy value is half done.
    pub hold: u32,
    pub object: Value,
}

struct State {
    current: Current,
    stack: Vec<crate::vm::Frame>,
    vals: Vec<Value>,
    items: rustc_hash::FxHashMap<String, Value>,
    completed: bool,
    exception: Option<(String, Value)>,
    web: Box<WebState>,
    culture: [Option<Value>; 2],
}

impl State {
    fn new(current: Current) -> Self {
        let mut web = Box::<WebState>::default();
        web.request_items = Value::new_map(false);
        State { current, stack: Vec::new(), vals: Vec::new(), items: Default::default(), completed: false, exception: None, web, culture: [None, None] }
    }

    fn swap(&mut self, vm: &mut Vm) {
        use std::mem::swap;
        swap(&mut self.current, &mut vm.thread);
        swap(&mut self.stack, &mut vm.call_stack);
        swap(&mut self.vals, &mut vm.vals);
        swap(&mut self.items, &mut vm.http_items);
        swap(&mut self.completed, &mut vm.request_completed);
        swap(&mut self.exception, &mut vm.last_exception);
        vm.web.swap_request(&mut self.web);
        for (slot, name) in self.culture.iter_mut().zip(["ui", "format"]) {
            let key = (Name::new("$culture"), Name::new(name));
            let old = vm.statics.remove(&key);
            if let Some(v) = std::mem::replace(slot, old) { vm.statics.insert(key, v); }
        }
    }
}

/// Runs a request with the interpreter.
pub fn request<T>(vm: &Arc<Mutex<Vm>>, f: impl FnOnce(&mut Vm) -> T) -> T {
    acquire(true);
    let _turn = Holder;
    let p: *mut Vm = &mut *vm.lock().unwrap_or_else(|p| p.into_inner());
    THE_VM.store(p, Release);
    crate::shared::track();
    // SAFETY: the server keeps the interpreter for the life of the process, and the turn makes this the only user.
    let vm = unsafe { &mut *p };
    let id = NEXT_ID.fetch_add(1, Relaxed);
    vm.thread = Current { id, ..Default::default() };
    let r = f(vm);
    vm.locks.retain(|_, l| l.0 != id);
    tidy(vm.trace_errors);
    r
}

/// The number of objects at which the next search for unreachable ones starts
static LIMIT: AtomicUsize = AtomicUsize::new(MORE);
const MORE: usize = 50_000;

/// Starts that search on a thread of its own when enough objects are new. It waits until no request does.
fn tidy(report: bool) {
    let limit = LIMIT.load(Relaxed);
    if crate::shared::count() < limit { return; }
    // Nothing else starts while this one waits.
    LIMIT.store(usize::MAX, Relaxed);
    let run = std::thread::Builder::new().name("collect".into()).stack_size(64 << 20).spawn(move || {
        acquire(false);
        let _turn = Holder;
        let (from, before) = (Instant::now(), crate::shared::count());
        let freed = crate::shared::collect::<ObjData>();
        let left = crate::shared::count();
        LIMIT.store(left + MORE.max(left / 4), Relaxed);
        if report { eprintln!("Freed {} of {} objects in {} ms", freed, before, from.elapsed().as_millis()); }
    });
    if run.is_err() { LIMIT.store(limit, Relaxed); }
}

/// Lets other threads run for a while.
pub fn pause(vm: &mut Vm, time: Duration) {
    if THE_VM.load(Acquire).is_null() { std::thread::sleep(time); return; }
    let request = !vm.thread.background;
    let mut state = State::new(Current::default());
    state.swap(vm);
    release();
    if time.is_zero() { std::thread::yield_now(); } else { std::thread::sleep(time); }
    acquire(request);
    state.swap(vm);
}

/// A background thread calls this every few thousand instructions.
pub fn breathe(vm: &mut Vm) {
    if vm.thread.hold == 0 && WAITING.load(Acquire) > 0 { pause(vm, Duration::ZERO); }
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("RUST_ASPNET_BACKGROUND").map(|v| v != "0").unwrap_or(true)) && !THE_VM.load(Acquire).is_null()
}

/// Starts a thread that runs `f` whenever it has the turn. `wait` passes before it starts.
fn start(object: Value, wait: Duration, f: impl FnOnce(&mut Vm) -> Result<(), String> + Send + 'static) -> bool {
    if !enabled() { return false; }
    let id = NEXT_ID.fetch_add(1, Relaxed);
    ALIVE.fetch_add(1, AcqRel);
    std::thread::Builder::new().name("managed".into()).stack_size(64 << 20).spawn(move || {
        if !wait.is_zero() { std::thread::sleep(wait); }
        // Code that asks for the request gets an empty one instead of a panic.
        let Ok((mut ctx, _out)) = rusthttp::HttpContext::from_raw(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n") else { return };
        rusthttp::ambient::enter(&mut ctx, || {
            acquire(false);
            let _turn = Holder;
            // SAFETY: see `request`.
            let vm = unsafe { &mut *THE_VM.load(Acquire) };
            let mut state = State::new(Current { id, background: true, hold: 0, object: object.clone() });
            state.swap(vm);
            if let Err(e) = f(vm) { eprintln!("Background thread {}: {}", id, e.replace("__MANAGED_EX__:", "")); }
            vm.locks.retain(|_, l| l.0 != id);
            object.setf("$ended", Value::Bool(true));
            state.swap(vm);
            // Objects may only go away while this thread has the turn.
            drop(object);
        });
        ALIVE.fetch_sub(1, AcqRel);
    }).is_ok()
}

/// Delegate.BeginInvoke and EndInvoke: the method runs on another thread, and the result waits in the IAsyncResult.
pub fn begin_invoke(vm: &mut Vm, d: &Value, args: &[Value]) -> Result<Option<Value>, String> {
    let n = args.len().saturating_sub(2);
    let (params, callback, state) = (args[..n].to_vec(), args.get(n).cloned().unwrap_or(Value::Null), args.get(n + 1).cloned().unwrap_or(Value::Null));
    let r = Value::managed("System.Runtime.Remoting.Messaging.AsyncResult").with("AsyncState", state).with("AsyncDelegate", d.clone());
    r.setf("$async", Value::Bool(true));
    let (d, r2) = (d.clone(), r.clone());
    let work = move |vm: &mut Vm| -> Result<(), String> {
        match vm.invoke_delegate(&d, params.clone()) { Ok(v) => r2.setf("$result", v.unwrap_or(Value::Null)), Err(e) => { let x = vm.exception_value(&e); r2.setf("$error", x); } }
        r2.set("IsCompleted", Value::Bool(true));
        if !callback.is_null() { vm.invoke_delegate(&callback, vec![r2.clone()])?; }
        Ok(())
    };
    if enabled() { start(Value::managed("System.Threading.Thread"), Duration::ZERO, work); } else { work(vm)?; }
    Ok(Some(r))
}

pub fn end_invoke(vm: &mut Vm, r: &Value) -> Result<Option<Value>, String> {
    until(vm, None, |_| r.gb("IsCompleted"));
    let e = r.f("$error");
    if !e.is_null() { return Err(vm.raise(e)); }
    Ok(Some(r.f("$result")))
}

// ---- Locks ----

/// Identity of an object that code locks. Equal text is one object, as interned literals are.
fn key(v: &Value) -> usize {
    match v {
        Value::Obj(o) => ObjRef::as_ptr(o) as usize,
        v => { use std::hash::{Hash, Hasher}; let mut h = rustc_hash::FxHasher::default(); v.to_display_string().hash(&mut h); h.finish() as usize | 1 }
    }
}

/// None waits forever.
fn time(v: &Value) -> Option<Duration> {
    let ms = match v { Value::I4(_) | Value::I8(_) | Value::Zero(_) | Value::Enum(..) => v.as_i64(), v => v.ticks().map(|t| t / 10_000).unwrap_or(0) };
    if ms < 0 { None } else { Some(Duration::from_millis(ms as u64)) }
}

/// Gives the turn away until `ready` says so. False when the time is over.
fn until(vm: &mut Vm, limit: Option<Duration>, mut ready: impl FnMut(&mut Vm) -> bool) -> bool {
    let from = Instant::now();
    let mut step = 1;
    loop {
        if ready(vm) { return true; }
        let left = match limit { Some(l) => match l.checked_sub(from.elapsed()) { Some(d) if !d.is_zero() => d, _ => return false }, None => Duration::MAX };
        pause(vm, left.min(Duration::from_millis(step)));
        step = (step * 2).min(20);
    }
}

fn enter(vm: &mut Vm, k: usize, limit: Option<Duration>) -> bool {
    until(vm, limit, |vm| {
        let me = vm.thread.id;
        let l = vm.locks.entry(k).or_insert((me, 0));
        if l.0 == me { l.1 += 1; }
        l.0 == me
    })
}

fn leave(vm: &mut Vm, k: usize) {
    let me = vm.thread.id;
    if let Some(l) = vm.locks.get_mut(&k).filter(|l| l.0 == me) {
        l.1 -= 1;
        if l.1 == 0 { vm.locks.remove(&k); }
    }
}

fn is_timeout(v: &Value) -> bool { !matches!(v, Value::Ref(_) | Value::Bool(_)) }

fn monitor(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    let k = key(a.first()?);
    match name {
        "Enter" => {
            enter(vm, k, None);
            if let Some(r @ Value::Ref(_)) = a.get(1) { tri!(vm.write_ref(r, Value::Bool(true))); }
            VOID
        }
        "TryEnter" => {
            let limit = match a.get(1) { Some(v) if is_timeout(v) => time(v), _ => Some(Duration::ZERO) };
            let ok = enter(vm, k, limit);
            if let Some(r @ Value::Ref(_)) = a.last() { tri!(vm.write_ref(r, Value::Bool(ok))); return VOID; }
            yes(ok)
        }
        "Exit" => { leave(vm, k); VOID }
        "IsEntered" => { let me = vm.thread.id; yes(vm.locks.get(&k).map(|l| l.0 == me).unwrap_or(false)) }
        "Pulse" | "PulseAll" => { *vm.pulses.entry(k).or_insert(0) += 1; VOID }
        "Wait" => {
            let limit = match a.get(1) { Some(v) if is_timeout(v) => time(v), _ => None };
            let seen = vm.pulses.get(&k).copied().unwrap_or(0);
            let mine = vm.locks.remove(&k);
            // Nobody could pulse when no other thread exists.
            let ok = if ALIVE.load(Acquire) == 0 { true } else { until(vm, limit, |vm| vm.pulses.get(&k).copied().unwrap_or(0) != seen) };
            if let Some(l) = mine { enter(vm, k, None); vm.locks.insert(k, l); }
            yes(ok)
        }
        _ => None,
    }
}

/// Readers take the lock alone too: only one thread runs at a time anyway.
fn reader_writer(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    let this = a.first()?;
    let count = |k: &str| this.f(k).as_i32();
    let field = |n: &str| if n.contains("Upgrade") { "$u" } else if n.contains("Write") { "$w" } else { "$r" };
    let k = key(this);
    let me = vm.thread.id;
    let mine = vm.locks.get(&k).map(|l| l.0 == me).unwrap_or(false);
    match name {
        ".ctor" => some(Value::managed("System.Threading.ReaderWriterLockSlim").with_raw("$policy", Value::I4(a.get(1).map(|v| v.as_i32()).unwrap_or(0)))),
        n if n.starts_with("Enter") || n.starts_with("TryEnter") => {
            let wait = n.starts_with("Enter");
            let ok = enter(vm, k, if wait { None } else { time(a.get(1)?) });
            if ok { this.setf(field(n), Value::I4(count(field(n)) + 1)); }
            if wait { VOID } else { yes(ok) }
        }
        n if n.starts_with("Exit") => {
            if !mine || count(field(n)) == 0 { return Some(crate::vm::throw("System.Threading.SynchronizationLockException", "The lock is being released without being held.")); }
            this.setf(field(n), Value::I4(count(field(n)) - 1));
            leave(vm, k);
            VOID
        }
        "get_IsReadLockHeld" | "get_IsWriteLockHeld" | "get_IsUpgradeableReadLockHeld" => yes(mine && count(field(name)) > 0),
        "get_RecursionPolicy" => some(Value::Enum("System.Threading.LockRecursionPolicy".into(), count("$policy") as i64)),
        "get_CurrentReadCount" => some(Value::I4(count("$r").min(1))),
        "get_RecursiveReadCount" | "get_RecursiveWriteCount" | "get_RecursiveUpgradeCount" => some(Value::I4(if mine { count(field(name)) } else { 0 })),
        "get_WaitingReadCount" | "get_WaitingWriteCount" | "get_WaitingUpgradeCount" => some(Value::I4(0)),
        "Dispose" => VOID,
        _ => None,
    }
}

/// The members of a ReaderWriterLockSlim that need no waiting: the lock is free or belongs to this thread.
pub fn fast_lock(member: &str) -> Option<crate::sites::Fast> {
    use crate::name;
    use crate::value::ObjData;
    /// Changes the number of times that this thread holds the lock in one way, unless it would fall below zero.
    fn count(v: &Value, field: Name, by: i32) -> Option<i32> {
        let Value::Obj(o) = v else { return None };
        let ObjData::Managed { fields, .. } = &mut *o.lock().unwrap() else { return None };
        let n = fields.near(field, 1).map(|x| x.1.as_i32()).unwrap_or(0) + by;
        if n < 0 { return None; }
        if by != 0 { fields.insert(field, Value::I4(n)); }
        Some(n)
    }
    fn held(vm: &mut Vm, b: usize, field: Name) -> Option<Value> {
        let mine = vm.locks.get(&key(&vm.vals[b])).is_some_and(|l| l.0 == vm.thread.id);
        Some(Value::Bool(count(&vm.vals[b], field, 0)? > 0 && mine))
    }
    fn take(vm: &mut Vm, b: usize, field: Name) -> Option<Value> {
        let (k, me) = (key(&vm.vals[b]), vm.thread.id);
        if vm.locks.get(&k).is_some_and(|l| l.0 != me) { return None; }
        count(&vm.vals[b], field, 1)?;
        vm.locks.entry(k).or_insert((me, 0)).1 += 1;
        Some(Value::Bool(true))
    }
    fn give(vm: &mut Vm, b: usize, field: Name) -> Option<Value> {
        let k = key(&vm.vals[b]);
        if vm.locks.get(&k).is_none_or(|l| l.0 != vm.thread.id) { return None; }
        count(&vm.vals[b], field, -1)?;
        leave(vm, k);
        Some(Value::Null)
    }
    Some(match member {
        "get_IsReadLockHeld" => |vm, _, b| held(vm, b, name!("$r")),
        "get_IsWriteLockHeld" => |vm, _, b| held(vm, b, name!("$w")),
        "EnterReadLock" | "TryEnterReadLock" => |vm, _, b| take(vm, b, name!("$r")),
        "ExitReadLock" => |vm, _, b| give(vm, b, name!("$r")),
        "get_RecursionPolicy" => |vm, _, b| count(&vm.vals[b], name!("$policy"), 0).map(Value::I4),
        _ => return None,
    })
}

// ---- Threads, events and timers ----

/// Data that every thread keeps for itself. A slot is an object of its own; a named one is shared by its name.
fn data_slot(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    const SLOT: &str = "System.LocalDataStoreSlot";
    let new = |vm: &mut Vm| { let n = vm.infos.len() as i32; let s = Value::managed(SLOT); s.setf("$id", Value::str(format!("$slot:{}:{}", n, NEXT_ID.fetch_add(1, Relaxed)))); s };
    match name {
        "AllocateDataSlot" => some(new(vm)),
        "GetNamedDataSlot" | "AllocateNamedDataSlot" => {
            let k = format!("slot:{}", a[0].to_display_string());
            if let Some(s) = vm.infos.get(&k) { return some(s.clone()); }
            let s = new(vm);
            vm.infos.insert(k, s.clone());
            some(s)
        }
        "FreeNamedDataSlot" => { vm.infos.remove(&format!("slot:{}", a[0].to_display_string())); Some(Ok(None)) }
        "GetData" => { let me = vm.external("System.Threading.Thread", "get_CurrentThread", vec![], None).ok()??; some(me.f(&a[0].f("$id").to_display_string())) }
        "SetData" => { let me = vm.external("System.Threading.Thread", "get_CurrentThread", vec![], None).ok()??; me.setf(&a[0].f("$id").to_display_string(), a[1].clone()); Some(Ok(None)) }
        _ => None,
    }
}

fn thread(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    if let Some(r) = data_slot(vm, name, a) { return Some(r); }
    match name {
        ".ctor" => some(Value::managed("System.Threading.Thread").with_raw("$start", a.get(1)?.clone())),
        "get_CurrentThread" => {
            if vm.thread.object.is_null() { vm.thread.object = Value::managed("System.Threading.Thread").with_raw("$id", Value::I4(vm.thread.id as i32)).with_raw("$running", Value::Bool(true)); }
            some(vm.thread.object.clone())
        }
        "Sleep" => {
            let t = time(a.first()?).unwrap_or(Duration::from_secs(10));
            pause(vm, if vm.thread.background { t } else { t.min(Duration::from_secs(10)) });
            VOID
        }
        "Yield" => { pause(vm, Duration::ZERO); yes(true) }
        "SpinWait" | "MemoryBarrier" | "BeginCriticalRegion" | "EndCriticalRegion" => VOID,
        "Start" => {
            let this = a.first()?.clone();
            let (body, arg) = (this.f("$start"), a.get(1).cloned());
            this.setf("$id", Value::I4(NEXT_ID.load(Relaxed) as i32));
            // A ParameterizedThreadStart always takes one argument.
            let params = if arg.is_some() || matches!(&body, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { declared, .. } if declared.contains("Parameterized"))) { vec![arg.unwrap_or(Value::Null)] } else { vec![] };
            if start(this.clone(), Duration::ZERO, move |vm| vm.invoke_delegate(&body, params).map(|_| ())) { this.setf("$running", Value::Bool(true)); }
            VOID
        }
        "Join" => {
            let this = a.first()?.clone();
            let limit = a.get(1).map(time).unwrap_or(None);
            let ok = !this.f("$running").as_bool() || until(vm, limit, |_| this.f("$ended").as_bool());
            if a.len() > 1 { yes(ok) } else { VOID }
        }
        "get_IsAlive" => yes(a.first()?.f("$running").as_bool() && !a[0].f("$ended").as_bool()),
        "get_ManagedThreadId" => some(Value::I4(a.first()?.f("$id").as_i32().max(1))),
        "get_ThreadState" => some(Value::Enum("System.Threading.ThreadState".into(), if a.first()?.f("$ended").as_bool() { 16 } else if a[0].f("$running").as_bool() { 0 } else { 8 })),
        "get_Name" => some(a.first()?.f("Name")),
        "set_Name" => { a.first()?.setf("Name", a[1].clone()); VOID }
        "get_IsBackground" => yes(a.first()?.f("Background").as_bool()),
        "set_IsBackground" => { a.first()?.setf("Background", a[1].clone()); VOID }
        "get_IsThreadPoolThread" => yes(!vm.thread.background),
        "get_Priority" => some(Value::Enum("System.Threading.ThreadPriority".into(), 2)),
        "set_Priority" | "Interrupt" | "Abort" | "SetApartmentState" | "ResetAbort" | "DisableComObjectEagerCleanup" => VOID,
        "TrySetApartmentState" => yes(true),
        _ => None,
    }
}

fn event(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let auto = |e: &Value| e.f("$auto").as_bool();
    let wait_for = |vm: &mut Vm, list: Vec<Value>, all: bool, limit: Option<Duration>| -> Option<usize> {
        // Without other threads nobody can set the event.
        let alone = ALIVE.load(Acquire) == usize::from(vm.thread.background);
        let limit = if alone && limit.is_none() { Some(Duration::ZERO) } else { limit };
        let ready = |l: &[Value]| if all { l.iter().all(|e| e.f("$set").as_bool()).then_some(0) } else { l.iter().position(|e| e.f("$set").as_bool()) };
        until(vm, limit, |_| ready(&list).is_some());
        let hit = ready(&list)?;
        for (i, e) in list.iter().enumerate() { if auto(e) && (all || i == hit) { e.setf("$set", Value::Bool(false)); } }
        Some(hit)
    };
    match name {
        ".ctor" => {
            let mode = if class.ends_with("AutoResetEvent") { true } else { class.ends_with("EventWaitHandle") && a.get(2).map(|m| m.as_i32() == 0).unwrap_or(false) };
            some(Value::managed(class).with_raw("$set", Value::Bool(a.get(1).map(|v| v.as_bool()).unwrap_or(false))).with_raw("$auto", Value::Bool(mode)))
        }
        "Set" => { a[0].setf("$set", Value::Bool(true)); if class.ends_with("Slim") { VOID } else { yes(true) } }
        "Reset" => { a[0].setf("$set", Value::Bool(false)); if class.ends_with("Slim") { VOID } else { yes(true) } }
        "get_IsSet" => yes(a[0].f("$set").as_bool()),
        "get_WaitHandle" => some(a[0].clone()),
        "WaitOne" | "Wait" => { let l = match a.get(1) { Some(v) if !v.is_managed() || v.ticks().is_some() => time(v), _ => None }; let ok = wait_for(vm, vec![a[0].clone()], true, l).is_some(); if name == "Wait" && a.len() == 1 { VOID } else { yes(ok) } }
        "WaitAll" | "WaitAny" => {
            let l = a.get(1).map(time).unwrap_or(None);
            let hit = wait_for(vm, a[0].items(), name == "WaitAll", l);
            if name == "WaitAll" { yes(hit.is_some()) } else { some(Value::I4(hit.map(|h| h as i32).unwrap_or(258))) }
        }
        "Close" | "Dispose" => VOID,
        _ => None,
    }
}

/// Runs a timer from now on, until it changes again.
fn arm(t: &Value, due: Option<Duration>, period: Option<Duration>) {
    let turn = t.f("$turn").as_i32() + 1;
    t.setf("$turn", Value::I4(turn));
    let Some(due) = due else { return };
    let t = t.clone();
    start(Value::managed("System.Threading.Thread"), due, move |vm| loop {
        if t.f("$turn").as_i32() != turn { return Ok(()); }
        let (f, state) = (t.f("$call"), t.f("$state"));
        if let Err(e) = vm.invoke_delegate(&f, vec![state]) { eprintln!("Timer: {}", e.replace("__MANAGED_EX__:", "")); }
        match period.filter(|p| !p.is_zero()) { Some(p) => pause(vm, p), None => return Ok(()) }
    });
}

fn timer(name: &str, a: &[Value]) -> Option<Ret> {
    match name {
        ".ctor" => {
            let t = Value::managed("System.Threading.Timer").with_raw("$call", a.get(1)?.clone()).with_raw("$state", a.get(2).cloned().unwrap_or(Value::Null));
            if a.len() > 4 { arm(&t, time(&a[3]), time(&a[4])); }
            some(t)
        }
        "Change" => { arm(a.first()?, time(a.get(1)?), time(a.get(2)?)); yes(true) }
        "Dispose" => { arm(a.first()?, None, None); VOID }
        _ => None,
    }
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    match class.strip_prefix("System.Threading.")? {
        "Monitor" => monitor(vm, name, a),
        "ReaderWriterLockSlim" => reader_writer(vm, name, a),
        "Thread" => thread(vm, name, a),
        "Timer" => timer(name, a),
        "ThreadPool" => match name {
            "QueueUserWorkItem" | "UnsafeQueueUserWorkItem" => {
                let (f, state) = (a.first()?.clone(), a.get(1).cloned().unwrap_or(Value::Null));
                // The container would compile its services to IL here; they are already resolved natively.
                if let Value::Obj(o) = &f { if let ObjData::Delegate { target, .. } = &*o.lock().unwrap() { if vm.type_name(target).starts_with("Microsoft.Extensions.DependencyInjection.") { return yes(true); } } }
                start(Value::managed("System.Threading.Thread"), Duration::ZERO, move |vm| vm.invoke_delegate(&f, vec![state]).map(|_| ()));
                yes(true)
            }
            _ => None,
        },
        c @ ("ManualResetEvent" | "AutoResetEvent" | "EventWaitHandle" | "ManualResetEventSlim" | "WaitHandle") => {
            // Mutexes and semaphores are always free.
            if a.first().map(|v| v.is_managed() && !v.has("$set") && name != ".ctor").unwrap_or(false) { return None; }
            let full = format!("System.Threading.{}", c);
            event(vm, &full, name, a)
        }
        _ => None,
    }
}
