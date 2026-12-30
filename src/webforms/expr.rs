//! Evaluates the C# that appears in markup: `<%= %>`, `<%: %>`, `<%# %>` and `<% %>` blocks. Code-behind is
//! compiled IL and runs in the VM; markup code is source text, so it gets this small interpreter.
use std::sync::Arc;

use super::types;
use crate::text::Targs;
use crate::value::Value;
use crate::vm::{arith, Vm};

#[derive(Debug, Clone)]
pub enum E {
    Lit(Value),
    Id(String),
    Member(Box<E>, String),
    Index(Box<E>, Vec<E>),
    Call(Box<E>, Vec<E>),
    New(String, Vec<E>),
    Unary(char, Box<E>),
    Bin(String, Box<E>, Box<E>),
    Cond(Box<E>, Box<E>, Box<E>),
    Cast(String, Box<E>),
    Is(Box<E>, String, bool),
    Assign(String, Box<E>, Box<E>),
    Step(Box<E>, char, bool),
    /// Parameters and body. The lambda sees the variables as they are when it is created.
    Lambda(Vec<String>, Arc<S>),
    /// Element type (empty: inferred), items, length
    Array(String, Vec<E>, Option<Box<E>>),
    Init(Box<E>, Vec<Init>),
    TypeOf(String),
}

/// One entry of an object or collection initializer
#[derive(Debug, Clone)]
pub enum Init {
    Member(String, E),
    Item(Vec<E>),
    Index(E, E),
}

/// A method in `<script runat="server">`, or a @helper of a Razor view.
#[derive(Debug, Clone)]
pub struct Func {
    pub name: String,
    pub params: Vec<String>,
    pub body: S,
    pub helper: bool,
}

#[derive(Debug, Clone)]
pub enum S {
    Var(String, Option<E>),
    Expr(E),
    If(E, Box<S>, Option<Box<S>>),
    For(Vec<S>, Option<E>, Vec<E>, Box<S>),
    Foreach(String, E, Box<S>),
    While(E, Box<S>),
    Block(Vec<S>),
    Break,
    Continue,
    Return(Option<E>),
    Using(Box<S>, Box<S>),
    Throw(E),
    /// A markup segment between code blocks.
    Segment(usize),
}

#[derive(Debug, Clone, PartialEq)]
enum T {
    Num(String),
    Str(String),
    Chr(char),
    Id(String),
    Op(String),
    Seg(usize),
    End,
}

pub const SEG: char = '\u{1}';

fn lex(src: &str) -> Result<Vec<T>, String> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == SEG {
            let e = (i + 1..c.len()).find(|&k| c[k] == SEG).unwrap();
            out.push(T::Seg(c[i + 1..e].iter().collect::<String>().parse().unwrap()));
            i = e + 1;
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < c.len() && !(c[i] == '*' && c[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if ch.is_ascii_digit() || ch == '.' && c.get(i + 1).map(|d| d.is_ascii_digit()).unwrap_or(false) {
            let s = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '.' && c.get(i + 1).map(|d| d.is_ascii_digit()).unwrap_or(false)) {
                i += 1;
            }
            out.push(T::Num(c[s..i].iter().collect()));
        } else if ch.is_alphabetic() || ch == '_' {
            let s = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(T::Id(c[s..i].iter().collect()));
        } else if ch == '"' || ch == '\'' || ch == '@' && c.get(i + 1) == Some(&'"') {
            let verbatim = ch == '@';
            let q = if verbatim { i += 1; '"' } else { ch };
            i += 1;
            let mut s = String::new();
            loop {
                let Some(&x) = c.get(i) else { return Err("Unterminated string in markup code".into()) };
                i += 1;
                if x == q {
                    if verbatim && c.get(i) == Some(&q) { s.push(q); i += 1; continue; }
                    break;
                }
                if x == '\\' && !verbatim {
                    let e = c.get(i).copied().unwrap_or('\\');
                    i += 1;
                    s.push(match e { 'n' => '\n', 'r' => '\r', 't' => '\t', '0' => '\0', o => o });
                } else {
                    s.push(x);
                }
            }
            // Bind('Name') may be written with single quotes; more than one character is no character.
            out.push(if q == '\'' && s.chars().count() == 1 { T::Chr(s.chars().next().unwrap_or(' ')) } else { T::Str(s) });
        } else {
            let three: String = c[i..(i + 2).min(c.len())].iter().collect();
            let op = if ["==", "!=", "<=", ">=", "&&", "||", "??", "++", "--", "+=", "-=", "*=", "/=", "?.", "=>"].contains(&three.as_str()) { three } else { ch.to_string() };
            i += op.chars().count();
            out.push(T::Op(op));
        }
    }
    out.push(T::End);
    Ok(out)
}

struct P {
    t: Vec<T>,
    i: usize,
}

type R<X> = Result<X, String>;

impl P {
    fn peek(&self) -> &T { &self.t[self.i.min(self.t.len() - 1)] }
    fn next(&mut self) -> T { let t = self.peek().clone(); self.i += 1; t }
    fn is(&self, op: &str) -> bool { matches!(self.peek(), T::Op(o) if o == op) }
    fn word(&self, w: &str) -> bool { matches!(self.peek(), T::Id(o) if o == w) }
    fn eat(&mut self, op: &str) -> bool { let y = self.is(op); if y { self.i += 1; } y }
    fn eat_word(&mut self, w: &str) -> bool { let y = self.word(w); if y { self.i += 1; } y }
    fn need(&mut self, op: &str) -> R<()> { if self.eat(op) { Ok(()) } else { Err(format!("Markup code: expected '{}' but found {:?}", op, self.peek())) } }
    fn id(&mut self) -> R<String> { match self.next() { T::Id(s) => Ok(s), t => Err(format!("Markup code: expected a name but found {:?}", t)) } }

