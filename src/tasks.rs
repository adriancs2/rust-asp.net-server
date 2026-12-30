//! System.Threading.Tasks and async methods. A request runs on one thread: Task.Run and StartNew run their delegate
//! at once, and an async method runs on until it awaits a task that something else completes later
//! (TaskCompletionSource). Such a task keeps its continuations and runs them when it completes.
use crate::bcl::Ret;
use crate::value::{ObjData, Value};
use crate::vm::{host_delegate, throw, Vm, ABORT};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn yes(b: bool) -> Option<Ret> { some(Value::Bool(b)) }
const VOID: Option<Ret> = Some(Ok(None));

const TASK: &str = "System.Threading.Tasks.Task`1";
const CREATED: i32 = 0;
const WAITING: i32 = 1;
const RAN: i32 = 5;
const CANCELED: i32 = 6;
const FAULTED: i32 = 7;

fn pending() -> Value { Value::managed(TASK).with_raw("$state", Value::I4(WAITING)).with_raw("$next", Value::list(vec![])) }
fn state(t: &Value) -> i32 { t.f("$state").as_i32() }
fn done(t: &Value) -> bool { state(t) >= RAN }

pub fn finished(v: Value) -> Value { let t = pending(); t.setf("$state", Value::I4(RAN)); t.setf("$result", v); t }

/// Completes a task and runs what waits for it. False when it was complete already.
fn complete(vm: &mut Vm, t: &Value, how: i32, v: Value) -> Result<bool, String> {
    if done(t) { return Ok(false); }
    t.setf(if how == FAULTED { "$error" } else { "$result" }, v);
    t.setf("$state", Value::I4(how));
    let next = t.f("$next").items();
    t.setf("$next", Value::list(vec![]));
    for d in next { vm.invoke_delegate(&d, vec![])?; }
    Ok(true)
}

/// Completes `to` with the outcome of a call. Response.End is no failure of the task and goes on upwards.
fn settle(vm: &mut Vm, to: &Value, r: Result<Value, String>) -> Result<(), String> {
    match r {
        Ok(v) => complete(vm, to, RAN, v)?,
        Err(e) if e == ABORT => return Err(e),
        Err(e) => {
            let ex = vm.exception_value(&e);
            let how = if vm.is_type(&vm.type_name(&ex), "System.OperationCanceledException") { CANCELED } else { FAULTED };
            complete(vm, to, how, ex)?
        }
    };
    Ok(())
}

/// Runs `f` now if the task is complete, else when it completes.
fn after(vm: &mut Vm, t: &Value, f: impl Fn(&mut Vm) -> Result<(), String> + Send + Sync + 'static) -> Result<(), String> {
    if done(t) { return f(vm); }
    let d = host_delegate(0, move |vm, _| f(vm).map(|_| None));
    t.f("$next").edit_items(|l| l.push(d));
    Ok(())
}

/// A task that takes over the outcome of the task `v`, or a completed task for any other value.
fn unwrap(vm: &mut Vm, v: Value) -> Result<Value, String> {
    if v.ftype() != TASK { return Ok(finished(v)); }
    let out = pending();
    let (from, to) = (v.clone(), out.clone());
    after(vm, &v, move |vm| copy(vm, &from, &to))?;
    Ok(out)
}

fn copy(vm: &mut Vm, from: &Value, to: &Value) -> Result<(), String> {
    let how = state(from);
    complete(vm, to, how, from.f(if how == FAULTED { "$error" } else { "$result" })).map(|_| ())
}

fn aggregate(list: Vec<Value>) -> Value {
    let v = Value::managed("System.AggregateException").with_raw("_message", Value::str("One or more errors occurred.")).with_raw("_inner", list.first().cloned().unwrap_or(Value::Null));
    v.with_raw("$list", Value::list(list))
}

fn failure(t: &Value) -> Value {
    if state(t) == CANCELED { return Value::managed("System.Threading.Tasks.TaskCanceledException").with_raw("_message", Value::str("A task was canceled.")); }
    t.f("$error")
}

/// The result, or the failure as it is (await) or wrapped (Wait, Result).
fn result(vm: &mut Vm, t: &Value, wrap: bool) -> Ret {
    if !done(t) { return throw("System.InvalidOperationException", "The task never completes: the request has a single thread, and nothing is left that could complete it."); }
    if state(t) == RAN { return Ok(Some(t.f("$result"))); }
    let e = failure(t);
    let e = if wrap && e.ftype() != "System.AggregateException" { aggregate(vec![e]) } else { e };
    Err(vm.raise(e))
}

