//! The interpreter loop. The IL of a method is decoded once into instructions of a fixed size, with everything that a
//! token means already looked up. Branch targets are instruction numbers.
use crate::metadata::{strip_args, EhClause};
use crate::sites::{class_of, is_object_ctor, CallSite, Field, Local, Method, Shape, TypeSite};
use crate::text::{Fields, Name, Targs, STRUCT};
use crate::value::{ObjData, RefTarget, Value};
use crate::vm::{arith, copy_fields, eq_val, list_items_len, ord, ord_un, small_integer, throw, truthy, unboxed, Frame, Vm, ABORT, EX};

/// One decoded instruction: the operation, two operands, where it is in the IL, and what its token means.
#[derive(Clone, Copy)]
pub struct Ins {
    op: Op,
    b: u16,
    a: u32,
    il: u32,
    item: Item,
}

/// What a token means. The operation says which one of these it is.
#[derive(Clone, Copy)]
union Item {
    none: (),
    call: &'static CallSite,
    field: &'static Field,
    ty: &'static TypeSite,
    value: &'static Value,
    switch: &'static Vec<u32>,
}
// SAFETY: these are shared references to things that live as long as the process.
unsafe impl Send for Item {}
unsafe impl Sync for Item {}
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
enum Op {
    Nop,
    /// Slot `a`; the `S` form may have to copy a structure
    Load, LoadS, Store, LoadRef,
    Null, Int, Const, Dup, Pop,
    Call, CallVirt, New, Ret,
    Br, BrTrue, BrFalse, BrIf, Switch,
    Compare, Math, Shift, Neg, Not, Convert,
    /// Field `a`; the fused form reads it from the object in slot `b`
    Field, SlotField, FieldRef, SetField, Static, StaticRef, SetStatic,
    /// Fused: slot `b`, branch to `a`
    SlotTrue, SlotFalse,
    LoadInd, StoreInd, LoadObj, StoreObj,
    IsInst, Cast, Box, UnboxAny, Token, NewArr, Len, ElemRef, Elem, SetElem,
    Leave, EndFinally, Throw, Rethrow, FnPtr, VirtFnPtr, LocAlloc, InitObj, Constrained,
    Unsupported,
    End,
}

struct Handler { flags: u32, from: u32, to: u32, start: u32, class_token: u32 }

pub struct Code {
    ins: Vec<Ins>,
    handlers: Vec<Handler>,
    pub shape: Shape,
}

pub enum Then { Goto(usize), Catch(usize, Value), Raise(String) }
pub struct Pending { finals: Vec<usize>, then: Then }

// ---- Decoding ----

fn u32_at(c: &[u8], p: usize) -> u32 { c.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0) }

/// Bytes of the operand of a one-byte opcode; a switch has its own length.
fn operand(op: u8) -> usize {
    match op {
        0x0E..=0x13 | 0x1F | 0x2B..=0x37 | 0xDE => 1,
        0x20 | 0x22 | 0x27..=0x29 | 0x38..=0x44 | 0x6F..=0x75 | 0x79 | 0x7B..=0x81 | 0x8C | 0x8D | 0x8F | 0xA3..=0xA5 | 0xC2 | 0xC6 | 0xD0 | 0xDD => 4,
        0x21 | 0x23 => 8,
        _ => 0,
    }
}