    /// Reads a type name such as `System.Collections.Generic.List<string>[]`, or restores the position.
    fn ty(&mut self) -> Option<String> {
        let s = self.i;
        let T::Id(mut n) = self.next() else { self.i = s; return None };
        while self.is(".") && matches!(self.t.get(self.i + 1), Some(T::Id(_))) { self.i += 1; n = format!("{}.{}", n, self.id().ok()?); }
        if self.is("<") {
            self.i += 1;
            let mut k = 0;
            loop { if self.ty().is_none() { self.i = s; return None; } k += 1; if !self.eat(",") { break; } }
            if !self.eat(">") { self.i = s; return None; }
            n = format!("{}`{}", n, k);
        }
        self.eat("?");
        while self.is("[") && matches!(self.t.get(self.i + 1), Some(T::Op(o)) if o == "]") { self.i += 2; n.push_str("[]"); }
        Some(n)
    }

    fn stmt(&mut self) -> R<S> {
        if let T::Seg(n) = *self.peek() { self.i += 1; return Ok(S::Segment(n)); }
        if self.eat("{") {
            let mut b = Vec::new();
            while !self.eat("}") { if *self.peek() == T::End { return Err("Markup code: a '}' is missing".into()); } b.push(self.stmt()?); }
            return Ok(S::Block(b));
        }
        if self.eat(";") { return Ok(S::Block(vec![])); }
        if self.eat_word("if") {
            self.need("(")?; let c = self.expr()?; self.need(")")?;
            let a = self.body()?;
            // Whitespace between '}' and 'else' may have become a segment
            let save = self.i;
            while matches!(self.peek(), T::Seg(_)) { self.i += 1; }
            let b = if self.eat_word("else") { Some(Box::new(self.body()?)) } else { self.i = save; None };
            return Ok(S::If(c, Box::new(a), b));
        }
        if self.eat_word("while") { self.need("(")?; let c = self.expr()?; self.need(")")?; return Ok(S::While(c, Box::new(self.body()?))); }
        if self.eat_word("foreach") {
            self.need("(")?; self.ty().ok_or("Markup code: bad foreach")?; let v = self.id()?;
            if !self.eat_word("in") { return Err("Markup code: expected 'in'".into()); }
            let e = self.expr()?; self.need(")")?;
            return Ok(S::Foreach(v, e, Box::new(self.body()?)));
        }
        if self.eat_word("for") {
            self.need("(")?;
            let init = if self.eat(";") { vec![] } else { let s = self.simple()?; self.need(";")?; vec![s] };
            let c = if self.is(";") { None } else { Some(self.expr()?) }; self.need(";")?;
            let mut step = Vec::new();
            while !self.is(")") { step.push(self.expr()?); self.eat(","); }
            self.need(")")?;
            return Ok(S::For(init, c, step, Box::new(self.body()?)));
        }
        for (w, s) in [("break", S::Break), ("continue", S::Continue)] { if self.eat_word(w) { self.need(";")?; return Ok(s); } }
        if self.eat_word("return") { if self.eat(";") { return Ok(S::Return(None)); } let e = self.expr()?; self.need(";")?; return Ok(S::Return(Some(e))); }
        if self.eat_word("throw") { let e = self.expr()?; self.need(";")?; return Ok(S::Throw(e)); }
        if self.eat_word("using") { self.need("(")?; let r = self.simple()?; self.need(")")?; return Ok(S::Using(Box::new(r), Box::new(self.body()?))); }
        let s = self.simple()?;
        self.need(";")?;
        Ok(s)
    }

    fn body(&mut self) -> R<S> { self.stmt() }

    fn simple(&mut self) -> R<S> {
        let s = self.i;
        if self.ty().is_some() {
            if let T::Id(n) = self.peek().clone() {
                self.i += 1;
                if self.eat("=") { return Ok(S::Var(n, Some(self.expr()?))); }
                if self.is(";") { return Ok(S::Var(n, None)); }
            }
        }
        self.i = s;
        Ok(S::Expr(self.expr()?))
    }

    /// `x => ...`, `(a, b) => ...` or `() => ...`; restores the position when it is something else.
    fn lambda(&mut self) -> R<Option<E>> {
        let start = self.i;
        let mut names = Vec::new();
        if let T::Id(n) = self.peek().clone() { self.i += 1; names.push(n); } else if self.eat("(") {
            while !self.eat(")") {
                let Ok(mut n) = self.id() else { self.i = start; return Ok(None) };
                if let T::Id(m) = self.peek().clone() { self.i += 1; n = m; }
                names.push(n);
                if !self.eat(",") && !self.is(")") { self.i = start; return Ok(None); }
            }
        }
        if !self.eat("=>") { self.i = start; return Ok(None); }
        let body = if self.is("{") { self.stmt()? } else { S::Return(Some(self.expr()?)) };
        Ok(Some(E::Lambda(names, Arc::new(body))))
    }

