//! System.Text.RegularExpressions: a backtracking matcher with .NET syntax. The `regex` crate has no lookaround,
//! backreferences or atomic groups, which .NET code uses freely. Works on UTF-16 units, as .NET does.
use rustc_hash::FxHashMap as HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::bcl::Ret;
use crate::value::{ObjData, Value};
use crate::vm::{throw, Vm};

const IGNORE_CASE: i32 = 1;
const MULTILINE: i32 = 2;
const EXPLICIT: i32 = 4;
const SINGLELINE: i32 = 16;
const SPACED: i32 = 32;

#[derive(Debug, Clone)]
enum Item { Range(u16, u16), Digit(bool), Word(bool), Space(bool), Prop(String, bool) }

#[derive(Debug, Clone)]
struct Set { items: Vec<Item>, neg: bool, ic: bool, minus: Option<Box<Set>> }

#[derive(Debug, Clone)]
enum Node {
    Char(u16, bool),
    Set(Set),
    Any(bool),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Group(Box<Node>, usize),
    /// `(?<push-pop>...)`: takes the last capture of `pop` away; `push` receives the text since then.
    Balance(Box<Node>, Option<usize>, usize),
    Repeat { node: Box<Node>, min: usize, max: usize, greedy: bool },
    Look { node: Box<Node>, ahead: bool, neg: bool },
    Atomic(Box<Node>),
    Back(usize, bool),
    /// `(?(n)yes|no)`
    If(usize, Box<Node>, Box<Node>),
    Start, StartLine, End, EndLine, EndZ, Boundary(bool), Last,
}

pub struct Re {
    root: Node,
    pub names: Vec<String>, // by group number
}

pub type Caps = Vec<Vec<(usize, usize)>>;

struct St { caps: Caps, last: usize }

fn low(c: u16) -> u16 {
    if c < 128 { return if (65..=90).contains(&c) { c + 32 } else { c }; }
    char::from_u32(c as u32).and_then(|c| { let mut l = c.to_lowercase(); let f = l.next(); if l.next().is_some() { None } else { f } }).map(|c| c as u32 as u16).unwrap_or(c)
}
fn ch(c: u16) -> char { char::from_u32(c as u32).unwrap_or('\u{FFFD}') }
fn is_word(c: u16) -> bool { let c = ch(c); c.is_alphanumeric() || c == '_' }

impl Set {
    fn has(&self, c: u16) -> bool {
        let one = |c: u16| self.items.iter().any(|i| match i {
            Item::Range(a, b) => (*a..=*b).contains(&c),
            Item::Digit(n) => ch(c).is_ascii_digit() != *n,
            Item::Word(n) => is_word(c) != *n,
            Item::Space(n) => ch(c).is_whitespace() != *n,
            Item::Prop(p, n) => prop(p, ch(c)) != *n,
        });
        let hit = one(c) || self.ic && (one(low(c)) || ch(c).to_uppercase().next().map(|u| one(u as u32 as u16)).unwrap_or(false));
        hit != self.neg && !self.minus.as_ref().map(|m| m.has(c)).unwrap_or(false)
    }
}

fn prop(p: &str, c: char) -> bool {
    match p {
        "L" => c.is_alphabetic(), "Lu" => c.is_uppercase(), "Ll" => c.is_lowercase(),
        "N" => c.is_numeric(), "Nd" => c.is_ascii_digit(),
        "P" => c.is_ascii_punctuation() && !matches!(c, '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~') || matches!(c, '«' | '»' | '–' | '—' | '‘' | '’' | '“' | '”' | '…'),
        "S" => matches!(c, '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~'),
        "Z" | "Zs" => c == ' ' || c == '\u{A0}' || c == '\u{3000}' || ('\u{2000}'..='\u{200A}').contains(&c),
        "C" | "Cc" => c.is_control(),
        "M" | "Mn" => ('\u{300}'..='\u{36F}').contains(&c),
        _ => false,
    }
}

// ---- Parser ----

const NAMED: usize = 100_000; // temporary numbers of named groups

struct Parser<'a> { p: &'a [u16], i: usize, opts: i32, count: usize, named: Vec<String> }

