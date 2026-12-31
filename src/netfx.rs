//! .NET Framework types grouped by family: Guid, cultures, time zones, files, text writers, response and routing.
//! `bcl::dispatch` asks this module first. `None` means the older shims decide.
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusthttp::ambient;

use crate::bcl::Ret;
use crate::datetime::{system_time_to_ticks, ticks_to_system_time, TICKS_PER_SEC};
use crate::format;
use crate::text::{Name, Targs};
use crate::value::{ObjData, Value, ObjRef};
use crate::vm::{throw, Vm};

type Buf = Mutex<Vec<u8>>;

fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn text(s: impl Into<String>) -> Option<Ret> { some(Value::str(s.into())) }
fn yes(b: bool) -> Option<Ret> { some(Value::Bool(b)) }
fn int(n: i32) -> Option<Ret> { some(Value::I4(n)) }
fn fail(ty: &str, msg: impl AsRef<str>) -> Option<Ret> { Some(throw(ty, msg)) }
const VOID: Option<Ret> = Some(Ok(None));

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }

fn is_obj(v: Option<&Value>, f: impl Fn(&ObjData) -> bool) -> bool {
    matches!(v, Some(Value::Obj(o)) if f(&o.lock().unwrap()))
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    if vm.strict && !matches!(name, "GetCustomAttributes" | "GetCustomAttribute" | "IsDefined") {
        if class.starts_with("System.Linq.") || name.ends_with("FromHandle") { if let Some(r) = crate::linqexpr::dispatch(vm, class, name, args) { return Some(r); } }
        if let Some(r) = crate::reflect::dispatch(vm, class, name, args) { return Some(r); }
        if class.starts_with("System.Threading.") { if let Some(r) = crate::threads::dispatch(vm, class, name, args) { return Some(r); } }
        if class.starts_with("System.Drawing.") { if let Some(r) = crate::drawing::dispatch(vm, class, name, args) { return Some(r); } }
        if class.starts_with("System.IO.Compression.") { if let Some(r) = crate::archive::dispatch(vm, class, name, args) { return Some(r); } }
        if class.starts_with("System.Xml.Serialization.") { if let Some(r) = crate::xmlser::dispatch(vm, class, name, args) { return Some(r); } }
        if class == "System.IDisposable" && args.first().map(|a| a.ftype().starts_with("System.IO.Compression.")).unwrap_or(false) {
            let t = args[0].ftype();
            return if t.ends_with("ZipArchive") { crate::archive::dispatch(vm, &t, name, args) } else { crate::io::dispatch(vm, "System.IO.Stream", name, args) };
        }
        if class.starts_with("System.IO.") || class == "System.BitConverter" || class == "System.IDisposable" { if let Some(r) = crate::io::dispatch(vm, class, name, args) { return Some(r); } }
    }
    match class {
        "System.Guid" => guid(vm, name, args),
        // The code pages of a provider are never looked up; Encoding.GetEncoding knows a fixed set.
        c if c.starts_with("System.Threading.Tasks.") || c == "System.AggregateException" || c.starts_with("System.Runtime.CompilerServices.") && ["Awaiter", "Awaitable", "MethodBuilder"].iter().any(|p| c.contains(p)) => crate::tasks::dispatch(vm, class, name, args),
        "System.Collections.Generic.LinkedList`1" | "System.Collections.Generic.LinkedListNode`1" => crate::linked::dispatch(vm, class, name, args),
        "System.Collections.Generic.ICollection`1" | "System.Collections.ICollection" | "System.Collections.Generic.IEnumerable`1" | "System.Collections.IEnumerable" if args.first().map(|v| v.f_opt("$nodes").is_some()).unwrap_or(false) => crate::linked::dispatch(vm, class, name, args),
        "System.Net.IPAddress" => ip_address(vm, name, args),
        "System.Runtime.ExceptionServices.ExceptionDispatchInfo" => match name {
            "Capture" => some(Value::managed(class).with("SourceException", args[0].clone())),
            "get_SourceException" => some(args[0].get("SourceException")),
            "Throw" => { let e = if args[0].ftype() == class { args[0].get("SourceException") } else { args[0].clone() }; Some(Err(vm.raise(e))) }
            _ => None,
        },
        "System.Reflection.Module" if name == "GetType" => Some(vm.external("System.Type", "GetType", vec![args[1].clone()], None)),
        "System.Reflection.Module" if name.starts_with("get_") => some(args[0].get(&name[4..])),
        "System.Diagnostics.Trace" if name == "get_CorrelationManager" => some(Value::managed("System.Diagnostics.CorrelationManager")),
        "System.Diagnostics.CorrelationManager" => match name { "get_ActivityId" => some(Value::str("00000000-0000-0000-0000-000000000000")), _ => VOID },
        "System.Web.Compilation.BuildManager" if matches!(name, "ReadCachedFile" | "CreateCachedFile") => some(Value::Null),
        "System.Globalization.IdnMapping" => idn(class, name, args),
        "System.Text.EncodingProvider" if name == ".ctor" => VOID,
        "System.Text.Encoding" if name == "RegisterProvider" => VOID,
        "System.Runtime.InteropServices.MemoryMarshal" => crate::slice::dispatch(vm, class, name, args),
        c if ["System.MemoryExtensions", "System.Span`", "System.ReadOnlySpan`", "System.Memory`", "System.ReadOnlyMemory`", "System.ArraySegment`", "System.Buffers.ArrayPool`", "System.Runtime.CompilerServices.ConditionalWeakTable`"].iter().any(|p| c.starts_with(p)) => crate::slice::dispatch(vm, class, name, args),
        "System.Globalization.CultureInfo" => culture(vm, name, args),
        "System.Threading.Thread" if name.ends_with("Culture") || name.ends_with("UICulture") => culture(vm, name, args),
        "System.Globalization.DateTimeFormatInfo" => date_info(name, args),
        "System.Globalization.NumberFormatInfo" => number_info(name, args),
        "System.Globalization.TextInfo" => text_info(name, args),
        "System.Text.Decoder" => decoder(vm, name, args),
        "System.Globalization.CompareInfo" => compare_info(vm, name, args),
        "System.TimeZoneInfo" => time_zone(vm, name, args),
        "System.IO.File" => file(vm, name, args),
        "System.IO.Directory" => directory(name, args),
        "System.IO.Path" => path(name, args),
        "System.IO.FileInfo" | "System.IO.DirectoryInfo" | "System.IO.FileSystemInfo" => file_info(vm, name, args),
        "System.IO.StreamWriter" | "System.IO.TextWriter" => writer(vm, class, name, args),
        "System.IO.FileStream" | "System.IO.MemoryStream" | "System.IO.Stream" => stream(vm, class, name, args),
        "System.IO.StringReader" if name == ".ctor" => some(Value::managed("System.IO.StreamReader").with_raw("$text", Value::str(args[1].to_display_string())).with_raw("$pos", Value::I4(0))),
        "System.Net.WebUtility" => crate::webforms::services::dispatch(vm, "System.Web.HttpUtility", name, args).map(|r| r.map(Some)),
        "System.Web.HttpResponse" | "System.Web.HttpResponseBase" | "System.Web.HttpResponseWrapper" => response(vm, name, args),
        // Limits for a binary XML reader that nothing here uses.
        "System.Xml.XmlDictionaryReaderQuotas" => match name { ".ctor" => some(Value::managed(class).with("MaxDepth", Value::I4(32))), n if n.starts_with("set_") => { args[0].set(&n[4..], args[1].clone()); VOID } n if n.starts_with("get_") => some(args[0].get(&n[4..])), _ => None },
        "System.Runtime.Serialization.XsdDataContractExporter" => match name { ".ctor" => some(Value::managed(class)), "GetRootElementName" => some(Value::managed("System.Xml.XmlQualifiedName").with("Name", Value::str("root")).with("Namespace", Value::str(""))), _ => None },
        "System.Runtime.Serialization.DataContractSerializer" if name == ".ctor" => some(Value::managed(class).with("Type", args[1].clone())),
        c if c.starts_with("System.Text.") && c.ends_with("Encoding") => encoding(c, name, args),
        c if c.starts_with("System.Security.Cryptography.") => crate::crypto::dispatch(vm, c, name, args),
        "System.ComponentModel.TypeDescriptor" if !matches!(name, "Refresh" | "GetConverter") => crate::typedesc::dispatch(vm, class, name, args),
        "System.ComponentModel.ICustomTypeDescriptor" | "System.ComponentModel.CustomTypeDescriptor" | "System.ComponentModel.TypeDescriptionProvider" | "System.ComponentModel.DataAnnotations.AssociatedMetadataTypeTypeDescriptionProvider" | "System.ComponentModel.PropertyDescriptorCollection" | "System.ComponentModel.AttributeCollection" | "System.ComponentModel.PropertyDescriptor" | "System.ComponentModel.MemberDescriptor" => crate::typedesc::dispatch(vm, class, name, args),
        "System.Web.HttpCacheVaryByParams" | "System.Web.HttpCacheVaryByHeaders" | "System.Web.HttpCacheVaryByContentEncodings" => VOID,
        "System.Threading.Thread" | "System.Threading.Volatile" if matches!(name, "VolatileRead" | "Read") => some(tri!(vm.read_maybe_ref(&args[0]))),
        "System.Threading.Thread" | "System.Threading.Volatile" if matches!(name, "VolatileWrite" | "Write") => { tri!(vm.write_ref(&args[0], args[1].clone())); VOID }
        "System.Enum" if name == "CompareTo" && args.len() == 2 => { let n = |v: &Value| if v.is_managed() { v.f("$boxed").as_i32() } else { v.as_i32() }; let (x, y) = (tri!(vm.read_maybe_ref(&args[0])), args[1].clone()); int(n(&x).cmp(&n(&y)) as i32) }
        "System.IntPtr" if name == "get_Size" => int(8),
        "System.AppDomain" if name == "SetPrincipalPolicy" => VOID,
        "System.AppDomain" if name == "get_IsHomogenous" || name == "get_IsFullyTrusted" => yes(true),
        "System.Runtime.CompilerServices.RuntimeHelpers" if name == "GetHashCode" => int(match args.first() { Some(Value::Obj(o)) => ObjRef::as_ptr(o) as usize as i32, Some(Value::Str(s)) => s.bytes().fold(5381i32, |h, b| h.wrapping_mul(33) ^ b as i32), _ => 0 }),
        "System.Runtime.CompilerServices.RuntimeHelpers" if name == "Equals" => yes(args[0].same(&args[1]) || args[0].equals(&args[1])),
        "System.IEquatable`1" | "System.IComparable`1" if matches!(name, "Equals" | "CompareTo") && args.len() == 2 => if name == "Equals" { yes(tri!(vm.same_value(&args[0], &args[1], None))) } else { int(args[0].compare(&args[1]) as i32) },
        "System.ComponentModel.TypeDescriptor" => match name { "Refresh" => VOID, "GetConverter" => some(Value::managed("System.ComponentModel.TypeConverter").with("For", Value::Str(if args[0].is_str() { args[0].to_display_string().into() } else { vm.type_name(&args[0]).into() }))), _ => None },
        "System.ComponentModel.TypeConverter" => type_converter(vm, name, args),
        "System.Dynamic.ExpandoObject" | "System.Runtime.CompilerServices.CallSite`1" => crate::dynamic::dispatch(vm, class, name, args),
        c if c.starts_with("Microsoft.CSharp.RuntimeBinder.") => crate::dynamic::dispatch(vm, c, name, args),
        "System.Web.HtmlString" | "System.Web.IHtmlString" => match name { ".ctor" => some(Value::managed("System.Web.HtmlString").with("Value", args[1].clone())), "ToHtmlString" | "ToString" => some(args[0].get("Value")), _ => None },
        "System.Type" | "System.Attribute" | "System.Reflection.Assembly" | "System.Reflection.MemberInfo" | "System.Reflection.MethodInfo" | "System.Reflection.MethodBase" | "System.Reflection.ConstructorInfo" | "System.Reflection.PropertyInfo" | "System.Reflection.FieldInfo" | "System.Reflection.ParameterInfo" | "System.Reflection.ICustomAttributeProvider" | "System.Reflection.CustomAttributeExtensions"
            if matches!(name, "GetCustomAttributes" | "GetCustomAttribute" | "IsDefined") && args.first().map(|a| a.is_str() || a.is_managed() && (!a.ftype().ends_with("ParameterInfo") || a.has("$row"))).unwrap_or(false) => crate::attrs::dispatch(vm, name, args),
        // Attributes on code, not those of XML
        c if c.ends_with("Attribute") && !c.starts_with("System.Xml.") && name.starts_with("get_") && args.first().map(|a| a.is_managed()).unwrap_or(false) => some(args[0].get(&name[4..])),
        "System.Web.Script.Serialization.JavaScriptSerializer" => crate::json::dispatch(vm, name, args),
        "System.Reflection.MethodInfo" | "System.Reflection.MethodBase" | "System.Reflection.MemberInfo" if args.first().map(|a| a.f("$fx").as_bool()).unwrap_or(false) => framework_method(vm, name, args),
        "System.IConvertible" => convertible(vm, name, args),
        "System.ICloneable" if name == "Clone" => clone(vm, &args[0]),
        "System.Web.HttpCookieCollection" if vm.strict => cookies(vm, name, args),
        "System.Data.SqlTypes.SqlDateTime" => match name {
            ".ctor" | "op_Implicit" | "op_Explicit" => some(args.last()?.clone()),
            "get_Value" => some(args[0].clone()),
            "get_IsNull" => yes(args[0].is_null()),
            _ => None,
        },
        "System.Collections.Specialized.NameValueCollection" | "System.Collections.Specialized.NameObjectCollectionBase" if vm.strict && is_obj(args.first(), |o| matches!(o, ObjData::NameValueMarker(_))) => response_headers(name, args),
        "System.Web.HttpCookie" => cookie(vm, name, args),
        c if c.starts_with("Newtonsoft.Json.") => json_settings(c, name, args),
        c if c.starts_with("Microsoft.VisualBasic.") => crate::vb::dispatch(vm, c, name, args),
        "System.Uri" | "System.UriBuilder" => crate::uri::dispatch(vm, class, name, args),
        c if c.starts_with("System.Text.RegularExpressions.") => crate::netregex::dispatch(vm, c, name, args),
        // Code asks the registry which framework is installed. The shims follow version 4.8, and nothing else is there.
        "Microsoft.Win32.RegistryKey" | "Microsoft.Win32.Registry" => {
            const FULL: &str = r"software\microsoft\net framework setup\ndp\v4\full";
            let path = |v: &Value| v.gs("Path").trim_matches('\\').to_lowercase();
            match name {
                "OpenBaseKey" => some(Value::managed("Microsoft.Win32.RegistryKey").with("Path", Value::str(""))),
                "OpenSubKey" => {
                    let p = format!("{}\\{}", path(&args[0]), args[1].to_display_string().trim_matches('\\').to_lowercase());
                    let p = p.trim_matches('\\');
                    some(if FULL.starts_with(p) { Value::managed("Microsoft.Win32.RegistryKey").with("Path", Value::str(p)) } else { Value::Null })
                }
                "GetValue" => {
                    let none = args.get(2).cloned().unwrap_or(Value::Null);
                    some(if !args[0].is_managed() || path(&args[0]) != FULL { none } else { match args[1].to_display_string().as_str() { "Release" => Value::I4(528_040), "Version" => Value::str("4.8.03761"), "Install" => Value::I4(1), _ => none } })
                }
                "Close" | "Dispose" => VOID,
                _ => None,
            }
        }
        "System.Security.Principal.WindowsIdentity" => match name {
            "GetCurrent" => {
                let get = |n: &str, none: &str| std::env::var(n).unwrap_or_else(|_| none.to_string());
                some(Value::managed(class).with("Name", Value::str(format!("{}\\{}", get("USERDOMAIN", "localhost"), get("USERNAME", &get("USER", "user"))))).with("AuthenticationType", Value::str("NTLM")).with("IsAuthenticated", Value::Bool(true)))
            }
            "Dispose" => VOID,
            n => some(args.first()?.get(n.strip_prefix("get_")?)),
        },
        "System.Security.Permissions.ReflectionPermission" | "System.Net.WebPermission" | "System.Web.AspNetHostingPermission" | "System.Security.CodeAccessPermission" | "System.Security.Permissions.SecurityPermission" => match name { ".ctor" => some(Value::managed(class)), "Demand" | "Assert" => VOID, _ => None },
        c if c.starts_with("System.Xml.Linq.") => crate::dom::xlinq(vm, c, name, args),
        c if c.starts_with("System.Xml.") => crate::dom::dispatch(vm, c, name, args),
        "System.Web.Hosting.VirtualPathProvider" | "System.Web.Hosting.VirtualFile" | "System.Web.Hosting.VirtualFileBase" | "System.Web.Util.IWebObjectFactory" => virtual_path(vm, class, name, args),
        "System.Web.Hosting.HostingEnvironment" if name == "get_VirtualPathProvider" => some(Value::managed("System.Web.Hosting.VirtualPathProvider")),
        c if c.starts_with("System.Web.Routing.") => crate::webforms::routing::dispatch(vm, c, name, args),
        c if c.starts_with("System.Net.Http.") => crate::nethttp::dispatch(vm, c, name, args),
        _ => None,
    }
}

