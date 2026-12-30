//! Custom attributes: reads the attribute blobs of the metadata (ECMA-335 II.23.3) and creates the attribute objects.
use crate::bcl::Ret;
use crate::metadata::{read_compressed_uint, strip_args};
use crate::value::Value;
use crate::vm::Vm;

struct Blob<'a> { b: &'a [u8], p: usize }

impl Blob<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> { let r = self.b.get(self.p..self.p + n)?; self.p += n; Some(r) }
    fn int(&mut self, n: usize) -> Option<i64> { let r = self.take(n)?; let mut v = [0u8; 8]; v[..n].copy_from_slice(r); let sh = 64 - n * 8; Some(i64::from_le_bytes(v) << sh >> sh) }
    /// None: malformed. Some(None): null.
    fn text(&mut self) -> Option<Option<String>> {
        if *self.b.get(self.p)? == 0xFF { self.p += 1; return Some(None); }
        let n = read_compressed_uint(self.b, &mut self.p);
        Some(Some(String::from_utf8_lossy(self.take(n)?).into_owned()))
    }

    fn value(&mut self, vm: &Vm, ty: &str) -> Option<Value> {
        if let Some(el) = ty.strip_suffix("[]") {
            let n = self.int(4)?;
            if n < 0 { return Some(Value::Null); }
            return (0..n).map(|_| self.value(vm, el)).collect::<Option<Vec<_>>>().map(|l| Value::array(el, l));
        }
        Some(match ty {
            "System.String" => self.text()?.map(Value::str).unwrap_or(Value::Null),
            "System.Type" => self.text()?.map(|t| Value::str(t.split(',').next().unwrap_or("").trim())).unwrap_or(Value::Null),
            "System.Boolean" => Value::Bool(self.int(1)? != 0),
            "System.Char" => Value::Char(self.int(2)? as u16),
            "System.Byte" | "System.SByte" => Value::I4(self.int(1)? as i32),
            "System.Int16" | "System.UInt16" => Value::I4(self.int(2)? as i32),
            "System.Int32" | "System.UInt32" => Value::I4(self.int(4)? as i32),
            "System.Int64" | "System.UInt64" => Value::I8(self.int(8)?),
            "System.Single" => Value::R8(f32::from_le_bytes(self.take(4)?.try_into().ok()?) as f64),
            "System.Double" => Value::R8(f64::from_le_bytes(self.take(8)?.try_into().ok()?)),
            "System.Object" => { let t = self.kind()?; self.value(vm, &t)? }
            // Any other type here is an enum, stored as Int32.
            e => Value::Enum(e.into(), self.int(4)?),
        })
    }

    /// The type tag of a named argument or a boxed value.
    fn kind(&mut self) -> Option<String> {
        Some(match self.int(1)? as u8 {
            0x02 => "System.Boolean".into(), 0x03 => "System.Char".into(), 0x04 => "System.SByte".into(), 0x05 => "System.Byte".into(), 0x06 => "System.Int16".into(), 0x07 => "System.UInt16".into(),
            0x08 => "System.Int32".into(), 0x09 => "System.UInt32".into(), 0x0A => "System.Int64".into(), 0x0B => "System.UInt64".into(), 0x0C => "System.Single".into(), 0x0D => "System.Double".into(),
            0x0E => "System.String".into(), 0x50 => "System.Type".into(), 0x51 => "System.Object".into(),
            0x1D => format!("{}[]", self.kind()?),
            0x55 => self.text()??.split(',').next().unwrap_or("").trim().to_string(),
            _ => return None,
        })
    }
}