impl Parser<'_> {
    fn peek(&self) -> Option<char> { self.p.get(self.i).map(|c| ch(*c)) }
    fn at(&self, s: &str) -> bool { s.encode_utf16().enumerate().all(|(k, c)| self.p.get(self.i + k) == Some(&c)) }
    fn eat(&mut self, s: &str) -> bool { let ok = self.at(s); if ok { self.i += s.encode_utf16().count(); } ok }
    fn on(&self, o: i32) -> bool { self.opts & o != 0 }
    fn until(&mut self, end: char) -> Result<String, String> {
        let from = self.i;
        while let Some(c) = self.peek() { self.i += 1; if c == end { return Ok(String::from_utf16_lossy(&self.p[from..self.i - 1])); } }
        Err(format!("Missing '{}'.", end))
    }
    fn named_id(&mut self, n: &str) -> usize {
        if let Ok(k) = n.parse::<usize>() { self.count = self.count.max(k); return k; }
        match self.named.iter().position(|x| x == n) { Some(k) => NAMED + k, None => { self.named.push(n.into()); NAMED + self.named.len() - 1 } }
    }

    fn alt(&mut self) -> Result<Node, String> {
        let mut all = vec![self.cat()?];
        while self.eat("|") { all.push(self.cat()?); }
        Ok(if all.len() == 1 { all.remove(0) } else { Node::Alt(all) })
    }

    fn cat(&mut self) -> Result<Node, String> {
        let mut out = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' { break; }
            if self.on(SPACED) {
                if c.is_whitespace() { self.i += 1; continue; }
                if c == '#' { while let Some(c) = self.peek() { self.i += 1; if c == '\n' { break; } } continue; }
            }
            let Some(atom) = self.atom(c)? else { continue };
            out.push(self.quantify(atom)?);
        }
        Ok(if out.len() == 1 { out.remove(0) } else { Node::Cat(out) })
    }

    fn quantify(&mut self, mut node: Node) -> Result<Node, String> {
        loop {
            if self.on(SPACED) { while self.peek().map(|c| c.is_whitespace()).unwrap_or(false) { self.i += 1; } }
            let (min, max) = match self.peek() {
                Some('*') => (0, usize::MAX), Some('+') => (1, usize::MAX), Some('?') => (0, 1),
                Some('{') => {
                    let from = self.i;
                    let body = { self.i += 1; self.until('}').unwrap_or_default() };
                    let (a, b) = body.split_once(',').map(|(a, b)| (a, Some(b))).unwrap_or((&body, None));
                    match (a.parse::<usize>(), b) {
                        (Ok(a), None) => { self.i -= 1; (a, a) }
                        (Ok(a), Some("")) => { self.i -= 1; (a, usize::MAX) }
                        (Ok(a), Some(b)) if b.parse::<usize>().is_ok() => { self.i -= 1; (a, b.parse().unwrap()) }
                        _ => { self.i = from; return Ok(node); }
                    }
                }
                _ => return Ok(node),
            };
            self.i += 1;
            let greedy = !self.eat("?");
            node = Node::Repeat { node: Box::new(node), min, max, greedy };
        }
    }

    fn atom(&mut self, c: char) -> Result<Option<Node>, String> {
        let ic = self.on(IGNORE_CASE);
        self.i += 1;
        Ok(Some(match c {
            '.' => Node::Any(self.on(SINGLELINE)),
            '^' => if self.on(MULTILINE) { Node::StartLine } else { Node::Start },
            '$' => if self.on(MULTILINE) { Node::EndLine } else { Node::End },
            '[' => Node::Set(self.set()?),
            '(' => return self.group(),
            '\\' => self.escape()?,
            '*' | '+' | '?' => return Err("Quantifier {x,y} following nothing.".into()),
            _ => { let u = self.p[self.i - 1]; Node::Char(if ic { low(u) } else { u }, ic) }
        }))
    }

    fn close(&mut self) -> Result<(), String> { if self.eat(")") { Ok(()) } else { Err("Not enough )'s.".into()) } }

    fn group(&mut self) -> Result<Option<Node>, String> {
        let saved = self.opts;
        let node = if self.eat("?#") { self.until(')')?; return Ok(None); }
        else if self.eat("?:") { self.alt()? }
        else if self.eat("?=") { Node::Look { node: Box::new(self.alt()?), ahead: true, neg: false } }
        else if self.eat("?!") { Node::Look { node: Box::new(self.alt()?), ahead: true, neg: true } }
        else if self.eat("?<=") { Node::Look { node: Box::new(self.alt()?), ahead: false, neg: false } }
        else if self.eat("?<!") { Node::Look { node: Box::new(self.alt()?), ahead: false, neg: true } }
        else if self.eat("?>") { Node::Atomic(Box::new(self.alt()?)) }
        else if self.at("?<") || self.at("?'") || self.at("?P<") {
            if self.at("?P<") { self.i += 1; }
            let end = if self.at("?'") { '\'' } else { '>' };
            self.i += 2;
            let n = self.until(end)?;
            if let Some((push, pop)) = n.split_once('-') {
                let push = if push.is_empty() { None } else { Some(self.named_id(push)) };
                let pop = self.named_id(pop);
                Node::Balance(Box::new(self.alt()?), push, pop)
            } else {
                let id = self.named_id(&n);
                Node::Group(Box::new(self.alt()?), id)
            }
        } else if self.eat("?(") {
            let n = self.until(')')?;
            let id = self.named_id(&n);
            let (a, b) = match self.alt()? { Node::Alt(mut v) if v.len() == 2 => { let b = v.remove(1); (v.remove(0), b) } n => (n, Node::Cat(vec![])) };
            Node::If(id, Box::new(a), Box::new(b))
        } else if self.eat("?") {
            let mut set = true;
            loop {
                let c = self.peek().ok_or("Unrecognized grouping construct.")?;
                self.i += 1;
                let bit = match c { 'i' => IGNORE_CASE, 'm' => MULTILINE, 'n' => EXPLICIT, 's' => SINGLELINE, 'x' => SPACED, '-' => { set = false; continue; } '+' => { set = true; continue; } ')' => return Ok(None), ':' => break, _ => return Err("Unrecognized grouping construct.".into()) };
                if set { self.opts |= bit } else { self.opts &= !bit }
            }
            self.alt()?
        } else if self.on(EXPLICIT) { self.alt()? } else {
            self.count += 1;
            let id = self.count;
            Node::Group(Box::new(self.alt()?), id)
        };
        self.opts = saved;
        self.close()?;
        // A quantifier applies to the whole group, also when it holds a single item.
        Ok(Some(match node { Node::Cat(_) | Node::Group(..) | Node::Balance(..) | Node::Look { .. } | Node::Atomic(_) | Node::Alt(_) | Node::If(..) => node, n => Node::Cat(vec![n]) }))
    }

    fn hex(&mut self, n: usize) -> Result<u16, String> {
        let t = String::from_utf16_lossy(self.p.get(self.i..self.i + n).ok_or("Insufficient hexadecimal digits.")?);
        self.i += n;
        u16::from_str_radix(&t, 16).map_err(|_| "Insufficient hexadecimal digits.".into())
    }

    /// A character escape shared by patterns and classes.
    fn literal(&mut self, c: char) -> Result<u16, String> {
        Ok(match c { 'n' => 10, 'r' => 13, 't' => 9, 'f' => 12, 'v' => 11, 'a' => 7, 'e' => 27, '0' => 0, 'x' => self.hex(2)?, 'u' => self.hex(4)?, 'c' => { let u = self.p.get(self.i).copied().unwrap_or(64); self.i += 1; u & 31 } c => c as u32 as u16 })
    }

    fn class(&mut self, c: char) -> Result<Option<Item>, String> {
        Ok(Some(match c {
            'd' => Item::Digit(false), 'D' => Item::Digit(true), 'w' => Item::Word(false), 'W' => Item::Word(true), 's' => Item::Space(false), 'S' => Item::Space(true),
            'p' | 'P' => { if !self.eat("{") { return Err("Malformed \\p{X} character escape.".into()); } Item::Prop(self.until('}')?, c == 'P') }
            _ => return Ok(None),
        }))
    }

    fn escape(&mut self) -> Result<Node, String> {
        let c = self.peek().ok_or("Illegal \\ at end of pattern.")?;
        self.i += 1;
        let ic = self.on(IGNORE_CASE);
        if let Some(item) = self.class(c)? { return Ok(Node::Set(Set { items: vec![item], neg: false, ic: false, minus: None })); }
        Ok(match c {
            'b' => Node::Boundary(true), 'B' => Node::Boundary(false), 'A' => Node::Start, 'Z' => Node::End, 'z' => Node::EndZ, 'G' => Node::Last,
            'k' => { let end = if self.eat("<") { '>' } else { self.i += 1; '\'' }; let n = self.until(end)?; Node::Back(self.named_id(&n), ic) }
            '1'..='9' => { let mut n = c as usize - 48; while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) { if n * 10 + d as usize > self.count { break; } n = n * 10 + d as usize; self.i += 1; } Node::Back(n, ic) }
            _ => { let u = self.literal(c)?; Node::Char(if ic { low(u) } else { u }, ic) }
        })
    }

    fn set(&mut self) -> Result<Set, String> {
        let mut s = Set { neg: self.eat("^"), items: vec![], ic: self.on(IGNORE_CASE), minus: None };
        let mut first = true;
        loop {
            let c = self.peek().ok_or("Unterminated [] set.")?;
            self.i += 1;
            if c == ']' && !first { return Ok(s); }
            first = false;
            if c == '-' && self.at("[") { self.i += 1; s.minus = Some(Box::new(self.set()?)); continue; }
            let a = if c == '\\' {
                let e = self.peek().ok_or("Illegal \\ at end of pattern.")?;
                self.i += 1;
                if let Some(item) = self.class(e)? { s.items.push(item); continue; }
                if e == 'b' { 8 } else { self.literal(e)? }
            } else { self.p[self.i - 1] };
            if self.at("-") && self.p.get(self.i + 1).map(|c| *c != ']' as u16 && *c != '[' as u16).unwrap_or(false) {
                self.i += 1;
                let mut b = self.p[self.i];
                self.i += 1;
                if b == '\\' as u16 {
                    let e = ch(self.p[self.i]);
                    self.i += 1;
                    if let Some(item) = self.class(e)? { s.items.extend([Item::Range(a, a), Item::Range(45, 45), item]); continue; }
                    b = self.literal(e)?;
                }
                if b < a { return Err("[x-y] range in reverse order.".into()); }
                s.items.push(Item::Range(a, b));
            } else { s.items.push(Item::Range(a, a)); }
        }
    }
}

