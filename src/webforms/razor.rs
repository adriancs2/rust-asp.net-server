//! Razor views (.cshtml). ASP.NET compiles a view to a class with an `Execute` method. Here the view becomes a class
//! name whose `Execute` is interpreted: markup turns into numbered segments and the C# around them into the same
//! small language that `<% %>` blocks use.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use super::expr::{self, Func, Scope, E, S, SEG};
use super::tree::R;
use crate::value::Value;
use crate::vm::{throw, Vm};

enum Seg {
    Text(String),
    Expr(Arc<E>),
    /// ` name="@value"`: the whole attribute disappears when the value is null or false.
    Attr(String, Arc<E>, String),
}

pub struct View {
    segs: Vec<Seg>,
    body: Vec<S>,
    pub funcs: Vec<Func>,
    inherits: String,
}

const BLOCKS: [&str; 6] = ["if", "foreach", "for", "while", "using", "switch"];
const VOID: [&str; 14] = ["input", "img", "br", "hr", "meta", "link", "area", "base", "col", "embed", "source", "track", "wbr", "param"];

struct Reader { c: Vec<char>, i: usize, code: String, text: String, segs: Vec<Seg>, funcs: Vec<Func>, inherits: String }

impl Reader {
    fn at(&self, s: &str) -> bool { s.chars().enumerate().all(|(k, x)| self.c.get(self.i + k) == Some(&x)) }
    fn peek(&self) -> char { self.c.get(self.i).copied().unwrap_or('\0') }
    fn end(&self) -> bool { self.i >= self.c.len() }
    fn space(&mut self) { while self.peek().is_whitespace() { self.i += 1; } }
    fn err<T>(&self, m: &str) -> R<T> { let line = self.c[..self.i.min(self.c.len())].iter().filter(|c| **c == '\n').count() + 1; Err(format!("Razor view, line {}: {}", line, m)) }
    fn word(&self) -> String { self.c[self.i.min(self.c.len())..].iter().take_while(|c| c.is_alphanumeric() || **c == '_').collect() }
    fn mark(&mut self) { self.code.push_str(&format!("{}{}{}", SEG, self.segs.len() - 1, SEG)); }
    fn flush(&mut self) { if !self.text.is_empty() { let t = std::mem::take(&mut self.text); self.segs.push(Seg::Text(t)); self.mark(); } }
    fn line(&mut self) -> String { let s = self.i; while !self.end() && self.peek() != '\n' { self.i += 1; } let t = self.c[s..self.i].iter().collect(); self.i += 1; t }

    /// Copies a string or character literal of C#.
    fn literal(&mut self) -> R<String> {
        let s = self.i;
        let verbatim = self.peek() == '@';
        if verbatim { self.i += 1; }
        let q = self.peek();
        self.i += 1;
        while !self.end() && self.peek() != q { if self.peek() == '\\' && !verbatim { self.i += 1; } self.i += 1; }
        if self.end() { return self.err("a string is not closed"); }
        self.i += 1;
        Ok(self.c[s..self.i].iter().collect())
    }

    /// Reads from an opening bracket to its partner, both included.
    fn balanced(&mut self) -> R<String> {
        let (s, mut depth) = (self.i, 0);
        while !self.end() {
            match self.peek() {
                '"' | '\'' => { self.literal()?; continue; }
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => { depth -= 1; if depth == 0 { self.i += 1; return Ok(self.c[s..self.i].iter().collect()); } }
                _ => {}
            }
            self.i += 1;
        }
        self.err("a bracket is not closed")
    }

    fn markup(&mut self) -> R<()> {
        while !self.end() { if self.peek() == '@' { self.transition()?; } else { self.text.push(self.peek()); self.i += 1; } }
        self.flush();
        Ok(())
    }

    fn expression(&mut self, src: &str) -> R<()> { let e = expr::parse_expr(src)?; self.flush(); self.segs.push(Seg::Expr(e)); self.mark(); Ok(()) }

    /// `name.member(args)[index]` after an @
    fn implicit(&mut self) -> R<String> {
        let s = self.i;
        self.i += self.word().chars().count();
        loop {
            match self.peek() {
                '(' | '[' => { self.balanced()?; }
                '.' if self.c.get(self.i + 1).map(|c| c.is_alphabetic() || *c == '_').unwrap_or(false) => { self.i += 1; self.i += self.word().chars().count(); }
                _ => return Ok(self.c[s..self.i].iter().collect()),
            }
        }
    }