/// The property that the first constructor argument of a framework attribute sets.
fn first_property(ty: &str) -> &'static str {
    match ty.rsplit('.').next().unwrap_or("") {
        "DescriptionAttribute" => "Description", "DisplayNameAttribute" => "DisplayName", "CategoryAttribute" => "Category", "DefaultValueAttribute" => "Value", "ObsoleteAttribute" => "Message", "DefaultPropertyAttribute" => "Name",
        "XmlElementAttribute" | "XmlRootAttribute" | "XmlArrayItemAttribute" | "XmlArrayAttribute" => "ElementName", "XmlAttributeAttribute" => "AttributeName", "XmlEnumAttribute" => "Name", "XmlTypeAttribute" => "TypeName",
        "JsonPropertyAttribute" => "PropertyName", "ConfigurationPropertyAttribute" => "Name", "TypeConverterAttribute" => "ConverterTypeName", "BrowsableAttribute" => "Browsable", "EditorBrowsableAttribute" => "State", "AttributeUsageAttribute" => "ValidOn", "GuidAttribute" => "Value",
        "AssemblyTitleAttribute" => "Title", "AssemblyDescriptionAttribute" => "Description", "AssemblyCompanyAttribute" => "Company", "AssemblyProductAttribute" => "Product", "AssemblyCopyrightAttribute" => "Copyright", "AssemblyFileVersionAttribute" => "Version", "AssemblyInformationalVersionAttribute" => "InformationalVersion",
        _ => "",
    }
}

fn create(vm: &mut Vm, ty: &str, params: &[crate::text::Name], blob: &[u8]) -> Result<Option<Value>, String> {
    let mut b = Blob { b: blob, p: 2 };
    let mut args = Vec::new();
    for p in params { match b.value(vm, p) { Some(v) => args.push(v), None => return Ok(None) } }
    let user = vm.is_user_type(ty);
    let o = if user {
        let found = vm.resolve_virtual(ty, ".ctor", params.len(), Some(params));
        let o = vm.new_object_raw(ty);
        if let Some((asm, m)) = found { let mut all = vec![o.clone()]; all.extend(args); vm.exec_method_def(asm, m, all)?; }
        o
    } else {
        let o = Value::managed(ty);
        if ty == "System.Runtime.Serialization.DataMemberAttribute" { o.set("EmitDefaultValue", Value::Bool(true)); o.set("Order", Value::I4(-1)); }
        if let (Some(v), p) = (args.into_iter().next(), first_property(ty)) { if !p.is_empty() { o.set(p, v); } }
        o
    };
    for _ in 0..b.int(2).unwrap_or(0) {
        let (Some(kind), Some(t)) = (b.int(1), b.kind()) else { break };
        let Some(Some(name)) = b.text() else { break };
        let Some(v) = b.value(vm, &t) else { break };
        if !user { o.set(&name, v); } else if kind as u8 == 0x53 { o.setf(&name, v); } else { vm.set_member(&o, &name, v)?; }
    }
    Ok(Some(o))
}

/// Where a member lives: assembly number and coded parent token. A type also yields its base classes.
fn owners(vm: &mut Vm, m: &Value, inherit: bool) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    if let Value::Str(t) = m {
        let mut cur = strip_args(t).to_string();
        while let Some(&a) = vm.type_to_asm.get(&cur) {
            out.push((a, ((vm.assemblies[a].type_by_name[&cur] as u32 + 1) << 5) | 3));
            if !inherit { break; }
            cur = vm.base_of(&cur).unwrap_or_default().to_string();
        }
        return out;
    }
    let ty = m.ftype();
    if ty == "System.Reflection.Assembly" { let a = m.gi("$asmId"); if a >= 0 { out.push((a as usize, (1 << 5) | 14)); } return out; }
    if ty == "System.Reflection.ParameterInfo" { let r = m.f("$$row").as_i32(); if r > 0 { out.push((m.f("$$asmId").as_i32() as usize, ((r as u32) << 5) | 4)); } return out; }
    if ty == "System.Reflection.PropertyInfo" || ty == "System.Reflection.FieldInfo" {
        let (owner, name) = (strip_args(&m.gs("DeclaringType")).to_string(), m.gs("Name"));
        if let Some(&a) = vm.type_to_asm.get(&owner) {
            let asm = &vm.assemblies[a];
            if ty.ends_with("PropertyInfo") { if let Some(i) = asm.properties.iter().position(|p| p.0 == owner && p.1 == name) { out.push((a, ((i as u32 + 1) << 5) | 9)); } }
            else { let td = &asm.type_defs[asm.type_by_name[&owner]]; if let Some(f) = (td.field_list..td.field_end).find(|f| asm.field_defs[f - 1].name == name) { out.push((a, ((f as u32) << 5) | 1)); } }
        }
        return out;
    }
    let tok = m.gi("$tok") as u32;
    if tok >> 24 == 6 { out.push((m.gi("$asmId").max(0) as usize, (tok & 0xFF_FFFF) << 5)); }
    out
}