/// Char.GetUnicodeCategory in the numbers of System.Globalization.UnicodeCategory.
pub fn category(c: char) -> i64 {
    match c {
        '\u{300}'..='\u{36F}' | '\u{483}'..='\u{487}' | '\u{591}'..='\u{5BD}' | '\u{610}'..='\u{61A}' | '\u{64B}'..='\u{65F}' | '\u{E31}' | '\u{E34}'..='\u{E3A}' | '\u{E47}'..='\u{E4E}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20DC}' | '\u{FE20}'..='\u{FE2F}' => 5,
        c if c.is_uppercase() => 0,
        c if c.is_lowercase() => 1,
        c if c.is_alphabetic() => 4,
        c if c.is_ascii_digit() => 8,
        c if c.is_numeric() => 10,
        '\u{2028}' => 12, '\u{2029}' => 13,
        c if c.is_control() => 14,
        c if c.is_whitespace() => 11,
        '_' => 18, '-' | '\u{2010}'..='\u{2015}' => 19, '(' | '[' | '{' => 20, ')' | ']' | '}' => 21, '\u{AB}' | '\u{2018}' | '\u{201C}' => 22, '\u{BB}' | '\u{2019}' | '\u{201D}' => 23,
        '+' | '<' | '=' | '>' | '|' | '~' | '\u{AC}' | '\u{B1}' | '\u{D7}' | '\u{F7}' => 25, '$' | '\u{A2}'..='\u{A5}' | '\u{20A0}'..='\u{20BF}' => 26, '^' | '`' | '\u{A8}' | '\u{AF}' | '\u{B4}' | '\u{B8}' => 27,
        '\u{A6}' | '\u{A7}' | '\u{A9}' | '\u{AE}' | '\u{B0}' | '\u{B6}' => 28,
        _ => 24,
    }
}

/// String.Normalize through the operating system. Text in ASCII is the same in every form.
#[cfg(windows)]
pub fn normalize(t: &str, form: i32) -> String {
    #[link(name = "kernel32")]
    extern "system" { fn NormalizeString(form: i32, src: *const u16, src_len: i32, dst: *mut u16, dst_len: i32) -> i32; }
    if t.is_ascii() { return t.into(); }
    let w: Vec<u16> = t.encode_utf16().collect();
    let mut size = w.len() * 4 + 16;
    for _ in 0..4 {
        let mut out = vec![0u16; size];
        // SAFETY: both buffers live through the call and their lengths are passed along.
        let n = unsafe { NormalizeString(form, w.as_ptr(), w.len() as i32, out.as_mut_ptr(), size as i32) };
        if n > 0 { return String::from_utf16_lossy(&out[..n as usize]); }
        size *= 2;
    }
    t.into()
}

/// Without the tables of the operating system the text stays as it is.
#[cfg(not(windows))]
pub fn normalize(t: &str, _form: i32) -> String { t.into() }

/// Framework types that code looks up by name and that are not in the Web Forms type table.
pub fn is_known_type(t: &str) -> bool {
    matches!(t, "System.Object" | "System.String" | "System.Boolean" | "System.Char" | "System.Byte" | "System.SByte" | "System.Int16" | "System.UInt16" | "System.Int32" | "System.UInt32" | "System.Int64" | "System.UInt64" | "System.Single" | "System.Double" | "System.Decimal" | "System.DateTime" | "System.TimeSpan" | "System.Guid" | "System.Uri" | "System.Version" | "System.Collections.Hashtable" | "System.Collections.ArrayList" | "System.Web.Script.Serialization.JavaScriptSerializer" | "System.Xml.XmlDocument" | "System.Data.DataTable" | "System.Data.DataSet")
        || matches!(crate::metadata::strip_args(t), "System.Collections.Generic.List`1" | "System.Collections.Generic.Dictionary`2" | "System.Nullable`1")
}

impl Value {
    /// Adds a raw field and returns the object.
    pub fn with_raw(self, key: &str, v: Value) -> Value {
        self.setf(key, v);
        self
    }
}

// ---- Guid (kept as text in the "D" format) ----

