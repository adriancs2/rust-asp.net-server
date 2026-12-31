//! System.IO readers, writers and streams for classic sites. Every reader and writer works on any stream, also on
//! one that the application implements, through its virtual Read and Write.
use std::sync::{Arc, Mutex};

use crate::bcl::Ret;
use crate::tasks::finished;
use crate::value::{ObjData, Value};
use crate::vm::{throw, Vm};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn yes(b: bool) -> Option<Ret> { some(Value::Bool(b)) }
fn int(n: i32) -> Option<Ret> { some(Value::I4(n)) }
const VOID: Option<Ret> = Some(Ok(None));

type Buf = Mutex<Vec<u8>>;

pub fn array(b: &[u8]) -> Value { Value::array("System.Byte", b.iter().map(|x| Value::I4(*x as i32)).collect()) }
pub fn bytes(v: &Value) -> Vec<u8> {
    match v { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::List(i) | ObjData::Array { items: i, .. } => i.iter().map(|b| b.as_i32() as u8).collect(), _ => vec![] }, _ => vec![] }
}

pub fn memory(data: Vec<u8>) -> Value {
    Value::managed("System.IO.MemoryStream").with_raw("$bytes", Value::native(Arc::new(Buf::new(data)))).with_raw("$pos", Value::I8(0))
}

// ---- Streams ----

/// Everything in the buffer of a memory stream, wherever its position is.
pub fn contents(s: &Value) -> Vec<u8> { s.f("$bytes").as_native::<Buf>().map(|b| b.lock().unwrap().clone()).unwrap_or_default() }

/// Reads up to `n` bytes from any stream.
pub fn read(vm: &mut Vm, s: &Value, n: usize) -> Result<Vec<u8>, String> {
    let ty = vm.type_name(s);
    let overridden = vm.is_user_type(&ty) && vm.resolve_virtual(&ty, "Read", 3, None).is_some();
    if let Some(b) = s.f("$bytes").as_native::<Buf>().filter(|_| !overridden) {
        let g = b.lock().unwrap();
        let at = (s.f("$pos").as_i64().max(0) as usize).min(g.len());
        let end = at.saturating_add(n).min(g.len());
        s.setf("$pos", Value::I8(end as i64));
        return Ok(g[at..end].to_vec());
    }
    let chunk = n.min(16384);
    let a = Value::array("System.Byte", vec![Value::I4(0); chunk]);
    let got = vm.call_method(s, "Read", vec![a.clone(), Value::I4(0), Value::I4(chunk as i32)])?.as_i32().max(0) as usize;
    let mut b = bytes(&a);
    b.truncate(got);
    Ok(b)
}

pub fn read_all(vm: &mut Vm, s: &Value) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let b = read(vm, s, usize::MAX)?;
        if b.is_empty() { return Ok(out); }
        out.extend(b);
    }
}

/// Whether the bytes of a stream are simply in its buffer (memory and file streams).
fn plain(vm: &Vm, s: &Value) -> bool {
    s.f("$bytes").as_native::<Buf>().is_some() && s.f("$transform").is_null() && !vm.is_user_type(&vm.type_name(s))
}

fn put(s: &Value, b: &[u8]) {
    let Some(buf) = s.f("$bytes").as_native::<Buf>() else { return };
    let mut g = buf.lock().unwrap();
    let at = s.f("$pos").as_i64().max(0) as usize;
    if g.len() < at { g.resize(at, 0); }
    let over = b.len().min(g.len() - at);
    g[at..at + over].copy_from_slice(&b[..over]);
    g.extend_from_slice(&b[over..]);
    s.setf("$pos", Value::I8((at + b.len()) as i64));
}

pub fn write(vm: &mut Vm, s: &Value, b: &[u8]) -> Result<(), String> {
    if b.is_empty() { return Ok(()); }
    if plain(vm, s) { put(s, b); return Ok(()); }
    vm.call_method(s, "Write", vec![array(b), Value::I4(0), Value::I4(b.len() as i32)]).map(|_| ())
}

