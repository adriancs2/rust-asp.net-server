//! System.IO.Compression for classic sites: gzip and deflate streams, and zip archives.
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::bcl::Ret;
use crate::io;
use crate::value::Value;
use crate::vm::{throw, Vm};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
const VOID: Option<Ret> = Some(Ok(None));
type R<T> = Result<T, String>;

const ENTRY: &str = "System.IO.Compression.ZipArchiveEntry";

fn bad<T>(m: &str) -> R<T> { throw("System.IO.InvalidDataException", m) }

fn inflate(d: &[u8]) -> R<Vec<u8>> {
    let mut out = Vec::new();
    match flate2::read::DeflateDecoder::new(d).read_to_end(&mut out) { Ok(_) => Ok(out), Err(_) => bad("Block length does not match with its complement.") }
}

fn deflate(d: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = e.write_all(d);
    e.finish().unwrap_or_default()
}

fn crc(d: &[u8]) -> u32 { let mut c = flate2::Crc::new(); c.update(d); c.sum() }

fn gunzip(d: &[u8]) -> R<Vec<u8>> {
    if d.is_empty() { return Ok(vec![]); }
    let mut out = Vec::new();
    match flate2::read::MultiGzDecoder::new(d).read_to_end(&mut out) { Ok(_) => Ok(out), Err(_) => bad("The magic number in GZip header is not correct. Make sure you are passing in a GZip stream.") }
}

// ---- GZipStream and DeflateStream ----

fn packed(vm: &mut Vm, class: &str, a: &[Value]) -> R<Value> {
    let (base, mode) = (a[1].clone(), a.get(2).cloned().unwrap_or(Value::I4(1)));
    // The second argument is a CompressionMode (0 reads) or a CompressionLevel (always writes).
    let reads = mode.as_i32() == 0 && vm.web.last_param != "System.IO.Compression.CompressionLevel";
    let s = if reads {
        let d = io::read_all(vm, &base)?;
        io::memory(if class.contains("GZip") { gunzip(&d)? } else { inflate(&d)? })
    } else { io::memory(vec![]).with_raw("$pack", Value::str(if class.contains("GZip") { "gzip" } else { "deflate" })) };
    let o = Value::managed(class);
    for k in ["$bytes", "$pos", "$pack"] { o.setf(k, s.f(k)); }
    o.setf("$base", base);
    o.setf("$leave", Value::Bool(a.get(3).map(|v| v.as_bool()).unwrap_or(false)));
    Ok(o)
}

/// Close of a compressing stream: everything that was written goes to the stream below in one piece.
pub fn finish(vm: &mut Vm, s: &Value) -> R<()> {
    let kind = s.f("$pack").to_display_string();
    if kind.is_empty() { return Ok(()); }
    s.setf("$pack", Value::Null);
    let d = io::contents(s);
    let base = s.f("$base");
    if !d.is_empty() {
        let mut out = deflate(&d);
        if kind == "gzip" {
            let mut g = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 4, 0];
            g.append(&mut out);
            g.extend(crc(&d).to_le_bytes());
            g.extend((d.len() as u32).to_le_bytes());
            out = g;
        }
        io::write(vm, &base, &out)?;
    }
    if !s.f("$leave").as_bool() { vm.call_method(&base, "Dispose", vec![])?; }
    Ok(())
}

// ---- Zip archives ----

/// .NET ticks (local time) of the two DOS words, and back.
fn from_dos(time: u16, date: u16) -> i64 {
    let (y, m, d) = (1980 + (date >> 9) as i64, ((date >> 5) & 15).max(1) as i64, (date & 31).max(1) as i64);
    // Days since 0001-01-01 by the civil calendar.
    let (yy, mm) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = yy * 365 + yy / 4 - yy / 100 + yy / 400 + (mm * 153 + 2) / 5 + d - 1 - 306;
    ((days * 86_400) + (time >> 11) as i64 * 3600 + ((time >> 5) & 63) as i64 * 60 + (time & 31) as i64 * 2) * 10_000_000
}

fn to_dos(ticks: i64) -> (u16, u16) {
    let t = crate::format::date(ticks, "yyyy MM dd HH mm ss");
    let n: Vec<u16> = t.split(' ').map(|p| p.parse().unwrap_or(0)).collect();
    if n.len() < 6 || n[0] < 1980 { return (0, 0x21); }
    (n[3] << 11 | n[4] << 5 | n[5] / 2, (n[0] - 1980) << 9 | n[1] << 5 | n[2])
}