pub fn guid_text(s: &str) -> Option<String> {
    let hex: String = s.trim().trim_matches(|c| matches!(c, '{' | '}' | '(' | ')')).chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let h = hex.to_ascii_lowercase();
    Some(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

fn guid_from_bytes(b: &[u8]) -> String {
    let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
    guid_text(&order.iter().map(|&i| format!("{:02x}", b[i])).collect::<String>()).unwrap()
}

fn guid(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    const EMPTY: &str = "00000000-0000-0000-0000-000000000000";
    let val = |v: &Value| if v.is_null() { EMPTY.to_string() } else { guid_text(&v.to_display_string()).unwrap_or_else(|| v.to_display_string()) };
    match name {
        ".ctor" => {
            let g = match args.get(1) {
                Some(Value::Str(s)) => match guid_text(s) { Some(g) => g, None => return fail("System.FormatException", "Guid should contain 32 digits with 4 dashes (xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx).") },
                Some(v) if v.items().len() == 16 => guid_from_bytes(&v.items().iter().map(|b| b.as_i32() as u8).collect::<Vec<_>>()),
                None => EMPTY.into(),
                _ => return None,
            };
            some(Value::str(g))
        }
        "NewGuid" => {
            let mut b: [u8; 16] = rand::random();
            b[7] = b[7] & 0x0F | 0x40;
            b[8] = b[8] & 0x3F | 0x80;
            text(guid_from_bytes(&b))
        }
        "Parse" => match guid_text(&args[0].to_display_string()) { Some(g) => text(g), None => fail("System.FormatException", "Unrecognized Guid format.") },
        "TryParse" => {
            let g = guid_text(&args[0].to_display_string());
            let ok = g.is_some();
            tri!(vm.write_ref(args.last()?, Value::str(g.unwrap_or(EMPTY.into()))));
            yes(ok)
        }
        "ToString" => {
            let g = val(&tri!(vm.read_maybe_ref(&args[0])));
            text(match args.get(1).map(|f| f.to_display_string().to_ascii_uppercase()).as_deref() { Some("N") => g.replace('-', ""), Some("B") => format!("{{{}}}", g), Some("P") => format!("({})", g), _ => g })
        }
        "Equals" | "op_Equality" => yes(val(&tri!(vm.read_maybe_ref(&args[0]))) == val(&args[1])),
        "op_Inequality" => yes(val(&args[0]) != val(&args[1])),
        "CompareTo" => int(val(&args[0]).cmp(&val(&args[1])) as i32),
        "ToByteArray" => {
            let h = val(&args[0]).replace('-', "");
            let b: Vec<u8> = (0..16).map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect();
            let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
            some(Value::array("System.Byte", order.iter().map(|&i| Value::I4(b[i] as i32)).collect()))
        }
        _ => None,
    }
}

// ---- Cultures. Number and date formatting is always en-US. ----

const CULTURES: &[(&str, &str, &str, &str, i32)] = &[
    ("en-US", "English (United States)", "English (United States)", "eng", 1033), ("en-GB", "English (United Kingdom)", "English (United Kingdom)", "eng", 2057),
    ("en", "English", "English", "eng", 9), ("de-DE", "German (Germany)", "Deutsch (Deutschland)", "deu", 1031), ("de", "German", "Deutsch", "deu", 7),
    ("fr-FR", "French (France)", "français (France)", "fra", 1036), ("fr", "French", "français", "fra", 12), ("es-ES", "Spanish (Spain)", "español (España)", "spa", 3082),
    ("es", "Spanish", "español", "spa", 10), ("it-IT", "Italian (Italy)", "italiano (Italia)", "ita", 1040), ("nl-NL", "Dutch (Netherlands)", "Nederlands (Nederland)", "nld", 1043),
    ("pt-BR", "Portuguese (Brazil)", "português (Brasil)", "por", 1046), ("ru-RU", "Russian (Russia)", "русский (Россия)", "rus", 1049), ("ja-JP", "Japanese (Japan)", "日本語 (日本)", "jpn", 1041),
    ("zh-CN", "Chinese (Simplified, China)", "中文(中国)", "zho", 2052), ("ko-KR", "Korean (Korea)", "한국어(대한민국)", "kor", 1042), ("ar-SA", "Arabic (Saudi Arabia)", "العربية (المملكة العربية السعودية)", "ara", 1025),
    ("fa-IR", "Persian (Iran)", "فارسى (ایران)", "fas", 1065), ("he-IL", "Hebrew (Israel)", "עברית (ישראל)", "heb", 1037), ("tr-TR", "Turkish (Turkey)", "Türkçe (Türkiye)", "tur", 1055), ("ms-MY", "Malay (Malaysia)", "Melayu (Malaysia)", "msa", 1086),
];

pub fn new_culture(name: &str) -> Value {
    Value::managed("System.Globalization.CultureInfo").with("Name", Value::str(name))
}

pub fn culture(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let slot = |n: &str| (Name::new("$culture"), Name::new(if n.contains("UICulture") { "ui" } else { "format" }));
    match name {
        ".ctor" | "GetCultureInfo" | "CreateSpecificCulture" | "GetCultureInfoByIetfLanguageTag" => {
            let want = args.iter().find(|v| v.is_str()).map(|v| v.to_display_string());
            let lcid = args.iter().find_map(|v| if let Value::I4(n) = v { Some(*n) } else { None });
            let n = match (want, lcid) { (Some(w), _) => w, (None, Some(127)) => String::new(), (None, Some(l)) => CULTURES.iter().find(|c| c.4 == l).map(|c| c.0.to_string())?, _ => String::new() };
            if !n.is_empty() && !n.split('-').all(|p| !p.is_empty() && p.len() <= 8 && p.bytes().all(|b| b.is_ascii_alphanumeric())) {
                return fail("System.Globalization.CultureNotFoundException", format!("Culture is not supported.\r\nParameter name: name\r\n{} is an invalid culture identifier.", n));
            }
            let known = CULTURES.iter().find(|c| c.0.eq_ignore_ascii_case(&n)).map(|c| c.0.to_string()).unwrap_or(n);
            if let Some(this) = args.first().filter(|v| v.is_managed() && name == ".ctor") {
                this.set("Name", Value::str(known));
                return VOID;
            }
            return some(new_culture(&known));
        }
        "get_InvariantCulture" => return some(new_culture("")),
        "get_CurrentCulture" | "get_CurrentUICulture" => return some(vm.statics.get(&slot(name)).cloned().unwrap_or_else(|| new_culture("en-US"))),
        "set_CurrentCulture" | "set_CurrentUICulture" => { vm.statics.insert(slot(name), args.last()?.clone()); return VOID; }
        "GetCultures" => return some(Value::array("System.Globalization.CultureInfo", CULTURES.iter().map(|c| new_culture(c.0)).collect())),
        _ => {}
    }
    let this = args.first()?;
    let n = if this.has("Name") { this.gs("Name") } else { "en-US".into() };
    let info = CULTURES.iter().find(|c| c.0.eq_ignore_ascii_case(&n));
    let lang = n.split('-').next().unwrap_or("").to_string();
    match name {
        "get_Name" | "ToString" | "get_IetfLanguageTag" => text(n),
        "get_TwoLetterISOLanguageName" => text(if n.is_empty() { "iv".into() } else { lang }),
        "get_ThreeLetterISOLanguageName" => text(info.map(|c| c.3.to_string()).unwrap_or(if n.is_empty() { "ivl".into() } else { lang })),
        "get_DisplayName" | "get_EnglishName" => text(info.map(|c| c.1.to_string()).unwrap_or(if n.is_empty() { "Invariant Language (Invariant Country)".into() } else { n })),
        "get_NativeName" => text(info.map(|c| c.2.to_string()).unwrap_or(n)),
        "get_LCID" => int(info.map(|c| c.4).unwrap_or(if n.is_empty() { 127 } else { 4096 })),
        "get_IsNeutralCulture" => yes(!n.is_empty() && !n.contains('-')),
        "get_IsReadOnly" | "get_UseUserOverride" => yes(false),
        "get_Parent" => some(new_culture(n.rsplit_once('-').map(|p| p.0).unwrap_or(""))),
        "get_CompareInfo" => some(Value::managed("System.Globalization.CompareInfo").with("Name", Value::Str(n.into()))),
        "get_TextInfo" => some(Value::managed("System.Globalization.TextInfo").with("Lang", Value::str(lang))),
        "get_DateTimeFormat" => some(Value::managed("System.Globalization.DateTimeFormatInfo")),
        "get_NumberFormat" => some(Value::managed("System.Globalization.NumberFormatInfo")),
        "get_Calendar" => some(Value::managed("System.Globalization.GregorianCalendar")),
        "Equals" => yes(n == args.get(1)?.gs("Name")),
        "Clone" => some(new_culture(&n)),
        "GetHashCode" => int(n.bytes().fold(5381i32, |h, b| h.wrapping_mul(33) ^ b as i32)),
        "GetFormat" => some(Value::Null),
        // DateTimeFormat and NumberFormat setters: formatting does not vary by culture.
        n if n.starts_with("set_") => VOID,
        _ => None,
    }
}

fn date_info(name: &str, args: &[Value]) -> Option<Ret> {
    let list = |l: Vec<String>| some(Value::array("System.String", l.into_iter().map(Value::str).collect()));
    let short = |s: &str| s.chars().take(3).collect::<String>();
    if let Some(p) = name.strip_prefix("set_") { args[0].set(p, args[1].clone()); return VOID; }
    if let Some(p) = name.strip_prefix("get_") { if args.first().map(|t| t.has(p)).unwrap_or(false) { return some(args[0].get(p)); } }
    match name {
        ".ctor" | "get_CurrentInfo" | "get_InvariantInfo" => some(Value::managed("System.Globalization.DateTimeFormatInfo")),
        "get_MonthNames" | "get_MonthGenitiveNames" => list(format::MONTHS.iter().map(|m| m.to_string()).chain([String::new()]).collect()),
        "get_AbbreviatedMonthNames" | "get_AbbreviatedMonthGenitiveNames" => list(format::MONTHS.iter().map(|m| short(m)).chain([String::new()]).collect()),
        "get_DayNames" => list(format::DAYS.iter().map(|d| d.to_string()).collect()),
        "get_AbbreviatedDayNames" => list(format::DAYS.iter().map(|d| short(d)).collect()),
        "get_ShortestDayNames" => list(format::DAYS.iter().map(|d| d.chars().take(2).collect()).collect()),
        "GetMonthName" => text(*format::MONTHS.get(args[1].as_i32() as usize - 1)?),
        "GetAbbreviatedMonthName" => text(short(format::MONTHS.get(args[1].as_i32() as usize - 1)?)),
        "GetDayName" => text(*format::DAYS.get(args[1].as_i32() as usize)?),
        "get_FirstDayOfWeek" => int(0),
        "get_ShortDatePattern" => text("M/d/yyyy"),
        "get_LongDatePattern" => text("dddd, MMMM d, yyyy"),
        "get_ShortTimePattern" => text("h:mm tt"),
        "get_LongTimePattern" => text("h:mm:ss tt"),
        "get_FullDateTimePattern" => text("dddd, MMMM d, yyyy h:mm:ss tt"),
        "get_AMDesignator" => text("AM"),
        "get_PMDesignator" => text("PM"),
        "get_DateSeparator" => text("/"),
        "get_TimeSeparator" => text(":"),
        "get_Calendar" => some(Value::managed("System.Globalization.GregorianCalendar")),
        _ => None,
    }
}

pub fn number_info(name: &str, args: &[Value]) -> Option<Ret> {
    if let Some(p) = name.strip_prefix("set_") { args[0].set(p, args[1].clone()); return VOID; }
    match name {
        ".ctor" | "get_CurrentInfo" | "get_InvariantInfo" => some(Value::managed("System.Globalization.NumberFormatInfo")),
        "get_CurrencySymbol" => text("$"),
        "get_NumberDecimalSeparator" | "get_CurrencyDecimalSeparator" | "get_PercentDecimalSeparator" => text("."),
        "get_NumberGroupSeparator" | "get_CurrencyGroupSeparator" => text(","),
        "get_NegativeSign" => text("-"),
        "get_NumberDecimalDigits" | "get_CurrencyDecimalDigits" => int(2),
        _ => None,
    }
}

/// The options IgnoreCase and OrdinalIgnoreCase count; the text rules are those of String.
fn compare_info(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    if name == "get_Name" { return some(args[0].get("Name")); }
    if args.len() < 3 || args[1..].iter().filter(|v| v.is_str() || v.is_null()).count() != 2 { return None; }
    let ic = args.get(3).map(|v| v.as_i32() & 0x1000_0001 != 0).unwrap_or(false);
    let (x, y) = (args[1].to_display_string(), args[2].to_display_string());
    let (lx, ly) = if ic { (x.to_lowercase(), y.to_lowercase()) } else { (x, y) };
    let place = |p: Option<usize>| int(p.map(|i| lx[..i].encode_utf16().count() as i32).unwrap_or(-1));
    match name {
        "Compare" => crate::bcl::dispatch(vm, "System.String", "Compare", &[args[1].clone(), args[2].clone(), Value::Bool(ic)]),
        "IndexOf" => place(lx.find(&ly)),
        "LastIndexOf" => place(lx.rfind(&ly)),
        "IsPrefix" => yes(lx.starts_with(&ly)),
        "IsSuffix" => yes(lx.ends_with(&ly)),
        _ => None,
    }
}

fn text_info(name: &str, args: &[Value]) -> Option<Ret> {
    let s = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
    match name {
        "get_IsRightToLeft" => yes(matches!(args[0].gs("Lang").as_str(), "ar" | "he" | "fa" | "ur")),
        "ToLower" => text(s.to_lowercase()),
        "ToUpper" => text(s.to_uppercase()),
        "ToTitleCase" => {
            // A word in capitals is an acronym and stays as it is.
            let mut out = String::new();
            for w in s.split_inclusive(|c: char| !c.is_alphanumeric() && c != '\'') {
                let letters = w.chars().filter(|c| c.is_alphabetic()).count();
                if letters > 1 && w.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase()) { out.push_str(w); continue; }
                let mut c = w.chars();
                if let Some(f) = c.next() { out.extend(f.to_uppercase()); out.push_str(&c.as_str().to_lowercase()); }
            }
            text(out)
        }
        _ => None,
    }
}

// ---- Time zones: standard offsets only, daylight saving is not applied ----

const ZONES: &[(&str, i32, &str)] = &[
    ("UTC", 0, "(UTC) Coordinated Universal Time"), ("GMT Standard Time", 0, "(UTC+00:00) Dublin, Edinburgh, Lisbon, London"), ("W. Europe Standard Time", 60, "(UTC+01:00) Amsterdam, Berlin, Bern, Rome, Stockholm, Vienna"),
    ("Romance Standard Time", 60, "(UTC+01:00) Brussels, Copenhagen, Madrid, Paris"), ("GTB Standard Time", 120, "(UTC+02:00) Athens, Bucharest"), ("Russian Standard Time", 180, "(UTC+03:00) Moscow, St. Petersburg"),
    ("Arabian Standard Time", 240, "(UTC+04:00) Abu Dhabi, Muscat"), ("India Standard Time", 330, "(UTC+05:30) Chennai, Kolkata, Mumbai, New Delhi"), ("SE Asia Standard Time", 420, "(UTC+07:00) Bangkok, Hanoi, Jakarta"),
    ("Singapore Standard Time", 480, "(UTC+08:00) Kuala Lumpur, Singapore"), ("China Standard Time", 480, "(UTC+08:00) Beijing, Chongqing, Hong Kong, Urumqi"), ("Tokyo Standard Time", 540, "(UTC+09:00) Osaka, Sapporo, Tokyo"),
    ("AUS Eastern Standard Time", 600, "(UTC+10:00) Canberra, Melbourne, Sydney"), ("New Zealand Standard Time", 720, "(UTC+12:00) Auckland, Wellington"), ("E. South America Standard Time", -180, "(UTC-03:00) Brasilia"),
    ("Atlantic Standard Time", -240, "(UTC-04:00) Atlantic Time (Canada)"), ("Eastern Standard Time", -300, "(UTC-05:00) Eastern Time (US & Canada)"), ("Central Standard Time", -360, "(UTC-06:00) Central Time (US & Canada)"),
    ("Mountain Standard Time", -420, "(UTC-07:00) Mountain Time (US & Canada)"), ("Pacific Standard Time", -480, "(UTC-08:00) Pacific Time (US & Canada)"), ("Alaskan Standard Time", -540, "(UTC-09:00) Alaska"), ("Hawaiian Standard Time", -600, "(UTC-10:00) Hawaii"),
];

fn zone(id: &str, minutes: i32, display: &str) -> Value {
    Value::managed("System.TimeZoneInfo").with("Id", Value::str(id)).with("Minutes", Value::I4(minutes)).with("DisplayName", Value::str(display))
}

fn time_zone(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let find = |id: &str| ZONES.iter().find(|z| z.0.eq_ignore_ascii_case(id)).map(|z| zone(z.0, z.1, z.2));
    let offset = |z: &Value| z.gi("Minutes") as i64 * 60 * TICKS_PER_SEC;
    let _ = vm;
    match name {
        "get_Utc" => some(find("UTC")?),
        "get_Local" => { let now = crate::datetime::now_utc_ticks(); let m = ((crate::datetime::to_local(now) - now) / (60 * TICKS_PER_SEC)) as i32; some(ZONES.iter().find(|z| z.1 == m).map(|z| zone(z.0, z.1, z.2)).unwrap_or_else(|| zone("Local", m, "Local"))) }
        "ClearCachedData" => VOID,
        "FindSystemTimeZoneById" => { let id = args[0].to_display_string(); match find(&id) { Some(z) => some(z), None => fail("System.TimeZoneNotFoundException", format!("The time zone ID '{}' was not found on the local computer.", id)) } }
        "GetSystemTimeZones" => some(Value::list(ZONES.iter().map(|z| zone(z.0, z.1, z.2)).collect())),
        "CreateCustomTimeZone" => some(zone(&args[0].to_display_string(), (args[1].ticks()? / (60 * TICKS_PER_SEC)) as i32, &args[2].to_display_string())),
        "get_Id" | "get_DisplayName" => some(args[0].get(&name[4..])),
        "get_StandardName" | "ToString" => some(args[0].get(if name == "ToString" { "DisplayName" } else { "Id" })),
        "get_BaseUtcOffset" | "GetUtcOffset" => some(Value::obj(ObjData::TimeSpan(offset(&args[0])))),
        "get_SupportsDaylightSavingTime" | "IsDaylightSavingTime" | "IsInvalidTime" => yes(false),
        "ConvertTimeFromUtc" => some(Value::date(args[0].ticks()? + offset(&args[1]))),
        "ConvertTimeToUtc" => some(Value::date_k(match args.get(1) { Some(z) if args[0].date_kind() != 1 => args[0].ticks()? - offset(z), _ => args[0].utc_ticks()? }, 1)),
        "ConvertTime" if args.len() == 3 => some(Value::date(args[0].ticks()? - offset(&args[1]) + offset(&args[2]))),
        "ConvertTime" => some(Value::date(args[0].utc_ticks()? + offset(&args[1]))),
        "Equals" => yes(args[0].gs("Id") == args[1].gs("Id")),
        _ => None,
    }
}

// ---- Reflection over framework methods ----

/// The MethodInfo objects of a framework class. Empty when its methods are not listed in `json::methods`.
pub fn framework_methods(class: &str) -> Vec<Value> {
    crate::json::methods(class).iter().map(|(n, params, generic)| {
        let m = Value::managed("System.Reflection.MethodInfo").with("$name", Value::str(*n)).with("$owner", Value::str(class)).with("Generic", Value::Bool(*generic));
        m.setf("$fx", Value::Bool(true));
        m.set("Params", Value::list(params.iter().map(|p| Value::str(*p)).collect()));
        m
    }).collect()
}

fn framework_method(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let m = &args[0];
    match name {
        "get_IsGenericMethod" | "get_IsGenericMethodDefinition" | "get_ContainsGenericParameters" => yes(m.gb("Generic") && !m.has("TypeArgs")),
        "GetParameters" => some(Value::array("System.Reflection.ParameterInfo", m.get("Params").items().into_iter().enumerate().map(|(i, t)| Value::managed("System.Reflection.ParameterInfo").with("Name", Value::str(format!("p{}", i))).with("ParameterType", t).with("Position", Value::I4(i as i32))).collect())),
        "MakeGenericMethod" => { let c = framework_methods(&m.gs("$owner")).into_iter().find(|x| x.gs("$name") == m.gs("$name"))?; c.set("TypeArgs", args[1].clone()); some(c) }
        "Invoke" => {
            vm.web.type_args = Targs::new(&m.get("TypeArgs").items().iter().map(|t| Name::from(t.to_display_string())).collect::<Vec<_>>());
            let fixed = m.gs("$owner") == "System.Linq.Queryable";
            let mut all = if fixed { vec![] } else { vec![args[1].clone()] };
            all.extend(args.last()?.items());
            Some(vm.external(&m.gs("$owner"), &m.gs("$name"), all, None).map(|v| Some(v.unwrap_or(Value::Null))))
        }
        "get_IsPublic" => yes(true),
        "get_IsStatic" => yes(m.gs("$owner") == "System.Linq.Queryable"),
        "GetGenericArguments" => some(Value::array("System.Type", if m.has("TypeArgs") { m.get("TypeArgs").items() } else if m.gs("$owner") == "System.Linq.Queryable" { vec![Value::str("!!0"), Value::str("!!1")] } else if m.gb("Generic") { vec![Value::str("!!0")] } else { vec![] })),
        _ => None,
    }
}

// ---- TypeConverter for the types that have a text form ----

fn type_converter(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    if !args.first()?.has("For") { return None; }
    let ty = args[0].gs("For");
    let ty = ty.strip_prefix("System.Nullable`1<").and_then(|t| t.strip_suffix('>')).unwrap_or(&ty).to_string();
    let known = is_known_type(&ty) && ty != "System.Object" && !ty.starts_with("System.Collections.") || vm.is_enum(&ty);
    let read = |vm: &mut Vm, v: &Value| match (ty.as_str(), v) {
        ("System.Guid", v) => match guid(vm, "Parse", &[v.clone()]) { Some(Ok(Some(g))) => Ok(g), Some(Err(e)) => Err(e), _ => Ok(Value::Null) },
        ("System.Uri", v) => vm.external("System.Uri", ".ctor", vec![Value::Null, v.clone()], None).map(|v| v.unwrap_or(Value::Null)),
        (t, Value::Str(s)) => vm.parse_as(s, t),
        (t, v) => vm.convert(v, t),
    };
    match name {
        "CanConvertFrom" | "CanConvertTo" => yes(known && args.last()?.to_display_string() == "System.String"),
        "IsValid" => { let ok = known && read(vm, args.last()?).is_ok(); yes(ok) }
        "ConvertFrom" | "ConvertFromString" | "ConvertFromInvariantString" if known => { let v = args.iter().skip(1).rev().find(|v| !v.is_managed()).cloned().unwrap_or(Value::Null); Some(read(vm, &v).map(Some)) }
        "ConvertTo" | "ConvertToString" | "ConvertToInvariantString" => { let v = args.iter().skip(1).find(|v| !v.is_null() && v.ftype() != "System.Globalization.CultureInfo").cloned().unwrap_or(Value::Null); Some(vm.to_s(&v).map(|t| Some(Value::str(t)))) }
        _ => fail("System.NotSupportedException", format!("TypeConverter cannot convert to {}.", ty)),
    }
}

// ---- IConvertible, ICloneable ----

fn convertible(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let v = args.first()?.unzero();
    if name == "GetTypeCode" {
        let ty = match &v { Value::Enum(..) => "System.Int32".to_string(), v => vm.type_name(v).to_string() };
        return int(match ty.as_str() { "System.DBNull" => 2, "System.Boolean" => 3, "System.Char" => 4, "System.SByte" => 5, "System.Byte" => 6, "System.Int16" => 7, "System.UInt16" => 8, "System.Int32" => 9, "System.UInt32" => 10, "System.Int64" => 11, "System.UInt64" => 12, "System.Single" => 13, "System.Double" => 14, "System.Decimal" => 15, "System.DateTime" => 16, "System.String" => 18, _ => 1 });
    }
    let ty = if name == "ToType" { args[1].to_display_string() } else { format!("System.{}", name.strip_prefix("To")?) };
    let v = if let Value::Enum(_, n) = v { if ty == "System.String" { v } else { Value::I8(n) } } else { v };
    Some(vm.convert(&v, &ty).map(Some))
}

fn clone(vm: &mut Vm, v: &Value) -> Option<Ret> {
    let Value::Obj(o) = v else { return some(v.clone()) };
    let copy = match &*o.lock().unwrap() {
        ObjData::Array { elem_type, items } => Some(ObjData::Array { elem_type: elem_type.clone(), items: items.clone() }),
        ObjData::List(l) => Some(ObjData::List(l.clone())),
        ObjData::Map(m) => Some(ObjData::Map(m.clone())),
        _ => None,
    };
    match copy { Some(c) => some(Value::obj(c)), None => { let ty = v.ftype(); if ty.is_empty() || ty == "System.ICloneable" { None } else { Some(vm.external(&ty, "Clone", vec![v.clone()], None)) } } }
}

// ---- Encodings ----

pub fn encode(name: &str, s: &str) -> Vec<u8> {
    match name {
        "utf-16" => s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect(),
        "utf-16BE" => s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect(),
        "us-ascii" => s.encode_utf16().map(|u| if u < 128 { u as u8 } else { b'?' }).collect(),
        "iso-8859-1" | "windows-1252" => s.encode_utf16().map(|u| if u < 256 { u as u8 } else { b'?' }).collect(),
        // Hebrew. Latin letters with accents fall back to the plain letter; code uses this to strip accents.
        "iso-8859-8" => s.chars().map(|c| match c { c if (c as u32) < 0xA0 => c as u8, '\u{5D0}'..='\u{5EA}' => (c as u32 - 0x5D0 + 0xE0) as u8, c => plain_letter(c) }).collect(),
        _ => s.as_bytes().to_vec(),
    }
}

fn plain_letter(c: char) -> u8 {
    const TABLE: [(&str, u8); 28] = [("ÀÁÂÃÄÅĀĂĄ", b'A'), ("àáâãäåāăą", b'a'), ("ÇĆĈĊČ", b'C'), ("çćĉċč", b'c'), ("ĎĐ", b'D'), ("ďđ", b'd'), ("ÈÉÊËĒĔĖĘĚ", b'E'), ("èéêëēĕėęě", b'e'), ("ĜĞĠĢ", b'G'), ("ĝğġģ", b'g'), ("ÌÍÎÏĨĪĬĮİ", b'I'), ("ìíîïĩīĭįı", b'i'), ("ĹĻĽŁ", b'L'), ("ĺļľł", b'l'), ("ÑŃŅŇ", b'N'), ("ñńņň", b'n'), ("ÒÓÔÕÖØŌŎŐ", b'O'), ("òóôõöøōŏő", b'o'), ("ŔŘ", b'R'), ("ŕř", b'r'), ("ŚŜŞŠ", b'S'), ("śŝşš", b's'), ("ŢŤ", b'T'), ("ţť", b't'), ("ÙÚÛÜŨŪŬŮŰŲ", b'U'), ("ùúûüũūŭůűų", b'u'), ("ÝŶŸŹŻŽ", b'Y'), ("ýÿŷźżž", b'y')];
    if let 'Ź' | 'Ż' | 'Ž' = c { return b'Z'; }
    if let 'ź' | 'ż' | 'ž' = c { return b'z'; }
    TABLE.iter().find(|t| t.0.contains(c)).map(|t| t.1).unwrap_or(b'?')
}

pub fn decode(name: &str, b: &[u8]) -> String {
    let units = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>());
    match name {
        "utf-16" => units(u16::from_le_bytes),
        "utf-16BE" => units(u16::from_be_bytes),
        "us-ascii" => b.iter().map(|c| if *c < 128 { *c as char } else { '?' }).collect(),
        "iso-8859-8" => b.iter().map(|c| if *c >= 0xE0 && *c <= 0xFA { char::from_u32(*c as u32 - 0xE0 + 0x5D0).unwrap() } else { *c as char }).collect(),
        "iso-8859-1" | "windows-1252" => b.iter().map(|c| *c as char).collect(),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

pub fn decode_text(name: &str, b: &[u8]) -> String { decode(if name == "utf-8-nobom" { "utf-8" } else { name }, b) }
pub fn encode_text(name: &str, t: &str) -> Vec<u8> { encode(if name == "utf-8-nobom" { "utf-8" } else { name }, t) }

fn encoding(class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    // `new UTF8Encoding()` writes no byte order mark, unlike Encoding.UTF8.
    if class == "System.Text.UTF8Encoding" && name == ".ctor" && !args[0].is_managed() && !args.get(1).map(|v| v.as_bool()).unwrap_or(false) { return some(Value::obj(ObjData::Encoding("utf-8-nobom".into()))); }
    if name == "GetPreamble" && is_obj(args.first(), |o| matches!(o, ObjData::Encoding(n) if n == "utf-8-nobom")) { return some(byte_array(&[])); }
    let new = |n: &str| some(Value::obj(ObjData::Encoding(n.into())));
    let canon = |n: &str| Some(match n.to_ascii_lowercase().as_str() { "utf-8" | "utf8" | "65001" | "0" | "utf-8-nobom" => "utf-8", "utf-16" | "unicode" | "utf-16le" | "1200" => "utf-16", "utf-16be" | "unicodefffe" | "1201" => "utf-16BE", "ascii" | "us-ascii" | "20127" => "us-ascii", "iso-8859-1" | "latin1" | "28591" => "iso-8859-1", "iso-8859-8" | "28598" => "iso-8859-8", "windows-1252" | "1252" => "windows-1252", _ => return None });
    match name {
        ".ctor" => return if args[0].is_managed() { None } else { new(match class { "System.Text.UnicodeEncoding" => if args.get(1).map(|v| v.as_bool()).unwrap_or(false) { "utf-16BE" } else { "utf-16" }, "System.Text.ASCIIEncoding" => "us-ascii", _ => "utf-8" }) },
        "get_UTF8" => return new("utf-8"), "get_Unicode" => return new("utf-16"), "get_BigEndianUnicode" => return new("utf-16BE"), "get_ASCII" => return new("us-ascii"), "get_Default" => return new("windows-1252"),
        "GetEncoding" => { let n = args[0].to_display_string(); return match canon(&n) { Some(c) => new(c), None => fail("System.ArgumentException", format!("'{}' is not a supported encoding name.\r\nParameter name: name", n)) }; }
        "Convert" => { let e = |v: &Value| match v { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Encoding(n) => n.clone(), _ => "utf-8".into() }, _ => "utf-8".into() }; return some(byte_array(&encode(&e(&args[1]), &decode(&e(&args[0]), &bytes_of(&args[2]))))); }
        _ => {}
    }
    let n = match args.first()? { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Encoding(n) => canon(n).unwrap_or("utf-8"), _ => return None }, _ => return None };
    let range = |v: &Value| { let b = bytes_of(v); if args.len() > 3 { let (i, c) = (args[2].as_i32().max(0) as usize, args[3].as_i32().max(0) as usize); b.get(i..i + c).map(|x| x.to_vec()).unwrap_or_default() } else { b } };
    let chars = |v: &Value| if v.is_str() { v.to_display_string() } else { v.items().iter().map(|c| c.to_display_string()).collect() };
    match name {
        "GetDecoder" => some(Value::managed("System.Text.Decoder").with_raw("$name", Value::str(n)).with_raw("$rest", byte_array(&[]))),
        "GetChars" if args.len() == 6 => {
            let c: Vec<u16> = decode(n, &range(&args[1])).encode_utf16().collect();
            put_chars(&args[4], args[5].as_i32(), &c)?;
            int(c.len() as i32)
        }
        "GetBytes" if args.len() == 4 => some(byte_array(&encode(n, &crate::bcl::text_part(&args[1], args[2].as_i32() as usize, args[3].as_i32() as usize)))),
        "GetBytes" if args.len() == 6 => {
            let b = encode(n, &crate::bcl::text_part(&args[1], args[2].as_i32() as usize, args[3].as_i32() as usize));
            let at = args[5].as_i32().max(0) as usize;
            if at + b.len() > args[4].items().len() { return fail("System.ArgumentException", "The output byte buffer is too small to contain the encoded data."); }
            args[4].edit_items(|d| for (i, x) in b.iter().enumerate() { d[at + i] = Value::I4(*x as i32); });
            int(b.len() as i32)
        }
        "GetBytes" if args.len() == 2 => some(byte_array(&encode(n, &chars(&args[1])))),
        "GetByteCount" => int(encode(n, &chars(&args[1])).len() as i32),
        "GetString" => text(decode(n, &range(&args[1]))),
        "GetChars" => some(Value::array("System.Char", decode(n, &range(&args[1])).encode_utf16().map(Value::Char).collect())),
        "GetCharCount" => int(decode(n, &range(&args[1])).encode_utf16().count() as i32),
        "get_WebName" | "get_HeaderName" | "get_BodyName" => text(n),
        "get_EncodingName" => text(match n { "utf-8" => "Unicode (UTF-8)", "utf-16" => "Unicode", "us-ascii" => "US-ASCII", n => n }),
        "get_CodePage" | "GetHashCode" => int(match n { "utf-8" => 65001, "utf-16" => 1200, "utf-16BE" => 1201, "us-ascii" => 20127, "iso-8859-1" => 28591, _ => 1252 }),
        "GetPreamble" => some(byte_array(match n { "utf-8" => &[0xEF, 0xBB, 0xBF], "utf-16" => &[0xFF, 0xFE], "utf-16BE" => &[0xFE, 0xFF], _ => &[] })),
        "GetMaxByteCount" => int((args[1].as_i32() + 1) * if n == "utf-8" { 3 } else { 2 }),
        "Clone" => new(n),
        "Equals" => yes(is_obj(args.get(1), |o| matches!(o, ObjData::Encoding(m) if canon(m) == Some(n)))),
        _ => None,
    }
}