fn stream(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let this = a.first()?.clone();
    // Closing ends a lock, before what is left goes to the file.
    if matches!(name, "Close" | "Dispose") && !this.f("$lock").is_null() { this.setf("$lock", Value::Null); }
    // Buffering changes nothing that code could see here.
    if class == "System.IO.BufferedStream" { return if name == ".ctor" { some(arg(1)) } else { None }; }
    if name == ".ctor" && class == "System.IO.Stream" { return if this.is_managed() { VOID } else { None }; }
    if name == ".ctor" && class == "System.IO.MemoryStream" {
        // (), (capacity), (bytes[, writable]) or (bytes, index, count[, ...])
        let mut data = a.get(1).map(bytes).unwrap_or_default();
        if a.len() > 3 { let (i, n) = (a[2].as_i32().max(0) as usize, a[3].as_i32().max(0) as usize); data = data.get(i..i + n).map(|x| x.to_vec()).unwrap_or_default(); }
        let m = memory(data);
        if this.is_managed() { for k in ["$bytes", "$pos"] { this.setf(k, m.f(k)); } return VOID; }
        return some(m);
    }
    let own = this.f("$bytes").as_native::<Buf>();
    let mine = own.is_some() && this.f("$transform").is_null();
    let length = || own.as_ref().map(|b| b.lock().unwrap().len() as i64).unwrap_or(0);
    let base = name.strip_suffix("Async").unwrap_or(name);
    match base {
        "Read" if a.len() >= 4 && name != "Read" => { let r = tri!(vm.call_method(&this, "Read", a[1..4].to_vec())); some(finished(r)) }
        "Read" if a.len() >= 4 && mine => {
            let (at, n) = (a[2].as_i32().max(0) as usize, a[3].as_i32().max(0) as usize);
            let g = own.as_ref().unwrap().lock().unwrap();
            let from = (this.f("$pos").as_i64().max(0) as usize).min(g.len());
            let part = &g[from..from.saturating_add(n).min(g.len())];
            a[1].edit_items(|d| for (i, b) in part.iter().enumerate() { if at + i < d.len() { d[at + i] = Value::I4(*b as i32); } });
            this.setf("$pos", Value::I8((from + part.len()) as i64));
            int(part.len() as i32)
        }
        "ReadByte" => { let b = tri!(read(vm, &this, 1)); int(b.first().map(|b| *b as i32).unwrap_or(-1)) }
        "Write" if a.len() >= 4 && name != "Write" => { tri!(vm.call_method(&this, "Write", a[1..4].to_vec())); some(finished(Value::Null)) }
        "Write" if a.len() == 4 && mine => {
            let (at, n) = (a[2].as_i32().max(0) as usize, a[3].as_i32().max(0) as usize);
            let b: Vec<u8> = bytes(&a[1]).into_iter().skip(at).take(n).collect();
            put(&this, &b);
            VOID
        }
        "WriteByte" => { tri!(write(vm, &this, &[a[1].as_i32() as u8])); VOID }
        "CopyTo" => {
            let to = arg(1);
            loop { let b = tri!(read(vm, &this, usize::MAX)); if b.is_empty() { break; } tri!(write(vm, &to, &b)); }
            if name == "CopyTo" { VOID } else { some(finished(Value::Null)) }
        }
        "BeginRead" | "BeginWrite" => {
            let r = tri!(vm.call_method(&this, &base[5..], a[1..4].to_vec()));
            let t = finished(r);
            t.setf("$async", arg(5));
            if !arg(4).is_null() { tri!(vm.invoke_delegate(&a[4], vec![t.clone()])); }
            some(t)
        }
        "EndRead" => some(a[1].f("$result")),
        "EndWrite" => VOID,
        "get_Length" if mine => some(Value::I8(length())),
        "get_Capacity" if mine => int(length() as i32),
        "set_Capacity" | "set_ReadTimeout" | "set_WriteTimeout" => VOID,
        "get_CanTimeout" => yes(false),
        "get_ReadTimeout" | "get_WriteTimeout" => Some(throw("System.InvalidOperationException", "Timeouts are not supported on this stream.")),
        "get_Position" if mine => some(Value::I8(this.f("$pos").as_i64())),
        "set_Position" if mine => { this.setf("$pos", Value::I8(a[1].as_i64())); VOID }
        "Seek" if mine => {
            let p = a[1].as_i64() + match a[2].as_i32() { 1 => this.f("$pos").as_i64(), 2 => length(), _ => 0 };
            if p < 0 { return Some(throw("System.IO.IOException", "An attempt was made to move the position before the beginning of the stream.")); }
            this.setf("$pos", Value::I8(p));
            some(Value::I8(p))
        }
        "ToArray" if mine => some(array(&own.unwrap().lock().unwrap())),
        "get_CanRead" | "get_CanSeek" if mine => yes(true),
        "get_CanWrite" if mine => yes(this.f("$path").is_null() || this.f("$write").as_bool()),
        // Other processes must not write the file while it is locked: Lucene keeps two writers of one index apart by it.
        "Lock" if !this.f("$path").is_null() => match hold(&this.f("$path").to_display_string()) {
            Ok(f) => { this.setf("$lock", Value::native(Arc::new(f))); VOID }
            Err(_) => Some(throw("System.IO.IOException", "The process cannot access the file because another process has locked a portion of the file.")),
        },
        "Lock" | "Unlock" => { this.setf("$lock", Value::Null); VOID }
        "Close" | "Dispose" if !this.f("$pack").is_null() => { tri!(crate::archive::finish(vm, &this)); VOID }
        "Flush" if name == "Flush" && !this.f("$base").is_null() => VOID,
        "get_Name" if !this.f("$path").is_null() => some(this.f("$path")),
        "Flush" if name == "FlushAsync" => { tri!(vm.call_method(&this, "Flush", vec![])); some(finished(Value::Null)) }
        // Close and Dispose() end in Dispose(true), which a derived class overrides.
        "Close" | "Dispose" if a.len() == 1 && vm.is_user_type(&vm.type_name(&this)) => {
            let ty = vm.type_name(&this);
            if vm.resolve_virtual(&ty, "Dispose", 1, None).is_some() { tri!(vm.call_method(&this, "Dispose", vec![Value::Bool(true)])); }
            VOID
        }
        "Dispose" if a.len() == 2 && !mine => VOID,
        "Flush" if !mine && vm.is_user_type(&vm.type_name(&this)) => VOID,
        _ => None,
    }
}