    fn creation(&mut self) -> R<E> {
        if self.eat("[") { self.need("]")?; self.need("{")?; return Ok(E::Array(String::new(), self.args("}")?, None)); }
        let t = self.ty().ok_or("Markup code: expected a type")?;
        if let Some(el) = t.strip_suffix("[]") { self.need("{")?; return Ok(E::Array(el.into(), self.args("}")?, None)); }
        if self.eat("[") {
            let n = self.expr()?;
            self.need("]")?;
            let items = if self.eat("{") { self.args("}")? } else { vec![] };
            return Ok(E::Array(t, items, Some(Box::new(n))));
        }
        let made = E::New(t, if self.eat("(") { self.args(")")? } else { vec![] });
        if !self.eat("{") { return Ok(made); }
        let mut list = Vec::new();
        while !self.eat("}") {
            if self.eat("{") { list.push(Init::Item(self.args("}")?)); }
            else if self.eat("[") { let k = self.expr()?; self.need("]")?; self.need("=")?; list.push(Init::Index(k, self.expr()?)); }
            else if matches!((self.peek(), self.t.get(self.i + 1)), (T::Id(_), Some(T::Op(o))) if o == "=") { let n = self.id()?; self.i += 1; list.push(Init::Member(n, self.expr()?)); }
            else { list.push(Init::Item(vec![self.expr()?])); }
            if !self.eat(",") { self.need("}")?; break; }
        }
        Ok(E::Init(Box::new(made), list))
    }

    fn expr(&mut self) -> R<E> {
        if let Some(l) = self.lambda()? { return Ok(l); }
        let c = self.bin(0)?;
        if self.eat("?") { let a = self.expr()?; self.need(":")?; let b = self.expr()?; return Ok(E::Cond(Box::new(c), Box::new(a), Box::new(b))); }
        for op in ["=", "+=", "-=", "*=", "/="] { if self.eat(op) { let v = self.expr()?; return Ok(E::Assign(op.trim_end_matches('=').into(), Box::new(c), Box::new(v))); } }
        Ok(c)
    }

