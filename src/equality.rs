//! Equality as collections and LINQ see it: an IEqualityComparer, an Equals override of the application, or
//! Object.Equals. A map stores keys by a text of their own; a key whose class defines equality is first replaced by
//! the equal key that the map knows already.
use crate::name;
use crate::value::{ObjData, OrdMap, Value};
use crate::vm::Vm;

impl Vm {
    /// Whether a class of the application overrides Equals(object).
    fn defines_equality(&mut self, v: &Value) -> bool {
        let ty = match v { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Managed { type_name, fields, .. } if !fields.contains_key("$struct") => type_name.clone(), _ => return false }, _ => return false };
        if !self.is_user_type(&ty) { return false; }
        let object = [name!("System.Object")];
        self.resolve_virtual(&ty, "Equals", 1, Some(&object)).is_some_and(|(a, m)| self.assemblies[a].method_defs[m].sig.param_types == object)
    }

    pub fn same_value(&mut self, a: &Value, b: &Value, cmp: Option<&Value>) -> Result<bool, String> {
        if let Some(c) = cmp.filter(|c| !c.is_null()) {
            return Ok(match c.ftype().as_str() {
                "System.StringComparer" => { let (x, y) = (a.to_display_string(), b.to_display_string()); if c.gb("ignore") { x.to_lowercase() == y.to_lowercase() } else { x == y } }
                t if t.contains("EqualityComparer`1") && !self.is_user_type(&self.type_name(c)) => return self.same_value(a, b, None),
                _ => self.call_method(c, "Equals", vec![a.clone(), b.clone()])?.as_bool(),
            });
        }
        if a.equals(b) { return Ok(true); }
        if !matches!((a, b), (Value::Obj(_), Value::Obj(_))) { return Ok(false); }
        if self.defines_equality(a) { return Ok(self.call_method(a, "Equals", vec![b.clone()])?.as_bool()); }
        // Structs compare by their fields.
        Ok(a.f_opt("$struct").is_some() && b.f_opt("$struct").is_some() && OrdMap::default().key_text(a) == OrdMap::default().key_text(b))
    }

    fn hash_value(&mut self, v: &Value, cmp: &Value) -> Result<i32, String> {
        if v.is_null() { return Ok(0); }
        let r = if cmp.is_null() { self.call_method(v, "GetHashCode", vec![])? } else { self.call_method(cmp, "GetHashCode", vec![v.clone()])? };
        Ok(r.as_i32())
    }

    /// The key under which `map` knows a key equal to `key`; `keep` remembers a new one.
    pub fn known_key(&mut self, map: &Value, key: &Value, keep: bool) -> Result<Value, String> {
        let cmp = map.map(|m| m.cmp.clone()).flatten().unwrap_or(Value::Null);
        if cmp.is_null() && !self.defines_equality(key) { return Ok(key.clone()); }
        let h = self.hash_value(key, &cmp)?;
        for k in map.map(|m| m.canon.get(&h).cloned()).flatten().unwrap_or_default() {
            if self.same_value(&k, key, Some(&cmp))? { return Ok(k); }
        }
        if keep { map.map(|m| m.canon.entry(h).or_default().push(key.clone())); }
        Ok(key.clone())
    }

    /// A comparer argument that this runtime has to call. Ordinal and ignore-case comparers are built in.
    pub fn custom_comparer(&mut self, args: &[Value]) -> Option<Value> {
        args.iter().find(|a| {
            if !a.is_managed() { return false; }
            let ty = self.type_name(a);
            self.is_user_type(&ty) && (self.is_type(&ty, "System.Collections.Generic.IEqualityComparer`1") || self.is_type(&ty, "System.Collections.IEqualityComparer"))
        }).cloned()
    }

    /// Any comparer among the arguments of a LINQ operator.
    pub fn comparer_arg(&mut self, args: &[Value]) -> Option<Value> {
        self.custom_comparer(args).or_else(|| args.iter().find(|a| a.ftype() == "System.StringComparer").cloned())
    }

    /// Position of an equal value in a list.
    pub fn find_value(&mut self, list: &[Value], v: &Value, cmp: Option<&Value>) -> Result<Option<usize>, String> {
        for (i, x) in list.iter().enumerate() { if self.same_value(x, v, cmp)? { return Ok(Some(i)); } }
        Ok(None)
    }
}