fn entry(archive: &Value, name: &str, ticks: i64) -> Value {
    let e = Value::managed(ENTRY);
    e.setf("$name", Value::str(name));
    e.setf("$time", Value::I8(ticks));
    e.setf("$archive", archive.clone());
    e
}

fn native(b: Vec<u8>) -> Value { Value::native(std::sync::Arc::new(b)) }

fn parse(archive: &Value, d: &[u8]) -> R<Vec<Value>> {
    let w = |p: usize| d.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let l = |p: usize| d.get(p..p + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    const NO_END: &str = "End of Central Directory record could not be found.";
    if d.len() < 22 { return bad(NO_END); }
    let Some(end) = (d.len().saturating_sub(65_557)..=d.len() - 22).rev().find(|p| d[*p..].starts_with(b"PK\x05\x06")) else { return bad(NO_END) };
    let (count, mut p) = (w(end + 10).unwrap_or(0), l(end + 16).unwrap_or(0));
    let mut out = Vec::new();
    for _ in 0..count {
        let read = || -> Option<(Value, usize)> {
            if !d.get(p..)?.starts_with(b"PK\x01\x02") { return None; }
            let (flags, method, time, date) = (w(p + 8)?, w(p + 10)?, w(p + 12)?, w(p + 14)?);
            let (size, full, n, x, c, at) = (l(p + 20)?, l(p + 24)?, w(p + 28)?, w(p + 30)?, w(p + 32)?, l(p + 42)?);
            let raw = d.get(p + 46..p + 46 + n)?;
            // Without the UTF-8 flag, old tools write the local code page; plain ASCII reads the same.
            let name = if flags & 0x800 != 0 { String::from_utf8_lossy(raw).into_owned() } else { String::from_utf8(raw.to_vec()).unwrap_or_else(|_| raw.iter().map(|b| *b as char).collect()) };
            let data = at + 30 + w(at + 26)? + w(at + 28)?;
            let e = entry(archive, &name, from_dos(time as u16, date as u16));
            e.setf("$packed", native(d.get(data..data + size)?.to_vec()));
            e.setf("$method", Value::I4(method as i32));
            e.setf("$length", Value::I8(full as i64));
            e.setf("$size", Value::I8(size as i64));
            Some((e, p + 46 + n + x + c))
        };
        let Some((e, next)) = read() else { return bad("Central Directory corrupt.") };
        out.push(e);
        p = next;
    }
    Ok(out)
}

fn data(e: &Value) -> R<Vec<u8>> {
    if !e.f("$stream").is_null() { return Ok(io::contents(&e.f("$stream"))); }
    let Some(p) = e.f("$packed").as_native::<Vec<u8>>() else { return Ok(vec![]) };
    match e.f("$method").as_i32() { 0 => Ok(p.to_vec()), 8 => inflate(&p), _ => bad("The archive entry was compressed using an unsupported compression method.") }
}

fn build(entries: &[Value]) -> R<Vec<u8>> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for e in entries {
        let name = e.f("$name").to_display_string();
        let plain = data(e)?;
        let small = deflate(&plain);
        let (method, body) = if small.len() < plain.len() { (8u16, small) } else { (0, plain.clone()) };
        let (time, date) = to_dos(e.f("$time").as_i64());
        let mut head = Vec::new();
        for n in [20u16, 0x800, method, time, date] { head.extend(n.to_le_bytes()); }
        for n in [crc(&plain), body.len() as u32, plain.len() as u32] { head.extend(n.to_le_bytes()); }
        head.extend((name.len() as u16).to_le_bytes());
        head.extend([0, 0]);
        let at = out.len() as u32;
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(&body);
        dir.extend(b"PK\x01\x02\x14\x00");
        dir.extend(&head);
        dir.extend([0; 10]);
        dir.extend(at.to_le_bytes());
        dir.extend(name.as_bytes());
    }
    let (at, n) = (out.len() as u32, entries.len() as u16);
    out.extend(&dir);
    out.extend(b"PK\x05\x06\0\0\0\0");
    for _ in 0..2 { out.extend(n.to_le_bytes()); }
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    Ok(out)
}

/// ZipArchiveMode: Read 0, Create 1, Update 2.
fn open(vm: &mut Vm, base: Value, mode: i32, leave: bool) -> R<Value> {
    let z = Value::managed("System.IO.Compression.ZipArchive");
    let list = if mode == 1 { vec![] } else { let d = io::read_all(vm, &base)?; if d.is_empty() && mode == 2 { vec![] } else { parse(&z, &d)? } };
    // Entries refer to the archive; Dispose breaks the circle.
    z.setf("$entries", Value::list(list));
    z.setf("$base", base);
    z.setf("$mode", Value::I4(mode));
    z.setf("$leave", Value::Bool(leave));
    Ok(z)
}