impl Vm {
    pub fn code(&mut self, m: &'static Method) -> &'static Code {
        if let Some(c) = m.code.get() { return c; }
        let c = self.decode(m);
        m.code.get_or_init(|| c)
    }

    fn decode(&mut self, m: &'static Method) -> Code {
        let mut out = Code { ins: Vec::new(), handlers: Vec::new(), shape: Shape::Normal };
        let Some(body) = &m.body else { return out };
        let (c, asm, args) = (&body.code[..], m.target.0, m.argc);
        // Values of these slots are never structures of the application, so that loading them needs no look at them.
        let sig = &m.def.sig;
        let mut copies: Vec<bool> = (0..args).map(|i| if sig.has_this { i > 0 && self.may_copy(sig.param_types[i - 1]) } else { self.may_copy(sig.param_types[i]) }).collect();
        copies.extend(body.local_types.iter().map(|t| self.may_copy(*t)));
        let mut switches = Vec::new();
        let mut index = vec![u32::MAX; c.len() + 1];
        let mut p = 0;
        while p < c.len() {
            let il = p as u32;
            index[p] = out.ins.len() as u32;
            let mut op = c[p] as u16;
            p += 1;
            if op == 0xFE { op = 0xFE00 | c.get(p).copied().unwrap_or(0xFF) as u16; p += 1; }
            let size = match op { 0xFE06 | 0xFE07 | 0xFE15 | 0xFE16 | 0xFE1C => 4, 0xFE09..=0xFE0E => 2, 0xFE12 | 0xFE19 => 1, o if o < 0x100 => operand(o as u8), _ => 0 };
            let (at, tok) = (p, u32_at(c, p));
            let byte = c.get(p).copied().unwrap_or(0);
            p += size;
            let slot = match size { 1 => byte as usize, 2 => u16::from_le_bytes([byte, c.get(at + 1).copied().unwrap_or(0)]) as usize, _ => 0 };
            // A branch target as an IL offset; it becomes an instruction number below.
            let target = if size == 1 { (p as i64 + byte as i8 as i64) as u32 } else { (p as i64 + tok as i32 as i64) as u32 };
            let load = |i: usize| (if copies.get(i).copied().unwrap_or(true) { Op::LoadS } else { Op::Load }, 0, i as u32);
            let mut item = Item { none: () };
            macro_rules! with { ($op:expr, $k:ident: $v:expr) => {{ item = Item { $k: $v }; ($op, 0, 0) }}; }
            let (op, b, a) = match op {
                0x00 | 0x01 | 0xFE12..=0xFE14 | 0xFE19 | 0xFE1E => (Op::Nop, 0, 0),
                0x02..=0x05 => load(op as usize - 2),
                0x06..=0x09 => load(args + op as usize - 6),
                0x0A..=0x0D => (Op::Store, 0, (args + op as usize - 0x0A) as u32),
                0x0E | 0xFE09 => load(slot),
                0x0F | 0xFE0A => (Op::LoadRef, 1, slot as u32),
                0x10 | 0xFE0B => (Op::Store, 0, slot as u32),
                0x11 | 0xFE0C => load(args + slot),
                0x12 | 0xFE0D => (Op::LoadRef, 0, slot as u32),
                0x13 | 0xFE0E => (Op::Store, 0, (args + slot) as u32),
                0x14 => (Op::Null, 0, 0),
                0x15..=0x1E => (Op::Int, 0, (op as i32 - 0x16) as u32),
                0x1F => (Op::Int, 0, byte as i8 as i32 as u32),
                0x20 => (Op::Int, 0, tok),
                0x21 | 0x23 => { let raw = u32_at(c, at) as u64 | (u32_at(c, at + 4) as u64) << 32; with!(Op::Const, value: Box::leak(Box::new(if op == 0x21 { Value::I8(raw as i64) } else { Value::R8(f64::from_bits(raw)) }))) }
                0x22 => with!(Op::Const, value: Box::leak(Box::new(Value::R8(f32::from_bits(tok) as f64)))),
                0x25 => (Op::Dup, 0, 0),
                0x26 => (Op::Pop, 0, 0),
                0x28 | 0x6F | 0x73 => match self.call_site(asm, tok) {
                    Ok(s) => with!(match op { 0x28 if is_object_ctor(s) => Op::Pop, 0x28 => Op::Call, 0x6F => Op::CallVirt, _ => Op::New }, call: s),
                    Err(_) => (Op::Unsupported, op, 0),
                },
                0x2A => (Op::Ret, sig.returns_void as u16, 0),
                0x2B | 0x38 => (Op::Br, 0, target),
                0x2C | 0x39 => (Op::BrFalse, 0, target),
                0x2D | 0x3A => (Op::BrTrue, 0, target),
                0x2E..=0x37 => (Op::BrIf, op - 0x2E, target),
                0x3B..=0x44 => (Op::BrIf, op - 0x3B, target),
                0x45 => {
                    let n = tok as usize;
                    let end = at + 4 + 4 * n;
                    p = end;
                    switches.push((out.ins.len(), (0..n).map(|i| (end as i64 + u32_at(c, at + 4 + 4 * i) as i32 as i64) as u32).collect::<Vec<u32>>()));
                    (Op::Switch, 0, 0)
                }
                0x46..=0x50 => (Op::LoadInd, 0, 0),
                0x51..=0x57 | 0xDF => (Op::StoreInd, 0, 0),
                0x58 | 0xD6 | 0xD7 => (Op::Math, b'+' as u16, 0),
                0x59 | 0xDA | 0xDB => (Op::Math, b'-' as u16, 0),
                0x5A | 0xD8 | 0xD9 => (Op::Math, b'*' as u16, 0),
                0x5B | 0x5C => (Op::Math, b'/' as u16, 0),
                0x5D | 0x5E => (Op::Math, b'%' as u16, 0),
                0x5F => (Op::Math, b'&' as u16, 0),
                0x60 => (Op::Math, b'|' as u16, 0),
                0x61 => (Op::Math, b'^' as u16, 0),
                0x62..=0x64 => (Op::Shift, op, 0),
                0x65 => (Op::Neg, 0, 0),
                0x66 => (Op::Not, 0, 0),
                0x67..=0x6E | 0x76 | 0x82..=0x8B | 0xB3..=0xBA | 0xD1..=0xD5 | 0xE0 => (Op::Convert, op, 0),
                0x71 => (Op::LoadObj, 0, 0),
                0x81 => (Op::StoreObj, 0, 0),
                0x72 => { let v = self.literal(asm, tok); with!(Op::Const, value: Box::leak(Box::new(v))) }
                0x74 => with!(Op::Cast, ty: self.type_site(asm, tok)),
                0x75 => with!(Op::IsInst, ty: self.type_site(asm, tok)),
                0x79 => (Op::Nop, 0, 0),
                0x7A => (Op::Throw, 0, 0),
                0x7B => with!(Op::Field, field: self.field_site(asm, tok)),
                0x7C => with!(Op::FieldRef, field: self.field_site(asm, tok)),
                0x7D => with!(Op::SetField, field: self.field_site(asm, tok)),
                0x7E => with!(Op::Static, field: self.field_site(asm, tok)),
                0x7F => with!(Op::StaticRef, field: self.field_site(asm, tok)),
                0x80 => with!(Op::SetStatic, field: self.field_site(asm, tok)),
                0x8C => with!(Op::Box, ty: self.type_site(asm, tok)),
                0xA5 => with!(Op::UnboxAny, ty: self.type_site(asm, tok)),
                0x8D => with!(Op::NewArr, ty: self.type_site(asm, tok)),
                0x8E => (Op::Len, 0, 0),
                0x8F => (Op::ElemRef, 0, 0),
                0x90..=0x9A | 0xA3 => (Op::Elem, (op == 0x9A) as u16, 0),
                0x9B..=0xA2 | 0xA4 => (Op::SetElem, 0, 0),
                0xD0 => (Op::Token, 0, tok),
                0xDC => (Op::EndFinally, 0, 0),
                0xDD | 0xDE => (Op::Leave, 0, target),
                0xFE01..=0xFE05 => (Op::Compare, op & 0xFF, 0),
                0xFE06 => (Op::FnPtr, 0, tok),
                0xFE07 => (Op::VirtFnPtr, 0, tok),
                0xFE0F => (Op::LocAlloc, 0, 0),
                0xFE15 => with!(Op::InitObj, ty: self.type_site(asm, tok)),
                0xFE16 => with!(Op::Constrained, ty: self.type_site(asm, tok)),
                0xFE1A => (Op::Rethrow, 0, 0),
                o => (Op::Unsupported, o, 0),
            };
            out.ins.push(Ins { op, b, a, il, item });
        }
        let end = out.ins.len() as u32;
        index[c.len()] = end;
        let to_index = |il: u32| index.get(il as usize).copied().filter(|i| *i != u32::MAX).unwrap_or(end);
        for i in &mut out.ins { if matches!(i.op, Op::Br | Op::BrTrue | Op::BrFalse | Op::BrIf | Op::Leave) { i.a = to_index(i.a); } }
        for (n, l) in switches { out.ins[n].item = Item { switch: Box::leak(Box::new(l.into_iter().map(to_index).collect())) }; }
        out.handlers = body.eh_clauses.iter().map(|h: &EhClause| Handler { flags: h.flags, from: to_index(h.try_offset as u32), to: to_index((h.try_offset + h.try_length) as u32), start: to_index(h.handler_offset as u32), class_token: h.class_token }).collect();
        // The list needs an end: running past it returns.
        out.ins.push(Ins { op: Op::End, b: 0, a: 0, il: c.len() as u32, item: Item { none: () } });
        out.shape = shape(m, &out);
        fuse(&mut out.ins);
        out
    }
}

/// Recognizes methods that only read or write a field, return a constant or do nothing.
fn shape(m: &Method, c: &Code) -> Shape {
    if m.native.is_some() || !c.handlers.is_empty() { return Shape::Normal; }
    let l: Vec<&Ins> = c.ins.iter().filter(|i| !matches!(i.op, Op::Nop | Op::End)).take(5).collect();
    let ops: Vec<Op> = l.iter().map(|i| i.op).collect();
    // SAFETY: the operation of the instruction says that it has a field.
    let field = |i: &Ins| unsafe { i.item.field };
    let this = |i: &Ins| i.a == 0 && m.def.sig.has_this;
    match ops[..] {
        [Op::Ret] if m.def.sig.returns_void => Shape::Empty,
        [Op::Load, Op::Pop, Op::Ret] if m.def.sig.returns_void => Shape::Empty,
        [Op::Load, Op::Field, Op::Ret] if m.argc == 1 && this(l[0]) => Shape::Getter(field(l[1])),
        [Op::Load, Op::Load | Op::LoadS, Op::SetField, Op::Ret] if m.argc == 2 && this(l[0]) && l[1].a == 1 && l[1].op == Op::Load => Shape::Setter(field(l[2])),
        [Op::Load, Op::Field, Op::BrFalse, ..] if m.argc == 1 && this(l[0]) && m.def.sig.returns_void && c.ins[l[2].a as usize].op == Op::Ret => Shape::Guard(field(l[1])),
        [Op::Null, Op::Ret] => Shape::Constant(Value::Null),
        [Op::Int, Op::Ret] => Shape::Constant(Value::I4(l[0].a as i32)),
        [Op::Const, Op::Ret] => Shape::Constant(unsafe { l[0].item.value }.clone()),
        _ => Shape::Normal,
    }
}

/// Joins frequent pairs. The second instruction stays in its place, because a branch may lead to it.
fn fuse(ins: &mut [Ins]) {
    for i in 0..ins.len().saturating_sub(1) {
        let (x, y) = (ins[i], ins[i + 1]);
        if !matches!(x.op, Op::Load | Op::LoadS) || x.a > u16::MAX as u32 { continue; }
        let op = match y.op { Op::Field => Op::SlotField, Op::BrTrue if x.op == Op::Load => Op::SlotTrue, Op::BrFalse if x.op == Op::Load => Op::SlotFalse, _ => continue };
        ins[i] = Ins { op, b: x.a as u16, a: y.a, il: x.il, item: y.item };
    }
}

// ---- Running ----

const NULL: &str = "Object reference not set to an instance of an object.";
fn null<T>() -> Result<T, String> { throw("System.NullReferenceException", NULL) }

/// What became of a call: it is done and the stack ends at this place, or the method has a frame now and still has to
/// run, and the stack of the caller will go on at this place.
enum Called { Done(usize), Opened(usize) }

/// What a frame needs once it has reached a try block: interrupted finally blocks and caught exceptions.
#[derive(Default)]
pub struct Trying {
    pending: Vec<Pending>,
    caught: Vec<Value>,
}

/// Values that all frames of a thread together can have. The block never moves, because running frames point into it.
const VALUES: usize = 1 << 17;

impl Vm {
    /// An empty list of values for the arguments of a framework call. Finished calls give theirs back.
    pub fn values(&mut self) -> Vec<Value> { self.spare.pop().unwrap_or_else(|| Vec::with_capacity(16)) }
    pub fn give_back(&mut self, mut v: Vec<Value>) { v.clear(); if v.capacity() <= 256 && self.spare.len() < 64 { self.spare.push(v); } }