    /// At an @ in markup.
    fn transition(&mut self) -> R<()> {
        let before = if self.i > 0 { self.c[self.i - 1] } else { ' ' };
        self.i += 1;
        if self.at("@") { self.text.push('@'); self.i += 1; return Ok(()); }
        if self.at("*") { while !self.end() && !self.at("*@") { self.i += 1; } self.i += 2; return Ok(()); }
        if self.at("(") { let e = self.balanced()?; return self.expression(&e); }
        if self.at("{") {
            self.flush();
            // Variables of a code block stay visible in the rest of the view.
            let from = self.code.len();
            self.block()?;
            let inner = self.code[from..].trim().trim_start_matches('{').trim_end_matches('}').to_string();
            self.code.truncate(from);
            self.code.push_str(&inner);
            return Ok(());
        }
        let w = self.word();
        if w.is_empty() || before.is_alphanumeric() { self.text.push('@'); return Ok(()); }
        match w.as_str() {
            "inherits" | "model" => { let l = self.line(); if w == "inherits" { self.inherits = l["inherits".len()..].trim().trim_end_matches(';').to_string(); } Ok(()) }
            "using" if !self.c[self.i + 5..].iter().find(|c| !c.is_whitespace()).map(|c| *c == '(').unwrap_or(false) => { self.line(); Ok(()) }
            "helper" => {
                self.i += w.len();
                self.space();
                let name = self.word();
                self.i += name.chars().count();
                self.space();
                let params = self.balanced()?;
                self.space();
                let keep = (std::mem::take(&mut self.code), std::mem::take(&mut self.text));
                self.block()?;
                let body = std::mem::replace(&mut self.code, keep.0);
                self.text = keep.1;
                self.funcs.push(expr::function(&name, &params, &body, true)?);
                Ok(())
            }
            "functions" => { self.i += w.len(); self.space(); let b = self.balanced()?; self.funcs.extend(expr::parse_script(&b[1..b.len() - 1])?); Ok(()) }
            w if BLOCKS.contains(&w) => { self.flush(); self.statement() }
            _ => { let e = self.implicit()?; self.expression(&e) }
        }
    }

    /// `if (...) { }`, with its else branches, and the other statements that take a block.
    fn statement(&mut self) -> R<()> {
        let w = self.word();
        self.i += w.chars().count();
        self.space();
        let head = self.balanced()?;
        self.code.push_str(&format!("{} {} ", w, head));
        self.space();
        if self.at("{") { self.block()?; } else { self.simple()?; }
        if w == "if" {
            let keep = self.i;
            self.space();
            if self.word() == "else" {
                self.i += 4;
                self.code.push_str(" else ");
                self.space();
                if self.word() == "if" { return self.statement(); }
                return if self.at("{") { self.block() } else { self.simple() };
            }
            self.i = keep;
        }
        Ok(())
    }

    fn simple(&mut self) -> R<()> {
        let s = self.i;
        while !self.end() && self.peek() != ';' {
            match self.peek() { '"' | '\'' => { self.literal()?; } '@' if self.at("@\"") => { self.literal()?; } '(' | '[' | '{' => { self.balanced()?; } '}' => break, _ => self.i += 1 }
        }
        if self.at(";") { self.i += 1; }
        self.code.extend(&self.c[s..self.i]);
        Ok(())
    }

    /// A `{ }` block of C# in which markup may stand where a statement may.
    fn block(&mut self) -> R<()> {
        self.i += 1;
        self.code.push('{');
        loop {
            self.space();
            if self.end() { return self.err("a '}' is missing"); }
            let next = self.c.get(self.i + 1).copied().unwrap_or(' ');
            match self.peek() {
                '}' => { self.i += 1; self.code.push('}'); return Ok(()); }
                '{' => self.block()?,
                '<' if next.is_alphabetic() || next == '!' => { self.element()?; self.text.push('\n'); self.flush(); }
                '@' if next == ':' => { self.i += 2; while !self.end() && self.peek() != '\n' { if self.peek() == '@' { self.transition()?; } else { self.text.push(self.peek()); self.i += 1; } } self.text.push('\n'); self.flush(); }
                '@' => { self.transition()?; self.flush(); }
                '/' if next == '/' => { self.line(); }
                '/' if next == '*' => { while !self.end() && !self.at("*/") { self.i += 1; } self.i += 2; }
                _ if BLOCKS.contains(&self.word().as_str()) => self.statement()?,
                _ => self.simple()?,
            }
        }
    }