fn renumber(n: &mut Node, count: usize) {
    let fix = |g: &mut usize| if *g >= NAMED { *g = *g - NAMED + count + 1; };
    match n {
        Node::Cat(v) | Node::Alt(v) => v.iter_mut().for_each(|x| renumber(x, count)),
        Node::Group(x, g) => { fix(g); renumber(x, count) }
        Node::Balance(x, push, pop) => { if let Some(p) = push { fix(p); } fix(pop); renumber(x, count) }
        Node::Back(g, _) => fix(g),
        Node::If(g, a, b) => { fix(g); renumber(a, count); renumber(b, count) }
        Node::Repeat { node, .. } | Node::Look { node, .. } | Node::Atomic(node) => renumber(node, count),
        _ => {}
    }
}

// ---- Matcher ----

type Next<'a> = &'a mut dyn FnMut(usize, &mut St) -> bool;

fn single(n: &Node, c: u16) -> Option<bool> {
    Some(match n { Node::Char(x, ic) => *x == if *ic { low(c) } else { c }, Node::Set(s) => s.has(c), Node::Any(all) => *all || c != 10, _ => return None })
}

fn run(n: &Node, t: &[u16], i: usize, st: &mut St, k: Next) -> bool {
    match n {
        Node::Char(..) | Node::Set(_) | Node::Any(_) => i < t.len() && single(n, t[i]).unwrap() && k(i + 1, st),
        Node::Cat(v) => cat(v, t, i, st, k),
        Node::Alt(v) => v.iter().any(|x| run(x, t, i, st, k)),
        Node::Group(x, g) => run(x, t, i, st, &mut |j, st| { st.caps[*g].push((i, j)); let ok = k(j, st); if !ok { st.caps[*g].pop(); } ok }),
        Node::Balance(x, push, pop) => run(x, t, i, st, &mut |j, st| {
            let Some(c) = st.caps[*pop].pop() else { return false };
            if let Some(p) = push { st.caps[*p].push((c.1.min(i), i)); }
            let ok = k(j, st);
            if !ok { if let Some(p) = push { st.caps[*p].pop(); } st.caps[*pop].push(c); }
            ok
        }),
        Node::Repeat { node, min, max, greedy } => {
            if single(node, 0).is_some() {
                let ok = |p: usize| p < t.len() && single(node, t[p]).unwrap();
                let mut n = 0;
                while n < *min { if !ok(i + n) { return false; } n += 1; }
                if !*greedy {
                    loop { if k(i + n, st) { return true; } if n >= *max || !ok(i + n) { return false; } n += 1; }
                }
                while n < *max && ok(i + n) { n += 1; }
                loop { if k(i + n, st) { return true; } if n == *min { return false; } n -= 1; }
            }
            repeat(node, *min, *max, *greedy, 0, t, i, st, k)
        }
        Node::Look { node, ahead, neg } => {
            let saved = st.caps.clone();
            let ok = if *ahead { run(node, t, i, st, &mut |_, _| true) } else { (0..=i).rev().any(|s| run(node, t, s, st, &mut |j, _| j == i)) };
            if *neg || !ok { st.caps = saved.clone(); }
            if ok == *neg { return false; }
            let done = k(i, st);
            if !done { st.caps = saved; }
            done
        }
        Node::Atomic(x) => {
            let saved = st.caps.clone();
            let mut end = None;
            if !run(x, t, i, st, &mut |j, _| { end = Some(j); true }) { return false; }
            let done = k(end.unwrap(), st);
            if !done { st.caps = saved; }
            done
        }
        Node::Back(g, ic) => {
            let Some(&(a, b)) = st.caps.get(*g).and_then(|c| c.last()) else { return false };
            let len = b - a;
            i + len <= t.len() && (0..len).all(|x| if *ic { low(t[a + x]) == low(t[i + x]) } else { t[a + x] == t[i + x] }) && k(i + len, st)
        }
        Node::If(g, a, b) => { let yes = st.caps.get(*g).map(|c| !c.is_empty()).unwrap_or(false); run(if yes { a } else { b }, t, i, st, k) }
        Node::Start => i == 0 && k(i, st),
        Node::StartLine => (i == 0 || t[i - 1] == 10) && k(i, st),
        Node::End => (i == t.len() || i + 1 == t.len() && t[i] == 10) && k(i, st),
        Node::EndLine => (i == t.len() || t[i] == 10) && k(i, st),
        Node::EndZ => i == t.len() && k(i, st),
        Node::Last => i == st.last && k(i, st),
        Node::Boundary(want) => { let a = i > 0 && is_word(t[i - 1]); let b = i < t.len() && is_word(t[i]); (a != b) == *want && k(i, st) }
    }
}

