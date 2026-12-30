//! Class-by-class description of the Web Forms framework (generated from the real assemblies, see
//! `tools/export-framework-types.ps1`). Property defaults, enum members and inheritance all come from here.
use rustc_hash::FxHashMap as HashMap;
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
        let mut map = HashMap::default();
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
        let mut m = HashMap::default();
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
        || builtin_base(ty).map(|b| is_a(b, target)).unwrap_or(false)
}

fn builtin_base(ty: &str) -> Option<&'static str> {
    match ty {
        "Newtonsoft.Json.JsonException" | "System.Data.SQLite.SQLiteException" | "System.Data.SqlClient.SqlException" => Some("System.Exception"),
        "System.Data.SqlClient.SqlClientFactory" => Some("System.Data.Common.DbProviderFactory"),
        "System.Data.SqlClient.SqlConnection" => Some("System.Data.Common.DbConnection"),
        "System.Data.SqlClient.SqlCommand" => Some("System.Data.Common.DbCommand"),
        "System.Data.SqlClient.SqlDataReader" => Some("System.Data.Common.DbDataReader"),
        "System.Data.SqlClient.SqlParameter" => Some("System.Data.Common.DbParameter"),
        "System.Data.SqlClient.SqlParameterCollection" => Some("System.Data.Common.DbParameterCollection"),
        "System.Data.SqlClient.SqlTransaction" => Some("System.Data.Common.DbTransaction"),
        "System.Data.SqlClient.SqlDataAdapter" => Some("System.Data.Common.DbDataAdapter"),
        "System.Data.SqlClient.SqlConnectionStringBuilder" => Some("System.Data.Common.DbConnectionStringBuilder"),
        "System.Xml.Linq.XElement" | "System.Xml.Linq.XDocument" => Some("System.Xml.Linq.XContainer"),
        "System.Xml.Linq.XContainer" | "System.Xml.Linq.XText" | "System.Xml.Linq.XComment" => Some("System.Xml.Linq.XNode"),
        "System.Xml.Linq.XNode" | "System.Xml.Linq.XAttribute" => Some("System.Xml.Linq.XObject"),
        "System.Data.Common.DbDataReader" => Some("System.Data.IDataReader"),
        "System.Data.IDataReader" => Some("System.Data.IDataRecord"),
        "System.Data.Common.DbConnection" => Some("System.Data.IDbConnection"),
        "System.Data.Common.DbCommand" => Some("System.Data.IDbCommand"),
        "System.Data.Common.DbParameter" => Some("System.Data.IDbDataParameter"),
        "System.Data.IDbDataParameter" => Some("System.Data.IDataParameter"),
        "System.Data.Common.DbTransaction" => Some("System.Data.IDbTransaction"),
        "System.Data.Common.DbDataAdapter" => Some("System.Data.IDbDataAdapter"),
        "System.Web.UI.CompiledTemplate" => Some("System.Web.UI.CompiledTemplateBuilder"),
        "System.Xml.XmlElement" => Some("System.Xml.XmlLinkedNode"),
        "System.Xml.XmlLinkedNode" | "System.Xml.XmlAttribute" | "System.Xml.XmlDocument" | "System.Xml.XmlDocumentFragment" => Some("System.Xml.XmlNode"),
        "System.Xml.XmlText" | "System.Xml.XmlComment" | "System.Xml.XmlCDataSection" | "System.Xml.XmlWhitespace" => Some("System.Xml.XmlCharacterData"),
        "System.Xml.XmlCharacterData" | "System.Xml.XmlDeclaration" | "System.Xml.XmlProcessingInstruction" => Some("System.Xml.XmlLinkedNode"),
        "System.Xml.XmlNode" | "System.Xml.XPath.XPathDocument" => Some("System.Xml.XPath.IXPathNavigable"),
        "System.Xml.XmlTextReader" | "System.Xml.XmlNodeReader" => Some("System.Xml.XmlReader"),
        "System.Xml.XmlTextWriter" => Some("System.Xml.XmlWriter"),
        "System.Xml.XmlAttributeCollection" => Some("System.Xml.XmlNamedNodeMap"),
        "System.Web.HttpContextWrapper" => Some("System.Web.HttpContextBase"),
        "System.Web.HttpRequestWrapper" => Some("System.Web.HttpRequestBase"),
        "System.Web.HttpResponseWrapper" => Some("System.Web.HttpResponseBase"),
        "System.Web.HttpServerUtilityWrapper" => Some("System.Web.HttpServerUtilityBase"),
        "System.Web.HttpSessionStateWrapper" => Some("System.Web.HttpSessionStateBase"),
        "System.IO.FileStream" | "System.IO.MemoryStream" => Some("System.IO.Stream"),
        "System.IO.StreamReader" => Some("System.IO.TextReader"),
        "System.Net.Http.StringContent" | "System.Net.Http.FormUrlEncodedContent" => Some("System.Net.Http.ByteArrayContent"),
        "System.Net.Http.MultipartFormDataContent" => Some("System.Net.Http.MultipartContent"),
        "System.Net.Http.ByteArrayContent" | "System.Net.Http.StreamContent" | "System.Net.Http.MultipartContent" => Some("System.Net.Http.HttpContent"),
        "System.Net.Http.MessageProcessingHandler" => Some("System.Net.Http.DelegatingHandler"),
        "System.Net.Http.DelegatingHandler" | "System.Net.Http.HttpClientHandler" => Some("System.Net.Http.HttpMessageHandler"),
        "System.Net.Http.HttpClient" => Some("System.Net.Http.HttpMessageInvoker"),
        "System.Net.Http.HttpRequestException" => Some("System.Exception"),
        "System.Net.Http.Headers.MediaTypeWithQualityHeaderValue" => Some("System.Net.Http.Headers.MediaTypeHeaderValue"),
        "System.Net.Http.Headers.HttpRequestHeaders" | "System.Net.Http.Headers.HttpResponseHeaders" | "System.Net.Http.Headers.HttpContentHeaders" => Some("System.Net.Http.Headers.HttpHeaders"),
        "System.Configuration.ConfigurationSection" | "System.Configuration.ConfigurationElementCollection" => Some("System.Configuration.ConfigurationElement"),
        "System.Web.Routing.Route" => Some("System.Web.Routing.RouteBase"),
        "System.Web.Security.FormsIdentity" | "System.Security.Principal.GenericIdentity" => Some("System.Security.Principal.IIdentity"),
        "System.Security.Principal.GenericPrincipal" => Some("System.Security.Principal.IPrincipal"),
        "System.Web.HttpTaskAsyncHandler" => Some("System.Web.IHttpAsyncHandler"),
        "System.Web.IHttpAsyncHandler" => Some("System.Web.IHttpHandler"),
        "System.Reflection.TypeInfo" => Some("System.Type"),
        "System.Type" => Some("System.Reflection.MemberInfo"),
        "System.Drawing.Bitmap" => Some("System.Drawing.Image"),
        "System.IO.Compression.GZipStream" | "System.IO.Compression.DeflateStream" => Some("System.IO.Stream"),
        "System.Reflection.MethodInfo" | "System.Reflection.ConstructorInfo" => Some("System.Reflection.MethodBase"),
        "System.Reflection.MethodBase" | "System.Reflection.PropertyInfo" | "System.Reflection.FieldInfo" | "System.Reflection.EventInfo" => Some("System.Reflection.MemberInfo"),
        "System.Reflection.MemberInfo" | "System.Reflection.ParameterInfo" | "System.Reflection.Assembly" | "System.Reflection.Module" => Some("System.Reflection.ICustomAttributeProvider"),
        _ => None,
    }
}

pub fn is_enum(ty: &str) -> bool {
    get(ty).map(|t| t.flags.split('=').next().unwrap_or("").contains('e')).unwrap_or(false)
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