/// A handle that keeps other writers out for as long as it is open.
#[cfg(windows)]
fn hold(path: &str) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    std::fs::OpenOptions::new().read(true).write(true).share_mode(FILE_SHARE_READ).open(path)
}

#[cfg(not(windows))]
fn hold(path: &str) -> std::io::Result<std::fs::File> {
    let f = std::fs::OpenOptions::new().read(true).write(true).open(crate::netfx::host_path(path))?;
    f.try_lock().map_err(|_| std::io::Error::from(std::io::ErrorKind::WouldBlock))?;
    Ok(f)
}

// ---- Text readers ----

#[derive(Default)]
struct TextIn {
    text: Vec<u16>,
    pos: usize,
    loaded: bool,
}

fn is_encoding(v: &Value) -> bool { matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Encoding(_))) }
fn encoding_of(v: &Value) -> String {
    match v { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Encoding(n) => n.clone(), _ => "utf-8".into() }, _ => "utf-8".into() }
}

fn decode(raw: &[u8], enc: &str) -> Vec<u16> {
    let (enc, b) = match raw {
        [0xEF, 0xBB, 0xBF, r @ ..] => ("utf-8", r),
        [0xFF, 0xFE, r @ ..] => ("utf-16", r),
        [0xFE, 0xFF, r @ ..] => ("utf-16BE", r),
        r => (enc, r),
    };
    crate::netfx::decode_text(enc, b).encode_utf16().collect()
}

/// The text behind a reader. The stream is read when the first character is needed.
fn input(vm: &mut Vm, r: &Value) -> Result<Option<Arc<Mutex<TextIn>>>, String> {
    let Some(t) = r.f("$in").as_native::<Mutex<TextIn>>() else { return Ok(None) };
    let loaded = t.lock().unwrap().loaded;
    if !loaded {
        let raw = read_all(vm, &r.f("$base"))?;
        let mut g = t.lock().unwrap();
        g.text = decode(&raw, &encoding_of(&r.f("$enc")));
        g.loaded = true;
    }
    Ok(Some(t))
}

fn new_reader(vm: &mut Vm, class: &str, a: &[Value]) -> Ret {
    let this = a[0].clone();
    let source = a.get(1).cloned().unwrap_or(Value::Null);
    if class == "System.IO.TextReader" { return Ok(if this.is_managed() { None } else { Some(Value::managed(class)) }); }
    if source.is_null() { return throw("System.ArgumentNullException", "Value cannot be null."); }
    let r = if this.is_managed() { this.clone() } else { Value::managed("System.IO.StreamReader") };
    let mut t = TextIn::default();
    if class == "System.IO.StringReader" {
        t.text = source.to_display_string().encode_utf16().collect();
        t.loaded = true;
    } else {
        let s = if source.is_str() { vm.external("System.IO.File", "OpenRead", vec![source], None)?.unwrap_or(Value::Null) } else { source };
        r.setf("$base", s);
    }
    r.setf("$enc", a.iter().skip(2).find(|v| is_encoding(v)).cloned().unwrap_or_else(|| Value::obj(ObjData::Encoding("utf-8".into()))));
    // (stream, encoding, detect, size, leaveOpen)
    r.setf("$leave", Value::Bool(a.len() == 6 && a[5].as_bool()));
    r.setf("$in", Value::native(Arc::new(Mutex::new(t))));
    Ok(if this.is_managed() { None } else { Some(r) })
}