fn open_file(vm: &mut Vm, path: &str, mode: i32) -> R<Value> {
    if mode == 0 {
        let Ok(d) = std::fs::read(path) else { return throw("System.IO.FileNotFoundException", format!("Could not find file '{}'.", path)) };
        return open(vm, io::memory(d), 0, false);
    }
    if mode == 1 && Path::new(path).exists() { return throw("System.IO.IOException", format!("The file '{}' already exists.", path)); }
    let z = open(vm, io::memory(std::fs::read(path).unwrap_or_default()), mode, false)?;
    z.setf("$path", Value::str(path));
    Ok(z)
}

fn close(vm: &mut Vm, z: &Value) -> R<()> {
    let (mode, base) = (z.f("$mode").as_i32(), z.f("$base"));
    if z.f("$closed").as_bool() { return Ok(()); }
    z.setf("$closed", Value::Bool(true));
    let list = z.f("$entries").items();
    if mode != 0 {
        let d = build(&list)?;
        let path = z.f("$path");
        if !path.is_null() {
            if std::fs::write(path.to_display_string(), d).is_err() { return throw("System.UnauthorizedAccessException", format!("Access to the path '{}' is denied.", path.to_display_string())); }
        } else {
            if mode == 2 { vm.call_method(&base, "SetLength", vec![Value::I8(0)])?; vm.call_method(&base, "set_Position", vec![Value::I8(0)])?; }
            io::write(vm, &base, &d)?;
        }
    }
    for e in &list { e.setf("$archive", Value::Null); }
    if !z.f("$leave").as_bool() { vm.call_method(&base, "Dispose", vec![])?; }
    Ok(())
}

fn create_entry(z: &Value, name: &str) -> R<Value> {
    if z.f("$mode").as_i32() == 0 { return throw("System.NotSupportedException", "Cannot create entries on an archive opened in read mode."); }
    let e = entry(z, name, crate::datetime::now_local_ticks());
    z.f("$entries").edit_items(|l| l.push(e.clone()));
    Ok(e)
}

fn full(p: &str) -> PathBuf { std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p)) }

fn extract(e: &Value, to: &Path, overwrite: bool) -> R<()> {
    if to.exists() && !overwrite { return throw("System.IO.IOException", format!("The file '{}' already exists.", to.display())); }
    let d = data(e)?;
    if let Some(p) = to.parent() { let _ = std::fs::create_dir_all(p); }
    match std::fs::write(to, d) { Ok(()) => Ok(()), Err(_) => throw("System.IO.IOException", format!("Could not write the file '{}'.", to.display())) }
}

fn extract_all(z: &Value, dir: &str) -> R<()> {
    let root = full(dir);
    let _ = std::fs::create_dir_all(&root);
    for e in z.f("$entries").items() {
        let name = e.f("$name").to_display_string();
        let to = full(&root.join(name.trim_start_matches(['/', '\\'])).to_string_lossy());
        // A name with ".." must not leave the folder.
        if !to.starts_with(&root) { return throw("System.IO.IOException", "Extracting Zip entry would have resulted in a file outside the specified destination directory."); }
        if name.ends_with(['/', '\\']) { let _ = std::fs::create_dir_all(&to); } else { extract(&e, &to, false)?; }
    }
    Ok(())
}

fn add_file(z: &Value, path: &str, name: &str) -> R<Value> {
    let Ok(d) = std::fs::read(path) else { return throw("System.IO.FileNotFoundException", format!("Could not find file '{}'.", path)) };
    let e = create_entry(z, name)?;
    if let Ok(t) = std::fs::metadata(path).and_then(|m| m.modified()) { e.setf("$time", Value::I8(crate::datetime::to_local(crate::datetime::system_time_to_ticks(t)))); }
    e.setf("$stream", io::memory(d));
    Ok(e)
}

fn add_folder(z: &Value, root: &Path, dir: &Path, prefix: &str) -> R<()> {
    let Ok(list) = std::fs::read_dir(dir) else { return throw("System.IO.DirectoryNotFoundException", format!("Could not find a part of the path '{}'.", dir.display())) };
    let mut all: Vec<PathBuf> = list.flatten().map(|e| e.path()).collect();
    all.sort();
    for p in all {
        let name = format!("{}{}", prefix, p.strip_prefix(root).unwrap_or(&p).to_string_lossy());
        if p.is_dir() { if std::fs::read_dir(&p).map(|mut d| d.next().is_none()).unwrap_or(false) { create_entry(z, &format!("{}\\", name))?; } else { add_folder(z, root, &p, prefix)?; } } else { add_file(z, &p.to_string_lossy(), &name)?; }
    }
    Ok(())
}