/// Writes characters into an array; None when they do not fit.
fn put_chars(to: &Value, at: i32, c: &[u16]) -> Option<()> {
    let at = at.max(0) as usize;
    to.edit_items(|d| if at + c.len() <= d.len() { for (i, x) in c.iter().enumerate() { d[at + i] = Value::Char(*x); } Some(()) } else { None })?
}

/// How many bytes at the start form whole characters.
fn whole(encoding: &str, b: &[u8]) -> usize {
    match encoding {
        "utf-8" => {
            // A sequence that is cut off begins in the last three bytes.
            for back in 1..=b.len().min(3) {
                let c = b[b.len() - back];
                let need = if c >= 0xF0 { 4 } else if c >= 0xE0 { 3 } else if c >= 0xC0 { 2 } else { 1 };
                if c >= 0xC0 { return if need > back { b.len() - back } else { b.len() }; }
                if c < 0x80 { break; }
            }
            b.len()
        }
        "utf-16" | "utf-16BE" => b.len() & !1,
        _ => b.len(),
    }
}

/// A decoder keeps the bytes of an unfinished character for the next call.
fn decoder(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let enc = args[0].f("$name").to_display_string();
    let num = |i: usize| args.get(i).map(|v| v.as_i32().max(0) as usize).unwrap_or(0);
    let input = |v: &Value, at: usize, n: usize| { let mut b = bytes_of(&args[0].f("$rest")); b.extend(bytes_of(v).into_iter().skip(at).take(n)); b };
    match name {
        "Reset" => { args[0].setf("$rest", byte_array(&[])); VOID }
        "GetCharCount" => { let b = input(&args[1], num(2), num(3)); let n = if args.get(4).map(|v| v.as_bool()).unwrap_or(false) { b.len() } else { whole(&enc, &b) }; int(decode(&enc, &b[..n]).encode_utf16().count() as i32) }
        "GetChars" => {
            let b = input(&args[1], num(2), num(3));
            let n = if args.get(6).map(|v| v.as_bool()).unwrap_or(false) { b.len() } else { whole(&enc, &b) };
            let c: Vec<u16> = decode(&enc, &b[..n]).encode_utf16().collect();
            if put_chars(&args[4], args[5].as_i32(), &c).is_none() { return fail("System.ArgumentException", "The output char buffer is too small to contain the decoded characters."); }
            args[0].setf("$rest", byte_array(&b[n..]));
            int(c.len() as i32)
        }
        // Convert(bytes, index, count, chars, index, count, flush, out bytesUsed, out charsUsed, out completed)
        "Convert" => {
            let b = input(&args[1], num(2), num(3));
            let (flush, room) = (args[7].as_bool(), num(6));
            let mut n = if flush { b.len() } else { whole(&enc, &b) };
            let mut c: Vec<u16> = decode(&enc, &b[..n]).encode_utf16().collect();
            // Take fewer bytes until the characters fit.
            while c.len() > room && n > 0 { n = whole(&enc, &b[..n - (c.len() - room).min(n)]); c = decode(&enc, &b[..n]).encode_utf16().collect(); }
            if n == 0 && !b.is_empty() && room == 0 { return fail("System.ArgumentException", "The output char buffer is too small to contain the decoded characters."); }
            put_chars(&args[4], args[5].as_i32(), &c)?;
            let had = bytes_of(&args[0].f("$rest")).len();
            let all = n == if flush { b.len() } else { whole(&enc, &b) };
            // What does not fit stays with the caller; an unfinished character stays here.
            args[0].setf("$rest", byte_array(if all { &b[n..] } else { &[] }));
            let used = if all { num(3) } else { n.saturating_sub(had) };
            for (r, v) in [(8, Value::I4(used as i32)), (9, Value::I4(c.len() as i32)), (10, Value::Bool(all && n == b.len()))] { if let Err(e) = vm.write_ref(&args[r], v) { return Some(Err(e)); } }
            VOID
        }
        _ => None,
    }
}