fn reader(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    if name == ".ctor" { return Some(new_reader(vm, class, a)); }
    let this = a.first()?.clone();
    let base = name.strip_suffix("Async").unwrap_or(name);
    let out = |v: Value| some(if name.ends_with("Async") { finished(v) } else { v });
    match name {
        "get_BaseStream" => return some(this.f("$base")),
        "get_CurrentEncoding" => return some(this.f("$enc")),
        "Synchronized" => return some(this),
        "DiscardBufferedData" => {
            if let Some(t) = this.f("$in").as_native::<Mutex<TextIn>>() { *t.lock().unwrap() = TextIn::default(); }
            return VOID;
        }
        "Close" | "Dispose" => {
            let ty = vm.type_name(&this);
            if a.len() == 1 && vm.is_user_type(&ty) && vm.resolve_virtual(&ty, "Dispose", 1, None).is_some() {
                tri!(vm.call_method(&this, "Dispose", vec![Value::Bool(true)]));
                return VOID;
            }
            let b = this.f("$base");
            if !b.is_null() && !this.f("$leave").as_bool() { tri!(vm.call_method(&b, "Close", vec![])); }
            return VOID;
        }
        _ => {}
    }
    let Some(t) = tri!(input(vm, &this)) else { return derived_reader(vm, base, a).map(|r| r.map(|v| v.map(|v| if name.ends_with("Async") { finished(v) } else { v }))) };
    let mut g = t.lock().unwrap();
    let (pos, len) = (g.pos, g.text.len());
    match base {
        "Peek" => int(g.text.get(pos).map(|c| *c as i32).unwrap_or(-1)),
        "Read" if a.len() == 1 => {
            let c = g.text.get(pos).copied();
            if c.is_some() { g.pos += 1; }
            int(c.map(|c| c as i32).unwrap_or(-1))
        }
        "Read" | "ReadBlock" => {
            let (at, n) = (a[2].as_i32().max(0) as usize, a[3].as_i32().max(0) as usize);
            let part: Vec<Value> = g.text[pos..pos.saturating_add(n).min(len)].iter().map(|c| Value::Char(*c)).collect();
            let got = part.len();
            g.pos += got;
            a[1].edit_items(|d| for (i, c) in part.into_iter().enumerate() { if at + i < d.len() { d[at + i] = c; } });
            out(Value::I4(got as i32))
        }
        "ReadToEnd" => {
            let v = String::from_utf16_lossy(&g.text[pos..]);
            g.pos = len;
            out(Value::str(v))
        }
        "ReadLine" => {
            if pos >= len { return out(Value::Null); }
            let end = g.text[pos..].iter().position(|c| *c == 13 || *c == 10).map(|i| pos + i).unwrap_or(len);
            let v = String::from_utf16_lossy(&g.text[pos..end]);
            g.pos = if g.text.get(end) == Some(&13) && g.text.get(end + 1) == Some(&10) { end + 2 } else { (end + 1).min(len) };
            out(Value::str(v))
        }
        "get_EndOfStream" => yes(pos >= len),
        _ => None,
    }
}

/// A reader that the application derives from TextReader: these methods rest on its own Read and Peek.
fn derived_reader(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    let this = a.first()?.clone();
    let next = |vm: &mut Vm, m: &str| vm.call_method(&this, m, vec![]).map(|v| v.as_i32());
    match name {
        "Peek" | "Read" if a.len() == 1 => int(-1),
        "Read" | "ReadBlock" if a.len() == 4 => {
            let (at, n) = (a[2].as_i32().max(0) as usize, a[3].as_i32().max(0) as usize);
            let mut got = 0;
            while got < n {
                let c = tri!(next(vm, "Read"));
                if c < 0 { break; }
                a[1].edit_items(|d| d[at + got] = Value::Char(c as u16));
                got += 1;
            }
            int(got as i32)
        }
        "ReadToEnd" | "ReadLine" => {
            let line = name == "ReadLine";
            let mut u = Vec::new();
            loop {
                let c = tri!(next(vm, "Read"));
                if c < 0 { if line && u.is_empty() { return some(Value::Null); } break; }
                if line && (c == 13 || c == 10) {
                    if c == 13 && tri!(next(vm, "Peek")) == 10 { tri!(next(vm, "Read")); }
                    break;
                }
                u.push(c as u16);
            }
            some(Value::str(String::from_utf16_lossy(&u)))
        }
        _ => None,
    }
}