pub fn find(vm: &mut Vm, member: &Value, wanted: &str, inherit: bool, create_them: bool) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for (a, parent) in owners(vm, member, inherit) {
        let asm = vm.assemblies[a].clone();
        for (_, ty, blob, params) in asm.attrs_of.get(&parent).into_iter().flatten().map(|i| &asm.custom_attrs[*i]) {
            if !wanted.is_empty() && !vm.is_type(ty, wanted) { continue; }
            if !create_them { return Ok(vec![Value::Null]); }
            // The nearest class wins when a base class has the same attribute.
            if out.iter().any(|o| vm.type_name(o) == *ty) && matches!(member, Value::Str(_)) && parent != owners(vm, member, false).first().map(|o| o.1).unwrap_or(0) { continue; }
            if let Some(v) = create(vm, ty, params, blob)? { out.push(v); }
        }
    }
    Ok(out)
}

/// MemberInfo.CustomAttributes: the attributes without creating them.
pub fn data(vm: &mut Vm, member: &Value) -> Value {
    let mut out = Vec::new();
    for (a, parent) in owners(vm, member, false) {
        let asm = vm.assemblies[a].clone();
        for (_, ty, blob, params) in asm.attrs_of.get(&parent).into_iter().flatten().map(|i| &asm.custom_attrs[*i]) {
            let mut b = Blob { b: blob, p: 2 };
            let mut given = Vec::new();
            for p in params { let Some(v) = b.value(vm, p) else { break }; given.push(Value::managed("System.Reflection.CustomAttributeTypedArgument").with("ArgumentType", Value::str(p.as_str())).with("Value", v)); }
            out.push(Value::managed("System.Reflection.CustomAttributeData").with("AttributeType", Value::str(ty.as_str())).with("ConstructorArguments", Value::list(given)).with("NamedArguments", Value::list(vec![])));
        }
    }
    Value::list(out)
}

/// The reflection calls. `args` holds the member, then an optional attribute type and an optional `inherit`.
pub fn dispatch(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Ret> {
    let all = matches!(name, "GetCustomAttributes");
    if !all && !matches!(name, "GetCustomAttribute" | "IsDefined") { return None; }
    let wanted = args.get(1).filter(|v| v.is_str()).map(|v| v.to_display_string()).or_else(|| if args.len() < 3 { vm.web.type_args.first().filter(|t| t.ends_with("Attribute")).map(|t| t.to_string()) } else { None }).unwrap_or_default();
    let inherit = args[1..].iter().find_map(|v| if let Value::Bool(b) = v { Some(*b) } else { None }).unwrap_or(true);
    let found = match find(vm, &args[0], &wanted, inherit, name != "IsDefined") { Ok(f) => f, Err(e) => return Some(Err(e)) };
    Some(Ok(Some(match name {
        "IsDefined" => Value::Bool(!found.is_empty()),
        "GetCustomAttribute" => found.into_iter().next().unwrap_or(Value::Null),
        _ => Value::array(if wanted.is_empty() { "System.Object" } else { &wanted }, found),
    })))
}