// ---- Files ----

/// Normalizes Windows backslashes to forward slashes on Unix; no-op on Windows.
#[cfg(windows)]
pub fn norm_path(p: &str) -> String { p.to_string() }

#[cfg(not(windows))]
pub fn norm_path(p: &str) -> String { p.replace('\\', "/") }

/// Resolves a .NET path to an actual host filesystem path.
/// On Windows, returns the path unchanged.
/// On Unix, normalizes `\` -> `/` and falls back to case-insensitive component matching
/// so Windows-authored ASP.NET apps (like DNN) work seamlessly on case-sensitive filesystems.
#[cfg(windows)]
pub fn host_path(p: &str) -> String { p.to_string() }

#[cfg(not(windows))]
pub fn host_path(p: &str) -> String {
    let norm = p.replace('\\', "/");
    if norm.is_empty() { return norm; }
    let target = Path::new(&norm);
    if target.exists() { return norm; }
    // Find the deepest existing ancestor directory and walk forward case-insensitively.
    let mut existing = target;
    let mut tail: Vec<&std::ffi::OsStr> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else { return norm; };
        tail.push(name);
        let Some(parent) = existing.parent() else { return norm; };
        if parent.as_os_str().is_empty() {
            existing = Path::new(".");
            break;
        }
        existing = parent;
    }
    let mut cur = existing.to_path_buf();
    for seg in tail.into_iter().rev() {
        let want = seg.to_string_lossy();
        let exact = cur.join(seg);
        if exact.exists() {
            cur = exact;
            continue;
        }
        let mut matched = None;
        if let Ok(rd) = fs::read_dir(&cur) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().eq_ignore_ascii_case(&want) {
                    matched = Some(e.path());
                    break;
                }
            }
        }
        cur = matched.unwrap_or(exact);
    }
    cur.to_string_lossy().into_owned()
}