fn cat(v: &[Node], t: &[u16], i: usize, st: &mut St, k: Next) -> bool {
    match v.split_first() {
        None => k(i, st),
        Some((x, [])) => run(x, t, i, st, k),
        Some((x, rest)) => run(x, t, i, st, &mut |j, st| cat(rest, t, j, st, k)),
    }
}

#[allow(clippy::too_many_arguments)]
fn repeat(n: &Node, min: usize, max: usize, greedy: bool, done: usize, t: &[u16], i: usize, st: &mut St, k: Next) -> bool {
    if done >= min && !greedy && k(i, st) { return true; }
    // An empty pass past the minimum would repeat forever.
    if done < max && run(n, t, i, st, &mut |j, st| (j != i || done < min) && repeat(n, min, max, greedy, done + 1, t, j, st, k)) { return true; }
    done >= min && greedy && k(i, st)
}

impl Re {
    pub fn new(pattern: &str, opts: i32) -> Result<Re, String> {
        let p: Vec<u16> = pattern.encode_utf16().collect();
        let mut q = Parser { p: &p, i: 0, opts, count: 0, named: vec![] };
        let mut root = q.alt()?;
        if q.i < p.len() { return Err("Too many )'s.".into()); }
        renumber(&mut root, q.count);
        let names = (0..=q.count).map(|n| n.to_string()).chain(q.named.iter().cloned()).collect();
        Ok(Re { root, names })
    }

