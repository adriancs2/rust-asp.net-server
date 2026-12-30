//! Microsoft.Extensions.DependencyInjection creates services through compiled expressions after the second use.
//! This is the same walk over the call sites in Rust. The rare branches still run the library's own IL.
use crate::name;
use crate::text::Targs;
use crate::value::Value;
use crate::vm::Vm;

const VISITOR: &str = "Microsoft.Extensions.DependencyInjection.ServiceLookup.CallSiteRuntimeResolver";

/// CallSiteVisitor.VisitCallSite(callSite, context)
pub fn visit(vm: &mut Vm, a: &[Value]) -> Result<Option<Value>, String> {
    site(vm, &a[0], &a[1], &a[2]).map(Some)
}

fn site(vm: &mut Vm, this: &Value, s: &Value, ctx: &Value) -> Result<Value, String> {
    match s.field(name!("<Cache>k__BackingField")).field(name!("<Location>k__BackingField")).as_i32() {
        0 => {
            let known = s.field(name!("<Value>k__BackingField"));
            if known.is_null() { vm.call_method(this, "VisitRootCache", vec![s.clone(), ctx.clone()]) } else { Ok(known) }
        }
        // In the root scope these services live as long as the provider, too.
        1 if ctx.field(name!("<Scope>k__BackingField")).field(name!("<IsRootScope>k__BackingField")).as_bool() && !s.field(name!("<Value>k__BackingField")).is_null() => Ok(s.field(name!("<Value>k__BackingField"))),
        1 => vm.call_method(this, "VisitScopeCache", vec![s.clone(), ctx.clone()]),
        2 => {
            let v = create(vm, this, s, ctx)?;
            let scope = ctx.field(name!("<Scope>k__BackingField"));
            let ty = vm.type_name(&v);
            if !v.is_managed() || v.same(&scope) || !(vm.is_type(&ty, "System.IDisposable") || vm.is_type(&ty, "System.IAsyncDisposable")) { return Ok(v); }
            vm.call_method(&scope, "CaptureDisposable", vec![v])
        }
        _ => create(vm, this, s, ctx),
    }
}

fn create(vm: &mut Vm, this: &Value, s: &Value, ctx: &Value) -> Result<Value, String> {
    match s.field(name!("<Kind>k__BackingField")).as_i32() {
        0 => {
            let factory = s.field(name!("<Factory>k__BackingField"));
            Ok(vm.invoke_delegate(&factory, vec![ctx.field(name!("<Scope>k__BackingField"))])?.unwrap_or(Value::Null))
        }
        1 => {
            let ctor = s.field(name!("<ConstructorInfo>k__BackingField"));
            let owner = ctor.f("$$owner").to_display_string();
            let targs = Targs::of(&crate::metadata::generic_args(&owner));
            let obj = vm.new_object_raw(crate::metadata::strip_args(&owner));
            obj.set_targs(targs);
            let mut args = vec![obj.clone()];
            for p in s.field(name!("<ParameterCallSites>k__BackingField")).items() { args.push(site(vm, this, &p, ctx)?); }
            let (asm, row) = (ctor.f("$$asmId").as_i32() as usize, (ctor.f("$$tok").as_i32() & 0x00FF_FFFF) as usize);
            vm.exec_method_def_generic(asm, row - 1, args, targs, Targs::default())?;
            Ok(obj)
        }
        2 => Ok(s.field(name!("<Value>k__BackingField"))),
        4 => Ok(ctx.field(name!("<Scope>k__BackingField"))),
        _ => vm.call_method(this, "VisitIEnumerable", vec![s.clone(), ctx.clone()]),
    }
}

