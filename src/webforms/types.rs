//! Class-by-class description of the Web Forms framework (generated from the real assemblies, see
//! `tools/export-framework-types.ps1`). Property defaults, enum members and inheritance all come from here.
use std::collections::HashMap;
use std::sync::OnceLock;

use crate::value::Value;

#[derive(Debug, Default)]
pub struct Prop {
    pub name: String,
    pub ty: String,
    pub default: String,
    pub flags: String,
}

#[derive(Debug, Default)]
pub struct Type {
    pub name: String,
    pub base: String,
    pub interfaces: Vec<String>,
    pub flags: String,
    pub props: Vec<Prop>,
    pub events: Vec<(String, String)>,
    pub ctors: Vec<Vec<(String, String)>>,
    pub methods: HashMap<String, String>, // name -> return type
    pub members: Vec<(String, i64)>,      // enum members
}

static TYPES: OnceLock<HashMap<String, Type>> = OnceLock::new();
static SHORT: OnceLock<HashMap<String, String>> = OnceLock::new();

pub fn all() -> &'static HashMap<String, Type> {
    TYPES.get_or_init(|| {
        let mut map = HashMap::new();
        let mut cur: Option<Type> = None;
        for line in include_str!("types.txt").lines() {
            let (kind, rest) = line.split_at(line.len().min(2));
            let f: Vec<&str> = rest.split('|').collect();
            match kind {
                "T " => {
                    if let Some(t) = cur.take() {
                        map.insert(t.name.clone(), t);
                    }
                    cur = Some(Type {
                        name: f[0].into(),
                        base: f[1].into(),
                        interfaces: f[2].split(';').filter(|s| !s.is_empty()).map(String::from).collect(),
                        flags: f[3].into(),
                        ..Default::default()
                    });
                }
                _ => {
                    let Some(t) = cur.as_mut() else { continue };
                    match kind {
                        "P " => t.props.push(Prop {
                            name: f[0].into(),
                            ty: f[1].into(),
                            default: f[2].replace("\\p", "|").replace("\\n", "\n").replace("\\\\", "\\"),
                            flags: f[3].into(),
                        }),
                        "E " => t.events.push((f[0].into(), f[1].into())),
                        "C " => t.ctors.push(
                            split_params(rest)
                                .iter()
                                .map(|p| p.split_once(':').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default())
                                .collect(),
                        ),
                        "M " => {
                            t.methods.insert(f[0].into(), f.get(2).copied().unwrap_or("").into());
                        }
                        "V " => t.members.push((f[0].into(), f[1].parse().unwrap_or(0))),
                        _ => {}
                    }
                }
            }
        }
        if let Some(t) = cur.take() {
            map.insert(t.name.clone(), t);
        }
        map
    })
}

fn split_params(s: &str) -> Vec<String> {
    let (mut depth, mut last, mut out) = (0, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[last..i].to_string());
                last = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[last..].to_string());
    out
}

pub fn get(name: &str) -> Option<&'static Type> {
    all().get(name)
}

/// Finds a control class by its tag name: `textbox` -> `System.Web.UI.WebControls.TextBox`.
pub fn by_tag(tag: &str) -> Option<&'static Type> {
    let map = SHORT.get_or_init(|| {
        let mut m = HashMap::new();
        for ns in ["System.Web.UI.WebControls.Expressions", "System.Web.UI", "System.Web.UI.WebControls.WebParts", "System.Web.UI.WebControls"] {
            for t in all().values() {
                if let Some(short) = t.name.strip_prefix(ns).and_then(|s| s.strip_prefix('.')) {
                    if !short.contains('.') {
                        m.insert(short.to_ascii_lowercase(), t.name.clone());
                    }
                }
            }
        }
        m
    });
    get(map.get(&tag.to_ascii_lowercase())?)
}

pub fn chain(name: &str) -> impl Iterator<Item = &'static Type> {
    std::iter::successors(get(name), |t| get(&t.base))
}

/// Case-insensitive property lookup through the inheritance chain.
pub fn prop(ty: &str, name: &str) -> Option<&'static Prop> {
    chain(ty).find_map(|t| t.props.iter().find(|p| p.name.eq_ignore_ascii_case(name)))
}

pub fn event(ty: &str, name: &str) -> Option<&'static (String, String)> {
    chain(ty).find_map(|t| t.events.iter().find(|e| e.0.eq_ignore_ascii_case(name)))
}

pub fn is_a(ty: &str, target: &str) -> bool {
    if ty == target || target == "System.Object" {
        return true;
    }
    chain(ty).any(|t| t.name == target || t.interfaces.iter().any(|i| i == target || is_a(i, target)))
        || exception_base(ty).map(|b| is_a(b, target)).unwrap_or(false)
}

fn exception_base(ty: &str) -> Option<&'static str> {
    match ty {
        "Newtonsoft.Json.JsonException" | "System.Data.SQLite.SQLiteException" => Some("System.Exception"),
        _ => None,
    }
}

pub fn is_enum(ty: &str) -> bool {
    get(ty).map(|t| t.flags.contains('e')).unwrap_or(false)
}

pub fn enum_name(ty: &str, value: i64) -> Option<&'static str> {
    get(ty)?.members.iter().find(|m| m.1 == value).map(|m| m.0.as_str())
}

pub fn enum_value(ty: &str, text: &str) -> Option<i64> {
    let t = get(ty)?;
    let mut total = 0;
    for part in text.split(',') {
        total |= t.members.iter().find(|m| m.0.eq_ignore_ascii_case(part.trim()))?.1;
    }
    Some(total)
}

/// The value a property has before anything assigns it.
pub fn default_value(ty: &str, name: &str) -> Value {
    for t in chain(ty) {
        if let Some(p) = t.props.iter().find(|p| p.name == name) {
            return match p.default.split_once(':') {
                Some(("s", s)) => Value::Str(s.into()),
                Some(("b", s)) => Value::Bool(s == "1"),
                Some(("i", s)) => Value::I4(s.parse().unwrap_or(0)),
                _ => match p.ty.as_str() {
                    "System.Boolean" => Value::Bool(false),
                    "System.Int32" | "System.Int16" => Value::I4(0),
                    ty if is_enum(ty) => Value::I4(0),
                    _ => Value::Null,
                },
            };
        }
    }
    Value::Null
}