#![allow(dead_code)]

use std::collections::HashMap;

use crate::metadata::{Assembly, MethodDef};
use crate::value::Value;
use crate::vm::Vm;

/// Native x86-64 function signature for JIT-compiled CIL methods.
/// - `vm`: pointer to Vm (for string/object helper calls)
/// - `args`: pointer to i64 array of method arguments (or handle IDs)
/// - `locals`: pointer to i64 array of method local variables
/// Returns i64 result (0 for void).
pub type JitFn = unsafe extern "C" fn(vm: *mut Vm, args: *const i64, locals: *mut i64) -> i64;

pub struct CompiledMethod {
    pub name: String,
    pub il_len: usize,
    pub code_bytes: Vec<u8>,
    pub mem_ptr: *mut u8,
    pub mem_len: usize,
    pub local_count: usize,
    pub returns_void: bool,
    pub param_count: usize,
    pub has_this: bool,
    pub uses_handles: bool,
}

// Executable memory is immutable after compilation and safe to share across threads.
unsafe impl Send for CompiledMethod {}
unsafe impl Sync for CompiledMethod {}

impl CompiledMethod {
    pub fn as_fn(&self) -> JitFn {
        unsafe { std::mem::transmute::<*const u8, JitFn>(self.mem_ptr as *const u8) }
    }

    pub fn hex_dump(&self) -> String {
        self.code_bytes
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(windows)]
mod exec_mem {
    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const PAGE_EXECUTE_READWRITE: u32 = 0x40;

    extern "system" {
        fn VirtualAlloc(addr: *mut u8, size: usize, alloc_type: u32, protect: u32) -> *mut u8;
    }

    pub fn alloc_exec(code: &[u8]) -> Result<(*mut u8, usize), String> {
        let len = code.len().max(1);
        let ptr = unsafe {
            VirtualAlloc(
                std::ptr::null_mut(),
                len,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
        };
        if ptr.is_null() {
            return Err("VirtualAlloc failed".into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), ptr, code.len());
        }
        Ok((ptr, len))
    }
}

#[cfg(unix)]
mod exec_mem {
    const PROT_READ: i32 = 1;
    const PROT_WRITE: i32 = 2;
    const PROT_EXEC: i32 = 4;
    const MAP_PRIVATE: i32 = 0x02;
    #[cfg(target_os = "macos")]
    const MAP_ANON: i32 = 0x1000;
    #[cfg(not(target_os = "macos"))]
    const MAP_ANON: i32 = 0x20;

    extern "C" {
        fn mmap(
            addr: *mut u8,
            len: usize,
            prot: i32,
            flags: i32,
            fd: i32,
            offset: isize,
        ) -> *mut u8;
    }

    pub fn alloc_exec(code: &[u8]) -> Result<(*mut u8, usize), String> {
        let len = code.len().max(4096);
        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                PROT_READ | PROT_WRITE | PROT_EXEC,
                MAP_PRIVATE | MAP_ANON,
                -1,
                0,
            )
        };
        if ptr as isize == -1 {
            return Err("mmap failed".into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), ptr, code.len());
        }
        Ok((ptr, len))
    }
}

/// Runtime helper callable directly from JITted x86-64 machine code:
/// returns UTF-16 length of a string handle stored in `vm.jit_handles`.
pub unsafe extern "C" fn jit_helper_str_len(vm: *mut Vm, handle: i64) -> i64 {
    let vm = &*vm;
    match vm.jit_handles.get(handle as usize) {
        Some(Value::Str(s)) => s.encode_utf16().count() as i64,
        _ => 0,
    }
}

/// Runtime helper callable directly from JITted x86-64 machine code:
/// returns UTF-16 code unit at `idx` of a string handle.
pub unsafe extern "C" fn jit_helper_str_char(vm: *mut Vm, handle: i64, idx: i64) -> i64 {
    let vm = &*vm;
    match vm.jit_handles.get(handle as usize) {
        Some(Value::Str(s)) => s.encode_utf16().nth(idx as usize).unwrap_or(0) as i64,
        _ => 0,
    }
}

struct Patch {
    patch_pos: usize,     // offset of rel32 in `buf`
    next_native: usize,   // offset of instruction following branch
    target_il_pc: usize,  // destination IL bytecode offset
}

struct X64Emitter {
    buf: Vec<u8>,
}

impl X64Emitter {
    fn new() -> Self {
        Self { buf: Vec::with_capacity(256) }
    }