// ---- Text writers ----

fn line_end(w: &Value) -> String { if w.get("NewLine").is_null() { "\r\n".into() } else { w.gs("NewLine") } }

fn writer(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
    let this = a.first()?.clone();
    if name == ".ctor" {
        // (path[, append[, encoding]]) or (stream[, encoding[, size[, leaveOpen]]])
        let w = if this.is_managed() { this.clone() } else { Value::managed("System.IO.StreamWriter") };
        let target = if arg(1).is_str() {
            let mode = if arg(2).as_bool() { 6 } else { 2 };
            tri!(vm.external("System.IO.FileStream", ".ctor", vec![Value::Null, arg(1), Value::I4(mode), Value::I4(2)], None)).unwrap_or(Value::Null)
        } else { arg(1) };
        w.setf("$enc", a.iter().skip(2).find(|v| is_encoding(v)).cloned().unwrap_or_else(|| Value::obj(ObjData::Encoding("utf-8-nobom".into()))));
        w.setf("$target", target);
        w.setf("$text", Value::obj(ObjData::StringBuilder(String::new())));
        w.setf("$leave", Value::Bool(!arg(1).is_str() && a.len() == 5 && arg(4).as_bool()));
        return if this.is_managed() { VOID } else { some(w) };
    }
    if this.f("$target").is_null() { return None; }
    let Value::Obj(buf) = this.f("$text") else { return None };
    let push = |t: &str| if let ObjData::StringBuilder(b) = &mut *buf.lock().unwrap() { b.push_str(t); };
    let base = name.strip_suffix("Async").unwrap_or(name);
    let done = || if name.ends_with("Async") { some(finished(Value::Null)) } else { VOID };
    match base {
        "Write" | "WriteLine" => {
            let t = tri!(text_of(vm, a));
            push(&t);
            if base == "WriteLine" { push(&line_end(&this)); }
            if this.gb("AutoFlush") { tri!(flush(vm, &this)); }
            done()
        }
        "Flush" => {
            tri!(flush(vm, &this));
            tri!(vm.call_method(&this.f("$target"), "Flush", vec![]));
            done()
        }
        "Close" | "Dispose" => {
            if this.f("$closed").as_bool() { return VOID; }
            this.setf("$closed", Value::Bool(true));
            tri!(flush(vm, &this));
            tri!(vm.call_method(&this.f("$target"), if this.f("$leave").as_bool() { "Flush" } else { "Close" }, vec![]));
            VOID
        }
        "get_BaseStream" => some(this.f("$target")),
        "get_Encoding" => some(this.f("$enc")),
        "get_NewLine" => some(Value::str(line_end(&this))),
        "get_AutoFlush" => yes(this.gb("AutoFlush")),
        "get_FormatProvider" => some(Value::Null),
        "set_AutoFlush" => {
            this.set("AutoFlush", arg(1));
            if arg(1).as_bool() { tri!(flush(vm, &this)); }
            VOID
        }
        "set_NewLine" => { this.set("NewLine", arg(1)); VOID }
        _ => None,
    }
}

fn flush(vm: &mut Vm, w: &Value) -> Result<(), String> {
    let t = match w.f("$text") { Value::Obj(o) => match &mut *o.lock().unwrap() { ObjData::StringBuilder(b) => std::mem::take(b), _ => String::new() }, _ => String::new() };
    if t.is_empty() { return Ok(()); }
    let (target, enc) = (w.f("$target"), w.f("$enc"));
    let mut out = Vec::new();
    if !w.f("$started").as_bool() {
        w.setf("$started", Value::Bool(true));
        // The byte order mark goes to the start of a file or buffer only.
        if plain(vm, &target) && target.f("$pos").as_i64() == 0 { out = bytes(&vm.call_method(&enc, "GetPreamble", vec![])?); }
    }
    out.extend(crate::netfx::encode_text(&encoding_of(&enc), &t));
    write(vm, &target, &out)
}