    /// Moves the values from `from` up to `to` into an argument list.
    fn take_args(&mut self, from: usize, to: usize) -> Vec<Value> {
        let mut args = self.values();
        args.extend(self.vals[from..to].iter_mut().map(std::mem::take));
        args
    }

    fn clear_values(&mut self, from: usize, to: usize) { for v in &mut self.vals[from..to] { *v = Value::Null; } }

    /// Runs a method for native code.
    pub fn enter(&mut self, m: &'static Method, args: Vec<Value>, type_args: Targs, method_type_args: Targs) -> Result<Option<Value>, String> {
        if self.jit_enabled { if let Some(r) = self.try_jit(m, &args) { return Ok(r); } }
        // The frames that are already there keep their values below this place.
        let (depth, base) = (self.call_stack.len(), self.call_stack.last().map(|f| f.limit).unwrap_or(0));
        self.make_room(base + m.argc)?;
        for (i, v) in args.into_iter().take(m.argc).enumerate() { self.vals[base + i] = v; }
        self.open_frame(m, base, type_args, method_type_args)?;
        let mut result = Value::Null;
        if self.profile.is_some() {
            let (outer, start) = (std::mem::take(&mut self.profile_child), std::time::Instant::now());
            let r = self.run(depth, &mut result);
            self.note_time(format!("{}::{}", m.def.owner_type, m.def.name), start, outer);
            r?;
        } else {
            self.run(depth, &mut result)?;
        }
        Ok(if m.def.sig.returns_void { None } else { Some(result) })
    }

    /// Makes sure that the values below `to` exist. Above the values in use everything is null.
    fn make_room(&mut self, to: usize) -> Result<(), String> {
        if to <= self.vals.len() { return Ok(()); }
        if self.vals.capacity() == 0 { self.vals.reserve_exact(VALUES); }
        if to > VALUES { return Err("Stack overflow: too many values".into()); }
        self.vals.resize((to + 256).min(VALUES), Value::Null);
        Ok(())
    }

    /// Starts a frame whose arguments are on the stack of values from `base` on. After an error they are gone.
    fn open_frame(&mut self, m: &'static Method, base: usize, type_args: Targs, method_type_args: Targs) -> Result<(), String> {
        let Some(body) = &m.body else { self.clear_values(base, base + m.argc); return Err(format!("Method {}::{} has no IL body", m.def.owner_type, m.def.name)) };
        if self.call_stack.len() > 400 { self.clear_values(base, base + m.argc); return Err(format!("Stack overflow in {}::{}", m.def.owner_type, m.def.name)); }
        let code = self.code(m);
        // A constructor call needs two places more than the IL knows of.
        let (sp, limit) = (base + m.slots(), base + m.slots() + body.max_stack + 4);
        self.make_room(limit)?;
        self.call_stack.push(Frame { method: m, code, pc: 0, base, sp, limit, type_args, method_type_args, trying: None });
        for (i, l) in m.locals.iter().enumerate() {
            // The start value may need the generic arguments of the new frame.
            let v = match l { Local::Same(Value::Null) => continue, Local::Same(v) => v.clone(), l => self.start_local(l) };
            self.vals[base + m.argc + i] = v;
        }
        Ok(())
    }