    /// One element with everything inside it.
    fn element(&mut self) -> R<()> {
        if self.at("<!") { while !self.end() && !self.at("-->") { self.text.push(self.peek()); self.i += 1; } self.text.push_str("-->"); self.i += 3; return Ok(()); }
        let name: String = self.c[self.i + 1..].iter().take_while(|c| c.is_alphanumeric() || matches!(c, '-' | ':')).collect();
        // <text> only groups content
        let group = name == "text";
        if group { self.i += "<text>".len(); } else {
            let mut quote = None;
            loop {
                if self.end() { return self.err("a tag is not closed"); }
                let ch = self.peek();
                if ch == '@' && matches!(self.c.get(self.i.wrapping_sub(1)), Some('"' | '\'')) && self.c.get(self.i.wrapping_sub(2)) == Some(&'=') && !self.at("@@") {
                    let q = self.c[self.i - 1];
                    let save = self.i;
                    self.i += 1;
                    let e = if self.at("(") { self.balanced()? } else { self.implicit()? };
                    if self.peek() == q && !e.is_empty() {
                        let cut = self.text.rfind(|c: char| c.is_whitespace()).unwrap_or(0);
                        let head = self.text.split_off(cut);
                        self.flush();
                        self.segs.push(Seg::Attr(head, expr::parse_expr(&e)?, q.to_string()));
                        self.mark();
                        self.i += 1;
                        quote = None;
                        continue;
                    }
                    self.i = save;
                }
                if ch == '@' { self.transition()?; continue; }
                self.text.push(ch);
                self.i += 1;
                match (quote, ch) {
                    (Some(q), c) if c == q => quote = None,
                    (None, '"' | '\'') => quote = Some(ch),
                    (None, '>') => { if self.c[self.i - 2] == '/' || VOID.contains(&name.to_ascii_lowercase().as_str()) { return Ok(()); } break; }
                    _ => {}
                }
            }
        }
        let raw = matches!(name.to_ascii_lowercase().as_str(), "script" | "style");
        loop {
            if self.end() { return self.err(&format!("the '{}' element is not closed", name)); }
            if self.at("</") {
                let n: String = self.c[self.i + 2..].iter().take_while(|c| c.is_alphanumeric() || matches!(c, '-' | ':')).collect();
                let same = n.eq_ignore_ascii_case(&name);
                while !self.end() && self.peek() != '>' { if !(same && group) { self.text.push(self.peek()); } self.i += 1; }
                self.i += 1;
                if !(same && group) { self.text.push('>'); }
                if same { return Ok(()); }
            } else if !raw && self.peek() == '<' && self.c.get(self.i + 1).map(|c| c.is_alphabetic() || *c == '!').unwrap_or(false) { self.element()?; }
            else if self.peek() == '@' { self.transition()?; }
            else { self.text.push(self.peek()); self.i += 1; }
        }
    }
}

pub fn parse(src: &str) -> R<View> {
    let mut r = Reader { c: src.trim_start_matches('\u{feff}').chars().collect(), i: 0, code: String::new(), text: String::new(), segs: vec![], funcs: vec![], inherits: String::new() };
    r.markup()?;
    let body = expr::parse_blocks(&[Ok(std::mem::take(&mut r.code))])?;
    Ok(View { segs: r.segs, body, funcs: r.funcs, inherits: r.inherits })
}

pub fn html(s: String) -> Value { Value::managed("System.Web.HtmlString").with("Value", Value::str(s)) }