fn io_error(e: std::io::Error, p: &str) -> Option<Ret> {
    match e.kind() {
        std::io::ErrorKind::NotFound if !Path::new(p).parent().map(|d| d.is_dir()).unwrap_or(true) => fail("System.IO.DirectoryNotFoundException", format!("Could not find a part of the path '{}'.", p)),
        std::io::ErrorKind::NotFound => fail("System.IO.FileNotFoundException", format!("Could not find file '{}'.", p)),
        std::io::ErrorKind::PermissionDenied => fail("System.UnauthorizedAccessException", format!("Access to the path '{}' is denied.", p)),
        _ => fail("System.IO.IOException", e.to_string()),
    }
}

macro_rules! io { ($e:expr, $p:expr) => { match $e { Ok(v) => v, Err(e) => return io_error(e, $p) } }; }

fn bytes_of(v: &Value) -> Vec<u8> {
    v.items().iter().map(|b| b.as_i32() as u8).collect()
}

fn byte_array(b: &[u8]) -> Value {
    Value::array("System.Byte", b.iter().map(|x| Value::I4(*x as i32)).collect())
}

fn new_file_stream(p: &str, data: Vec<u8>, pos: usize, write: bool) -> Value {
    Value::managed("System.IO.FileStream").with_raw("$bytes", Value::native(Arc::new(Mutex::new(data)))).with_raw("$pos", Value::I8(pos as i64)).with_raw("$path", Value::str(p)).with_raw("$write", Value::Bool(write))
}

/// FileMode: CreateNew 1, Create 2, Open 3, OpenOrCreate 4, Truncate 5, Append 6. FileAccess: Read 1, Write 2.
fn open_file(p: &str, mode: i32, access: Option<i32>) -> Option<Ret> {
    let hp = host_path(p);
    let p = hp.as_str();
    let exists = Path::new(p).is_file();
    if mode == 1 && exists { return fail("System.IO.IOException", format!("The file '{}' already exists.", p)); }
    if matches!(mode, 3 | 5) && !exists { return io_error(std::io::ErrorKind::NotFound.into(), p); }
    let write = access.map(|a| a & 2 != 0).unwrap_or(true);
    if matches!(mode, 1 | 2 | 5) || !exists { io!(fs::write(p, b""), p); }
    let data = io!(fs::read(p), p);
    let pos = if mode == 6 { data.len() } else { 0 };
    let f = new_file_stream(p, data, pos, write);
    if mode == 6 { f.setf("$append", Value::I8(pos as i64)); }
    some(f)
}

fn file(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let p = host_path(&s(0));
    let strip = |b: Vec<u8>| { let b = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { b[3..].to_vec() } else { b }; String::from_utf8_lossy(&b).into_owned() };
    match name {
        "ReadAllText" => text(strip(io!(fs::read(&p), &p))),
        "ReadAllLines" | "ReadLines" => { let t = strip(io!(fs::read(&p), &p)); some(Value::array("System.String", t.lines().map(Value::str).collect())) }
        "ReadAllBytes" => some(byte_array(&io!(fs::read(&p), &p))),
        "WriteAllText" => { io!(fs::write(&p, s(1)), &p); VOID }
        "WriteAllBytes" => { io!(fs::write(&p, bytes_of(&args[1])), &p); VOID }
        "WriteAllLines" => { let l = tri!(vm.iterate(&args[1])); io!(fs::write(&p, l.iter().map(|x| x.to_display_string() + "\r\n").collect::<String>()), &p); VOID }
        "AppendAllText" => { use std::io::Write; let mut f = io!(fs::OpenOptions::new().create(true).append(true).open(&p), &p); io!(f.write_all(s(1).as_bytes()), &p); VOID }
        "Copy" => { let d = host_path(&s(1)); if Path::new(&d).exists() && !args.get(2).map(|v| v.as_bool()).unwrap_or(false) { return fail("System.IO.IOException", format!("The file '{}' already exists.", d)); } io!(fs::copy(&p, &d), &p); VOID }
        "Open" => open_file(&p, args[1].as_i32(), args.get(2).map(|v| v.as_i32())),
        "OpenRead" => open_file(&p, 3, Some(1)),
        "OpenWrite" => open_file(&p, 4, Some(2)),
        "Create" => open_file(&p, 2, Some(3)),
        "OpenText" => { let st = match open_file(&p, 3, Some(1)) { Some(Ok(Some(v))) => v, r => return r }; Some(vm.external("System.IO.StreamReader", ".ctor", vec![Value::Null, st], None)) }
        "CreateText" | "AppendText" => { let st = match open_file(&p, if name == "CreateText" { 2 } else { 6 }, Some(2)) { Some(Ok(Some(v))) => v, r => return r }; writer(vm, "System.IO.StreamWriter", ".ctor", &[Value::Null, st]) }
        "GetLastWriteTime" => some(Value::date_k(crate::datetime::to_local(fs::metadata(&p).and_then(|m| m.modified()).map(system_time_to_ticks).unwrap_or(504_911_232_000_000_000)), 2)),
        "GetCreationTime" | "GetCreationTimeUtc" => some(Value::date(fs::metadata(&p).and_then(|m| m.created()).map(system_time_to_ticks).unwrap_or(504_911_232_000_000_000))),
        "SetLastWriteTime" | "SetLastWriteTimeUtc" => { let f = io!(fs::OpenOptions::new().write(true).open(&p), &p); io!(f.set_modified(ticks_to_system_time(args[1].ticks()?)), &p); VOID }
        "GetAttributes" => { let m = io!(fs::metadata(&p), &p); int(if m.is_dir() { 16 } else { 32 } | m.permissions().readonly() as i32) }
        "SetAttributes" => { let mut perm = io!(fs::metadata(&p), &p).permissions(); perm.set_readonly(args[1].as_i64() & 1 != 0); io!(fs::set_permissions(&p, perm), &p); VOID }
        _ => None,
    }
}

/// Matches a file name against a DOS pattern with `*` and `?`.
pub fn wildcard(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| go(&p[1..], &n[i..])),
            Some('?') => !n.is_empty() && go(&p[1..], &n[1..]),
            Some(c) => n.first() == Some(c) && go(&p[1..], &n[1..]),
        }
    }
    if pattern.is_empty() || pattern == "*.*" { return true; }
    let low = |s: &str| s.to_lowercase().chars().collect::<Vec<_>>();
    go(&low(pattern), &low(name))
}

/// Entries below a folder in name order, as NTFS returns them.
fn list(dir: &str, pattern: &str, deep: bool, files: bool, dirs: bool, out: &mut Vec<String>) -> std::io::Result<()> {
    // The listing says what is a folder; only a link has to be followed.
    let is_dir = |e: &fs::DirEntry| e.file_type().is_ok_and(|t| if t.is_symlink() { e.path().is_dir() } else { t.is_dir() });
    let mut all: Vec<_> = fs::read_dir(dir)?.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), is_dir(&e))).filter(|(n, d)| *d && deep || (if *d { dirs } else { files }) && wildcard(pattern, n)).collect();
    all.sort_by_cached_key(|e| e.0.to_uppercase());
    let full = |n: &str| Path::new(dir).join(n).to_string_lossy().into_owned();
    for (n, d) in &all { if (if *d { dirs } else { files }) && wildcard(pattern, n) { out.push(full(n)); } }
    if deep { for (n, _) in all.iter().filter(|e| e.1) { list(&full(n), pattern, deep, files, dirs, out)?; } }
    Ok(())
}

fn directory(name: &str, args: &[Value]) -> Option<Ret> {
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let p = host_path(&s(0));
    match name {
        "GetFiles" | "GetDirectories" | "EnumerateFiles" | "EnumerateDirectories" | "GetFileSystemEntries" | "EnumerateFileSystemEntries" => {
            let (f, d) = (name.contains("File"), !name.ends_with("Files"));
            let mut out = Vec::new();
            io!(list(&p, &if args.len() > 1 { s(1) } else { "*".into() }, args.get(2).map(|v| v.as_i32() == 1).unwrap_or(false), f, d, &mut out), &format!("{}{}*", p, std::path::MAIN_SEPARATOR));
            some(Value::array("System.String", out.into_iter().map(Value::str).collect()))
        }
        "CreateDirectory" => { io!(fs::create_dir_all(&p), &p); some(Value::obj(ObjData::FileInfo { path: p, is_dir: true })) }
        "Delete" => { io!(if args.get(1).map(|v| v.as_bool()).unwrap_or(false) { fs::remove_dir_all(&p) } else { fs::remove_dir(&p) }, &p); VOID }
        "Move" => { io!(fs::rename(&p, host_path(&s(1))), &p); VOID }
        "GetParent" => some(Path::new(&p).parent().map(|d| Value::obj(ObjData::FileInfo { path: d.to_string_lossy().into_owned(), is_dir: true })).unwrap_or(Value::Null)),
        "GetLastWriteTimeUtc" => some(Value::date_k(fs::metadata(&p).and_then(|m| m.modified()).map(system_time_to_ticks).unwrap_or(504_911_232_000_000_000), 1)),
        "GetLastWriteTime" => some(Value::date_k(crate::datetime::to_local(fs::metadata(&p).and_then(|m| m.modified()).map(system_time_to_ticks).unwrap_or(504_911_232_000_000_000)), 2)),
        "GetCurrentDirectory" => text(std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()),
        _ => None,
    }
}

fn path(name: &str, args: &[Value]) -> Option<Ret> {
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    match name {
        "Combine" if args.len() == 1 && args[0].is_managed() || args.len() == 1 && !args[0].is_str() => {
            let mut p = std::path::PathBuf::new();
            #[cfg(not(windows))]
            let mut win_sep = false;
            for x in args[0].items() {
                let raw = x.to_display_string();
                #[cfg(not(windows))]
                if raw.starts_with('\\') || (raw.contains('\\') && !raw.contains('/')) { win_sep = true; }
                let t = norm_path(&raw);
                if !t.is_empty() { p.push(t); }
            }
            let out = p.to_string_lossy().into_owned();
            #[cfg(not(windows))]
            let out = if win_sep { out.replace('/', "\\") } else { out };
            text(out)
        }
        "HasExtension" => yes(Path::new(&norm_path(&s(0))).extension().is_some()),
        "GetRandomFileName" => { let n: String = (0..11).map(|_| char::from(b"abcdefghijklmnopqrstuvwxyz012345"[(rand::random::<u8>() % 32) as usize])).collect(); text(format!("{}.{}", &n[..8], &n[8..])) }
        "ChangeExtension" => {
            if args[0].is_null() { return some(Value::Null); }
            let p = s(0);
            let cut = p.rfind('.').filter(|i| !p[*i..].contains(['\\', '/'])).unwrap_or(p.len());
            let e = s(1);
            text(if args[1].is_null() { p[..cut].to_string() } else { format!("{}.{}", &p[..cut], e.trim_start_matches('.')) })
        }
        _ => None,
    }
}