    /// Runs the frame on top, and every frame that it opens, until only `depth` frames are left.
    ///
    /// The loop works with pointers into `vals`: `slots` is the first argument of the running frame, `sp` the first free
    /// place of its evaluation stack. The block does not move, `open_frame` has made sure that the deepest stack of
    /// the method fits, and every place from `sp` on holds null.
    fn run(&mut self, depth: usize, result: &mut Value) -> Result<(), String> {
        let mut constrained: Option<Name> = None;
        let (mut m, mut code, mut slots, mut sp, mut pc): (&'static Method, *const Ins, *mut Value, *mut Value, usize);
        // SAFETY (for all of this function): see above. Instructions are read inside the code of the method: it ends with
        // `End`, and the decoder lets every branch lead to an instruction.
        macro_rules! load { () => {{ let f = self.call_stack.last().unwrap(); let v = self.vals.as_mut_ptr(); (m, code, slots, sp, pc) = (f.method, f.code.ins.as_ptr(), unsafe { v.add(f.base) }, unsafe { v.add(f.sp) }, f.pc); }}; }
        load!();
        'next: loop {
            let i = unsafe { &*code.add(pc) };
            let at = pc;
            pc += 1;
            macro_rules! slot { ($n:expr) => { *unsafe { &mut *slots.add($n as usize) } }; }
            macro_rules! go { ($t:expr) => {{ let t = $t as usize; if t <= at { self.tick(m, i.il); } pc = t; continue 'next; }}; }
            macro_rules! field { ($n:expr) => { unsafe { i.item.field } }; }
            macro_rules! site { ($n:expr) => { unsafe { i.item.call } }; }
            macro_rules! ty { ($n:expr) => { unsafe { i.item.ty } }; }
            macro_rules! push { ($v:expr) => {{ let v = $v; unsafe { sp.write(v); sp = sp.add(1); } }}; }
            // The place above keeps null, so that nothing has to be dropped when it is written again.
            macro_rules! pop { () => { unsafe { sp = sp.sub(1); sp.replace(Value::Null) } }; }
            macro_rules! index { () => { unsafe { sp.offset_from(self.vals.as_ptr()) as usize } }; }
            let mut err: String = 'step: {
                macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => break 'step e } }; }
                macro_rules! fail { ($t:expr, $m:expr) => { break 'step format!("{}{}|{}", EX, $t, $m) }; }
                macro_rules! no_object { () => { fail!("System.NullReferenceException", NULL) }; }
                // A property that only reads a field, of an object of the same class as the last time.
                macro_rules! getter { () => {
                    if let (Some((ty, f)), None) = (site!(i.a).getter.get(), constrained) {
                        let top = unsafe { &mut *sp.sub(1) };
                        if matches!(&*top, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Managed { type_name, .. } if *type_name == ty)) {
                            let v = tri!(self.read_field(f, top));
                            *top = v;
                            continue 'next;
                        }
                    }
                } }
                // After a call either this frame goes on with a new top, or another frame starts.
                macro_rules! called { ($e:expr) => {{
                    match tri!($e) {
                        Called::Done(top) => sp = unsafe { self.vals.as_mut_ptr().add(top) },
                        Called::Opened(top) => { let n = self.call_stack.len(); let f = &mut self.call_stack[n - 2]; f.pc = pc; f.sp = top; load!(); }
                    }
                }}; }
                match i.op {
                    Op::Nop => {}
                    Op::Load => push!(slot!(i.a).clone()),
                    Op::LoadS => push!(self.copy_struct(slot!(i.a).clone())),
                    Op::Store => { let v = pop!(); slot!(i.a) = v; }
                    Op::LoadRef => { let top = self.call_stack.len() - 1; push!(Value::Ref(if i.b == 1 { RefTarget::Arg(top, i.a as usize) } else { RefTarget::Local(top, i.a as usize) })) }
                    Op::Null => push!(Value::Null),
                    Op::Int => push!(Value::I4(i.a as i32)),
                    Op::Const => push!(unsafe { i.item.value }.clone()),
                    Op::Dup => { let v = unsafe { (*sp.sub(1)).clone() }; push!(v); }
                    Op::Pop => { pop!(); }
                    Op::Call => { getter!(); called!(self.call_site_method(site!(i.a), false, constrained.take(), index!())) }
                    Op::CallVirt => { getter!(); called!(self.call_site_method(site!(i.a), true, constrained.take(), index!())) }
                    Op::New => called!(self.make(site!(i.a), index!())),
                    Op::Ret | Op::End => {
                        let v = if i.op == Op::Ret && i.b == 0 { pop!() } else { Value::Null };
                        let void = i.op == Op::End || i.b == 1;
                        while sp > slots { pop!(); }
                        self.call_stack.pop();
                        if self.call_stack.len() == depth { *result = v; return Ok(()); }
                        load!();
                        if !void { push!(v); }
                    }
                    Op::Br => go!(i.a),
                    Op::BrTrue => { let v = pop!(); if truthy(&v) { go!(i.a); } }
                    Op::BrFalse => { let v = pop!(); if !truthy(&v) { go!(i.a); } }
                    Op::SlotTrue => { if truthy(&slot!(i.b)) { go!(i.a); } pc += 1; }
                    Op::SlotFalse => { if !truthy(&slot!(i.b)) { go!(i.a); } pc += 1; }
                    Op::BrIf => {
                        let (b, a) = (pop!(), pop!());
                        let yes = match (&a, &b) { (Value::I4(x), Value::I4(y)) => match i.b { 0 => x == y, 1 => x >= y, 2 => x > y, 3 => x <= y, 4 => x < y, 5 => x != y, _ => branch(i.b, &a, &b) }, _ => branch(i.b, &a, &b) };
                        if yes { go!(i.a); }
                    }
                    Op::Switch => {
                        let v = pop!().as_i32();
                        if v >= 0 { if let Some(t) = unsafe { i.item.switch }.get(v as usize) { go!(*t); } }
                    }
                    Op::Compare => {
                        let (b, a) = (pop!(), pop!());
                        let yes = match i.b { 1 => eq_val(&a, &b), 2 => ord(&a, &b).is_gt(), 3 => if b.is_null() { !a.is_null() } else { ord_un(&a, &b).is_gt() }, 4 => ord(&a, &b).is_lt(), _ => ord_un(&a, &b).is_lt() };
                        push!(Value::I4(yes as i32));
                    }
                    Op::Math => {
                        let (b, a) = (pop!(), pop!());
                        let v = match (&a, &b, i.b as u8) {
                            (Value::I4(x), Value::I4(y), b'+') => Value::I4(x.wrapping_add(*y)),
                            (Value::I4(x), Value::I4(y), b'-') => Value::I4(x.wrapping_sub(*y)),
                            (Value::I4(x), Value::I4(y), b'&') => Value::I4(x & y),
                            _ => tri!(arith(a, b, i.b as u8 as char)),
                        };
                        push!(v);
                    }
                    Op::Shift => { let n = pop!().as_i32() as u32; let a = pop!(); push!(shift(i.b, a, n)); }
                    Op::Neg => { let v = match pop!() { Value::R8(a) => Value::R8(-a), Value::I8(a) => Value::I8(a.wrapping_neg()), a => Value::I4(a.as_i32().wrapping_neg()) }; push!(v); }
                    Op::Not => { let v = match pop!() { Value::I8(a) => Value::I8(!a), a => Value::I4(!a.as_i32()) }; push!(v); }
                    Op::Convert => { let v = pop!(); push!(convert(i.b, v)); }
                    Op::Field => {
                        let o = pop!(); let o = tri!(self.object(o));
                        push!(tri!(self.read_field(field!(i.a), &o)));
                    }
                    Op::SlotField => {
                        let f = field!(i.a);
                        let o = &slot!(i.b);
                        let v = if let Value::Ref(_) = o { let o = tri!(self.read_maybe_ref(o)); tri!(self.read_field(f, &o)) } else { tri!(self.read_field(f, o)) };
                        push!(v);
                        pc += 1;
                    }
                    Op::FieldRef => {
                        let f = field!(i.a);
                        let o = pop!(); let o = tri!(self.object(o));
                        let Value::Obj(o) = o else {
                            if self.strict { if self.trace_errors { eprintln!("    null ldfld {}::{}", f.class, f.name); } no_object!(); }
                            push!(Value::Null);
                            continue 'next;
                        };
                        let missing = matches!(&*o.lock().unwrap(), ObjData::Managed { fields, .. } if !fields.has(f.name));
                        if missing {
                            let d = self.field_default(f);
                            if let ObjData::Managed { fields, .. } = &mut *o.lock().unwrap() { fields.insert(f.name, d); }
                        }
                        push!(Value::Ref(RefTarget::InstanceField(o, f.name)));
                    }
                    Op::SetField => { let v = pop!(); let o = pop!(); let o = tri!(self.object(o)); tri!(self.write_field(field!(i.a), &o, v)); }
                    Op::Static => push!(tri!(self.read_static(field!(i.a)))),
                    Op::StaticRef => { let f = field!(i.a); let k = tri!(self.static_key(f)); push!(Value::Ref(RefTarget::StaticField(k, f.name))); }
                    Op::SetStatic => {
                        let f = field!(i.a);
                        let v = pop!();
                        if let Some(n) = f.slot.get() { self.statics.set_at(n, v); } else { let k = f.class.closed(self.field_args(f)); self.statics.insert((k, f.name), v); }
                    }
                    Op::LoadInd => { let a = pop!(); push!(tri!(self.read_maybe_ref(&a))); }
                    Op::StoreInd => { let v = pop!(); let a = pop!(); tri!(self.write_ref(&a, v)); }
                    Op::LoadObj => { let a = pop!(); let v = tri!(self.read_maybe_ref(&a)); push!(self.copy_struct(v)); }
                    Op::StoreObj => { let v = pop!(); let a = pop!(); if let (Value::Obj(dst), Value::Obj(src)) = (&a, &v) { copy_fields(src, dst); } else { tri!(self.write_ref(&a, v)); } }
                    Op::IsInst | Op::Cast => {
                        let t = ty!(i.a);
                        let v = pop!();
                        if v.is_null() { push!(v); continue 'next; }
                        let yes = match self.quick_instance(t, &v) { Some(y) => y, None => self.instance_of(t, &v) };
                        if yes { push!(v); }
                        else if i.op == Op::IsInst { push!(Value::Null); }
                        else if self.strict { let target = self.site_type(t); fail!("System.InvalidCastException", format!("Unable to cast object of type '{}' to type '{}'.", self.type_name(&v), strip_args(&target))); }
                        else { push!(v); }
                    }
                    Op::Box => { let v = pop!(); push!(self.box_value(ty!(i.a), v)); }
                    Op::UnboxAny => { let v = pop!(); push!(tri!(self.unbox_any(ty!(i.a), v))); }
                    Op::Token | Op::FnPtr => push!(Value::I8((((m.target.0 as u64) << 32) | i.a as u64) as i64)),
                    Op::NewArr => {
                        let et = self.site_type(ty!(i.a));
                        let len = pop!().as_i32().max(0) as usize;
                        let items = if et.has(STRUCT) { (0..len).map(|_| Value::managed(&et)).collect() } else { vec![self.default_of(&et); len] };
                        push!(Value::obj(ObjData::Array { elem_type: et, items }));
                    }
                    Op::Len => {
                        let a = pop!();
                        if self.strict && a.is_null() { no_object!(); }
                        push!(Value::I4(list_items_len(&a) as i32));
                    }
                    Op::ElemRef => {
                        let (n, a) = (pop!().as_i32() as usize, pop!());
                        if self.strict && n >= list_items_len(&a) { fail!("System.IndexOutOfRangeException", "Index was outside the bounds of the array."); }
                        push!(if let Value::Obj(o) = a { Value::Ref(RefTarget::ArrayElem(o, n)) } else { Value::Null });
                    }
                    Op::Elem => {
                        let (n, a) = (pop!().as_i32(), pop!());
                        let v = match &a { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Array { items, .. } => items.get(n as usize).cloned(), _ => None }, _ => None };
                        if v.is_none() && self.strict { if a.is_null() { no_object!(); } fail!("System.IndexOutOfRangeException", "Index was outside the bounds of the array."); }
                        let v = self.copy_struct(v.unwrap_or(Value::Null));
                        push!(if i.b == 1 { v.zero() } else { v });
                    }
                    Op::SetElem => {
                        let v = pop!().unzero();
                        let n = pop!().as_i32() as usize;
                        if let Value::Obj(o) = pop!() {
                            if let ObjData::Array { items, elem_type } = &mut *o.lock().unwrap() {
                                let v = match &v { Value::I4(x) if *elem_type == "System.Char" => Value::Char(*x as u16), Value::I4(x) if *elem_type == "System.Boolean" => Value::Bool(*x != 0), _ => v };
                                if let Some(s) = items.get_mut(n) { *s = v; } else if self.strict { fail!("System.IndexOutOfRangeException", "Index was outside the bounds of the array."); }
                            }
                        }
                    }
                    Op::Throw => { let e = pop!(); break 'step self.raise(e); }
                    Op::VirtFnPtr => { let o = pop!(); push!(self.virtual_pointer(m.target.0, i.a, &o)); }
                    Op::LocAlloc => { let n = pop!().as_i32().max(0) as usize; push!(Value::array("System.Byte", vec![Value::I4(0); n])); }
                    Op::InitObj => { let a = pop!(); let t = self.site_type(ty!(i.a)); let d = self.default_of(&t); tri!(self.write_ref(&a, d)); }
                    Op::Constrained => constrained = Some(self.site_type(ty!(i.a))),
                    Op::Unsupported => break 'step format!("Unsupported opcode 0x{:02X} in {}::{} at IL_{:04X}", i.b, m.def.owner_type, m.def.name, i.il),
                    Op::Leave => {
                        let floor = unsafe { slots.add(m.slots()) }; while sp > floor { pop!(); }
                        let (a, t) = (at as u32, i.a);
                        let finals: Vec<usize> = m.code.get().unwrap().handlers.iter().filter(|c| c.flags == 2 && a >= c.from && a < c.to && !(t >= c.from && t < c.to)).map(|c| c.start as usize).collect();
                        if finals.is_empty() { pc = t as usize; } else { let mut caught = Value::Null; pc = tri!(self.follow(Pending { finals, then: Then::Goto(t as usize) }, &mut caught)); }
                    }
                    Op::EndFinally => if let Some(p) = self.trying().pending.pop() { let mut caught = Value::Null; pc = tri!(self.follow(p, &mut caught)); if !caught.is_null() { push!(caught); } },
                    Op::Rethrow => { let ex = self.trying().caught.last().cloned().unwrap_or(Value::Null); break 'step self.raise(ex); }
                }
                continue 'next;
            };
            constrained = None;
            // The frames without a handler end here, one after the other.
            let mut at = at;
            loop {
                let c = m.code.get().unwrap();
                if self.trace_errors { eprintln!("    IL_{:04X} ({:?}) in {}::{}: {}", c.ins[at].il, c.ins[at].op, m.def.owner_type, m.def.name, err); }
                let mut caught = Value::Null;
                let r = self.unwind(err, at as u32, c).and_then(|p| self.follow(p, &mut caught));
                let floor = if r.is_ok() { unsafe { slots.add(m.slots()) } } else { slots };
                while sp > floor { pop!(); }
                match r {
                    Ok(t) => { if !caught.is_null() { push!(caught); } pc = t; continue 'next; }
                    Err(e) => err = e,
                }
                if self.trace_errors { eprintln!("    at {}::{} ({})", m.def.owner_type, m.def.name, err); self.trace_errors = self.call_stack.len() < 390; }
                self.call_stack.pop();
                if self.call_stack.len() == depth { return Err(err); }
                load!();
                at = pc - 1;
            }
        }
    }
    fn trying(&mut self) -> &mut Trying { self.call_stack.last_mut().unwrap().trying.get_or_insert_with(Default::default) }

    /// Where the running frame goes on: at the next finally block, or at the end of them. A catch block starts with its
    /// exception on the stack.
    fn follow(&mut self, mut p: Pending, caught: &mut Value) -> Result<usize, String> {
        if !p.finals.is_empty() {
            let t = p.finals.remove(0);
            self.trying().pending.push(p);
            return Ok(t);
        }
        match p.then {
            Then::Goto(t) => Ok(t),
            Then::Catch(t, v) => { self.trying().caught.push(v.clone()); *caught = v; Ok(t) }
            Then::Raise(e) => Err(e),
        }
    }

    /// Calls and backward jumps count, so that a background thread gives way and a loop without an end shows up.
    #[inline]
    fn tick(&mut self, m: &Method, il: u32) {
        self.steps += 1;
        if self.steps & 0x1FF == 0 { self.rest(m, il); }
    }

    #[inline(never)]
    fn rest(&mut self, m: &Method, il: u32) {
        if self.thread.background { crate::threads::breathe(self); }
        if self.trace_errors && self.steps % (1 << 24) == 0 { eprintln!("STILL RUNNING in {}::{} IL_{:04X}, depth {}", m.def.owner_type, m.def.name, il, self.call_stack.len()); }
    }
    fn unwind(&mut self, err: String, at: u32, code: &Code) -> Result<Pending, String> {
        let mut finals = Vec::new();
        let inside = |c: &&Handler| at >= c.from && at < c.to;
        if err != ABORT {
            let ty = Name::new(err.strip_prefix(EX).map(|r| r.split('|').next().unwrap_or("")).unwrap_or("System.NotImplementedException"));
            for c in code.handlers.iter().filter(inside) {
                if c.flags == 0 {
                    let a = self.cur_asm_id();
                    let site = self.type_site(a, c.class_token);
                    let target = self.site_type(site);
                    if target.is_empty() || matches!(target.as_str(), "System.Exception" | "System.Object") || self.is_named(ty, target) {
                        let v = self.exception_value(&err);
                        return Ok(Pending { finals, then: Then::Catch(c.start as usize, v) });
                    }
                } else if c.flags & 6 != 0 {
                    finals.push(c.start as usize);
                }
            }
        } else {
            finals = code.handlers.iter().filter(inside).filter(|c| c.flags & 6 != 0).map(|c| c.start as usize).collect();
        }
        if finals.is_empty() { Err(err) } else { Ok(Pending { finals, then: Then::Raise(err) }) }
    }

    // ---- Types ----

    /// The type that a token means in the running method, without its arguments.
    pub fn site_type(&self, t: &TypeSite) -> Name { if t.open { self.subst_name(t.name).plain() } else { t.name } }

    #[inline(never)]
    fn instance_of(&mut self, t: &TypeSite, v: &Value) -> bool {
        let mut target = self.site_type(t);
        // Types often differ only in their arguments.
        if t.tok >> 24 == 0x1B && matches!(v, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Delegate { .. } | ObjData::Multicast(_) | ObjData::Managed { .. })) { target = self.full_type(t.tok, target); }
        self.is_instance(v, &target)
    }

    fn box_value(&mut self, t: &TypeSite, v: Value) -> Value {
        let ty = self.site_type(t);
        if v.is_null() && ty == "System.Nullable`1" { return v; }
        let ty = self.nullable_arg(t.tok).unwrap_or(ty);
        crate::vm::box_small(self.coerce(v, &ty), &ty).unwrap_or_else(|v| { let v = self.copy_struct(v); self.mark_boxed(&v); v.zero() })
    }

    fn unbox_any(&mut self, t: &TypeSite, v: Value) -> Result<Value, String> {
        let ty = self.site_type(t);
        // To object it is only a cast, and the value stays boxed.
        if ty == "System.Object" { return Ok(v); }
        let v = v.unzero();
        if self.strict && ty != "System.Nullable`1" {
            let value_type = ty.has(STRUCT) || matches!(ty.as_str(), "System.Int32" | "System.Boolean" | "System.DateTime" | "System.Decimal" | "System.Double" | "System.Int64" | "System.Char");
            if v.is_null() && value_type { return null(); }
            let enum_ok = matches!(v, Value::I4(_) | Value::Enum(..)) && self.is_enum(&ty);
            if !v.is_null() && !enum_ok && !(small_integer(&ty) && matches!(v, Value::I4(_) | Value::Enum(..))) && !(ty == "System.Int32" && matches!(v, Value::Enum(..))) && !self.is_instance(&v, &ty) {
                return throw("System.InvalidCastException", "Specified cast is not valid.");
            }
        }
        let v = match v { Value::Enum(_, n) => Value::I4(n as i32), v => v };
        Ok(self.copy_struct(unboxed(v)))
    }

    /// ldvirtftn: finds the override now, so that the delegate calls the right method.
    #[inline(never)]
    fn virtual_pointer(&mut self, asm: usize, tok: u32, obj: &Value) -> Value {
        let tok = self.unwrap_method_spec_in(asm, tok);
        let row = (tok & 0x00FF_FFFF) as usize;
        let (name, sig) = match tok >> 24 {
            0x06 => { let d = &self.assemblies[asm].method_defs[row - 1]; (d.name, d.sig.clone()) }
            _ => {
                let r = self.assemblies[asm].member_refs[row - 1].clone();
                if !r.class_assembly.is_empty() { let _ = self.ensure_assembly(&r.class_assembly); }
                (r.name, r.sig.clone())
            }
        };
        let ty = self.type_name(obj);
        let (a, t) = match self.resolve_virtual(&ty, &name, sig.param_count, Some(&sig.param_types)) { Some((a, i)) => (a, 0x0600_0000 | (i as u32 + 1)), None => (asm, tok) };
        Value::I8((((a as u64) << 32) | t as u64) as i64)
    }

    // ---- Fields ----

    /// The object itself, also behind a reference.
    fn object(&self, v: Value) -> Result<Value, String> { if let Value::Ref(_) = v { self.read_maybe_ref(&v) } else { Ok(v) } }

    #[inline]
    fn read_field(&self, f: &Field, o: &Value) -> Result<Value, String> {
        let Value::Obj(o) = o else { return self.no_object(f) };
        let stored = match &*o.lock().unwrap() {
            ObjData::Managed { fields, .. } => fields.near(f.name, f.hint.get() as usize).map(|(at, v)| { f.hint.set(at as u32); v.clone() }),
            _ => None,
        };
        let v = match stored { Some(v) => v, None => self.field_default(f) };
        Ok(if f.copies { self.copy_struct(v) } else { v })
    }

    #[inline(never)]
    fn no_object(&self, f: &Field) -> Result<Value, String> {
        if !self.strict { return Ok(Value::Null); }
        if self.trace_errors { eprintln!("    null ldfld {}::{}", f.class, f.name); }
        null()
    }

    #[inline]
    fn write_field(&self, f: &Field, o: &Value, v: Value) -> Result<(), String> {
        let Value::Obj(o) = o else { return if self.strict { null() } else { Ok(()) } };
        // What the field held is dropped after the lock is open again.
        let _old = match &mut *o.lock().unwrap() {
            ObjData::Managed { fields, .. } => match fields.near_mut(f.name, f.hint.get() as usize) {
                Some((at, s)) => { f.hint.set(at as u32); Some(std::mem::replace(s, v)) }
                None => { fields.append(f.name, v); None }
            },
            _ => None,
        };
        Ok(())
    }

    /// Name of the class with its arguments, after its static constructor has run.
    fn static_key(&mut self, f: &'static Field) -> Result<Name, String> {
        let targs = self.field_args(f);
        self.ensure_cctor_generic(f.class, targs)?;
        let key = f.class.closed(targs);
        if self.statics.get(&(key, f.name)).is_none() {
            let d = self.default_of(&crate::text::subst(f.ty, targs, Targs::default()));
            self.statics.insert((key, f.name), d);
        }
        if targs.is_empty() && !f.generic { f.slot.set(self.statics.number(&(key, f.name))); }
        Ok(key)
    }

    fn read_static(&mut self, f: &'static Field) -> Result<Value, String> {
        if let Some(v) = f.slot.get().and_then(|n| self.statics.at(n)) { let v = v.clone(); return Ok(if f.copies { self.copy_struct(v) } else { v }); }
        if !self.is_user_type(&f.class) { if let Some(v) = crate::bcl::static_field(&f.class, &f.name) { return Ok(v); } }
        let key = self.static_key(f)?;
        let v = self.statics.get(&(key, f.name)).cloned().unwrap_or(Value::Null);
        Ok(self.copy_struct(v))
    }

    // ---- Calls ----

    /// Calls a method with the arguments below 	op on the stack of values.
    fn call_site_method(&mut self, site: &'static CallSite, virt: bool, constrained: Option<Name>, top: usize) -> Result<Called, String> {
        let base = top.checked_sub(site.argc).ok_or("CIL stack underflow")?;
        if let (Some(f), None, true) = (site.fast, constrained, self.unobserved()) {
            if let Some(v) = f(self, site, base) {
                self.clear_values(base, top);
                if site.returns_void { return Ok(Called::Done(base)); }
                self.vals[base] = v;
                return Ok(Called::Done(base + 1));
            }
        }
        if self.trace.is_some() { self.note_ref(site); }
        let has_this = site.has_this;
        let mut method = None;
        let mut found = false;
        if has_this {
            if let Some(t) = constrained { let v = self.read_maybe_ref(&self.vals[base])?; self.vals[base] = self.coerce(v, &t); }
            if virt {
                let class = match &self.vals[base] {
                    Value::Null => return self.null_target(site, base, top),
                    r @ Value::Ref(_) => { let v = self.read_maybe_ref(r)?; if v.is_null() { return self.null_target(site, base, top); } class_of(&v) }
                    v => class_of(v),
                };
                if site.is_virtual {
                    if let Some(ty) = class { method = self.virtual_method(site, ty); }
                    if method.is_some() { found = true; }
                    // An abstract method that no class implements belongs to the framework.
                    else if let Some((a, d)) = site.def { if !self.assemblies[a].method_defs[d].has_body() { found = true; } }
                }
            }
        }
        if !found { method = self.direct_method(site); }
        self.start_method(site, method, base, top)
    }

    #[inline(never)]
    fn null_target(&mut self, site: &'static CallSite, base: usize, top: usize) -> Result<Called, String> {
        if self.strict && !site.name.starts_with("get_HasValue") {
            if self.trace_errors { eprintln!("    null target for {}::{}", site.class, site.name); }
            return null();
        }
        let method = self.direct_method(site);
        self.start_method(site, method, base, top)
    }

    fn start_method(&mut self, site: &'static CallSite, method: Option<&'static Method>, base: usize, top: usize) -> Result<Called, String> {
        let Some(m) = method.filter(|m| m.body.is_some()) else { return self.call_framework(site, base, top) };
        // A structure whose assembly was not loaded yet when the local variable started
        if site.struct_ctor.get() && matches!(&self.vals[base], Value::Ref(_)) && self.read_maybe_ref(&self.vals[base])?.is_null() {
            let inst = self.allocate(site.class);
            let r = self.vals[base].clone();
            self.write_ref(&r, inst)?;
        }
        // An object of a generic class exists already, so the static constructor has run.
        if (m.ready.get() || m.generic_owner && matches!(self.code(m).shape, Shape::Getter(_) | Shape::Setter(_) | Shape::Guard(_))) && self.profile.is_none() {
            match &self.code(m).shape {
                // The start value of an open type depends on the arguments of the class, which only a frame knows.
                Shape::Getter(f) => {
                    let o = std::mem::take(&mut self.vals[base]); let o = self.object(o)?;
                    if !f.ty.is_open() && self.unobserved() { if let Some(ty) = class_of(&o).filter(|_| o.is_managed()) { site.getter.set(Some((ty, f))); } }
                    if !f.ty.is_open() || matches!(&o, Value::Obj(o) if matches!(&*o.lock().unwrap(), ObjData::Managed { fields, .. } if fields.has(f.name))) {
                        self.vals[base] = self.read_field(f, &o)?;
                        return Ok(Called::Done(base + 1));
                    }
                    self.vals[base] = o;
                }
                Shape::Guard(f) => {
                    let o = self.vals[base].clone(); let o = self.object(o)?;
                    if !f.ty.is_open() && !truthy(&self.read_field(f, &o)?) { self.clear_values(base, top); return Ok(Called::Done(base)); }
                }
                Shape::Setter(f) => {
                    let v = std::mem::take(&mut self.vals[base + 1]);
                    let o = std::mem::take(&mut self.vals[base]);
                    let o = self.object(o)?;
                    self.write_field(f, &o, v)?;
                    return Ok(Called::Done(base));
                }
                Shape::Empty => { self.clear_values(base, top); return Ok(Called::Done(base)); }
                Shape::Constant(v) => { self.clear_values(base, top); self.vals[base] = v.clone(); return Ok(Called::Done(base + 1)); }
                Shape::Normal => {}
            }
        }
        let mut targs = Targs::default();
        if m.generic_owner {
            if site.has_this { let (ty, own) = self.class_with_args(base); targs = self.site_targs_up(site, ty, own, m.def.owner_type); }
            if targs.is_empty() && !site.class_args.is_empty() {
                let own = self.site_class_args(site);
                targs = self.site_targs_up(site, site.class, own, m.def.owner_type);
            }
            if targs.is_empty() { targs = self.call_stack.last().map(|f| f.type_args).unwrap_or_default(); }
        }
        let margs = self.site_spec_args(site);
        if !m.ready.get() { self.method_ready(m, targs)?; }
        self.tick(m, 0);
        if m.native.is_some() || self.profile.is_some() || self.jit_enabled {
            let args = self.take_args(base, top);
            let r = match m.native { Some(f) => f(self, &args)?, None => self.enter(m, args, targs, margs)? };
            return Ok(self.finish_call(site, base, r));
        }
        self.open_frame(m, base, targs, margs)?;
        Ok(Called::Opened(base))
    }

    /// Puts the result of a finished call where its arguments were.
    fn finish_call(&mut self, site: &CallSite, base: usize, r: Option<Value>) -> Called {
        if site.returns_void { return Called::Done(base); }
        self.vals[base] = r.unwrap_or(Value::Null);
        Called::Done(base + 1)
    }

    /// Class and generic arguments of the object at `at`, also behind a reference.
    fn class_with_args(&self, at: usize) -> (Name, Targs) {
        let of = |v: &Value| match v { Value::Obj(o) => match &*o.lock().unwrap() { ObjData::Managed { type_name, targs, .. } => (*type_name, *targs), _ => Default::default() }, _ => Default::default() };
        match &self.vals[at] { r @ Value::Ref(_) => self.read_maybe_ref(r).map(|v| of(&v)).unwrap_or_default(), v => of(v) }
    }

    /// Coverage mode remembers which references of the application ran.
    #[inline(never)]
    fn note_ref(&mut self, site: &CallSite) { if site.asm == 0 && site.def.is_none() { self.ran_refs.insert(site.row); } }

    fn call_framework(&mut self, site: &'static CallSite, base: usize, top: usize) -> Result<Called, String> {
        let sig = site.sig();
        let mut ctor_ref = None;
        if site.has_this && matches!(&self.vals[base], Value::Ref(_)) {
            if site.name == crate::name!(".ctor") { ctor_ref = Some(self.vals[base].clone()); }
            else if site.class != crate::name!("System.Runtime.CompilerServices.TaskAwaiter") { self.vals[base] = self.read_maybe_ref(&self.vals[base])?; }
        }
        let class_args = self.site_class_args(site);
        if !class_args.is_empty() {
            let from = top - sig.param_types.len();
            for (i, n) in &site.needs.class_params {
                if let Some(real) = class_args.get(*n) {
                    let v = std::mem::take(&mut self.vals[from + i]);
                    self.vals[from + i] = self.coerce(v, real);
                }
            }
        }
        self.web.type_args = if site.spec_args.is_empty() { class_args } else { self.site_spec_args(site) };
        let args = self.take_args(base, top);
        let r = self.external_with(site.class, site.name, args, Some((sig, &site.needs)), Some(site))?;
        if let (Some(rf), Some(v)) = (ctor_ref, &r) { self.write_ref(&rf, v.clone())?; }
        Ok(self.finish_call(site, base, r))
    }

    /// newobj. While the constructor runs, the object is on the stack below its arguments.
    fn make(&mut self, site: &'static CallSite, top: usize) -> Result<Called, String> {
        if self.trace.is_some() { self.note_ref(site); }
        let sig = site.sig();
        let n = sig.param_count;
        let class_args = self.site_class_args(site);
        let base = top.checked_sub(n).ok_or("CIL stack underflow in newobj")?;
        if n == 2 && sig.param_types[1] == crate::name!("System.IntPtr") {
            let packed = self.vals[base + 1].as_i64() as u64;
            let (asm_id, method_token) = ((packed >> 32) as usize, packed as u32);
            let (type_args, method_args) = self.delegate_args(asm_id, method_token);
            let target = Box::new(std::mem::take(&mut self.vals[base]));
            self.clear_values(base, top);
            self.vals[base] = Value::obj(ObjData::Delegate { asm_id: asm_id as u32, method_token, target, type_args, method_args, declared: site.class.closed(class_args) });
            return Ok(Called::Done(base + 1));
        }
        let Some(m) = self.direct_method(site) else {
            self.web.type_args = class_args;
            let mut args = self.values();
            args.push(Value::Null);
            args.extend(self.vals[base..top].iter_mut().map(std::mem::take));
            let r = self.external_with(site.class, site.name, args, Some((sig, &site.needs)), Some(site))?;
            self.vals[base] = r.filter(|v| !v.is_null() || site.class == "System.Nullable`1").unwrap_or_else(|| Value::managed(&site.class));
            return Ok(Called::Done(base + 1));
        };
        let class = match site.made.get() { Some((e, c)) if e == self.assemblies.len() => c, _ => { let c = self.class(site.class); site.made.set(Some((self.assemblies.len(), c))); c } };
        let obj = new_instance(class, class_args);
        let targs = if m.generic_owner { let own = self.targs_up(site.class, class_args, m.def.owner_type); if own.is_empty() { class_args } else { own } } else { Targs::default() };
        if !m.ready.get() { self.method_ready(m, targs)?; }
        self.tick(m, 0);
        let direct = self.profile.is_none() && !self.jit_enabled;
        if direct && matches!(self.code(m).shape, Shape::Empty) { self.clear_values(base, top); self.vals[base] = obj; return Ok(Called::Done(base + 1)); }
        if m.native.is_some() || !direct {
            let mut args = self.values();
            args.push(obj.clone());
            args.extend(self.vals[base..top].iter_mut().map(std::mem::take));
            match m.native { Some(f) => f(self, &args)?, None => self.enter(m, args, targs, Targs::default())? };
            self.vals[base] = obj;
            return Ok(Called::Done(base + 1));
        }
        self.vals[base..top + 2].rotate_right(2);
        self.vals[base] = obj.clone();
        self.vals[base + 1] = obj;
        if let Err(e) = self.open_frame(m, base + 1, targs, Targs::default()) { self.vals[base] = Value::Null; return Err(e); }
        Ok(Called::Opened(base + 1))
    }
    /// An object whose constructor has not run.
    pub fn allocate(&mut self, ty: Name) -> Value { new_instance(self.class(ty), Targs::default()) }

    /// Marks a structure that code holds as an object or an interface. Such a value has an identity: loading it makes
    /// no copy.
    fn mark_boxed(&self, v: &Value) {
        if let Value::Obj(o) = v {
            if let ObjData::Managed { type_name, fields, .. } = &mut *o.lock().unwrap() { if type_name.has(STRUCT) { fields.insert(crate::name!("$boxed"), Value::Bool(true)); } }
        }
    }

    /// Loading a structure of the application yields a copy.
    pub fn copy_struct(&self, v: Value) -> Value {
        if let Value::Obj(o) = &v {
            if let ObjData::Managed { type_name, targs, fields } = &*o.lock().unwrap() {
                if type_name.has(STRUCT) && !fields.has(crate::name!("$boxed")) {
                    // Structures inside a structure are part of the copy.
                    let fields = fields.iter().map(|(k, x)| (*k, if matches!(x, Value::Obj(_)) { self.copy_struct(x.clone()) } else { x.clone() })).collect();
                    return Value::obj(ObjData::Managed { type_name: *type_name, targs: *targs, fields });
                }
            }
        }
        v
    }
}

fn new_instance(c: &crate::sites::Class, targs: Targs) -> Value {
    let mut fields = Fields::with_capacity(c.fields);
    if let Some(t) = &c.typed { fields.append(crate::name!("$type"), t.clone()); }
    if c.is_struct { fields.append(crate::name!("$struct"), Value::Bool(true)); }
    Value::obj(ObjData::Managed { type_name: c.name, targs, fields })
}

// ---- Arithmetic ----

fn branch(kind: u16, a: &Value, b: &Value) -> bool {
    match kind {
        0 => eq_val(a, b),
        1 => ord(a, b).is_ge(),
        2 => ord(a, b).is_gt(),
        3 => ord(a, b).is_le(),
        4 => ord(a, b).is_lt(),
        5 => !eq_val(a, b),
        6 => ord_un(a, b).is_ge(),
        7 => ord_un(a, b).is_gt(),
        8 => ord_un(a, b).is_le(),
        _ => ord_un(a, b).is_lt(),
    }
}

fn shift(op: u16, a: Value, n: u32) -> Value {
    match (a, op) {
        (Value::I8(a), 0x62) => Value::I8(a.wrapping_shl(n)),
        (Value::I8(a), 0x63) => Value::I8(a.wrapping_shr(n)),
        (Value::I8(a), _) => Value::I8((a as u64).wrapping_shr(n) as i64),
        (a, 0x62) => Value::I4(a.as_i32().wrapping_shl(n)),
        (a, 0x63) => Value::I4(a.as_i32().wrapping_shr(n)),
        (a, _) => Value::I4((a.as_i32() as u32).wrapping_shr(n) as i32),
    }
}

fn convert(op: u16, a: Value) -> Value {
    match op {
        0x67 | 0x82 | 0xB3 => Value::I4(a.as_i64() as i8 as i32),
        0x68 | 0x83 | 0xB5 => Value::I4(a.as_i64() as i16 as i32),
        0xD3 | 0xE0 if matches!(a, Value::Ref(_)) => a,
        0x6A | 0x85 | 0xB9 | 0xBA => Value::I8(a.as_i64()),
        0x6E | 0x89 => Value::I8(if let Value::I8(_) | Value::R8(_) = a { a.as_i64() } else { a.as_i32() as u32 as i64 }),
        0x6B => Value::R8(a.as_f64() as f32 as f64),
        0x6C => Value::R8(a.as_f64()),
        0x76 => Value::R8(if let Value::I8(n) = a { n as u64 as f64 } else { a.as_i32() as u32 as f64 }),
        0xD1 | 0x87 | 0xB6 => Value::I4(a.as_i64() as u16 as i32),
        0xD2 | 0x86 | 0xB4 => Value::I4(a.as_i64() as u8 as i32),
        _ => Value::I4(a.as_i64() as i32),
    }
}