    pub fn cached(pattern: &str, opts: i32) -> Result<Arc<Re>, String> {
        static CACHE: OnceLock<Mutex<HashMap<(String, i32), Arc<Re>>>> = OnceLock::new();
        let mut c = CACHE.get_or_init(Default::default).lock().unwrap();
        if let Some(r) = c.get(&(pattern.to_string(), opts)) { return Ok(r.clone()); }
        let r = Arc::new(Re::new(pattern, opts)?);
        if c.len() > 2000 { c.clear(); }
        c.insert((pattern.into(), opts), r.clone());
        Ok(r)
    }

    /// The first match at or after `from`. Group 0 is the whole match.
    pub fn find(&self, t: &[u16], from: usize) -> Option<Caps> {
        for i in from..=t.len() {
            let mut st = St { caps: vec![vec![]; self.names.len()], last: from };
            let mut end = 0;
            if run(&self.root, t, i, &mut st, &mut |j, _| { end = j; true }) {
                st.caps[0] = vec![(i, end)];
                return Some(st.caps);
            }
        }
        None
    }

    pub fn all(&self, t: &[u16]) -> Vec<Caps> {
        let (mut out, mut at) = (Vec::new(), 0);
        while let Some(c) = self.find(t, at) {
            let (a, b) = c[0][0];
            at = if b == a { b + 1 } else { b };
            out.push(c);
            if at > t.len() { break; }
        }
        out
    }