fn offset(ticks: i64) -> Value { Value::date_k(ticks, 2) }

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    match class.strip_prefix("System.IO.Compression.")? {
        "GZipStream" | "DeflateStream" => match name {
            ".ctor" => some(tri!(packed(vm, class, a))),
            "get_BaseStream" => some(a[0].f("$base")),
            _ => None,
        },
        "ZipArchive" => match name {
            ".ctor" => some(tri!(open(vm, a[1].clone(), a.get(2).map(|m| m.as_i32()).unwrap_or(0), a.get(3).map(|l| l.as_bool()).unwrap_or(false)))),
            "get_Entries" => some(Value::list(a[0].f("$entries").items())),
            "GetEntry" => some(a[0].f("$entries").items().into_iter().find(|e| e.f("$name").to_display_string() == s(1)).unwrap_or(Value::Null)),
            "CreateEntry" => some(tri!(create_entry(&a[0], &s(1)))),
            "get_Mode" => some(Value::Enum("System.IO.Compression.ZipArchiveMode".into(), a[0].f("$mode").as_i64())),
            "Dispose" => { tri!(close(vm, &a[0])); VOID }
            _ => None,
        },
        "ZipArchiveEntry" => {
            let e = a.first()?;
            match name {
                "get_FullName" | "ToString" => some(e.f("$name")),
                "get_Name" => some(Value::str(e.f("$name").to_display_string().rsplit(['/', '\\']).next().unwrap_or(""))),
                "get_Length" => some(Value::I8(if e.f("$length").is_null() { tri!(data(e)).len() as i64 } else { e.f("$length").as_i64() })),
                "get_CompressedLength" => some(Value::I8(e.f("$size").as_i64())),
                "get_LastWriteTime" => some(offset(e.f("$time").as_i64())),
                "set_LastWriteTime" => { e.setf("$time", Value::I8(a[1].ticks().unwrap_or(0))); VOID }
                "get_Archive" => some(e.f("$archive")),
                "Open" => {
                    let writes = e.f("$archive").f("$mode").as_i32() != 0;
                    if writes && !e.f("$stream").is_null() { e.f("$stream").setf("$pos", Value::I8(0)); return some(e.f("$stream")); }
                    let m = io::memory(tri!(data(e)));
                    if writes { e.setf("$stream", m.clone()); e.setf("$length", Value::Null); }
                    some(m)
                }
                "Delete" => { e.f("$archive").f("$entries").edit_items(|l| l.retain(|x| !x.same(e))); VOID }
                _ => None,
            }
        }
        "ZipFile" => match name {
            "OpenRead" => some(tri!(open_file(vm, &s(0), 0))),
            "Open" => some(tri!(open_file(vm, &s(0), a[1].as_i32()))),
            "ExtractToDirectory" => { let z = tri!(open_file(vm, &s(0), 0)); tri!(extract_all(&z, &s(1))); VOID }
            "CreateFromDirectory" => {
                let z = tri!(open_file(vm, &s(1), 1));
                let root = full(&s(0));
                let prefix = if a.get(3).map(|v| v.as_bool()).unwrap_or(false) { format!("{}\\", root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()) } else { String::new() };
                tri!(add_folder(&z, &root, &root, &prefix));
                tri!(close(vm, &z));
                VOID
            }
            _ => None,
        },
        "ZipFileExtensions" => match name {
            "CreateEntryFromFile" => some(tri!(add_file(&a[0], &s(1), &s(2)))),
            "ExtractToFile" => { tri!(extract(&a[0], &full(&s(1)), a.get(2).map(|v| v.as_bool()).unwrap_or(false))); VOID }
            "ExtractToDirectory" => { tri!(extract_all(&a[0], &s(1))); VOID }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dos_dates() {
        for t in ["2026-12-27 19:44:58", "2000-02-29 00:00:00", "1999-03-01 12:30:02"] {
            let n: Vec<u16> = t.split(['-', ' ', ':']).map(|p| p.parse().unwrap()).collect();
            let ticks = from_dos(n[3] << 11 | n[4] << 5 | n[5] / 2, (n[0] - 1980) << 9 | n[1] << 5 | n[2]);
            assert_eq!(crate::format::date(ticks, "yyyy-MM-dd HH:mm:ss"), t);
            assert_eq!(to_dos(ticks), (n[3] << 11 | n[4] << 5 | n[5] / 2, (n[0] - 1980) << 9 | n[1] << 5 | n[2]));
        }
    }
}