fn is_array(v: &Value) -> bool { matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Array { .. })) }

/// The text that the arguments of TextWriter.Write stand for.
fn text_of(vm: &mut Vm, a: &[Value]) -> Result<String, String> {
    let chars = |l: Vec<Value>| String::from_utf16_lossy(&l.iter().map(|c| c.as_i32() as u16).collect::<Vec<_>>());
    Ok(match a.len() {
        0 | 1 => String::new(),
        2 if a[1].is_null() => String::new(),
        2 if is_array(&a[1]) => chars(a[1].items()),
        2 => vm.to_s(&a[1])?,
        4 if is_array(&a[1]) => chars(a[1].items().into_iter().skip(a[2].as_i32().max(0) as usize).take(a[3].as_i32().max(0) as usize).collect()),
        _ => {
            let rest = if a.len() == 3 && is_array(&a[2]) { a[2].items() } else { a[2..].to_vec() };
            vm.string_format(&a[1].to_display_string(), &rest)?
        }
    })
}

/// The overload of Write that a class of the application declares for these parameter types.
fn own_write(vm: &mut Vm, ty: &str, params: &[&str]) -> Option<(usize, usize)> {
    let want: Vec<crate::text::Name> = params.iter().map(|p| crate::text::Name::new(p)).collect();
    vm.resolve_virtual(ty, "Write", want.len(), Some(&want)).filter(|(x, m)| vm.assemblies[*x].method_defs[*m].sig.param_types == want)
}

/// TextWriter as the base of a class of the application, which overrides Write(char) or more.
fn derived_writer(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    let this = a.first()?.clone();
    let ty = vm.type_name(&this);
    if !vm.is_user_type(&ty) { return None; }
    let base = name.strip_suffix("Async").unwrap_or(name);
    let done = || if name.ends_with("Async") { some(finished(Value::Null)) } else { VOID };
    match base {
        ".ctor" => VOID,
        "Write" if a.len() == 2 && matches!(a[1], Value::Char(_)) => done(),
        "Write" | "WriteLine" => {
            let mut t = tri!(text_of(vm, a));
            if base == "WriteLine" { t.push_str(&line_end(&this)); }
            let from_string = base == "Write" && a.len() == 2 && a[1].is_str();
            if let Some((x, m)) = own_write(vm, &ty, &["System.String"]).filter(|_| !from_string) {
                tri!(vm.exec_method_def(x, m, vec![this, Value::str(t)]));
                return done();
            }
            if let Some((x, m)) = own_write(vm, &ty, &["System.Char[]", "System.Int32", "System.Int32"]).filter(|_| a.len() != 4) {
                let u: Vec<Value> = t.encode_utf16().map(Value::Char).collect();
                let n = Value::I4(u.len() as i32);
                tri!(vm.exec_method_def(x, m, vec![this, Value::array("System.Char", u), Value::I4(0), n]));
                return done();
            }
            let (x, m) = own_write(vm, &ty, &["System.Char"])?;
            for c in t.encode_utf16() { tri!(vm.exec_method_def(x, m, vec![this.clone(), Value::Char(c)])); }
            done()
        }
        "Flush" => done(),
        "Close" | "Dispose" => {
            if a.len() == 1 && vm.resolve_virtual(&ty, "Dispose", 1, None).is_some() { tri!(vm.call_method(&this, "Dispose", vec![Value::Bool(true)])); }
            VOID
        }
        "get_NewLine" => some(Value::str(line_end(&this))),
        "set_NewLine" => { this.set("NewLine", a[1].clone()); VOID }
        _ => None,
    }
}

// ---- Binary ----