    pub fn is_match(&self, s: &str) -> bool { self.find(&s.encode_utf16().collect::<Vec<_>>(), 0).is_some() }

    fn group(&self, name: &str) -> Option<usize> { self.names.iter().position(|n| n == name) }

    /// Expands `$1`, `${name}`, `$&`, `$$` in a replacement text.
    fn expand(&self, rep: &[u16], t: &[u16], c: &Caps, out: &mut Vec<u16>) {
        let mut i = 0;
        while i < rep.len() {
            if rep[i] != 36 || i + 1 >= rep.len() { out.push(rep[i]); i += 1; continue; }
            let rest = String::from_utf16_lossy(&rep[i + 1..]);
            let (g, len) = if rest.starts_with('$') { out.push(36); i += 2; continue; }
            else if rest.starts_with('&') { (Some(0), 1) }
            else if let Some(n) = rest.strip_prefix('{').and_then(|r| r.split_once('}')).map(|x| x.0) { (self.group(n), n.encode_utf16().count() + 2) }
            else {
                let d: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                (0..d.len()).rev().find_map(|k| d[..=k].parse::<usize>().ok().filter(|n| *n < c.len()).map(|n| (Some(n), k + 1))).unwrap_or((None, 0))
            };
            match g { Some(g) => { if let Some(&(a, b)) = c[g].last() { out.extend_from_slice(&t[a..b]); } i += 1 + len; } None => { out.push(36); i += 1; } }
        }
    }
}

// ---- Shims ----

const NS: &str = "System.Text.RegularExpressions.";

fn piece(t: &[u16], class: &str, at: Option<(usize, usize)>) -> Value {
    let v = Value::managed(&format!("{}{}", NS, class));
    let (a, b) = at.unwrap_or((0, 0));
    v.setf("$ok", Value::Bool(at.is_some()));
    v.setf("$index", Value::I4(a as i32));
    v.setf("$length", Value::I4((b - a) as i32));
    v.setf("$value", Value::str(String::from_utf16_lossy(&t[a..b])));
    v
}