impl View {
    /// Writes one segment. Text is encoded unless it is marked as HTML.
    pub fn emit(&self, vm: &mut Vm, i: usize, s: &mut Scope, out: &mut String) -> R<()> {
        fn show(vm: &mut Vm, v: &Value) -> R<String> {
            if v.is_null() { return Ok(String::new()); }
            if v.ftype() == "System.Web.HtmlString" { return Ok(v.gs("Value")); }
            let ty = vm.type_name(v);
            if vm.is_user_type(&ty) && vm.is_type(&ty, "System.Web.IHtmlString") { return Ok(vm.call_method(v, "ToHtmlString", vec![])?.to_display_string()); }
            Ok(super::render::eh(&vm.to_s(v)?))
        }
        match &self.segs[i] {
            Seg::Text(t) => out.push_str(t),
            Seg::Expr(e) => { let v = vm.eval(e, s)?; out.push_str(&show(vm, &v)?); }
            Seg::Attr(head, e, tail) => {
                let v = vm.eval(e, s)?.unzero();
                if v.is_null() || matches!(v, Value::Bool(false)) { return Ok(()); }
                out.push_str(head);
                if let Value::Bool(true) = v { out.push_str(head.trim().split('=').next().unwrap_or("")); } else { out.push_str(&show(vm, &v)?); }
                out.push_str(tail);
            }
        }
        Ok(())
    }
}

fn load(vm: &Vm, vpath: &str) -> R<Arc<View>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (SystemTime, Arc<View>)>>> = OnceLock::new();
    let file = super::services::map(vm, vpath);
    let Ok(time) = std::fs::metadata(&file).and_then(|m| m.modified()) else { return throw("System.Web.HttpException", format!("The file '{}' does not exist.", vpath)) };
    let cache = CACHE.get_or_init(Default::default);
    if let Some((t, v)) = cache.lock().unwrap().get(vpath) { if *t == time { return Ok(v.clone()); } }
    let src = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let v = Arc::new(parse(&src).or_else(|e| throw("System.Web.HttpParseException", format!("{} ({})", e, vpath)))?);
    cache.lock().unwrap().insert(vpath.into(), (time, v.clone()));
    Ok(v)
}

/// BuildManager.GetCompiledType for a view: registers a class name that derives from the @inherits class.
pub fn compiled_type(vm: &mut Vm, vpath: &str) -> R<Value> {
    let view = load(vm, vpath)?;
    let name = format!("ASP._Page_{}", vpath.trim_start_matches(['~', '/']).replace(|c: char| !c.is_alphanumeric(), "_"));
    if !vm.is_user_type(&name) {
        let (base, args) = match view.inherits.split_once('<') {
            Some((b, a)) => { let args: Vec<String> = a.trim_end_matches('>').split(',').map(|t| vm.find_type(t.trim()).unwrap_or("System.Object".into())).collect(); (format!("{}`{}", b.trim(), args.len()), args) }
            None if view.inherits.is_empty() => ("System.Web.WebPages.WebPage".to_string(), vec![]),
            None => (view.inherits.clone(), vec![]),
        };
        if !vm.ensure_type(&base) { return throw("System.Web.HttpCompileException", format!("The type '{}' could not be found ({}).", base, vpath)); }
        vm.add_script_type(&name, &base, args, vpath);
    }
    Ok(Value::str(name))
}

/// The Execute method of a view.
pub fn execute(vm: &mut Vm, page: &Value, vpath: &str) -> R<()> {
    let view = load(vm, vpath)?;
    page.setf("$$razor", Value::native(view.clone()));
    let mut scope = Scope { this: page.clone(), ..Default::default() };
    let mut out = String::new();
    for st in &view.body {
        if vm.exec(st, &mut scope, &mut |vm, i, s| view.emit(vm, i, s, &mut out))? == expr::Flow::Return { break; }
    }
    vm.call_method(page, "WriteLiteral", vec![Value::str(out)]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_code_and_markup() {
        let v = parse("@inherits A.B<dynamic>\n<ul>@if (x > 1) { <li class=\"@c\">a@b.c @@ @n.M(\"}\")</li> } else { <text>none</text> }</ul>\n@helper H(IEnumerable<int> p) { foreach (var i in p) { <b>@i</b> } }").unwrap();
        assert_eq!(v.inherits, "A.B<dynamic>");
        assert_eq!((v.funcs.len(), v.funcs[0].name.as_str(), v.funcs[0].params.as_slice()), (1, "H", ["p".to_string()].as_slice()));
        let texts: Vec<&str> = v.segs.iter().filter_map(|s| if let Seg::Text(t) = s { Some(t.as_str()) } else { None }).collect();
        assert!(texts.contains(&"<ul>") && texts.iter().any(|t| t.contains("a@b.c @ ")) && texts.contains(&"none\n"));
        assert!(v.segs.iter().any(|s| matches!(s, Seg::Attr(h, _, _) if h == " class=\"")));
    }
}