fn binary_reader(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    let this = a.first()?.clone();
    if name == ".ctor" {
        let r = if this.is_managed() { this.clone() } else { Value::managed("System.IO.BinaryReader") };
        r.setf("$base", a[1].clone());
        r.setf("$leave", Value::Bool(a.len() > 3 && a[3].as_bool()));
        return if this.is_managed() { VOID } else { some(r) };
    }
    let base = this.f("$base");
    let need = |vm: &mut Vm, n: usize| -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        while out.len() < n {
            let b = read(vm, &base, n - out.len())?;
            if b.is_empty() { return throw("System.IO.EndOfStreamException", "Unable to read beyond the end of the stream."); }
            out.extend(b);
        }
        Ok(out)
    };
    let num = |b: &[u8]| { let mut x = [0u8; 8]; x[..b.len()].copy_from_slice(b); u64::from_le_bytes(x) };
    match name {
        "get_BaseStream" => some(base),
        "Close" | "Dispose" => {
            if !this.f("$leave").as_bool() { tri!(vm.call_method(&base, "Close", vec![])); }
            VOID
        }
        "ReadByte" => int(tri!(need(vm, 1))[0] as i32),
        "ReadSByte" => int(tri!(need(vm, 1))[0] as i8 as i32),
        "ReadBoolean" => yes(tri!(need(vm, 1))[0] != 0),
        "ReadInt16" => int(num(&tri!(need(vm, 2))) as i16 as i32),
        "ReadUInt16" => int(num(&tri!(need(vm, 2))) as i32),
        "ReadInt32" => int(num(&tri!(need(vm, 4))) as i32),
        "ReadUInt32" => some(Value::I8(num(&tri!(need(vm, 4))) as i64)),
        "ReadInt64" | "ReadUInt64" => some(Value::I8(num(&tri!(need(vm, 8))) as i64)),
        "ReadSingle" => some(Value::R8(f32::from_bits(num(&tri!(need(vm, 4))) as u32) as f64)),
        "ReadDouble" => some(Value::R8(f64::from_bits(num(&tri!(need(vm, 8)))))),
        "ReadBytes" => {
            let n = a[1].as_i32().max(0) as usize;
            let mut out = Vec::new();
            while out.len() < n {
                let b = tri!(read(vm, &base, n - out.len()));
                if b.is_empty() { break; }
                out.extend(b);
            }
            some(array(&out))
        }
        "Read" if a.len() == 4 => Some(vm.call_method(&base, "Read", a[1..].to_vec()).map(Some)),
        "Read7BitEncodedInt" | "ReadString" => {
            let (mut n, mut sh) = (0usize, 0);
            loop {
                let b = tri!(need(vm, 1))[0];
                n |= ((b & 0x7F) as usize) << sh;
                sh += 7;
                if b & 0x80 == 0 { break; }
                if sh > 35 { return Some(throw("System.FormatException", "Too many bytes in what should have been a 7 bit encoded Int32.")); }
            }
            if name != "ReadString" { return int(n as i32); }
            some(Value::str(String::from_utf8_lossy(&tri!(need(vm, n))).into_owned()))
        }
        _ => None,
    }
}

fn seven_bits(mut n: u32, out: &mut Vec<u8>) {
    while n >= 0x80 { out.push(n as u8 | 0x80); n >>= 7; }
    out.push(n as u8);
}

fn binary_writer(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    let this = a.first()?.clone();
    if name == ".ctor" {
        let w = if this.is_managed() { this.clone() } else { Value::managed("System.IO.BinaryWriter") };
        if let Some(t) = a.get(1) { w.setf("$base", t.clone()); w.setf("OutStream", t.clone()); }
        w.setf("$leave", Value::Bool(a.len() > 3 && a[3].as_bool()));
        return if this.is_managed() { VOID } else { some(w) };
    }
    let base = this.f("$base");
    match name {
        "get_BaseStream" => some(base),
        "Flush" => { tri!(vm.call_method(&base, "Flush", vec![])); VOID }
        "Close" | "Dispose" => { tri!(vm.call_method(&base, if this.f("$leave").as_bool() { "Flush" } else { "Close" }, vec![])); VOID }
        "Seek" => Some(vm.call_method(&base, "Seek", a[1..].to_vec()).map(Some)),
        "Write7BitEncodedInt" => { let mut out = Vec::new(); seven_bits(a[1].as_i32() as u32, &mut out); tri!(write(vm, &base, &out)); VOID }
        "Write" => {
            let v = &a[1];
            let mut out = Vec::new();
            match vm.web.last_param.clone().as_str() {
                "System.String" => { let t = v.to_display_string(); seven_bits(t.len() as u32, &mut out); out.extend(t.bytes()); }
                "System.Byte[]" => {
                    out = bytes(v);
                    if a.len() == 4 { let (i, n) = (a[2].as_i32().max(0) as usize, a[3].as_i32().max(0) as usize); out = out.into_iter().skip(i).take(n).collect(); }
                }
                "System.Char[]" => out.extend(String::from_utf16_lossy(&v.items().iter().map(|c| c.as_i32() as u16).collect::<Vec<_>>()).bytes()),
                "System.Char" => out.extend(String::from_utf16_lossy(&[v.as_i32() as u16]).bytes()),
                t => out.extend(number(v, t)),
            }
            tri!(write(vm, &base, &out));
            VOID
        }
        _ => None,
    }
}