fn match_value(re: &Arc<Re>, t: &Arc<Vec<u16>>, c: Option<&Caps>) -> Value {
    let v = piece(t, "Match", c.map(|c| c[0][0]));
    let groups: Vec<Value> = c.map(|c| c.iter().enumerate().map(|(i, l)| {
        let g = piece(t, "Group", l.last().copied());
        g.setf("$name", Value::str(re.names[i].as_str()));
        g.setf("$items", Value::list(l.iter().map(|x| piece(t, "Capture", Some(*x))).collect()));
        g
    }).collect()).unwrap_or_default();
    v.setf("$groups", Value::list(groups));
    v.setf("$re", Value::native(re.clone()));
    v.setf("$text", Value::native(t.clone()));
    v
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
    let some = |v: Value| Some(Ok(Some(v)));
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let compile = |p: &str, o: i32| Re::cached(p, o & 0x37).map_err(|e| throw::<()>("System.ArgumentException", format!("parsing \"{}\" - {}", p, e)).unwrap_err());
    let short = class.strip_prefix(NS)?;
    let this = args.first().cloned().unwrap_or(Value::Null);
    if short == "Regex" {
        if name == "Escape" {
            return some(Value::str(s(0).chars().flat_map(|c| match c { '\n' => vec!['\\', 'n'], '\r' => vec!['\\', 'r'], '\t' => vec!['\\', 't'], '\\' | '*' | '+' | '?' | '|' | '{' | '[' | '(' | ')' | '^' | '$' | '.' | '#' | ' ' => vec!['\\', c], c => vec![c] }).collect::<String>()));
        }
        if name == ".ctor" {
            let o = args.get(2).map(|v| v.as_i32()).unwrap_or(0);
            tri!(compile(&s(1), o));
            let r = if this.is_managed() { this.clone() } else { Value::managed(class) };
            r.setf("pattern", args[1].clone());
            r.setf("$options", Value::I4(o));
            return if this.is_managed() { Some(Ok(None)) } else { some(r) };
        }
        // Instance: (this, input, ...). Static: (input, pattern, ..., options).
        let inst = this.is_managed();
        let (input, pat) = if inst { (s(1), this.f("pattern").to_display_string()) } else { (s(0), s(1)) };
        let is_opt = |v: &Value| matches!(v, Value::I4(_) | Value::Enum(..));
        let is_timespan = |v: &Value| matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::TimeSpan(_)));
        let from = if name == "Replace" { 3 } else { 2 };
        let opts = if inst { this.f("$options").as_i32() } else { args.iter().skip(from).find(|v| is_opt(v) && !is_timespan(v)).map(|v| v.as_i32()).unwrap_or(0) };
        if name == "ToString" { return some(Value::str(pat)); }
        if name == "get_Options" { return some(Value::I4(opts)); }
        if args.get(if inst { 1 } else { 0 }).map(|v| v.is_null()).unwrap_or(false) { return Some(throw("System.ArgumentNullException", "Value cannot be null.\r\nParameter name: input")); }
        let re = tri!(compile(&pat, opts));
        let t: Arc<Vec<u16>> = Arc::new(input.encode_utf16().collect());
        let start = if inst { args.get(2).filter(|v| is_opt(v)).map(|v| v.as_i32().max(0) as usize).unwrap_or(0) } else { 0 };
        return match name {
            "IsMatch" => some(Value::Bool(re.find(&t, start).is_some())),
            "Match" => { let c = re.find(&t, start); some(match_value(&re, &t, c.as_ref())) }
            "Matches" => { let v = Value::managed("System.Text.RegularExpressions.MatchCollection"); v.setf("$items", Value::list(re.all(&t).iter().map(|c| match_value(&re, &t, Some(c))).collect())); some(v) }
            "Split" => {
                let (mut out, mut at) = (Vec::new(), 0);
                let mut left = args.get(2).filter(|_| inst).map(|v| v.as_i32()).filter(|n| *n > 0).unwrap_or(i32::MAX);
                for c in re.all(&t) {
                    left -= 1;
                    if left == 0 { break; }
                    let (a, b) = c[0][0];
                    out.push(String::from_utf16_lossy(&t[at..a]));
                    out.extend(c[1..].iter().filter_map(|g| g.last()).map(|&(a, b)| String::from_utf16_lossy(&t[a..b])));
                    at = b;
                }
                out.push(String::from_utf16_lossy(&t[at..]));
                some(Value::array("System.String", out.into_iter().map(Value::str).collect()))
            }
            "Replace" => {
                let rep = args.get(2)?.clone();
                let mut left = args.get(3).filter(|_| inst).map(|v| v.as_i32()).filter(|n| *n >= 0).unwrap_or(i32::MAX);
                let code = !rep.is_str();
                let units: Vec<u16> = if code { vec![] } else { rep.to_display_string().encode_utf16().collect() };
                let (mut out, mut at) = (Vec::with_capacity(t.len()), 0);
                for c in re.all(&t) {
                    if left == 0 { break; }
                    left -= 1;
                    let (a, b) = c[0][0];
                    out.extend_from_slice(&t[at..a]);
                    if code { let r = tri!(vm.invoke_delegate(&rep, vec![match_value(&re, &t, Some(&c))])).unwrap_or(Value::Null); if !r.is_null() { out.extend(r.to_display_string().encode_utf16()); } } else { re.expand(&units, &t, &c, &mut out); }
                    at = b;
                }
                out.extend_from_slice(&t[at..]);
                some(Value::str(String::from_utf16_lossy(&out)))
            }
            "GetGroupNames" => some(Value::array("System.String", re.names.iter().map(|n| Value::str(n.as_str())).collect())),
            "GetGroupNumbers" => some(Value::array("System.Int32", (0..re.names.len()).map(|n| Value::I4(n as i32)).collect())),
            "GroupNumberFromName" => some(Value::I4(re.group(&s(1)).map(|n| n as i32).unwrap_or(-1))),
            "GroupNameFromNumber" => some(Value::str(re.names.get(args[1].as_i32() as usize).cloned().unwrap_or_default())),
            _ => None,
        };
    }
    match (short, name) {
        ("Match", "get_Empty") => some(match_value(&Re::cached("", 0).ok()?, &Arc::new(vec![]), None)),
        (_, "get_Success") => some(this.f("$ok")),
        (_, "get_Value" | "ToString") => some(this.f("$value")),
        (_, "get_Index") => some(this.f("$index")),
        (_, "get_Length") => some(this.f("$length")),
        ("Group", "get_Name") => some(this.f("$name")),
        ("Match", "get_Groups") => { let g = Value::managed("System.Text.RegularExpressions.GroupCollection"); g.setf("$items", this.f("$groups")); some(g) }
        ("Group", "get_Captures") => { let g = Value::managed("System.Text.RegularExpressions.CaptureCollection"); g.setf("$items", if this.f("$items").is_null() { Value::list(vec![this.clone()]) } else { this.f("$items") }); some(g) }
        ("Match", "NextMatch" | "Result") => {
            let (re, t) = (this.f("$re").as_native::<Re>()?, this.f("$text").as_native::<Vec<u16>>()?);
            let (a, n) = (this.f("$index").as_i32() as usize, this.f("$length").as_i32() as usize);
            if name == "Result" { let c = re.find(&t, a)?; let mut o = vec![]; re.expand(&s(1).encode_utf16().collect::<Vec<_>>(), &t, &c, &mut o); return some(Value::str(String::from_utf16_lossy(&o))); }
            let next = if this.f("$ok").as_bool() { a + n + (n == 0) as usize } else { usize::MAX };
            let c = if next <= t.len() { re.find(&t, next) } else { None };
            some(match_value(&re, &t, c.as_ref()))
        }
        ("GroupCollection", "get_Item") => {
            let l = this.items();
            let hit = match &args[1] { Value::Str(n) => l.into_iter().find(|g| g.f("$name").to_display_string() == *n), i => l.into_iter().nth(i.as_i32().max(0) as usize) };
            some(hit.unwrap_or_else(|| piece(&[], "Group", None)))
        }
        (_, "get_Item") => match this.items().get(args[1].as_i32() as usize) { Some(v) => some(v.clone()), None => Some(throw("System.ArgumentOutOfRangeException", "Specified argument was out of the range of valid values.\r\nParameter name: i")) },
        (_, "get_Count") => some(Value::I4(this.items().len() as i32)),
        (_, "GetEnumerator") => some(Value::obj(ObjData::Enumerator { items: this.items(), index: -1 })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(p: &str, o: i32, t: &str) -> Option<String> {
        let u: Vec<u16> = t.encode_utf16().collect();
        Re::new(p, o).unwrap().find(&u, 0).map(|c| String::from_utf16_lossy(&u[c[0][0].0..c[0][0].1]))
    }

    #[test]
    fn dotnet_syntax() {
        assert_eq!(find(r"(?<=(?<p>&|\?))(?<tk>do301|do302)=(?<val>[^&]+)", 0, "/a?do301=x&b=1").as_deref(), Some("do301=x"));
        assert_eq!(find(r"(?<!(\?.+))/Default.aspx", 1, "/x?y=/default.aspx"), None);
        assert_eq!(find(r"(?<!(\?.+))/Default.aspx", 1, "/x/default.aspx").as_deref(), Some("/default.aspx"));
        assert_eq!(find(r"^(?!\s*[\\/]).*$", 0, "/abc"), None);
        assert_eq!(find(r"(a+)+$", 0, "aaab"), None);
        assert_eq!(find(r"(\w)\1", 0, "hello").as_deref(), Some("ll"));
        assert_eq!(find(r"(?>a*)ab", 0, "aaab"), None);
        assert_eq!(find(r"<(.+?)>", 0, "<a><b>").as_deref(), Some("<a>"));
        assert_eq!(find(r"[a-z-[aeiou]]+", 0, "aeixyz").as_deref(), Some("xyz"));
        assert_eq!(find(r"a{2,3}", 0, "aaaa").as_deref(), Some("aaa"));
        assert_eq!(find(r"^b$", 2, "a\nb\nc").as_deref(), Some("b"));
    }

    #[test]
    fn numbering_and_replacement() {
        let re = Re::new(r"(?<y>\d+)-(\d+)", 0).unwrap();
        assert_eq!(re.names, ["0", "1", "y"]);
        let t: Vec<u16> = "10-20".encode_utf16().collect();
        let mut out = vec![];
        re.expand(&"${y}/$1/$$/$9".encode_utf16().collect::<Vec<_>>(), &t, &re.find(&t, 0).unwrap(), &mut out);
        assert_eq!(String::from_utf16_lossy(&out), "10/20/$/$9");
    }
}
