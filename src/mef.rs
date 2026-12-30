//! System.ComponentModel.Composition (MEF), attributed model only: `[ImportMany]` fields receive the types that
//! carry a matching `[Export(typeof(T))]`. Catalogs are ignored, because every DLL in `bin/` is searched.
use crate::bcl::Ret;
use crate::metadata::{generic_args, read_compressed_uint, strip_args};
use crate::value::Value;
use crate::vm::{subst_params, Vm};

const NS: &str = "System.ComponentModel.Composition.";

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    match (class.strip_prefix(NS)?, name) {
        ("AttributedModelServices", "ComposeParts") => {
            for part in args.get(1).map(|p| p.items()).unwrap_or_default() {
                if let Err(e) = compose(vm, &part) {
                    return Some(Err(e));
                }
            }
            Some(Ok(None))
        }
        (c, ".ctor") if c.starts_with("Hosting.") || c.starts_with("Primitives.") || c.ends_with("Attribute") => {
            if args.first().map(|v| v.is_managed()).unwrap_or(false) { return Some(Ok(None)); }
            Some(Ok(Some(Value::managed(class))))
        }
        // `compose` searches every DLL itself, so a catalog has nothing to list.
        (_, "get_Parts") | ("Hosting.AggregateCatalog", "get_Catalogs") => Some(Ok(Some(Value::list(Vec::new())))),
        _ => None,
    }
}

/// The type names exported for a contract, in assembly order.
fn exports(vm: &mut Vm, contract: &str) -> Vec<String> {
    vm.ensure_bin_assemblies();
    let mut out = Vec::new();
    for asm in &vm.assemblies {
        for (parent, attr, blob, _) in &asm.custom_attrs {
            if parent & 31 != 3 || attr != "System.ComponentModel.Composition.ExportAttribute" {
                continue;
            }
            let Some(td) = asm.type_defs.get((parent >> 5) as usize - 1) else { continue };
            // Prolog, then the contract type as a string. A bare [Export] exports the class itself.
            let mut pos = 2;
            let named = if blob.len() > 4 && blob[2] != 0xFF {
                let len = read_compressed_uint(blob, &mut pos);
                blob.get(pos..pos + len).map(|b| String::from_utf8_lossy(b).split(',').next().unwrap_or("").trim().to_string())
            } else {
                None
            };
            if named.as_deref().unwrap_or(&td.full_name) == contract {
                out.push(td.full_name.to_string());
            }
        }
    }
    out
}

fn compose(vm: &mut Vm, part: &Value) -> Result<(), String> {
    let mut ty = vm.type_name(part);
    let mut targs: Vec<String> = part.targs().strings();
    while let Some(&asm_id) = vm.type_to_asm.get(&ty) {
        let asm = vm.assemblies[asm_id].clone();
        let td = &asm.type_defs[asm.type_by_name[&ty]];
        for f in td.field_list..td.field_end {
            let parent = ((f as u32) << 5) | 1;
            if !asm.custom_attrs.iter().any(|a| a.0 == parent && a.1 == "System.ComponentModel.Composition.ImportManyAttribute") {
                continue;
            }
            let fd = &asm.field_defs[f - 1];
            // IEnumerable<Lazy<T>>, IEnumerable<Lazy<T, TMetadata>> or IEnumerable<T>
            let item = generic_args(&subst_params(&fd.type_name, &targs, &[])).into_iter().next().unwrap_or_default();
            let lazy = strip_args(&item).starts_with("System.Lazy`");
            let contract = if lazy { generic_args(&item).into_iter().next().unwrap_or_default() } else { item.clone() };
            let mut items = Vec::new();
            for class in exports(vm, &contract) {
                let made = vm.new_object(&class, Vec::new())?;
                items.push(if lazy { crate::bcl::lazy_of(made) } else { made });
            }
            part.setf(&fd.name, Value::list(items));
        }
        targs = Vec::new();
        ty = vm.base_of(&ty).unwrap_or_default();
    }
    Ok(())
}