/// A number in little-endian bytes of its declared type.
fn number(v: &Value, ty: &str) -> Vec<u8> {
    match ty {
        "System.Boolean" => vec![v.as_bool() as u8],
        "System.Byte" | "System.SByte" => vec![v.as_i64() as u8],
        "System.Int16" | "System.UInt16" | "System.Char" => (v.as_i64() as u16).to_le_bytes().to_vec(),
        "System.Int64" | "System.UInt64" => v.as_i64().to_le_bytes().to_vec(),
        "System.Single" => (v.as_f64() as f32).to_le_bytes().to_vec(),
        "System.Double" => v.as_f64().to_le_bytes().to_vec(),
        _ => (v.as_i64() as u32).to_le_bytes().to_vec(),
    }
}

fn bit_converter(vm: &mut Vm, name: &str, a: &[Value]) -> Option<Ret> {
    match name {
        "GetBytes" => { let t = vm.web.last_param.clone(); return some(array(&number(&a[0], &t))); }
        "DoubleToInt64Bits" => return some(Value::I8(a[0].as_f64().to_bits() as i64)),
        "Int64BitsToDouble" => return some(Value::R8(f64::from_bits(a[0].as_i64() as u64))),
        _ => {}
    }
    let b = bytes(&a[0]);
    let at = a.get(1).map(|v| v.as_i32().max(0) as usize).unwrap_or(0);
    if name == "ToString" {
        let n = a.get(2).map(|v| v.as_i32().max(0) as usize).unwrap_or(b.len().saturating_sub(at));
        return some(Value::str(b.iter().skip(at).take(n).map(|x| format!("{:02X}", x)).collect::<Vec<_>>().join("-")));
    }
    let n = match name { "ToBoolean" => 1, "ToInt16" | "ToUInt16" | "ToChar" => 2, "ToInt32" | "ToUInt32" | "ToSingle" => 4, "ToInt64" | "ToUInt64" | "ToDouble" => 8, _ => return None };
    let Some(p) = b.get(at..at + n) else {
        return Some(throw("System.ArgumentException", "Destination array is not long enough to copy all the items in the collection. Check array index and length."));
    };
    let mut x = [0u8; 8];
    x[..n].copy_from_slice(p);
    let u = u64::from_le_bytes(x);
    some(match name {
        "ToBoolean" => Value::Bool(u != 0),
        "ToInt16" => Value::I4(u as i16 as i32),
        "ToUInt16" => Value::I4(u as i32),
        "ToChar" => Value::Char(u as u16),
        "ToInt32" => Value::I4(u as i32),
        "ToSingle" => Value::R8(f32::from_bits(u as u32) as f64),
        "ToDouble" => Value::R8(f64::from_bits(u)),
        _ => Value::I8(u as i64),
    })
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    match class {
        "System.IO.StreamReader" | "System.IO.StringReader" | "System.IO.TextReader" => reader(vm, class, name, a),
        "System.IO.StreamWriter" => writer(vm, name, a),
        "System.IO.TextWriter" if name == ".ctor" => derived_writer(vm, name, a),
        "System.IO.TextWriter" => writer(vm, name, a).or_else(|| derived_writer(vm, name, a)),
        "System.IO.BinaryReader" => binary_reader(vm, name, a),
        "System.IO.BinaryWriter" => binary_writer(vm, name, a),
        "System.BitConverter" => bit_converter(vm, name, a),
        "System.IO.Stream" | "System.IO.MemoryStream" | "System.IO.FileStream" | "System.IO.BufferedStream" => stream(vm, class, name, a),
        // Dispose through the interface
        "System.IDisposable" if name == "Dispose" => {
            let t = a.first()?.ftype();
            match t.as_str() {
                "System.IO.StreamReader" | "System.IO.StreamWriter" | "System.IO.BinaryReader" | "System.IO.BinaryWriter" => dispatch(vm, &t, name, a),
                // What was written reaches the file (or the next stream) when a using block ends.
                "System.IO.FileStream" | "System.IO.BufferedStream" | "System.Security.Cryptography.CryptoStream" | "System.Xml.XmlWriter" | "System.Xml.XmlTextWriter" => crate::netfx::dispatch(vm, &t, name, a),
                _ => None,
            }
        }
        _ => None,
    }
}