/// The result of a task that has to be complete by now; its failure is raised as it is.
pub fn wait(vm: &mut Vm, t: &Value) -> Result<Value, String> { if t.ftype() != TASK { return Ok(t.clone()); } Ok(result(vm, t, false)?.unwrap_or(Value::Null)) }

fn run(vm: &mut Vm, t: &Value) -> Result<(), String> {
    let r = vm.invoke_delegate(&t.f("$work"), t.f("$args").items()).map(|v| v.unwrap_or(Value::Null));
    settle(vm, t, r)
}

fn is_delegate(v: &Value) -> bool { matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. } | ObjData::Multicast(_))) }

/// The task of `new Task(work, state)`; the state counts only when the delegate takes one.
fn work(vm: &Vm, args: &[Value]) -> Option<Value> {
    let i = args.iter().position(is_delegate)?;
    let t = pending();
    t.setf("$state", Value::I4(CREATED));
    t.setf("$work", args[i].clone());
    let takes = vm.arity(&args[i]);
    t.setf("$args", Value::list(args.iter().skip(i + 1).take(takes.min(1)).cloned().collect()));
    t.setf("$async", args.get(i + 1).cloned().filter(|_| takes == 1).unwrap_or(Value::Null));
    Some(t)
}

fn continue_with(vm: &mut Vm, t: &Value, args: &[Value]) -> Option<Ret> {
    let d = args.iter().position(is_delegate)?;
    let takes = vm.arity(&args[d]);
    // TaskContinuationOptions: NotOnRanToCompletion, NotOnFaulted, NotOnCanceled
    let skip = args[d + 1..].iter().filter(|v| matches!(v, Value::I4(_) | Value::Enum(..))).map(|v| v.as_i32()).filter(|n| n & 0x70000 != 0).last().unwrap_or(0);
    let mut give = vec![t.clone()];
    if takes == 2 { give.push(args.get(d + 1).cloned().unwrap_or(Value::Null)); }
    let out = pending();
    let (from, to, f) = (t.clone(), out.clone(), args[d].clone());
    tri!(after(vm, t, move |vm| {
        let off = match state(&from) { RAN => 0x10000, FAULTED => 0x20000, _ => 0x40000 };
        if skip & off != 0 { return complete(vm, &to, CANCELED, Value::Null).map(|_| ()); }
        let r = vm.invoke_delegate(&f, give.clone()).map(|v| v.unwrap_or(Value::Null));
        settle(vm, &to, r)
    }));
    some(out)
}

fn when(vm: &mut Vm, list: Vec<Value>, all: bool) -> Result<Value, String> {
    let out = pending();
    if list.is_empty() && all { return Ok(finished(Value::array("System.Object", vec![]))); }
    for t in &list {
        let (tasks, to, one) = (list.clone(), out.clone(), t.clone());
        after(vm, t, move |vm| {
            if !all { return complete(vm, &to, RAN, one.clone()).map(|_| ()); }
            if !tasks.iter().all(done) { return Ok(()); }
            let bad: Vec<Value> = tasks.iter().filter(|t| state(t) == FAULTED).map(|t| t.f("$error")).collect();
            if let Some(e) = bad.first() { let e = if bad.len() == 1 { e.clone() } else { aggregate(bad) }; return complete(vm, &to, FAULTED, e).map(|_| ()); }
            let how = if tasks.iter().any(|t| state(t) == CANCELED) { CANCELED } else { RAN };
            complete(vm, &to, how, Value::array("System.Object", tasks.iter().map(|t| t.f("$result")).collect())).map(|_| ())
        })?;
    }
    Ok(out)
}