fn file_info(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let (p, dir) = match args.first()? { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::FileInfo { path, is_dir } => (host_path(path), *is_dir), _ => return None }, _ => return None };
    let info = |p: String, d: bool| Value::obj(ObjData::FileInfo { path: p, is_dir: d });
    let path = Value::str(p.clone());
    match name {
        "Create" if dir => { io!(fs::create_dir_all(&p), &p); VOID }
        "Delete" if dir => directory("Delete", &[path, args.get(1).cloned().unwrap_or(Value::Bool(false))]),
        "Delete" => { let _ = fs::remove_file(&p); VOID }
        "get_Parent" | "get_Directory" => directory("GetParent", &[path]),
        "get_DirectoryName" => text(Path::new(&p).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()),
        "get_Extension" => text(Path::new(&p).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()),
        "get_LastWriteTimeUtc" => directory("GetLastWriteTimeUtc", &[path]),
        "get_LastWriteTime" => file(vm, "GetLastWriteTime", &[path]),
        "get_CreationTime" | "get_CreationTimeUtc" => file(vm, "GetCreationTime", &[path]),
        "OpenRead" | "OpenText" | "Create" => file(vm, name, &[path]),
        "CopyTo" => { let mut a = vec![path]; a.extend(args[1..].iter().cloned()); match file(vm, "Copy", &a) { Some(Ok(_)) => some(info(args[1].to_display_string(), false)), r => r } }
        "GetFiles" | "GetDirectories" | "EnumerateFiles" | "EnumerateDirectories" => {
            let mut a = vec![path];
            a.extend(args[1..].iter().cloned());
            let found = match directory(name, &a) { Some(Ok(Some(v))) => v, r => return r };
            let d = name.ends_with("Directories");
            some(Value::array(if d { "System.IO.DirectoryInfo" } else { "System.IO.FileInfo" }, found.items().iter().map(|x| info(x.to_display_string(), d)).collect()))
        }
        "ToString" => text(p),
        _ => None,
    }
}

// ---- Streams and writers ----

fn stream(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    if class == "System.IO.FileStream" && name == ".ctor" {
        // (path, mode, rights, share, size, options) names the access with FileSystemRights.
        let access = args.get(3).map(|v| v.as_i32()).map(|a| if args.len() == 7 && a & 6 != 0 { a | 2 } else { a });
        return open_file(&args[1].to_display_string(), args.get(2).map(|v| v.as_i32()).unwrap_or(3), access);
    }
    let this = args.first()?;
    if name == ".ctor" {
        // A class of the application that derives from a stream keeps the buffer in its own fields.
        let data = args.get(1).filter(|v| !matches!(v, Value::I4(_))).map(bytes_of).unwrap_or_default();
        if this.is_managed() {
            this.setf("$bytes", Value::native(Arc::new(Mutex::new(data))));
            this.setf("$pos", Value::I8(0));
            return VOID;
        }
        return some(Value::managed(class).with_raw("$bytes", Value::native(Arc::new(Mutex::new(data)))).with_raw("$pos", Value::I8(0)));
    }
    if this.f("$response").as_bool() {
        return match name {
            "Write" => { let b = bytes_of(&args[1]); let (o, n) = (args[2].as_i32() as usize, args[3].as_i32() as usize); vm.web.raw_output = true; ambient::with(|c| c.response.write_bytes(&b[o..o + n])); VOID }
            "Flush" | "Close" | "Dispose" => VOID,
            "get_CanWrite" => yes(true),
            "get_CanRead" | "get_CanSeek" => yes(false),
            _ => None,
        };
    }
    let buf = this.f("$bytes").as_native::<Buf>()?;
    match name {
        "Flush" | "Close" | "Dispose" | "FlushAsync" => {
            if name != "Flush" { tri!(crate::crypto::flush(vm, this)); }
            if this.f("$write").as_bool() {
                let p = host_path(&this.f("$path").to_display_string());
                // The lock of this stream keeps every other handle out, so only its own handle can write.
                let locked = this.f("$lock").as_native::<fs::File>();
                if this.f("$append").is_null() {
                    let data = buf.lock().unwrap().clone();
                    io!(match &locked { Some(f) => rewrite(f, &data), None => fs::write(&p, data) }, &p);
                } else {
                    // A file that is only appended to can have other writers, and it can be long.
                    let from = this.f("$append").as_i64() as usize;
                    let data = { let b = buf.lock().unwrap(); b[from.min(b.len())..].to_vec() };
                    if !data.is_empty() {
                        this.setf("$append", Value::I8((from + data.len()) as i64));
                        io!(match &locked {
                            Some(f) => { let mut f: &fs::File = f; std::io::Seek::seek(&mut f, std::io::SeekFrom::End(0)).and_then(|_| std::io::Write::write_all(&mut f, &data)) }
                            None => fs::OpenOptions::new().append(true).create(true).open(&p).and_then(|mut f| std::io::Write::write_all(&mut f, &data)),
                        }, &p);
                    }
                }
                if name != "Flush" { this.setf("$write", Value::Bool(false)); }
            }
            VOID
        }
        "WriteByte" => { let one = Value::array("System.Byte", vec![args[1].clone()]); Some(vm.external("System.IO.Stream", "Write", vec![this.clone(), one, Value::I4(0), Value::I4(1)], None)) }
        "SetLength" => { buf.lock().unwrap().resize(args[1].as_i64().max(0) as usize, 0); VOID }
        "GetBuffer" => some(byte_array(&buf.lock().unwrap())),
        "CopyTo" | "WriteTo" => {
            let from = if name == "WriteTo" { 0 } else { this.f("$pos").as_i64().max(0) as usize };
            let data = { let b = buf.lock().unwrap(); b[from.min(b.len())..].to_vec() };
            let n = data.len() as i32;
            if name == "CopyTo" { this.setf("$pos", Value::I8((from + data.len()) as i64)); }
            Some(vm.call_method(&args[1], "Write", vec![byte_array(&data), Value::I4(0), Value::I4(n)]).map(|_| None))
        }
        _ => None,
    }
}

/// Replaces the content of an open file.
fn rewrite(mut f: &fs::File, data: &[u8]) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    f.seek(SeekFrom::Start(0))?;
    f.write_all(data)?;
    f.set_len(data.len() as u64)
}

/// StreamWriter collects text and hands it to its stream or file on Flush and Close.
fn writer(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let this = args.first()?;
    if class == "System.IO.StreamWriter" && name == ".ctor" {
        let target = match args.get(1)? {
            Value::Str(p) => match open_file(p, if args.get(2).map(|v| matches!(v, Value::Bool(true))).unwrap_or(false) { 6 } else { 2 }, Some(2)) { Some(Ok(Some(v))) => v, r => return r },
            v => v.clone(),
        };
        return some(Value::managed("System.IO.StreamWriter").with_raw("$target", target).with_raw("$out", Value::obj(ObjData::StringBuilder(String::new()))));
    }
    if this.f("$response").as_bool() {
        let line = if name.starts_with("WriteLine") { "\r\n" } else { "" };
        return match name { "Write" | "WriteLine" | "WriteAsync" => { let t = if args.len() > 1 { tri!(vm.to_s(&args[1])) } else { String::new() }; ambient::with(|c| c.response.write(t + line)); VOID } "Flush" | "Close" | "Dispose" => VOID, _ => None };
    }
    let Value::Obj(out) = this.f("$out") else { return None };
    match name {
        "Write" | "WriteLine" => {
            let t = match args.len() {
                1 => String::new(),
                2 if is_obj(args.get(1), |o| matches!(o, ObjData::Array { .. })) => args[1].items().iter().map(|c| c.to_display_string()).collect(),
                2 => tri!(vm.to_s(&args[1])),
                4 if !args[1].is_str() => args[1].items().iter().skip(args[2].as_i32() as usize).take(args[3].as_i32() as usize).map(|c| c.to_display_string()).collect(),
                _ => { let rest = if args.len() == 3 && is_obj(args.get(2), |o| matches!(o, ObjData::Array { .. })) { args[2].items() } else { args[2..].to_vec() }; tri!(vm.string_format(&args[1].to_display_string(), &rest)) }
            };
            if let ObjData::StringBuilder(b) = &mut *out.lock().unwrap() { b.push_str(&t); if name == "WriteLine" { b.push_str("\r\n"); } }
            VOID
        }
        "Flush" | "Close" | "Dispose" => {
            let t = if let ObjData::StringBuilder(b) = &mut *out.lock().unwrap() { std::mem::take(b) } else { String::new() };
            let target = this.f("$target");
            if !t.is_empty() {
                let n = t.len() as i32;
                tri!(vm.call_method(&target, "Write", vec![byte_array(t.as_bytes()), Value::I4(0), Value::I4(n)]));
            }
            tri!(vm.call_method(&target, if name == "Flush" { "Flush" } else { "Close" }, vec![]));
            VOID
        }
        "get_BaseStream" => some(this.f("$target")),
        "get_Encoding" => some(Value::obj(ObjData::Encoding("utf-8".into()))),
        "set_AutoFlush" | "set_NewLine" => VOID,
        _ => None,
    }
}

// ---- IP addresses: the text form is kept ----

pub fn ip_value(text: &str) -> Value { Value::managed("System.Net.IPAddress").with("Text", Value::str(text)) }

fn ip_address(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    use std::net::IpAddr;
    let parse = |t: &str| t.trim().trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().ok();
    let ip = |v: &Value| parse(&v.gs("Text"));
    match name {
        ".ctor" => { let b = bytes_of(&args[1]); let a = if let Ok(b) = <[u8; 4]>::try_from(b.as_slice()) { IpAddr::from(b) } else { IpAddr::from(<[u8; 16]>::try_from(b.as_slice()).ok()?) }; some(ip_value(&a.to_string())) }
        "Parse" => match parse(&args[0].to_display_string()) { Some(a) => some(ip_value(&a.to_string())), None => fail("System.FormatException", "An invalid IP address was specified.") },
        "TryParse" => {
            let a = parse(&args[0].to_display_string());
            if let Err(e) = vm.write_ref(&args[1], a.map(|a| ip_value(&a.to_string())).unwrap_or(Value::Null)) { return Some(Err(e)); }
            yes(a.is_some())
        }
        "IsLoopback" => yes(ip(&args[0])?.is_loopback()),
        "ToString" => some(args[0].get("Text")),
        "GetAddressBytes" => some(byte_array(&match ip(&args[0])? { IpAddr::V4(a) => a.octets().to_vec(), IpAddr::V6(a) => a.octets().to_vec() })),
        // AddressFamily: InterNetwork, InterNetworkV6
        "get_AddressFamily" => some(Value::Enum("System.Net.Sockets.AddressFamily".into(), if ip(&args[0])?.is_ipv4() { 2 } else { 23 })),
        "get_IsIPv6LinkLocal" => yes(matches!(ip(&args[0])?, IpAddr::V6(a) if a.segments()[0] & 0xFFC0 == 0xFE80)),
        "get_IsIPv6SiteLocal" => yes(matches!(ip(&args[0])?, IpAddr::V6(a) if a.segments()[0] & 0xFFC0 == 0xFEC0)),
        "Equals" => yes(args[1].ftype() == "System.Net.IPAddress" && ip(&args[0]) == ip(&args[1])),
        "GetHashCode" => int(args[0].gs("Text").bytes().fold(5381i32, |h, b| h.wrapping_mul(33) ^ b as i32)),
        _ => None,
    }
}

// ---- International host names ----