    fn bin(&mut self, min: u8) -> R<E> {
        let mut l = self.unary()?;
        loop {
            if min <= 7 && (self.word("is") || self.word("as")) { let is = self.word("is"); self.i += 1; let t = self.ty().ok_or("Markup code: expected a type")?; l = E::Is(Box::new(l), t, is); continue; }
            let T::Op(op) = self.peek().clone() else { break };
            let p = match op.as_str() { "??" => 1, "||" => 2, "&&" => 3, "|" => 4, "^" => 5, "&" => 5, "==" | "!=" => 6, "<" | ">" | "<=" | ">=" => 7, "+" | "-" => 9, "*" | "/" | "%" => 10, _ => break };
            if p < min.max(1) { break; }
            self.i += 1;
            let r = self.bin(p + 1)?;
            l = E::Bin(op, Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    fn unary(&mut self) -> R<E> {
        for op in ['-', '!', '+'] { if self.eat(&op.to_string()) { return Ok(E::Unary(op, Box::new(self.unary()?))); } }
        for op in ["++", "--"] { if self.eat(op) { let e = self.unary()?; return Ok(E::Step(Box::new(e), op.chars().next().unwrap(), true)); } }
        if self.is("(") {
            // A cast is "(Type)" followed by the start of an operand
            let s = self.i;
            self.i += 1;
            if let Some(t) = self.ty() {
                if self.eat(")") && (matches!(self.peek(), T::Id(w) if w != "is" && w != "as") || matches!(self.peek(), T::Num(_) | T::Str(_) | T::Chr(_)) || self.is("(")) { return Ok(E::Cast(t, Box::new(self.unary()?))); }
            }
            self.i = s;
        }
        let mut e = match self.next() {
            T::Num(n) => E::Lit(number(&n)?),
            T::Str(s) => E::Lit(Value::str(s)),
            T::Chr(c) => E::Lit(Value::Char(c as u16)),
            T::Id(w) => match w.as_str() {
                "true" => E::Lit(Value::Bool(true)), "false" => E::Lit(Value::Bool(false)), "null" => E::Lit(Value::Null),
                "new" => self.creation()?,
                "typeof" => { self.need("(")?; let t = self.ty().ok_or("Markup code: expected a type")?; self.need(")")?; E::TypeOf(t) }
                _ => E::Id(w),
            },
            T::Op(o) if o == "(" => { let e = self.expr()?; self.need(")")?; e }
            t => return Err(format!("Markup code: unexpected {:?}", t)),
        };
        loop {
            if self.eat(".") || self.eat("?.") { let n = self.id()?; if self.is("<") { let s = self.i; self.i += 1; if !(self.ty().is_some() && self.eat(">")) { self.i = s; } } e = E::Member(Box::new(e), n); }
            else if self.eat("(") { e = E::Call(Box::new(e), self.args(")")?); }
            else if self.eat("[") { e = E::Index(Box::new(e), self.args("]")?); }
            else if self.eat("++") { e = E::Step(Box::new(e), '+', false); }
            else if self.eat("--") { e = E::Step(Box::new(e), '-', false); }
            else { return Ok(e); }
        }
    }

    fn args(&mut self, end: &str) -> R<Vec<E>> {
        let mut a = Vec::new();
        while !self.eat(end) { a.push(self.expr()?); if !self.eat(",") { self.need(end)?; break; } }
        Ok(a)
    }
}

fn number(n: &str) -> R<Value> {
    let l = n.to_ascii_lowercase();
    if let Some(h) = l.strip_prefix("0x") { return i64::from_str_radix(h, 16).map(|v| Value::I4(v as i32)).map_err(|e| e.to_string()); }
    if let Some(m) = l.strip_suffix('m') { return crate::decimal::Decimal::parse(m).map(Value::Dec).ok_or("Bad number".into()); }
    if let Some(m) = l.strip_suffix('l') { return m.parse().map(Value::I8).map_err(|_| "Bad number".into()); }
    if l.contains('.') || l.ends_with(['d', 'f']) || l.contains('e') { return l.trim_end_matches(['d', 'f']).parse().map(Value::R8).map_err(|_| "Bad number".into()); }
    l.parse::<i32>().map(Value::I4).or_else(|_| l.parse().map(Value::I8)).map_err(|_| "Bad number".into())
}

pub fn parse_expr(src: &str) -> R<Arc<E>> {
    let mut p = P { t: lex(src)?, i: 0 };
    let e = p.expr()?;
    if *p.peek() != T::End { return Err(format!("Markup code: unexpected {:?} in '{}'", p.peek(), src)); }
    Ok(Arc::new(e))
}

/// Builds one program from alternating code blocks (Ok) and markup segments (Err(index)).
pub fn parse_blocks(parts: &[Result<String, usize>]) -> R<Vec<S>> {
    let src: String = parts.iter().map(|p| match p { Ok(c) => format!("{}\n", c), Err(i) => format!("{}{}{}", SEG, i, SEG) }).collect();
    let mut p = P { t: lex(&src)?, i: 0 };
    let mut out = Vec::new();
    while *p.peek() != T::End { out.push(p.stmt()?); }
    Ok(out)
}

/// `params` is the parameter list with its parentheses: `(string a, List<int> b)`.
pub fn function(name: &str, params: &str, body: &str, helper: bool) -> R<Func> {
    let mut p = P { t: lex(params)?, i: 0 };
    p.need("(")?;
    let mut names = Vec::new();
    while !p.eat(")") {
        for w in ["ref", "out", "params", "this"] { p.eat_word(w); }
        p.ty().ok_or("Markup code: expected a parameter type")?;
        names.push(p.id()?);
        if p.eat("=") { p.expr()?; }
        if !p.eat(",") { p.need(")")?; break; }
    }
    let mut b = P { t: lex(body)?, i: 0 };
    Ok(Func { name: name.into(), params: names, body: b.stmt()?, helper })
}

/// The methods of a `<script runat="server">` block. Fields and properties are not supported.
pub fn parse_script(src: &str) -> R<Vec<Func>> {
    let mut p = P { t: lex(src)?, i: 0 };
    let mut out = Vec::new();
    while *p.peek() != T::End {
        while ["public", "protected", "private", "internal", "static", "override", "virtual", "async", "new"].iter().any(|w| p.eat_word(w)) {}
        p.ty().ok_or("Script block: expected a method")?;
        let name = p.id()?;
        if !p.eat("(") { return Err(format!("Script block: '{}' is not a method, and only methods are supported", name)); }
        let mut params = Vec::new();
        while !p.eat(")") { p.ty().ok_or("Script block: expected a parameter type")?; params.push(p.id()?); if !p.eat(",") { p.need(")")?; break; } }
        let body = if p.eat("=>") { let e = p.expr()?; p.need(";")?; S::Return(Some(e)) } else { p.stmt()? };
        out.push(Func { name, params, body, helper: false });
    }
    Ok(out)
}

#[derive(Default)]
pub struct Scope {
    pub ret: Value,
    pub this: Value,      // the page, user control or master page that owns the markup
    pub container: Value, // `Container` in data-binding expressions
    pub vars: Vec<(String, Value)>,
}

enum X {
    Val(Value),
    Type(String),
    Name(String),
}

#[derive(PartialEq)]
pub enum Flow { Next, Break, Continue, Return }

fn builtin_type(n: &str) -> Option<&'static str> {
    Some(match n { "string" => "System.String", "int" => "System.Int32", "bool" => "System.Boolean", "double" => "System.Double", "decimal" => "System.Decimal", "long" => "System.Int64", "object" | "dynamic" => "System.Object", "char" => "System.Char", _ => return None })
}

impl Vm {
    /// The type that a name in markup means. The answer stays the same until another assembly loads.
    pub fn find_type(&self, n: &str) -> Option<String> {
        let key = crate::text::Name::new(n);
        if let Some(t) = self.markup_types.borrow().get(&key) { return t.clone(); }
        let t = self.search_type(n);
        self.markup_types.borrow_mut().insert(key, t.clone());
        t
    }

    fn search_type(&self, n: &str) -> Option<String> {
        if let Some(t) = builtin_type(n) { return Some(t.into()); }
        if self.is_user_type(n) || types::get(n).is_some() { return Some(n.into()); }
        let end = format!(".{}", n);
        for asm in &self.assemblies {
            if let Some(t) = asm.type_defs.iter().find(|t| t.full_name.ends_with(&end)) {
                return Some(t.full_name.to_string());
            }
        }
        let short = n.strip_prefix("System.").unwrap_or(n);
        for (known, ns) in [("Math Convert DateTime TimeSpan String Int32 Int64 Double Decimal Boolean Char Enum Environment Guid Object EventArgs Array Random", "System"), ("ConfigurationManager", "System.Configuration"), ("Enumerable", "System.Linq"), ("Regex", "System.Text.RegularExpressions"), ("StringBuilder", "System.Text"), ("CultureInfo", "System.Globalization"), ("List`1 Dictionary`2", "System.Collections.Generic"), ("Path File Directory", "System.IO")] {
            let name = short.rsplit('.').next().unwrap();
            if known.split(' ').any(|k| k == name) && (short == name || n == format!("{}.{}", ns, name)) { return Some(format!("{}.{}", ns, name)); }
        }
        for ns in ["System.Web", "System.Web.UI", "System.Web.UI.WebControls", "System.Web.UI.HtmlControls", "System.Web.Security"] { let f = format!("{}.{}", ns, n); if types::get(&f).is_some() { return Some(f); } }
        None
    }

    /// A method of the script block or Razor view behind `this`.
    fn script_func(&self, this: &Value, name: &str, argc: usize) -> Option<Func> {
        let pick = |l: &[Func]| l.iter().find(|f| f.name == name && f.params.len() == argc).cloned();
        this.f("$$script").as_native::<Vec<Func>>().and_then(|l| pick(&l)).or_else(|| this.f("$$razor").as_native::<super::razor::View>().and_then(|v| pick(&v.funcs)))
    }

    pub fn call_func(&mut self, this: &Value, f: &Func, args: Vec<Value>) -> R<Value> {
        let mut s = Scope { this: this.clone(), vars: f.params.iter().cloned().zip(args).collect(), ..Default::default() };
        if f.helper {
            let view = this.f("$$razor").as_native::<super::razor::View>().ok_or("The view is gone")?;
            let mut out = String::new();
            self.exec(&f.body, &mut s, &mut |vm, i, s| view.emit(vm, i, s, &mut out))?;
            return Ok(super::razor::html(out));
        }
        self.exec(&f.body, &mut s, &mut |_, _, _| Err("Markup is not possible here".into()))?;
        Ok(s.ret)
    }

    fn resolve_x(&mut self, e: &E, s: &mut Scope) -> R<X> {
        match e {
            E::Id(n) => {
                if let Some(v) = s.vars.iter().rev().find(|v| v.0 == *n) { return Ok(X::Val(v.1.clone())); }
                if n == "Container" { return Ok(X::Val(s.container.clone())); }
                if n == "this" { return Ok(X::Val(s.this.clone())); }
                if self.has_member(&s.this, n) { let t = s.this.clone(); return Ok(X::Val(self.get_member(&t, n)?)); }
                Ok(match self.find_type(n) { Some(t) => X::Type(t), None => X::Name(n.clone()) })
            }
            E::Member(o, n) => match self.resolve_x(o, s)? {
                X::Val(v) => if v.is_null() { crate::vm::throw("System.NullReferenceException", "Object reference not set to an instance of an object.") } else { Ok(X::Val(self.member_value(&v, n)?)) },
                X::Type(t) => {
                    if self.is_enum(&t) { let m = self.enum_members(&t); if let Some(x) = m.iter().find(|m| m.0 == *n) { return Ok(X::Val(Value::Enum(t.as_str().into(), x.1))); } }
                    if let Some(v) = crate::bcl::static_field(&t, n) { return Ok(X::Val(v)); }
                    if self.is_user_type(&t) {
                        self.ensure_cctor(&t)?;
                        if let Some(v) = self.statics.get(&((&t).into(), n.as_str().into())) { return Ok(X::Val(v.clone())); }
                        let g = format!("get_{}", n);
                        // A static property can come from a base class, which may be generic: ServiceLocator<IUsers, Users>.Instance.
                        let mut cur = Some(t.clone());
                        while let Some(c) = cur {
                            let base = crate::metadata::strip_args(&c).to_string();
                            if !self.is_user_type(&base) { break; }
                            if let Some((a, m)) = self.find_method(&base, &g) { return Ok(X::Val(self.exec_method_def_generic(a, m, vec![], Targs::of(&crate::metadata::generic_args(&c)), Targs::default())?.unwrap_or(Value::Null))); }
                            cur = self.base_full(&c);
                        }
                        return Ok(X::Val(self.invoke_by_name(&t, &g, vec![])?.unwrap_or(Value::Null)));
                    }
                    Ok(X::Val(self.external(&t, &format!("get_{}", n), vec![], None)?.unwrap_or(Value::Null)))
                }
                X::Name(p) => { let f = format!("{}.{}", p, n); Ok(match self.find_type(&f) { Some(t) => X::Type(t), None => X::Name(f) }) }
            },
            _ => Ok(X::Val(self.eval(e, s)?)),
        }
    }

    pub fn has_member(&mut self, v: &Value, n: &str) -> bool {
        let ty = self.type_name(v);
        if self.resolve_virtual(&ty, &format!("get_{}", n), 0, None).is_some() { return true; }
        let mut cur = ty;
        while self.is_user_type(&cur) {
            if let Some(&asm_id) = self.type_to_asm.get(&cur) {
                let asm = &self.assemblies[asm_id];
                let td = &asm.type_defs[asm.type_by_name[&cur]];
                if (td.field_list..td.field_end).any(|f| asm.field_defs[f - 1].name == n) { return true; }
            }
            cur = self.base_of(&cur).unwrap_or_default();
        }
        types::prop(&cur, n).is_some()
    }

    /// A member of any value, including arrays, strings and collections.
    pub fn member_value(&mut self, v: &Value, n: &str) -> R<Value> {
        if v.ftype() == "System.Dynamic.ExpandoObject" { return crate::dynamic::get(self, v, n); }
        match (v, n) {
            (Value::Str(s), "Length") => Ok(Value::I4(s.encode_utf16().count() as i32)),
            (Value::Obj(_), "Length" | "Count") if !v.is_managed() && v.map(|_| ()).is_none() => Ok(Value::I4(v.items().len() as i32)),
            _ => self.get_member(v, n),
        }
    }

    pub fn eval(&mut self, e: &E, s: &mut Scope) -> R<Value> {
        Ok(match e {
            E::Lit(v) => v.clone(),
            E::Id(_) | E::Member(..) => match self.resolve_x(e, s)? {
                X::Val(v) => v,
                X::Type(n) | X::Name(n) => return Err(format!("The name '{}' does not exist in the current context", n)),
            },
            E::Index(o, i) => {
                let o = self.eval(o, s)?;
                let mut a = Vec::new();
                for x in i { a.push(self.eval(x, s)?); }
                if let (Value::I4(n), false) = (&a[0], o.is_managed()) {
                    if o.is_str() { return Ok(Value::Char(o.to_display_string().encode_utf16().nth(*n as usize).unwrap_or(0))); }
                    let l = o.items();
                    if !l.is_empty() { return l.get(*n as usize).cloned().ok_or(format!("{}System.IndexOutOfRangeException|Index was outside the bounds of the array.", crate::vm::EX)); }
                }
                self.call_method(&o, "get_Item", a)?
            }
            E::Call(f, args) => {
                let mut a = Vec::new();
                for x in args { a.push(self.eval(x, s)?); }
                if let E::Id(n) = &**f {
                    if let Some(d) = s.vars.iter().rev().find(|v| v.0 == *n).map(|v| v.1.clone()) { return Ok(self.invoke_delegate(&d, a)?.unwrap_or(Value::Null)); }
                    if let Some(f) = self.script_func(&s.this, n, a.len()) { let this = s.this.clone(); return self.call_func(&this, &f, a); }
                }
                match &**f {
                    E::Id(n) => match n.as_str() {
                        "Eval" | "Bind" if a.len() <= 2 => {
                            let item = self.web.data_stack.last().cloned().unwrap_or(Value::Null);
                            self.data_eval(&item, &a[0].to_display_string(), a.get(1).map(|f| f.to_display_string()).as_deref())?
                        }
                        "XPath" => { let item = self.web.data_stack.last().cloned().unwrap_or(Value::Null); let x: Option<Arc<crate::xml::Xml>> = item.f("$xml").as_native(); Value::str(x.map(|x| x.eval_text(&a[0].to_display_string())).unwrap_or_default()) }
                        _ => {
                            let t = s.this.clone();
                            let ty = self.type_name(&t);
                            let a = if self.is_user_type(&ty) && self.resolve_virtual(&ty, n, a.len(), None).is_none() { crate::reflect::with_defaults(self, &ty, n, &a).unwrap_or(a) } else { a };
                            self.call_method(&t, n, a)?
                        }
                    },
                    E::Member(o, n) => match self.resolve_x(o, s)? {
                        X::Val(v) => {
                            if v.is_null() { return crate::vm::throw("System.NullReferenceException", "Object reference not set to an instance of an object."); }
                            // A culture as the argument changes nothing for the values that markup prints.
                            if n == "ToString" && (a.is_empty() || !a[0].is_str() && !v.is_managed()) { return Ok(Value::str(self.to_s(&v)?)); }
                            if n == "ToString" { if let Some(t) = crate::format::value(&v, &a[0].to_display_string()) { return Ok(Value::str(t)); } }
                            let known = matches!(n.as_str(), "Sum" | "Max" | "Min" | "Average" | "First" | "FirstOrDefault" | "Last" | "LastOrDefault" | "Single" | "SingleOrDefault" | "Count" | "Any" | "All" | "Skip" | "Take" | "ToList" | "ToArray" | "Distinct" | "Reverse" | "Where" | "Select" | "SelectMany" | "OrderBy" | "OrderByDescending" | "ThenBy" | "ThenByDescending" | "GroupBy" | "Concat" | "Union" | "Except" | "ToDictionary");
                            let linq = known && !v.is_str() && (!v.is_managed() || { let t = self.type_name(&v); v.f_opt("$items").is_some() || self.is_user_type(&t) && self.resolve_virtual(&t, n, a.len(), None).is_none() && self.resolve_virtual(&t, "GetEnumerator", 0, None).is_some() });
                            if linq { let mut all = vec![v]; all.extend(a); return Ok(self.external("System.Linq.Enumerable", n, all, None)?.unwrap_or(Value::Null)); }
                            self.call_method(&v, n, a)?
                        }
                        X::Type(t) if self.is_user_type(&t) => { let (asm_id, m) = self.resolve_virtual(&t, n, a.len(), None).ok_or(format!("'{}' does not contain a definition for '{}'", t, n))?; let ret = self.assemblies[asm_id].method_defs[m].sig.ret_type.clone(); let v = self.exec_method_def(asm_id, m, a)?.unwrap_or(Value::Null); self.coerce(v, &ret) }
                        X::Type(t) => self.external(&t, n, a, None)?.unwrap_or(Value::Null),
                        X::Name(t) => return Err(format!("The name '{}' does not exist in the current context", t)),
                    },
                    _ => { let d = self.eval(f, s)?; self.invoke_delegate(&d, a)?.unwrap_or(Value::Null) }
                }
            }
            E::New(t, args) => { let mut a = Vec::new(); for x in args { a.push(self.eval(x, s)?); } let t = self.find_type(t).ok_or(format!("The type '{}' could not be found", t))?; self.new_object(&t, a)? }
            E::Lambda(names, body) => {
                let (names, body, this, vars) = (names.clone(), body.clone(), s.this.clone(), s.vars.clone());
                crate::vm::host_delegate(names.len(), move |vm, a| {
                    let mut s = Scope { this: this.clone(), vars: vars.iter().cloned().chain(names.iter().cloned().zip(a)).collect(), ..Default::default() };
                    vm.exec(&body, &mut s, &mut |_, _, _| Err("Markup is not possible here".into()))?;
                    Ok(Some(s.ret))
                })
            }
            E::Array(t, items, len) => {
                let mut l = Vec::new();
                for x in items { l.push(self.eval(x, s)?); }
                let ty = if t.is_empty() { l.first().map(|v| self.type_name(v)).unwrap_or("System.Object".into()) } else { self.find_type(t).unwrap_or(t.clone()).into() };
                if let Some(n) = len { let n = self.eval(n, s)?.as_i32().max(0) as usize; let d = self.default_of(&ty); l.resize(n, d); }
                Value::array(&ty, l)
            }
            E::Init(made, list) => {
                let o = self.eval(made, s)?;
                for i in list {
                    match i {
                        Init::Member(n, e) => { let v = self.eval(e, s)?; if !crate::dynamic::set(&o, n, &v) { self.set_member(&o, n, v)?; } }
                        Init::Index(k, e) => { let (k, v) = (self.eval(k, s)?, self.eval(e, s)?); self.call_method(&o, "set_Item", vec![k, v])?; }
                        Init::Item(l) => { let mut a = Vec::new(); for x in l { a.push(self.eval(x, s)?); } self.call_method(&o, "Add", a)?; }
                    }
                }
                o
            }
            E::TypeOf(t) => Value::str(self.find_type(t).ok_or(format!("The type '{}' could not be found", t))?),
            E::Unary(op, x) => {
                let v = self.eval(x, s)?;
                match (op, v) { ('!', v) => Value::Bool(!v.as_bool()), ('-', Value::Dec(d)) => Value::Dec(d.neg()), ('-', v) => arith(Value::I4(0), v, '-')?, (_, v) => v }
            }
            E::Bin(op, l, r) => {
                let a = self.eval(l, s)?;
                match op.as_str() {
                    "&&" => return Ok(Value::Bool(a.as_bool() && self.eval(r, s)?.as_bool())),
                    "||" => return Ok(Value::Bool(a.as_bool() || self.eval(r, s)?.as_bool())),
                    "??" => return if a.is_null() { self.eval(r, s) } else { Ok(a) },
                    _ => {}
                }
                let b = self.eval(r, s)?;
                match op.as_str() {
                    "==" => Value::Bool(a.equals(&b)),
                    "!=" => Value::Bool(!a.equals(&b)),
                    "<" => Value::Bool(a.compare(&b).is_lt()),
                    ">" => Value::Bool(a.compare(&b).is_gt()),
                    "<=" => Value::Bool(a.compare(&b).is_le()),
                    ">=" => Value::Bool(a.compare(&b).is_ge()),
                    "+" if a.is_str() || b.is_str() => { let x = if a.is_null() { String::new() } else { self.to_s(&a)? }; let y = if b.is_null() { String::new() } else { self.to_s(&b)? }; Value::str(x + &y) }
                    o if matches!(a, Value::Dec(_)) || matches!(b, Value::Dec(_)) => {
                        let m = match o { "+" => "op_Addition", "-" => "op_Subtraction", "*" => "op_Multiply", "/" => "op_Division", _ => "op_Modulus" };
                        self.external("System.Decimal", m, vec![a, b], None)?.unwrap_or(Value::Null)
                    }
                    o => arith(a, b, o.chars().next().unwrap())?,
                }
            }
            E::Cond(c, a, b) => { if self.eval(c, s)?.as_bool() { self.eval(a, s)? } else { self.eval(b, s)? } }
            E::Cast(t, x) => { let v = self.eval(x, s)?; match self.find_type(t) { Some(t) if !v.is_managed() && t != "System.Object" && !v.is_str() => self.convert(&v, &t)?, _ => v } }
            E::Is(x, t, is) => { let v = self.eval(x, s)?; let t = self.find_type(t).unwrap_or_default(); let y = self.is_instance(&v, &t); if *is { Value::Bool(y) } else if y { v } else { Value::Null } }
            E::Assign(op, l, r) => {
                let mut v = self.eval(r, s)?;
                if !op.is_empty() { v = self.eval(&E::Bin(op.clone(), l.clone(), Box::new(E::Lit(v))), s)?; }
                self.assign(l, v.clone(), s)?;
                v
            }
            E::Step(l, op, pre) => { let old = self.eval(l, s)?; let new = arith(old.clone(), Value::I4(1), *op)?; self.assign(l, new.clone(), s)?; if *pre { new } else { old } }
        })
    }

    fn assign(&mut self, l: &E, v: Value, s: &mut Scope) -> R<()> {
        match l {
            E::Id(n) => match s.vars.iter_mut().rev().find(|x| x.0 == *n) { Some(x) => { x.1 = v; Ok(()) } None => { let t = s.this.clone(); if t.f_opt(n).is_some() { t.setf(n, v); Ok(()) } else { self.set_member(&t, n, v) } } },
            E::Member(o, n) => { let o = self.eval(o, s)?; if crate::dynamic::set(&o, n, &v) { return Ok(()); } self.set_member(&o, n, v) }
            E::Index(o, i) => { let o = self.eval(o, s)?; let k = self.eval(&i[0], s)?; self.call_method(&o, "set_Item", vec![k, v]).map(|_| ()) }
            _ => Err("Markup code: the left side cannot be assigned".into()),
        }
    }

    pub fn exec(&mut self, st: &S, s: &mut Scope, seg: &mut dyn FnMut(&mut Vm, usize, &mut Scope) -> R<()>) -> R<Flow> {
        let depth = s.vars.len();
        let flow = match st {
            S::Segment(i) => { seg(self, *i, s)?; Flow::Next }
            S::Var(n, e) => { let v = match e { Some(e) => self.eval(e, s)?, None => Value::Null }; s.vars.push((n.clone(), v)); return Ok(Flow::Next); }
            S::Expr(e) => { self.eval(e, s)?; Flow::Next }
            S::If(c, a, b) => if self.eval(c, s)?.as_bool() { self.exec(a, s, seg)? } else if let Some(b) = b { self.exec(b, s, seg)? } else { Flow::Next },
            S::Block(l) => { let mut f = Flow::Next; for x in l { f = self.exec(x, s, seg)?; if f != Flow::Next { break; } } f }
            S::While(c, b) => { let mut f = Flow::Next; while self.eval(c, s)?.as_bool() { match self.exec(b, s, seg)? { Flow::Break => break, Flow::Return => { f = Flow::Return; break; } _ => {} } } f }
            S::For(init, c, step, b) => {
                for x in init { self.exec(x, s, seg)?; }
                let mut f = Flow::Next;
                loop {
                    if let Some(c) = c { if !self.eval(c, s)?.as_bool() { break; } }
                    match self.exec(b, s, seg)? { Flow::Break => break, Flow::Return => { f = Flow::Return; break; } _ => {} }
                    for x in step { self.eval(x, s)?; }
                }
                f
            }
            S::Foreach(n, e, b) => {
                let l = self.eval(e, s)?;
                let mut f = Flow::Next;
                for x in self.iterate(&l)? {
                    s.vars.push((n.clone(), x));
                    let r = self.exec(b, s, seg)?;
                    s.vars.truncate(depth);
                    match r { Flow::Break => break, Flow::Return => { f = Flow::Return; break; } _ => {} }
                }
                f
            }
            S::Break => Flow::Break,
            S::Continue => Flow::Continue,
            S::Return(e) => { if let Some(e) = e { s.ret = self.eval(e, s)?; } Flow::Return }
            S::Throw(e) => { let v = self.eval(e, s)?; return Err(self.raise(v)); }
            S::Using(r, b) => {
                self.exec(r, s, seg)?;
                let held = s.vars.get(depth).map(|v| v.1.clone()).unwrap_or(Value::Null);
                let f = self.exec(b, s, seg);
                if !held.is_null() { self.call_method(&held, "Dispose", vec![])?; }
                f?
            }
        };
        s.vars.truncate(depth);
        Ok(flow)
    }

    /// DataBinder.Eval: a dotted path with optional indexers, plus an optional format string.
    pub fn data_eval(&mut self, item: &Value, path: &str, fmt: Option<&str>) -> R<Value> {
        let mut cur = item.clone();
        for part in path.split('.') {
            let (name, index) = part.split_once('[').map(|(n, i)| (n, Some(i.trim_end_matches(']').trim_matches(['"', '\''])))).unwrap_or((part, None));
            if !name.is_empty() { cur = self.data_member(&cur, name)?; }
            if let Some(i) = index {
                let key = i.parse::<i32>().map(Value::I4).unwrap_or_else(|_| Value::str(i));
                cur = match (&key, cur.is_managed()) { (Value::I4(n), false) => cur.items().get(*n as usize).cloned().unwrap_or(Value::Null), _ => self.call_method(&cur, "get_Item", vec![key])? };
            }
            if cur.is_null() { break; }
        }
        match fmt {
            Some(f) if !f.is_empty() => if cur.is_null() { Ok(Value::str("")) } else { Ok(Value::str(self.string_format(f, &[cur])?)) },
            _ => Ok(cur),
        }
    }

    pub fn data_member(&mut self, item: &Value, name: &str) -> R<Value> {
        if item.is_null() { return Ok(Value::Null); }
        if let Some(v) = crate::bcl::row_get(&if item.has("Row") { item.get("Row") } else { item.clone() }, &Value::str(name)) { return Ok(v); }
        if let Some(x) = item.f("$xml").as_native::<crate::xml::Xml>() { return x.attr(name).map(Value::str).ok_or(format!("{}System.Web.HttpException|DataBinding: '{}' does not contain a property with the name '{}'.", crate::vm::EX, x.name, name)); }
        if let Some(Some(v)) = item.map(|m| m.get(&Value::str(name))) { return Ok(v); }
        // Property names are matched without case, as TypeDescriptor does
        let ty = self.type_name(item);
        if self.is_user_type(&ty) {
            if let Some(p) = self.property_names(&ty).into_iter().find(|p| p.0.eq_ignore_ascii_case(name)) { return self.get_member(item, &p.0); }
            let base = self.framework_base(&ty);
            if types::prop(&base, name).is_none() { return crate::vm::throw("System.Web.HttpException", format!("DataBinding: '{}' does not contain a property with the name '{}'.", ty, name)); }
        }
        match name { "Length" | "Count" => self.member_value(item, name), _ => self.get_member(item, name) }
    }
}