/// The tasks of WhenAll(params) or WhenAll(IEnumerable).
fn tasks_of(vm: &mut Vm, args: &[Value]) -> Result<Vec<Value>, String> {
    if args.len() == 1 && args[0].ftype() != TASK { return vm.iterate(&args[0]); }
    Ok(args.iter().filter(|a| a.ftype() == TASK).cloned().collect())
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let short = class.strip_prefix("System.Threading.Tasks.").or_else(|| class.strip_prefix("System.Runtime.CompilerServices.")).or_else(|| class.strip_prefix("System."))?;
    let kind = short.split('`').next()?;
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    if short.contains("Awaiter") || short.contains("Awaitable") {
        let t = tri!(vm.read_maybe_ref(args.first()?)).f("$task");
        return match name {
            "GetAwaiter" => some(tri!(vm.read_maybe_ref(&args[0]))),
            "get_IsCompleted" => yes(done(&t)),
            "GetResult" => Some(result(vm, &t, false)),
            "OnCompleted" | "UnsafeOnCompleted" => { let d = arg(1); tri!(after(vm, &t, move |vm| vm.invoke_delegate(&d, vec![]).map(|_| ()))); VOID }
            _ => None,
        };
    }
    match kind {
        "Task" => task(vm, class, name, args),
        "ValueTask" => match name {
            ".ctor" => { let t = if arg(1).ftype() == TASK { arg(1) } else { finished(arg(1)) }; if let Value::Ref(_) = &args[0] { tri!(vm.write_ref(&args[0], t)); VOID } else { some(t) } }
            "AsTask" => some(tri!(vm.read_maybe_ref(&args[0]))),
            _ => { let t = tri!(vm.read_maybe_ref(args.first()?)); let t = if t.is_null() { finished(Value::Null) } else { t }; let mut a = args.to_vec(); a[0] = t; task(vm, class, name, &a) }
        },
        "TaskFactory" => match name {
            ".ctor" => some(Value::managed(class)),
            "StartNew" => { let t = work(vm, &args[1..])?; tri!(run(vm, &t)); some(t) }
            _ => None,
        },
        "TaskCompletionSource" => {
            let t = arg(0).f("$task");
            let once = |ok: bool| if name.starts_with("Try") { yes(ok) } else if ok { VOID } else { Some(throw("System.InvalidOperationException", "An attempt was made to transition a task to a final state when it had already completed.")) };
            match name {
                ".ctor" => { let v = if args[0].is_managed() { args[0].clone() } else { Value::managed(class) }; v.setf("$task", pending()); if args[0].is_managed() { VOID } else { some(v) } }
                "get_Task" => some(t),
                "SetResult" | "TrySetResult" => once(tri!(complete(vm, &t, RAN, arg(1)))),
                "SetCanceled" | "TrySetCanceled" => once(tri!(complete(vm, &t, CANCELED, Value::Null))),
                "SetException" | "TrySetException" => { let e = if arg(1).is_managed() { arg(1) } else { aggregate(tri!(vm.iterate(&args[1]))) }; once(tri!(complete(vm, &t, FAULTED, e))) }
                _ => None,
            }
        }
        "AsyncTaskMethodBuilder" | "AsyncVoidMethodBuilder" | "AsyncValueTaskMethodBuilder" => {
            if name == "Create" { return some(Value::managed(class).with_raw("$task", pending())); }
            let b = tri!(vm.read_maybe_ref(args.first()?));
            let t = b.f("$task");
            match name {
                "Start" => { let m = tri!(vm.read_maybe_ref(&args[1])); tri!(vm.call_method(&m, "MoveNext", vec![])); VOID }
                "SetStateMachine" => VOID,
                "get_Task" => some(t),
                "SetResult" => { tri!(complete(vm, &t, RAN, arg(1))); VOID }
                "SetException" => {
                    // Nobody can look at the task of an `async void` method.
                    if kind == "AsyncVoidMethodBuilder" { let e = vm.raise(arg(1)); return Some(Err(e)); }
                    let how = if vm.is_type(&vm.type_name(&args[1]), "System.OperationCanceledException") { CANCELED } else { FAULTED };
                    tri!(complete(vm, &t, how, arg(1)));
                    VOID
                }
                "AwaitOnCompleted" | "AwaitUnsafeOnCompleted" => {
                    let (a, m) = (tri!(vm.read_maybe_ref(&args[1])), tri!(vm.read_maybe_ref(&args[2])));
                    let go = move |vm: &mut Vm| vm.call_method(&m, "MoveNext", vec![]).map(|_| ());
                    let t = a.f("$task");
                    if t.is_null() { let d = host_delegate(0, move |vm, _| go(vm).map(|_| None)); tri!(vm.call_method(&a, "OnCompleted", vec![d])); } else { tri!(after(vm, &t, go)); }
                    VOID
                }
                _ => None,
            }
        }
        "AggregateException" => {
            let list = || args[0].f("$list").items();
            match name {
                ".ctor" => {
                    let v = aggregate(vec![]);
                    let mut inner = Vec::new();
                    for a in &args[1..] { if a.is_str() { v.setf("_message", a.clone()); } else if a.is_managed() { inner.push(a.clone()); } else { inner.extend(tri!(vm.iterate(a))); } }
                    v.setf("_inner", inner.first().cloned().unwrap_or(Value::Null));
                    v.setf("$list", Value::list(inner));
                    if args[0].is_managed() { for k in ["_message", "_inner", "$list"] { args[0].setf(k, v.f(k)); } VOID } else { some(v) }
                }
                "get_InnerExceptions" => some(Value::list(list())),
                "Flatten" => {
                    fn flat(v: &Value, out: &mut Vec<Value>) { for e in v.f("$list").items() { if e.ftype() == "System.AggregateException" { flat(&e, out); } else { out.push(e); } } }
                    let mut out = Vec::new();
                    flat(&args[0], &mut out);
                    some(aggregate(out))
                }
                "Handle" => {
                    let mut left = Vec::new();
                    for e in list() { if !tri!(vm.invoke_delegate(&args[1], vec![e.clone()])).map(|v| v.as_bool()).unwrap_or(false) { left.push(e); } }
                    if left.is_empty() { VOID } else { let e = vm.raise(aggregate(left)); Some(Err(e)) }
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn task(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let this = args.first().cloned().unwrap_or(Value::Null);
    let awaiter = |t: &Value, c: &str| some(Value::managed(&format!("System.Runtime.CompilerServices.{}", c)).with_raw("$task", t.clone()));
    match name {
        ".ctor" => { let t = work(vm, &args[1..])?; some(t) }
        "get_CompletedTask" | "Yield" => { let t = finished(Value::Null); if name == "Yield" { awaiter(&t, "YieldAwaitable") } else { some(t) } }
        "get_Factory" => some(Value::managed(if class.contains('`') { "System.Threading.Tasks.TaskFactory`1" } else { "System.Threading.Tasks.TaskFactory" })),
        "FromResult" => some(finished(this)),
        "FromException" => { let t = pending(); tri!(complete(vm, &t, FAULTED, this)); some(t) }
        "FromCanceled" => { let t = pending(); tri!(complete(vm, &t, CANCELED, Value::Null)); some(t) }
        "Delay" => {
            let ms = match &this { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::TimeSpan(t) => t / 10_000, _ => 0 }, v => v.as_i64() };
            // An endless delay ends only by cancellation, which nothing here can signal later.
            if ms < 0 { return some(pending()); }
            std::thread::sleep(std::time::Duration::from_millis(ms as u64));
            some(finished(Value::Null))
        }
        "Run" => {
            let t = work(vm, args)?;
            tri!(run(vm, &t));
            // Task.Run(Func<Task>) stands for the inner task.
            if state(&t) == RAN && t.f("$result").ftype() == TASK { return some(tri!(unwrap(vm, t.f("$result")))); }
            some(t)
        }
        "WhenAll" | "WhenAny" => { let l = tri!(tasks_of(vm, args)); some(tri!(when(vm, l, name == "WhenAll"))) }
        "WaitAll" | "WaitAny" => {
            let l = tri!(tasks_of(vm, args));
            if name == "WaitAny" { return some(Value::I4(l.iter().position(done).map(|i| i as i32).unwrap_or(-1))); }
            let t = tri!(when(vm, l, true));
            Some(result(vm, &t, true).map(|_| None))
        }
        "Start" | "RunSynchronously" => { if state(&this) != CREATED { return Some(throw("System.InvalidOperationException", "Start may not be called on a task that was already started.")); } tri!(run(vm, &this)); VOID }
        "ContinueWith" => continue_with(vm, &this, &args[1..]),
        "Unwrap" => some(tri!(unwrap(vm, this.f("$result")))),
        "GetAwaiter" => awaiter(&this, "TaskAwaiter"),
        "ConfigureAwait" => awaiter(&this, "ConfiguredTaskAwaitable"),
        // Wait(timeout) reports whether the task is complete.
        "Wait" if args.len() > 1 && !done(&this) => yes(false),
        "Wait" => { tri!(result(vm, &this, true)); if args.len() > 1 { yes(true) } else { VOID } }
        "get_Result" => Some(result(vm, &this, true)),
        "get_IsCompleted" => yes(done(&this)),
        "get_IsCompletedSuccessfully" => yes(state(&this) == RAN),
        "get_IsFaulted" => yes(state(&this) == FAULTED),
        "get_IsCanceled" => yes(state(&this) == CANCELED),
        "get_Status" => some(Value::Enum("System.Threading.Tasks.TaskStatus".into(), state(&this) as i64)),
        "get_Exception" => some(if state(&this) == FAULTED { let e = this.f("$error"); if e.ftype() == "System.AggregateException" { e } else { aggregate(vec![e]) } } else { Value::Null }),
        "get_AsyncState" => some(this.f("$async")),
        "Dispose" => VOID,
        _ => None,
    }
}