/// RFC 3492: encodes one label without its prefix, or None when it is too long to count.
fn punycode(label: &str) -> Option<String> {
    let input: Vec<u32> = label.chars().map(|c| c as u32).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let basic = out.len() as u32;
    if basic > 0 { out.push('-'); }
    let digit = |d: u32| if d < 26 { (b'a' + d as u8) as char } else { (b'0' + (d - 26) as u8) as char };
    let (mut n, mut delta, mut bias, mut done) = (128u32, 0u32, 72u32, basic);
    while (done as usize) < input.len() {
        let m = *input.iter().filter(|c| **c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(done + 1)?)?;
        n = m;
        for &c in &input {
            if c < n { delta += 1; }
            if c == n {
                let (mut q, mut k) = (delta, 36);
                loop {
                    let t = if k <= bias { 1 } else if k >= bias + 26 { 26 } else { k - bias };
                    if q < t { break; }
                    out.push(digit(t + (q - t) % (36 - t)));
                    q = (q - t) / (36 - t);
                    k += 36;
                }
                out.push(digit(q));
                let mut d = if done == basic { delta / 700 } else { delta / 2 };
                d += d / (done + 1);
                let mut k = 0;
                while d > 455 { d /= 35; k += 36; }
                bias = k + 36 * d / (d + 38);
                delta = 0;
                done += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Some(out)
}

fn idn(class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    match name {
        ".ctor" => some(Value::managed(class)),
        "set_AllowUnassigned" | "set_UseStd3AsciiRules" => { args[0].set(&name[4..], args[1].clone()); VOID }
        "GetAscii" if args.len() == 2 => {
            let mut out = Vec::new();
            for l in args[1].to_display_string().split(['.', '\u{3002}']) {
                let l = if l.is_ascii() { l.to_string() } else { format!("xn--{}", punycode(&l.to_lowercase())?) };
                if l.len() > 63 { return Some(throw("System.ArgumentException", "IDN labels must be between 1 and 63 characters long.\r\nParameter name: unicode")); }
                out.push(l);
            }
            text(out.join("."))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rewrite_replaces_longer_content() {
        let p = std::env::temp_dir().join(format!("rust-aspnet-rewrite-{}", std::process::id()));
        std::fs::write(&p, b"something longer").unwrap();
        let f = std::fs::OpenOptions::new().read(true).write(true).open(&p).unwrap();
        super::rewrite(&f, b"short").unwrap();
        drop(f);
        assert_eq!(std::fs::read(&p).unwrap(), b"short");
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn host_names() {
        for (a, b) in [("b\u{fc}cher", "bcher-kva"), ("m\u{fc}nchen", "mnchen-3ya"), ("\u{4f8b}\u{3048}", "r8jz45g")] { assert_eq!(super::punycode(a).unwrap(), b); }
    }
}

// ---- Virtual paths: always the files of the site ----

fn virtual_path(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    use crate::webforms::services::map;
    let arg = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
    match (class.rsplit('.').next()?, name) {
        ("VirtualPathProvider", ".ctor") => if args[0].is_managed() { VOID } else { some(Value::managed(class)) },
        ("VirtualPathProvider", "FileExists") => yes(map(vm, &arg).is_file()),
        ("VirtualPathProvider", "DirectoryExists") => yes(map(vm, &arg).is_dir()),
        ("VirtualPathProvider", "GetFile") => some(Value::managed("System.Web.Hosting.VirtualFile").with("VirtualPath", args[1].clone())),
        ("VirtualPathProvider", "GetCacheKey") => some(Value::Null),
        ("VirtualPathProvider", "GetFileHash") => text(fs::metadata(map(vm, &arg)).and_then(|m| m.modified()).map(|t| system_time_to_ticks(t).to_string()).unwrap_or_default()),
        ("VirtualFile" | "VirtualFileBase", "Open") => { let p = map(vm, &args[0].gs("VirtualPath")).to_string_lossy().into_owned(); open_file(&p, 3, Some(1)) }
        ("VirtualFile" | "VirtualFileBase", "get_VirtualPath") => some(args[0].get("VirtualPath")),
        ("VirtualFile" | "VirtualFileBase", "get_Name") => text(args[0].gs("VirtualPath").rsplit('/').next().unwrap_or("")),
        ("IWebObjectFactory", "CreateInstance") => { let p = args[0].f("$path").to_display_string(); let ty = tri!(crate::webforms::razor::compiled_type(vm, &p)); Some(vm.activate(&ty.to_display_string()).map(Some)) }
        _ => None,
    }
}

// ---- Response ----

fn response(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    match name {
        "get_ContentType" => text(ambient::with(|c| c.response.content_type.split(';').next().unwrap_or("").to_string())),
        "get_Charset" => text("utf-8"),
        "get_ContentEncoding" => some(Value::obj(ObjData::Encoding("utf-8".into()))),
        "get_StatusCode" => int(ambient::with(|c| c.response.status_code as i32)),
        "get_Status" => text(ambient::with(|c| c.response.status_code.to_string())),
        "get_Cookies" => some(Value::obj(ObjData::HttpCookieCollectionMarker { is_response: true })),
        "get_Headers" => some(Value::obj(ObjData::NameValueMarker(crate::value::NameValueKind::Headers))),
        "get_OutputStream" => some(Value::managed("System.IO.Stream").with_raw("$response", Value::Bool(true))),
        "get_Output" => some(Value::managed("System.IO.TextWriter").with_raw("$response", Value::Bool(true))),
        "AppendCookie" | "SetCookie" => Some(vm.external("System.Web.HttpCookieCollection", "Add", vec![Value::obj(ObjData::HttpCookieCollectionMarker { is_response: true }), args[1].clone()], None)),
        "TransmitFile" | "WriteFile" => {
            let raw = s(1);
            let hp = host_path(&raw);
            let path = if Path::new(&hp).is_file() {
                std::path::PathBuf::from(hp)
            } else if raw.starts_with(['~', '/']) {
                crate::webforms::services::map(vm, &raw)
            } else {
                std::path::PathBuf::from(hp)
            };
            vm.web.raw_output = true;
            if ambient::with(|c| c.response.transmit_file(&path)).is_err() { return Some(crate::vm::throw("System.IO.FileNotFoundException", format!("Could not find file '{}'.", path.display()))); }
            VOID
        }
        "set_RedirectLocation" => { ambient::with(|c| c.response.set_header("Location", s(1))); VOID }
        // IIS error pages do not exist here, so there is nothing to skip.
        "set_TrySkipIisCustomErrors" | "set_SuppressContent" => { if name == "set_SuppressContent" && args[1].as_bool() && !vm.web.flushed { ambient::with(|c| c.response.clear()); } VOID }
        // What was flushed has been sent in ASP.NET, so SuppressContent cannot take it back.
        "Flush" => { vm.web.flushed = true; None }
        _ => None,
    }
}

/// Response.Headers. Request.Headers and the other collections of the request are ordinary collections.
fn response_headers(name: &str, args: &[Value]) -> Option<Ret> {
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let key = s(1);
    match name {
        "get_Item" | "Get" => some(ambient::with(|c| c.response.headers().get(&key).map(Value::str)).unwrap_or(Value::Null)),
        "GetValues" => some(ambient::with(|c| { let l: Vec<Value> = c.response.headers().get_all(&key).map(Value::str).collect(); if l.is_empty() { Value::Null } else { Value::array("System.String", l) } })),
        "set_Item" | "Set" => { ambient::with(|c| c.response.set_header(&key, s(2))); VOID }
        "Add" => { ambient::with(|c| c.response.append_header(&key, s(2))); VOID }
        "Remove" => { ambient::with(|c| c.response.remove_header(&key)); VOID }
        "Clear" => { ambient::with(|c| c.response.clear_headers()); VOID }
        "get_Count" => int(ambient::with(|c| c.response.headers().len() as i32)),
        "HasKeys" => yes(ambient::with(|c| !c.response.headers().is_empty())),
        "get_AllKeys" | "get_Keys" => some(Value::array("System.String", ambient::with(|c| c.response.headers().iter().map(|(k, _)| Value::str(k)).collect()))),
        _ => None,
    }
}

/// Response cookies stay objects until the request ends, because code changes them after adding them.
fn cookies(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    if !is_obj(args.first(), |o| matches!(o, ObjData::HttpCookieCollectionMarker { is_response: true })) {
        return match name {
            "Get" => Some(vm.external("System.Web.HttpCookieCollection", "get_Item", args.to_vec(), None)),
            "get_AllKeys" => some(Value::array("System.String", ambient::with(|c| c.request.cookies().iter().map(|(k, _)| Value::str(k)).collect()))),
            _ => None,
        };
    }
    let key = Value::str("$cookies");
    let jar = match vm.web.request_items.map(|m| m.get(&key)).flatten() { Some(j) => j, None => { let j = Value::new_map(true); vm.web.request_items.map(|m| m.set(key, j.clone())); j } };
    let id = |vm: &mut Vm, c: &Value| vm.external("System.Web.HttpCookie", "get_Name", vec![c.clone()], None).map(|v| v.unwrap_or(Value::Null));
    match name {
        "Add" | "Set" => { let k = tri!(id(vm, &args[1])); jar.map(|m| m.set(k, args[1].clone())); VOID }
        "Get" | "get_Item" => some(match &args[1] {
            Value::I4(i) => jar.map(|m| m.pairs().get(*i as usize).map(|p| p.1.clone())).flatten().unwrap_or(Value::Null),
            // Reading a response cookie that is not there creates it.
            k => match jar.map(|m| m.get(k)).flatten() { Some(c) => c, None => { let c = tri!(vm.external("System.Web.HttpCookie", ".ctor", vec![Value::Null, k.clone()], None)).unwrap_or(Value::Null); jar.map(|m| m.set(k.clone(), c.clone())); c } },
        }),
        "Remove" => { jar.map(|m| m.remove(&args[1])); VOID }
        "Clear" => { jar.map(|m| m.clear()); VOID }
        "get_Count" => int(jar.map(|m| m.len()).unwrap_or(0) as i32),
        "get_AllKeys" => some(Value::array("System.String", jar.map(|m| m.pairs().into_iter().map(|p| p.0).collect()).unwrap_or_default())),
        _ => None,
    }
}

/// Adds a cookie of the framework itself (ticket, session) to Response.Cookies, where the application can read and change it.
/// `same_site` counts as in System.Web: -1 unspecified, 0 None, 1 Lax, 2 Strict.
pub fn set_cookie(vm: &mut Vm, name: String, value: String, same_site: i32, expires_ticks: Option<i64>) {
    let c = Value::cookie(name, value, true, false, same_site, expires_ticks);
    let _ = cookies(vm, "Set", &[Value::obj(ObjData::HttpCookieCollectionMarker { is_response: true }), c]);
}

/// Sends the collected cookies. Called once, when the request ends.
pub fn send_cookies(vm: &mut Vm) {
    for (_, c) in vm.web.request_items.map(|m| m.get(&Value::str("$cookies"))).flatten().and_then(|j| j.map(|m| m.pairs())).unwrap_or_default() {
        let _ = crate::shims::dispatch_external(vm, "System.Web.HttpCookieCollection", "Add", vec![Value::Null, c]);
    }
}

fn cookie(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let value = |vm: &mut Vm| vm.external("System.Web.HttpCookie", "get_Value", vec![args[0].clone()], None).map(|v| v.unwrap_or(Value::Null).to_display_string());
    match name {
        "get_Domain" => some(Value::Null),
        // Without a domain the browser keeps the cookie for this host, which is what an empty setting asks for.
        "set_Domain" if args[1].is_null() || args[1].to_display_string().is_empty() => VOID,
        "get_HasKeys" => { let v = tri!(value(vm)); yes(v.contains('=')) }
        "get_Values" => { let v = tri!(value(vm)); some(crate::obj::name_values(v.split('&').filter(|p| !p.is_empty()).map(|p| { let (k, v) = p.split_once('=').unwrap_or(("", p)); (k.to_string(), v.to_string()) }))) }
        "get_Path" => match args.first()? { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::HttpCookie { path, .. } => text(path.as_str()), _ => None }, _ => None },
        "get_Expires" => match args.first()? { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::HttpCookie { expires_ticks, .. } => some(match expires_ticks { Some(t) => Value::date_k(crate::datetime::to_local(**t), 2), None => Value::date(0) }), _ => None }, _ => None },
        _ => None,
    }
}

/// Json.NET settings and resolvers keep their properties. The serializer shims use their own rules.
fn json_settings(class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    let short = class.strip_prefix("Newtonsoft.Json.")?;
    if !matches!(short, "JsonSerializerSettings" | "JsonSerializer" | "Serialization.DefaultContractResolver" | "Serialization.CamelCasePropertyNamesContractResolver" | "JsonConverter" | "Converters.StringEnumConverter") { return None; }
    match name {
        ".ctor" => if args[0].is_managed() { VOID } else { some(Value::managed(class).with("Converters", Value::list(Vec::new()))) },
        n if n.starts_with("set_") => { args[0].set(&n[4..], args[1].clone()); VOID }
        n if n.starts_with("get_") => some(args[0].get(&n[4..])),
        _ => None,
    }
}