    fn emit(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    fn emit_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn emit_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Standard prologue: saves callee-saved regs and loads:
    /// r12 = vm, r13 = args, r14 = locals.
    fn emit_prologue(&mut self) {
        self.emit(&[0x55]);                   // push rbp
        self.emit(&[0x48, 0x89, 0xE5]);       // mov rbp, rsp
        self.emit(&[0x53]);                   // push rbx
        self.emit(&[0x41, 0x54]);             // push r12
        self.emit(&[0x41, 0x55]);             // push r13
        self.emit(&[0x41, 0x56]);             // push r14
        self.emit(&[0x41, 0x57]);             // push r15

        #[cfg(windows)]
        {
            // Windows x64 ABI: rcx=vm, rdx=args, r8=locals
            self.emit(&[0x49, 0x89, 0xCC]);   // mov r12, rcx
            self.emit(&[0x49, 0x89, 0xD5]);   // mov r13, rdx
            self.emit(&[0x4D, 0x89, 0xC6]);   // mov r14, r8
        }
        #[cfg(not(windows))]
        {
            // System V x64 ABI: rdi=vm, rsi=args, rdx=locals
            self.emit(&[0x49, 0x89, 0xFC]);   // mov r12, rdi
            self.emit(&[0x49, 0x89, 0xF5]);   // mov r13, rsi
            self.emit(&[0x49, 0x89, 0xD6]);   // mov r14, rdx
        }
    }

    /// Standard epilogue: restores rsp from rbp-40, pops callee-saved regs, ret.
    fn emit_epilogue(&mut self) {
        self.emit(&[0x48, 0x8D, 0x65, 0xD8]); // lea rsp, [rbp - 40]
        self.emit(&[0x41, 0x5F]);             // pop r15
        self.emit(&[0x41, 0x5E]);             // pop r14
        self.emit(&[0x41, 0x5D]);             // pop r13
        self.emit(&[0x41, 0x5C]);             // pop r12
        self.emit(&[0x5B]);                   // pop rbx
        self.emit(&[0x5D]);                   // pop rbp
        self.emit(&[0xC3]);                   // ret
    }

    fn push_imm32(&mut self, v: i32) {
        self.emit(&[0xB8]);                   // mov eax, imm32
        self.emit_i32(v);
        self.emit(&[0x48, 0x63, 0xC0]);       // movsxd rax, eax
        self.emit(&[0x50]);                   // push rax
    }

    fn load_arg(&mut self, idx: usize) {
        self.emit(&[0x49, 0x8B, 0x85]);       // mov rax, [r13 + disp32]
        self.emit_i32((idx * 8) as i32);
        self.emit(&[0x50]);                   // push rax
    }

    fn store_arg(&mut self, idx: usize) {
        self.emit(&[0x58]);                   // pop rax
        self.emit(&[0x49, 0x89, 0x85]);       // mov [r13 + disp32], rax
        self.emit_i32((idx * 8) as i32);
    }

    fn load_loc(&mut self, idx: usize) {
        self.emit(&[0x49, 0x8B, 0x86]);       // mov rax, [r14 + disp32]
        self.emit_i32((idx * 8) as i32);
        self.emit(&[0x50]);                   // push rax
    }

    fn store_loc(&mut self, idx: usize) {
        self.emit(&[0x58]);                   // pop rax
        self.emit(&[0x49, 0x89, 0x86]);       // mov [r14 + disp32], rax
        self.emit_i32((idx * 8) as i32);
    }

    /// Calls a 2-arg C helper `fn(vm, a1) -> i64` with 16-byte stack alignment + Windows shadow space.
    fn call_helper_1(&mut self, fn_ptr: usize) {
        self.emit(&[0x58]);                   // pop rax (a1)
        self.emit(&[0x48, 0x89, 0xE3]);       // mov rbx, rsp
        self.emit(&[0x48, 0x83, 0xE4, 0xF0]); // and rsp, -16
        self.emit(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32 (shadow space)
        #[cfg(windows)]
        {
            self.emit(&[0x4C, 0x89, 0xE1]);   // mov rcx, r12 (vm)
            self.emit(&[0x48, 0x89, 0xC2]);   // mov rdx, rax (a1)
        }
        #[cfg(not(windows))]
        {
            self.emit(&[0x4C, 0x89, 0xE7]);   // mov rdi, r12 (vm)
            self.emit(&[0x48, 0x89, 0xC6]);   // mov rsi, rax (a1)
        }
        self.emit(&[0x48, 0xB8]);             // mov rax, fn_ptr
        self.emit_u64(fn_ptr as u64);
        self.emit(&[0xFF, 0xD0]);             // call rax
        self.emit(&[0x48, 0x89, 0xDC]);       // mov rsp, rbx
        self.emit(&[0x50]);                   // push rax
    }

    /// Calls a 3-arg C helper `fn(vm, a1, a2) -> i64`.
    fn call_helper_2(&mut self, fn_ptr: usize) {
        self.emit(&[0x59]);                   // pop rcx (a2)
        self.emit(&[0x58]);                   // pop rax (a1)
        self.emit(&[0x48, 0x89, 0xE3]);       // mov rbx, rsp
        self.emit(&[0x48, 0x83, 0xE4, 0xF0]); // and rsp, -16
        self.emit(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32
        #[cfg(windows)]
        {
            self.emit(&[0x49, 0x89, 0xC8]);   // mov r8, rcx (a2)
            self.emit(&[0x48, 0x89, 0xC2]);   // mov rdx, rax (a1)
            self.emit(&[0x4C, 0x89, 0xE1]);   // mov rcx, r12 (vm)
        }
        #[cfg(not(windows))]
        {
            self.emit(&[0x48, 0x89, 0xCA]);   // mov rdx, rcx (a2)
            self.emit(&[0x48, 0x89, 0xC6]);   // mov rsi, rax (a1)
            self.emit(&[0x4C, 0x89, 0xE7]);   // mov rdi, r12 (vm)
        }
        self.emit(&[0x48, 0xB8]);             // mov rax, fn_ptr
        self.emit_u64(fn_ptr as u64);
        self.emit(&[0xFF, 0xD0]);             // call rax
        self.emit(&[0x48, 0x89, 0xDC]);       // mov rsp, rbx
        self.emit(&[0x50]);                   // push rax
    }
}

/// Attempts to compile a CIL MethodDef into native x86-64 machine code.
/// Returns `Ok(CompiledMethod)` if all opcodes in the method are supported by the JIT,
/// or `Err(reason)` if the method should fall back to the interpreter.
pub fn try_compile_method(asm: &Assembly, md: &MethodDef) -> Result<CompiledMethod, String> {
    let body = md.body.as_ref().ok_or("no IL body")?;
    if !body.eh_clauses.is_empty() {
        return Err("has exception handlers".into());
    }
    // Registers hold plain 32-bit values, so every value that enters or leaves must be one. Strings may enter as
    // handles. Without this check, `c => c` on a string would return an integer.
    let small = |t: &str| matches!(t, "System.Boolean" | "System.Char" | "System.SByte" | "System.Byte" | "System.Int16" | "System.UInt16" | "System.Int32" | "System.UInt32");
    if !(md.sig.returns_void || small(&md.sig.ret_type)) || !md.sig.param_types.iter().all(|t| small(t) || t == "System.String") || !body.local_types.iter().all(|t| small(t)) {
        return Err("signature is not 32-bit integral".into());
    }
    let code = &body.code;
    let mut e = X64Emitter::new();
    let mut il_to_native: HashMap<usize, usize> = HashMap::new();
    let mut patches: Vec<Patch> = Vec::new();
    let mut uses_handles = false;

    e.emit_prologue();

    let mut pc = 0usize;
    while pc < code.len() {
        il_to_native.insert(pc, e.buf.len());
        let op = code[pc];
        pc += 1;

        match op {
            0x00 => {} // nop
            0x02 => e.load_arg(0),
            0x03 => e.load_arg(1),
            0x04 => e.load_arg(2),
            0x05 => e.load_arg(3),
            0x06 => e.load_loc(0),
            0x07 => e.load_loc(1),
            0x08 => e.load_loc(2),
            0x09 => e.load_loc(3),
            0x0A => e.store_loc(0),
            0x0B => e.store_loc(1),
            0x0C => e.store_loc(2),
            0x0D => e.store_loc(3),
            0x0E => { let i = code[pc] as usize; pc += 1; e.load_arg(i); }
            0x10 => { let i = code[pc] as usize; pc += 1; e.store_arg(i); }
            0x11 => { let i = code[pc] as usize; pc += 1; e.load_loc(i); }
            0x13 => { let i = code[pc] as usize; pc += 1; e.store_loc(i); }
            0x14 => e.push_imm32(0), // ldnull
            0x15 => e.push_imm32(-1),
            0x16 => e.push_imm32(0),
            0x17 => e.push_imm32(1),
            0x18 => e.push_imm32(2),
            0x19 => e.push_imm32(3),
            0x1A => e.push_imm32(4),
            0x1B => e.push_imm32(5),
            0x1C => e.push_imm32(6),
            0x1D => e.push_imm32(7),
            0x1E => e.push_imm32(8),
            0x1F => { let v = code[pc] as i8 as i32; pc += 1; e.push_imm32(v); }
            0x20 => {
                let v = i32::from_le_bytes([code[pc], code[pc + 1], code[pc + 2], code[pc + 3]]);
                pc += 4;
                e.push_imm32(v);
            }
            0x25 => {
                // dup
                e.emit(&[0x48, 0x8B, 0x04, 0x24]); // mov rax, [rsp]
                e.emit(&[0x50]);                   // push rax
            }
            0x26 => e.emit(&[0x58]), // pop

            // Call to supported fast native helpers (e.g. String.get_Length, String.get_Chars)
            0x28 | 0x6F => {
                let tok = u32::from_le_bytes([code[pc], code[pc + 1], code[pc + 2], code[pc + 3]]);
                pc += 4;
                if (tok >> 24) == 0x0A {
                    let row = (tok & 0x00FF_FFFF) as usize;
                    let mr = asm.member_refs.get(row.saturating_sub(1)).ok_or("bad memberref")?;
                    match (mr.class_name.as_str(), mr.name.as_str()) {
                        ("System.String", "get_Length") => {
                            uses_handles = true;
                            e.call_helper_1(jit_helper_str_len as *const () as usize);
                        }
                        ("System.String", "get_Chars") => {
                            uses_handles = true;
                            e.call_helper_2(jit_helper_str_char as *const () as usize);
                        }
                        _ => return Err(format!("unsupported call {}::{}", mr.class_name, mr.name)),
                    }
                } else {
                    return Err(format!("unsupported call token 0x{:08X}", tok));
                }
            }

            // ret
            0x2A => {
                if md.sig.returns_void {
                    e.emit(&[0x31, 0xC0]); // xor eax, eax
                } else {
                    e.emit(&[0x58]);       // pop rax
                }
                e.emit_epilogue();
            }

            // Branches (short & long)
            0x2B | 0x38 => {
                let target = read_branch_target(code, &mut pc, op == 0x2B);
                e.emit(&[0xE9]);
                let patch_pos = e.buf.len();
                e.emit_i32(0);
                patches.push(Patch { patch_pos, next_native: e.buf.len(), target_il_pc: target });
            }
            0x2C | 0x39 => {
                // brfalse
                let target = read_branch_target(code, &mut pc, op == 0x2C);
                e.emit(&[0x58]);                   // pop rax
                e.emit(&[0x48, 0x85, 0xC0]);       // test rax, rax
                e.emit(&[0x0F, 0x84]);             // je rel32
                let patch_pos = e.buf.len();
                e.emit_i32(0);
                patches.push(Patch { patch_pos, next_native: e.buf.len(), target_il_pc: target });
            }
            0x2D | 0x3A => {
                // brtrue
                let target = read_branch_target(code, &mut pc, op == 0x2D);
                e.emit(&[0x58]);                   // pop rax
                e.emit(&[0x48, 0x85, 0xC0]);       // test rax, rax
                e.emit(&[0x0F, 0x85]);             // jne rel32
                let patch_pos = e.buf.len();
                e.emit_i32(0);
                patches.push(Patch { patch_pos, next_native: e.buf.len(), target_il_pc: target });
            }
            0x2E..=0x37 | 0x3B..=0x44 => {
                let is_short = op <= 0x37;
                let target = read_branch_target(code, &mut pc, is_short);
                let jcc = match op {
                    0x2E | 0x3B => 0x84, // beq  -> je
                    0x2F | 0x3C => 0x8D, // bge  -> jge
                    0x30 | 0x3D => 0x8F, // bgt  -> jg
                    0x31 | 0x3E => 0x8E, // ble  -> jle
                    0x32 | 0x3F => 0x8C, // blt  -> jl
                    0x33 | 0x40 => 0x85, // bne  -> jne
                    0x34 | 0x41 => 0x83, // bge.un -> jae
                    0x35 | 0x42 => 0x87, // bgt.un -> ja
                    0x36 | 0x43 => 0x86, // ble.un -> jbe
                    0x37 | 0x44 => 0x82, // blt.un -> jb
                    _ => unreachable!(),
                };
                e.emit(&[0x59, 0x58]);             // pop rcx (b); pop rax (a)
                e.emit(&[0x39, 0xC8]);             // cmp eax, ecx
                e.emit(&[0x0F, jcc]);              // jcc rel32
                let patch_pos = e.buf.len();
                e.emit_i32(0);
                patches.push(Patch { patch_pos, next_native: e.buf.len(), target_il_pc: target });
            }

            // Arithmetic & Bitwise
            0x58 => { e.emit(&[0x59, 0x58, 0x01, 0xC8, 0x48, 0x63, 0xC0, 0x50]); } // add
            0x59 => { e.emit(&[0x59, 0x58, 0x29, 0xC8, 0x48, 0x63, 0xC0, 0x50]); } // sub
            0x5A => { e.emit(&[0x59, 0x58, 0x0F, 0xAF, 0xC1, 0x48, 0x63, 0xC0, 0x50]); } // mul
            0x5B => { e.emit(&[0x59, 0x58, 0x99, 0xF7, 0xF9, 0x48, 0x63, 0xC0, 0x50]); } // div
            0x5D => { e.emit(&[0x59, 0x58, 0x99, 0xF7, 0xF9, 0x89, 0xD0, 0x48, 0x63, 0xC0, 0x50]); } // rem
            0x5F => { e.emit(&[0x59, 0x58, 0x21, 0xC8, 0x48, 0x63, 0xC0, 0x50]); } // and
            0x60 => { e.emit(&[0x59, 0x58, 0x09, 0xC8, 0x48, 0x63, 0xC0, 0x50]); } // or
            0x61 => { e.emit(&[0x59, 0x58, 0x31, 0xC8, 0x48, 0x63, 0xC0, 0x50]); } // xor
            0x62 => { e.emit(&[0x59, 0x58, 0xD3, 0xE0, 0x48, 0x63, 0xC0, 0x50]); } // shl
            0x63 => { e.emit(&[0x59, 0x58, 0xD3, 0xF8, 0x48, 0x63, 0xC0, 0x50]); } // shr
            0x64 => { e.emit(&[0x59, 0x58, 0xD3, 0xE8, 0x48, 0x63, 0xC0, 0x50]); } // shr.un
            0x65 => { e.emit(&[0x58, 0xF7, 0xD8, 0x48, 0x63, 0xC0, 0x50]); }       // neg
            0x66 => { e.emit(&[0x58, 0xF7, 0xD0, 0x48, 0x63, 0xC0, 0x50]); }       // not

            // Two-byte 0xFE comparisons
            0xFE => {
                let op2 = code[pc];
                pc += 1;
                let setcc = match op2 {
                    0x01 => 0x94, // ceq -> sete
                    0x02 => 0x9F, // cgt -> setg
                    0x03 => 0x97, // cgt.un -> seta
                    0x04 => 0x9C, // clt -> setl
                    0x05 => 0x92, // clt.un -> setb
                    _ => return Err(format!("unsupported 0xFE 0x{:02X}", op2)),
                };
                e.emit(&[0x59, 0x58, 0x39, 0xC8, 0x0F, setcc, 0xC0, 0x0F, 0xB6, 0xC0, 0x50]);
            }

            _ => return Err(format!("unsupported opcode 0x{:02X}", op)),
        }
    }

    // Backpatch all branch targets
    for p in patches {
        let &dest_native = il_to_native
            .get(&p.target_il_pc)
            .ok_or_else(|| format!("invalid branch target IL pc {}", p.target_il_pc))?;
        let rel = (dest_native as isize - p.next_native as isize) as i32;
        e.buf[p.patch_pos..p.patch_pos + 4].copy_from_slice(&rel.to_le_bytes());
    }

    let (mem_ptr, mem_len) = exec_mem::alloc_exec(&e.buf)?;
    Ok(CompiledMethod {
        name: format!("{}::{}", md.owner_type, md.name),
        il_len: code.len(),
        code_bytes: e.buf,
        mem_ptr,
        mem_len,
        local_count: body.local_count,
        returns_void: md.sig.returns_void,
        param_count: md.sig.param_count,
        has_this: md.sig.has_this,
        uses_handles,
    })
}

fn read_branch_target(code: &[u8], pc: &mut usize, is_short: bool) -> usize {
    if is_short {
        let d = code[*pc] as i8 as isize;
        *pc += 1;
        (*pc as isize + d) as usize
    } else {
        let d = i32::from_le_bytes([code[*pc], code[*pc + 1], code[*pc + 2], code[*pc + 3]]) as isize;
        *pc += 4;
        (*pc as isize + d) as usize
    }
}