/// QuickIO calls Win32 directly. Its File and Directory classes do what System.IO does, so they run on those shims.
fn quick_io(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Result<Option<Value>, String> {
    let mut args = Vec::new();
    for v in a { args.push(if v.is_managed() && v.ftype().starts_with("SchwabenCode.QuickIO.QuickIO") { vm.call_method(v, "get_FullName", vec![])? } else { v.clone() }); }
    let (name, keep) = match name {
        "EnumerateDirectoryPaths" => ("GetDirectories", 3),
        "EnumerateFilePaths" => ("GetFiles", 3),
        "Create" if class == "System.IO.Directory" => ("CreateDirectory", 1),
        "Exists" | "OpenRead" | "OpenText" | "GetAttributes" | "GetLastWriteTime" => (name, 1),
        "SetAttributes" => (name, 2),
        n => (n, 4),
    };
    args.truncate(keep);
    vm.external(if name == "GetAttributes" || name == "SetAttributes" { "System.IO.File" } else { class }, name, args, None)
}

macro_rules! quick {
    ($class:expr, $name:expr, $($n:literal),*) => { match $name {
        $($n => return Some(|vm, a| quick_io(vm, $class, $n, a)),
          concat!($n, "Async") => return Some(|vm, a| Ok(Some(crate::tasks::finished(quick_io(vm, $class, $n, a)?.unwrap_or(Value::Null))))),)*
        _ => return None,
    } };
}

type Native = fn(&mut Vm, &[Value]) -> Result<Option<Value>, String>;

/// Library methods that have a Rust version: those that emit IL at run time, and the hottest ones.
pub fn native(owner: &str, name: &str) -> Option<Native> {
    match (owner, name) {
        ("SchwabenCode.QuickIO.QuickIOFile", n) => quick!("System.IO.File", n, "Exists", "OpenRead", "OpenText", "Open", "Create", "Copy", "Move", "Delete", "GetAttributes", "SetAttributes", "GetLastWriteTime"),
        ("SchwabenCode.QuickIO.QuickIODirectory", n) => quick!("System.IO.Directory", n, "Exists", "Create", "Delete", "Move", "EnumerateFilePaths", "EnumerateDirectoryPaths", "SetAttributes"),
        ("DotNetNuke.Services.GeneratedImage.ImageQuantization.Quantizer", "Quantize") => Some(|vm, a| crate::drawing::quantize(vm, a)),
        ("PetaPoco.Core.PocoData", "GetFactory") => Some(|vm, a| crate::petapoco::factory(vm, a).map(Some)),
        ("Microsoft.Extensions.DependencyInjection.ServiceLookup.CallSiteVisitor`2", "VisitCallSite") => Some(|vm, a| {
            if vm.type_name(&a[0]) == VISITOR { return visit(vm, a); }
            let t = vm.find_method("Microsoft.Extensions.DependencyInjection.ServiceLookup.CallSiteVisitor`2", "VisitCallSite").unwrap();
            vm.exec_il(t, a.to_vec())
        }),
        ("System.Web.Http.Controllers.ReflectedHttpActionDescriptor+ActionExecutor", "GetExecutor") => Some(|_, a| {
            let m = a[0].clone();
            Ok(Some(crate::vm::host_delegate(2, move |vm, x| {
                let r = crate::reflect::call(vm, &m, &x[0], x[1].items())?;
                Ok(Some(if r.ftype() == "System.Threading.Tasks.Task`1" { r } else { crate::tasks::finished(r) }))
            })))
        }),
        // (this, presenter type, view type, view): the generated method only calls the constructor.
        ("WebFormsMvp.Binder.DefaultPresenterFactory", "Create") => Some(|vm, a| vm.new_object(&a[1].to_display_string(), vec![a[3].clone()]).map(Some)),
        ("System.Web.Http.Internal.TypeActivator", "Create") => Some(|vm, a| {
            let ty = match a.first() { Some(t) => t.to_display_string(), None => return vm.exec_il(vm.find_method("System.Web.Http.Internal.TypeActivator", "Create").unwrap(), a.to_vec()) };
            Ok(Some(crate::vm::host_delegate(0, move |vm, _| vm.activate(&ty).map(Some))))
        }),
        ("System.Web.Http.Internal.PropertyHelper" | "System.Web.WebPages.PropertyHelper" | "DotNetNuke.Web.Mvc.Common.PropertyHelper", "MakeFastPropertyGetter") => Some(|_, a| { let n = a[0].gs("Name"); Ok(Some(crate::vm::host_delegate(1, move |vm, x| vm.get_member(&x[0], &n).map(|v| Some(v.zero()))))) }),
        ("System.Web.Http.Internal.PropertyHelper" | "System.Web.WebPages.PropertyHelper" | "DotNetNuke.Web.Mvc.Common.PropertyHelper", "MakeFastPropertySetter") => Some(|_, a| { let n = a[0].gs("Name"); Ok(Some(crate::vm::host_delegate(2, move |vm, x| vm.set_member(&x[0], &n, x[1].clone()).map(|_| None)))) }),
        ("System.Web.Http.Metadata.Providers.AssociatedMetadataProvider`1", "CreateDynamicValueAccessor") => Some(|_, a| { let n = a[2].to_display_string(); Ok(Some(crate::vm::host_delegate(1, move |vm, x| vm.get_member(&x[0], &n).map(|v| Some(v.zero()))))) }),
        // Json.NET adds to a list that is already there, with the element type of that list. Lists and dictionaries do
        // not remember theirs here, so the declared type of the property says what the items are.
        ("Newtonsoft.Json.Serialization.JsonSerializerInternalReader", "CalculatePropertyDetails") => Some(|vm, a| {
            let t = vm.find_method("Newtonsoft.Json.Serialization.JsonSerializerInternalReader", "CalculatePropertyDetails").unwrap();
            let r = vm.exec_il(t, a.to_vec())?;
            let found = vm.read_maybe_ref(&a[9])?;
            if found.is_managed() && matches!(vm.call_method(&found, "get_UnderlyingType", vec![])?.to_display_string().as_str(), "System.Collections.Generic.List`1<System.Object>" | "System.Collections.Generic.Dictionary`2<System.Object,System.Object>") {
                let declared = vm.call_method(&a[1], "get_PropertyContract", vec![])?;
                if !declared.is_null() { vm.write_ref(&a[9], declared)?; }
            }
            Ok(r)
        }),
        // (writer, text, delimiter, with delimiters, flags, escape handling, ...): text goes through it character by character.
        ("Newtonsoft.Json.Utilities.JavaScriptUtils", "WriteEscapedJavaScriptString") => Some(|vm, a| {
            let (quote, how) = (a[2].as_i32() as u8 as char, a[5].as_i32());
            let text = if a[1].is_null() { String::new() } else { a[1].to_display_string() };
            let mut o = String::with_capacity(text.len() + text.len() / 8 + 2);
            if a[3].as_bool() { o.push(quote); }
            for c in text.chars() {
                match c {
                    '\t' => o.push_str("\\t"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\u{c}' => o.push_str("\\f"), '\u{8}' => o.push_str("\\b"), '\\' => o.push_str("\\\\"),
                    c if c == quote && how != 2 => { o.push('\\'); o.push(c); }
                    c if (c as u32) < 32 || matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}') || how == 2 && matches!(c, '<' | '>' | '&' | '\'' | '"') || how == 1 && !c.is_ascii() => { let mut b = [0u16; 2]; for u in c.encode_utf16(&mut b) { o.push_str(&format!("\\u{:04x}", u)); } }
                    c => o.push(c),
                }
            }
            if a[3].as_bool() { o.push(quote); }
            vm.call_method(&a[0], "Write", vec![Value::str(o)])?;
            Ok(None)
        }),
        // Json.NET would emit IL for speed; without it, it uses plain reflection.
        ("Newtonsoft.Json.Serialization.JsonTypeReflector", "get_DynamicCodeGeneration" | "get_FullyTrusted") => Some(|_, _| Ok(Some(Value::Bool(false)))),
        _ => None,
    }
}
