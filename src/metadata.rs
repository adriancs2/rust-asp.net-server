#![allow(dead_code)]
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Section {
    pub virtual_address: u32,
    pub virtual_size: u32,
    pub raw_offset: u32,
    pub raw_size: u32,
}

#[derive(Debug, Clone)]
pub struct TypeRef {
    pub resolution_scope: u32,
    pub name: String,
    pub namespace: String,
    pub full_name: String,
    pub assembly_name: String,
}

impl TypeRef {
    pub fn full_name(&self) -> String {
        self.full_name.clone()
    }
}

#[derive(Debug, Clone)]
pub struct TypeDef {
    pub index: usize, // 1-based
    pub flags: u32,
    pub name: String,
    pub namespace: String,
    pub extends: u32,
    pub field_list: usize,
    pub method_list: usize,
    pub field_end: usize,
    pub method_end: usize,
    pub full_name: String,
}

#[derive(Debug, Clone)]
pub struct FieldDef {
    pub index: usize, // 1-based
    pub flags: u32,
    pub name: String,
    pub owner_type: String,
    pub type_name: String,
}

#[derive(Debug, Clone, Default)]
pub struct MethodSig {
    pub has_this: bool,
    pub generic_param_count: usize,
    pub param_count: usize,
    pub returns_void: bool,
    pub ret_type: String,
    pub param_types: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct EhClause {
    pub flags: u32, // 0 = catch, 2 = finally, 4 = fault
    pub try_offset: usize,
    pub try_length: usize,
    pub handler_offset: usize,
    pub handler_length: usize,
    pub class_token: u32,
}

#[derive(Debug, Clone)]
pub struct MethodBody {
    pub max_stack: usize,
    pub code: Vec<u8>,
    pub local_count: usize,
    pub local_types: Vec<String>,
    pub eh_clauses: Vec<EhClause>,
}

#[derive(Debug, Clone)]
pub struct MethodDef {
    pub index: usize, // 1-based
    pub rva: u32,
    pub flags: u16,
    pub name: String,
    pub owner_type: String,
    pub param_names: Vec<String>,
    pub sig: MethodSig,
    pub body: Option<Arc<MethodBody>>,
}

#[derive(Debug, Clone)]
pub struct MemberRef {
    pub class_coded: u32,
    pub class_name: String,
    pub class_assembly: String,
    pub class_args: Vec<String>, // generic arguments of the declaring type
    pub name: String,
    pub is_field: bool,
    pub sig: MethodSig,
}

#[derive(Debug, Clone)]
pub struct MethodSpec {
    pub method_token: u32,
    pub type_args: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Assembly {
    pub name: String,
    pub data: Vec<u8>,
    pub sections: Vec<Section>,
    pub strings_heap: Vec<u8>,
    pub us_heap: Vec<u8>,
    pub blob_heap: Vec<u8>,
    pub assembly_refs: Vec<String>,  // 0-based (row i+1)
    pub type_refs: Vec<TypeRef>,     // 0-based (row i+1)
    pub type_defs: Vec<TypeDef>,     // 0-based (row i+1)
    pub field_defs: Vec<FieldDef>,   // 0-based (row i+1)
    pub method_defs: Vec<Arc<MethodDef>>, // 0-based (row i+1)
    pub member_refs: Vec<Arc<MemberRef>>, // 0-based (row i+1)
    pub method_specs: Vec<MethodSpec>,
    pub type_specs: Vec<String>,
    pub type_spec_assemblies: Vec<String>,
    pub type_spec_args: Vec<Vec<String>>,
    pub interfaces: HashMap<String, Vec<String>>,
    pub field_data: HashMap<usize, usize>, // 0-based field index -> file offset (FieldRVA)
    pub constants: HashMap<usize, i64>,    // 0-based field index -> integral literal (enum members)
    pub custom_attrs: Vec<(u32, String, Vec<u8>)>, // parent coded token, attribute type, value blob
    pub properties: Vec<(String, String)>, // declaring type, property name in declaration order
    pub type_by_name: HashMap<String, usize>, // full_name -> 0-based index in type_defs
}

fn read_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_u64(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

pub fn read_compressed_uint(buf: &[u8], pos: &mut usize) -> usize {
    let b0 = buf[*pos] as usize;
    if (b0 & 0x80) == 0 {
        *pos += 1;
        b0
    } else if (b0 & 0xC0) == 0x80 {
        let b1 = buf[*pos + 1] as usize;
        *pos += 2;
        ((b0 & 0x3F) << 8) | b1
    } else {
        let b1 = buf[*pos + 1] as usize;
        let b2 = buf[*pos + 2] as usize;
        let b3 = buf[*pos + 3] as usize;
        *pos += 4;
        ((b0 & 0x1F) << 24) | (b1 << 16) | (b2 << 8) | b3
    }
}

fn read_cstr(heap: &[u8], idx: usize) -> String {
    if idx >= heap.len() {
        return String::new();
    }
    let mut end = idx;
    while end < heap.len() && heap[end] != 0 {
        end += 1;
    }
    String::from_utf8_lossy(&heap[idx..end]).into_owned()
}

fn read_blob<'a>(heap: &'a [u8], idx: usize) -> &'a [u8] {
    if idx >= heap.len() {
        return &[];
    }
    let mut pos = idx;
    let len = read_compressed_uint(heap, &mut pos);
    let end = (pos + len).min(heap.len());
    &heap[pos..end]
}

fn parse_method_sig(blob: &[u8]) -> (bool, MethodSig) {
    if blob.is_empty() {
        return (
            false,
            MethodSig {
                returns_void: true,
                ..Default::default()
            },
        );
    }
    let cc = blob[0];
    if (cc & 0x0F) == 0x06 {
        // FIELD signature
        return (
            true,
            MethodSig {
                returns_void: false,
                ..Default::default()
            },
        );
    }
    let has_this = (cc & 0x20) != 0 && (cc & 0x40) == 0;
    let is_generic = (cc & 0x10) != 0;
    let mut pos = 1;
    let generic_param_count = if is_generic && pos < blob.len() {
        read_compressed_uint(blob, &mut pos)
    } else {
        0
    };
    let param_count = if pos < blob.len() {
        read_compressed_uint(blob, &mut pos)
    } else {
        0
    };
    // Skip custom modifiers on return type if any (0x1F CMOD_REQD, 0x20 CMOD_OPT)
    while pos < blob.len() && (blob[pos] == 0x1F || blob[pos] == 0x20) {
        pos += 1;
        let _ = read_compressed_uint(blob, &mut pos);
    }
    let returns_void = if pos < blob.len() {
        blob[pos] == 0x01 // ELEMENT_TYPE_VOID
    } else {
        true
    };
    (
        false,
        MethodSig {
            has_this,
            generic_param_count,
            param_count,
            returns_void,
            ..Default::default()
        },
    )
}

/// Decodes one type signature (ECMA-335 II.23.2.12) into a readable name such as `System.Int32` or `X[]`.
fn decode_type(blob: &[u8], p: &mut usize, name_of: &dyn Fn(u32) -> String) -> String {
    if *p >= blob.len() {
        return String::new();
    }
    let et = blob[*p];
    *p += 1;
    let simple = match et {
        0x01 => "System.Void",
        0x02 => "System.Boolean",
        0x03 => "System.Char",
        0x04 => "System.SByte",
        0x05 => "System.Byte",
        0x06 => "System.Int16",
        0x07 => "System.UInt16",
        0x08 => "System.Int32",
        0x09 => "System.UInt32",
        0x0A => "System.Int64",
        0x0B => "System.UInt64",
        0x0C => "System.Single",
        0x0D => "System.Double",
        0x0E => "System.String",
        0x18 => "System.IntPtr",
        0x19 => "System.UIntPtr",
        0x1C => "System.Object",
        _ => "",
    };
    if !simple.is_empty() {
        return simple.into();
    }
    match et {
        0x10 => format!("{}&", decode_type(blob, p, name_of)),
        0x0F => format!("{}*", decode_type(blob, p, name_of)),
        0x1D => format!("{}[]", decode_type(blob, p, name_of)),
        0x45 => decode_type(blob, p, name_of),
        0x1F | 0x20 => {
            let _ = read_compressed_uint(blob, p);
            decode_type(blob, p, name_of)
        }
        0x11 | 0x12 => name_of(read_compressed_uint(blob, p) as u32),
        0x13 => format!("!{}", read_compressed_uint(blob, p)),
        0x1E => format!("!!{}", read_compressed_uint(blob, p)),
        0x14 => {
            // Multi-dimensional array: element, rank, sizes, lower bounds
            let el = decode_type(blob, p, name_of);
            let rank = read_compressed_uint(blob, p);
            for _ in 0..2 {
                let n = read_compressed_uint(blob, p);
                for _ in 0..n {
                    let _ = read_compressed_uint(blob, p);
                }
            }
            format!("{}[{}]", el, ",".repeat(rank.saturating_sub(1)))
        }
        0x15 => {
            *p += 1;
            let base = name_of(read_compressed_uint(blob, p) as u32);
            let n = read_compressed_uint(blob, p);
            let args: Vec<String> = (0..n).map(|_| decode_type(blob, p, name_of)).collect();
            format!("{}<{}>", base, args.join(","))
        }
        _ => String::new(),
    }
}

/// Fills in the return and parameter type names of a method signature.
fn decode_sig_types(blob: &[u8], sig: &mut MethodSig, name_of: &dyn Fn(u32) -> String) {
    if blob.is_empty() || (blob[0] & 0x0F) == 0x06 {
        return;
    }
    let mut p = 1;
    if (blob[0] & 0x10) != 0 {
        let _ = read_compressed_uint(blob, &mut p);
    }
    let _ = read_compressed_uint(blob, &mut p);
    sig.ret_type = decode_type(blob, &mut p, name_of);
    sig.param_types = (0..sig.param_count).map(|_| decode_type(blob, &mut p, name_of)).collect();
}

/// Position of the generic argument list. Compiler-generated names such as `<>f__AnonymousType0` also start with '<'.
fn args_start(name: &str) -> Option<usize> {
    let tick = name.find('`')?;
    name[tick..].find('<').map(|i| i + tick)
}

/// `List`1<System.Int32>` -> `List`1`
pub fn strip_args(name: &str) -> &str {
    args_start(name).map(|i| &name[..i]).unwrap_or(name)
}

/// `A<B<C>,D>` -> ["B<C>", "D"]
pub fn generic_args(name: &str) -> Vec<String> {
    let Some(start) = args_start(name) else { return Vec::new() };
    let inner = &name[start + 1..name.rfind('>').unwrap_or(name.len())];
    let (mut depth, mut last, mut out) = (0, 0, Vec::new());
    for (i, c) in inner.char_indices() {
        match c {
            '<' | '[' => depth += 1,
            '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(inner[last..i].to_string());
                last = i + 1;
            }
            _ => {}
        }
    }
    out.push(inner[last..].to_string());
    out
}

fn parse_locals_count(blob: &[u8]) -> usize {
    if blob.len() < 2 || blob[0] != 0x07 {
        return 0;
    }
    let mut pos = 1;
    read_compressed_uint(blob, &mut pos)
}

impl Assembly {
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let data = fs::read(path.as_ref()).map_err(|e| format!("Failed to read DLL: {}", e))?;
        if data.len() < 0x40 || &data[0..2] != b"MZ" {
            return Err("Not a valid PE file".into());
        }
        let pe_off = read_u32(&data, 0x3C) as usize;
        if &data[pe_off..pe_off + 4] != b"PE\0\0" {
            return Err("Invalid PE signature".into());
        }
        let num_sections = read_u16(&data, pe_off + 6) as usize;
        let opt_size = read_u16(&data, pe_off + 20) as usize;
        let opt_off = pe_off + 24;
        let magic = read_u16(&data, opt_off);
        let dd_off = match magic {
            0x10B => opt_off + 96,  // PE32
            0x20B => opt_off + 112, // PE32+
            _ => return Err(format!("Unknown PE magic: 0x{:X}", magic)),
        };
        // Data directory 14 = CLR Runtime Header
        let clr_rva = read_u32(&data, dd_off + 14 * 8);
        if clr_rva == 0 {
            return Err("Not a .NET assembly (no CLR header)".into());
        }

        let sec_off = opt_off + opt_size;
        let mut sections = Vec::with_capacity(num_sections);
        for i in 0..num_sections {
            let s = sec_off + i * 40;
            sections.push(Section {
                virtual_size: read_u32(&data, s + 8),
                virtual_address: read_u32(&data, s + 12),
                raw_size: read_u32(&data, s + 16),
                raw_offset: read_u32(&data, s + 20),
            });
        }

        let rva_to_off = |rva: u32| -> Option<usize> {
            for sec in &sections {
                let size = sec.virtual_size.max(sec.raw_size);
                if rva >= sec.virtual_address && rva < sec.virtual_address + size {
                    return Some((sec.raw_offset + (rva - sec.virtual_address)) as usize);
                }
            }
            None
        };

        let clr_off = rva_to_off(clr_rva).ok_or("CLR header RVA unmapped")?;
        let md_rva = read_u32(&data, clr_off + 8);
        let md_off = rva_to_off(md_rva).ok_or("Metadata RVA unmapped")?;
        if &data[md_off..md_off + 4] != b"BSJB" {
            return Err("Invalid CLI metadata signature".into());
        }

        let ver_len = read_u32(&data, md_off + 12) as usize;
        let mut pos = md_off + 16 + ver_len;
        pos += 2; // flags
        let stream_count = read_u16(&data, pos) as usize;
        pos += 2;

        let mut tilde_off = 0usize;
        let mut strings_heap = Vec::new();
        let mut us_heap = Vec::new();
        let mut blob_heap = Vec::new();

        for _ in 0..stream_count {
            let s_off = read_u32(&data, pos) as usize;
            let s_size = read_u32(&data, pos + 4) as usize;
            pos += 8;
            let name_start = pos;
            while data[pos] != 0 {
                pos += 1;
            }
            let name = String::from_utf8_lossy(&data[name_start..pos]).into_owned();
            pos = (pos + 4) & !3; // 4-byte align including null terminator
            let abs = md_off + s_off;
            match name.as_str() {
                "#~" | "#-" => tilde_off = abs,
                "#Strings" => strings_heap = data[abs..abs + s_size].to_vec(),
                "#US" => us_heap = data[abs..abs + s_size].to_vec(),
                "#Blob" => blob_heap = data[abs..abs + s_size].to_vec(),
                _ => {}
            }
        }

        if tilde_off == 0 {
            return Err("Missing #~ metadata stream".into());
        }

        // Parse #~ header
        let heap_sizes = data[tilde_off + 6];
        let str_idx_size = if (heap_sizes & 1) != 0 { 4 } else { 2 };
        let guid_idx_size = if (heap_sizes & 2) != 0 { 4 } else { 2 };
        let blob_idx_size = if (heap_sizes & 4) != 0 { 4 } else { 2 };
        let valid = read_u64(&data, tilde_off + 8);
        let mut tpos = tilde_off + 24;
        let mut counts = [0usize; 64];
        for i in 0..64 {
            if (valid & (1u64 << i)) != 0 {
                counts[i] = read_u32(&data, tpos) as usize;
                tpos += 4;
            }
        }

        let tbl_idx_size = |t: usize| -> usize {
            if counts[t] < 65536 { 2 } else { 4 }
        };
        let coded_size = |tables: &[usize], tag_bits: u32| -> usize {
            let max_rows = tables.iter().map(|&t| counts[t]).max().unwrap_or(0);
            if max_rows < (1usize << (16 - tag_bits)) { 2 } else { 4 }
        };

        let read_idx = |buf: &[u8], p: &mut usize, sz: usize| -> u32 {
            let v = if sz == 2 {
                read_u16(buf, *p) as u32
            } else {
                read_u32(buf, *p)
            };
            *p += sz;
            v
        };

        let sz_td_or_ref = coded_size(&[0x02, 0x01, 0x1B], 2);
        let sz_has_const = coded_size(&[0x04, 0x08, 0x17], 2);
        let sz_has_ca = coded_size(
            &[
                0x06, 0x04, 0x01, 0x02, 0x08, 0x09, 0x0A, 0x00, 0x0E, 0x17, 0x14, 0x11, 0x1A,
                0x1B, 0x20, 0x23, 0x26, 0x27, 0x28, 0x2A, 0x2C, 0x2B,
            ],
            5,
        );
        let sz_has_fm = coded_size(&[0x04, 0x08], 1);
        let sz_has_ds = coded_size(&[0x02, 0x06, 0x20], 2);
        let sz_mr_parent = coded_size(&[0x02, 0x01, 0x1A, 0x06, 0x1B], 3);
        let sz_has_sem = coded_size(&[0x14, 0x17], 1);
        let sz_mdef_or_ref = coded_size(&[0x06, 0x0A], 1);
        let sz_mf = coded_size(&[0x04, 0x06], 1);
        let sz_impl = coded_size(&[0x26, 0x23, 0x27], 2);
        let sz_ca_type = coded_size(&[0x06, 0x0A], 3);
        let sz_res_scope = coded_size(&[0x00, 0x1A, 0x23, 0x01], 2);
        let sz_type_or_mdef = coded_size(&[0x02, 0x06], 1);

        let mut assembly_name = path
            .as_ref()
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut assembly_refs = Vec::new();
        let mut type_refs = Vec::new();
        let mut type_defs = Vec::new();
        let mut raw_fields: Vec<(u32, String, usize)> = Vec::new();
        let mut raw_methods: Vec<(u32, u16, String, MethodSig, usize, usize)> = Vec::new();
        let mut raw_member_refs: Vec<(u32, String, bool, MethodSig, usize)> = Vec::new();
        let mut stand_alone_sigs: Vec<Vec<u8>> = Vec::new();
        let mut raw_type_specs: Vec<Vec<u8>> = Vec::new();
        let mut nested_classes: Vec<(usize, usize)> = Vec::new();
        let mut raw_method_specs: Vec<(u32, usize)> = Vec::new();
        let mut raw_params: Vec<(u16, String)> = Vec::new();
        let mut raw_impls: Vec<(usize, u32)> = Vec::new();
        let mut raw_rvas: Vec<(u32, usize)> = Vec::new();
        let mut constants: HashMap<usize, i64> = HashMap::new();
        let mut raw_attrs: Vec<(u32, u32, usize)> = Vec::new();
        let mut property_map: Vec<(usize, usize)> = Vec::new();
        let mut property_names: Vec<String> = Vec::new();

        for tid in 0..64 {
            let n = counts[tid];
            if n == 0 {
                continue;
            }
            match tid {
                0x00 => {
                    // Module
                    let rsz = 2 + str_idx_size + guid_idx_size * 3;
                    tpos += n * rsz;
                }
                0x01 => {
                    // TypeRef
                    for _ in 0..n {
                        let scope = read_idx(&data, &mut tpos, sz_res_scope);
                        let name_i = read_idx(&data, &mut tpos, str_idx_size) as usize;
                        let ns_i = read_idx(&data, &mut tpos, str_idx_size) as usize;
                        let name = read_cstr(&strings_heap, name_i);
                        let namespace = read_cstr(&strings_heap, ns_i);
                        let full_name = if namespace.is_empty() {
                            name.clone()
                        } else {
                            format!("{}.{}", namespace, name)
                        };
                        type_refs.push(TypeRef {
                            resolution_scope: scope,
                            name,
                            namespace,
                            full_name,
                            assembly_name: String::new(),
                        });
                    }
                }
                0x02 => {
                    // TypeDef
                    for idx in 0..n {
                        let flags = read_u32(&data, tpos);
                        tpos += 4;
                        let name_i = read_idx(&data, &mut tpos, str_idx_size) as usize;
                        let ns_i = read_idx(&data, &mut tpos, str_idx_size) as usize;
                        let extends = read_idx(&data, &mut tpos, sz_td_or_ref);
                        let fl = read_idx(&data, &mut tpos, tbl_idx_size(0x04)) as usize;
                        let ml = read_idx(&data, &mut tpos, tbl_idx_size(0x06)) as usize;
                        let name = read_cstr(&strings_heap, name_i);
                        let namespace = read_cstr(&strings_heap, ns_i);
                        let full_name = if namespace.is_empty() {
                            name.clone()
                        } else {
                            format!("{}.{}", namespace, name)
                        };
                        type_defs.push(TypeDef {
                            index: idx + 1,
                            flags,
                            name,
                            namespace,
                            extends,
                            field_list: fl,
                            method_list: ml,
                            field_end: 0,
                            method_end: 0,
                            full_name,
                        });
                    }
                }
                0x04 => {
                    // Field
                    for _ in 0..n {
                        let flags = read_u16(&data, tpos) as u32;
                        tpos += 2;
                        let name_i = read_idx(&data, &mut tpos, str_idx_size) as usize;
                        let sig_i = read_idx(&data, &mut tpos, blob_idx_size) as usize;
                        raw_fields.push((flags, read_cstr(&strings_heap, name_i), sig_i));
                    }
                }
                0x06 => {
                    // MethodDef
                    for _ in 0..n {
                        let rva = read_u32(&data, tpos);
                        let _impl_flags = read_u16(&data, tpos + 4);
                        let flags = read_u16(&data, tpos + 6);
                        tpos += 8;
                        let name_i = read_idx(&data, &mut tpos, str_idx_size) as usize;
                        let sig_i = read_idx(&data, &mut tpos, blob_idx_size) as usize;
                        let param_l = read_idx(&data, &mut tpos, tbl_idx_size(0x08)) as usize;
                        let (_, sig) = parse_method_sig(read_blob(&blob_heap, sig_i));
                        raw_methods.push((rva, flags, read_cstr(&strings_heap, name_i), sig, sig_i, param_l));
                    }
                }
                0x08 => {
                    // Param
                    for _ in 0..n {
                        let seq = read_u16(&data, tpos + 2);
                        tpos += 4;
                        raw_params.push((seq, read_cstr(&strings_heap, read_idx(&data, &mut tpos, str_idx_size) as usize)));
                    }
                }
                0x09 => {
                    // InterfaceImpl
                    for _ in 0..n {
                        let class = read_idx(&data, &mut tpos, tbl_idx_size(0x02)) as usize;
                        raw_impls.push((class, read_idx(&data, &mut tpos, sz_td_or_ref)));
                    }
                }
                0x0A => {
                    // MemberRef
                    for _ in 0..n {
                        let class_c = read_idx(&data, &mut tpos, sz_mr_parent);
                        let name_i = read_idx(&data, &mut tpos, str_idx_size) as usize;
                        let sig_i = read_idx(&data, &mut tpos, blob_idx_size) as usize;
                        let (is_field, sig) = parse_method_sig(read_blob(&blob_heap, sig_i));
                        raw_member_refs.push((
                            class_c,
                            read_cstr(&strings_heap, name_i),
                            is_field,
                            sig,
                            sig_i,
                        ));
                    }
                }
                0x0B => {
                    // Constant: only integral field literals are needed (enum members)
                    for _ in 0..n {
                        let kind = data[tpos];
                        tpos += 2;
                        let parent = read_idx(&data, &mut tpos, sz_has_const);
                        let blob = read_blob(&blob_heap, read_idx(&data, &mut tpos, blob_idx_size) as usize);
                        if parent & 3 == 0 && (0x02..=0x0B).contains(&kind) && !blob.is_empty() {
                            let mut raw = [if matches!(kind, 4 | 6 | 8 | 10) && blob[blob.len() - 1] & 0x80 != 0 { 0xFF } else { 0u8 }; 8];
                            raw[..blob.len().min(8)].copy_from_slice(&blob[..blob.len().min(8)]);
                            constants.insert((parent >> 2) as usize - 1, i64::from_le_bytes(raw));
                        }
                    }
                }
                0x0C => {
                    // CustomAttribute
                    for _ in 0..n {
                        let parent = read_idx(&data, &mut tpos, sz_has_ca);
                        let ctor = read_idx(&data, &mut tpos, sz_ca_type);
                        raw_attrs.push((parent, ctor, read_idx(&data, &mut tpos, blob_idx_size) as usize));
                    }
                }
                0x0D => tpos += n * (sz_has_fm + blob_idx_size),        // FieldMarshal
                0x0E => tpos += n * (2 + sz_has_ds + blob_idx_size),    // DeclSecurity
                0x0F => tpos += n * (2 + 4 + tbl_idx_size(0x02)),       // ClassLayout
                0x10 => tpos += n * (4 + tbl_idx_size(0x04)),           // FieldLayout
                0x11 => {
                    // StandAloneSig
                    for _ in 0..n {
                        let sig_i = read_idx(&data, &mut tpos, blob_idx_size) as usize;
                        stand_alone_sigs.push(read_blob(&blob_heap, sig_i).to_vec());
                    }
                }
                0x12 => tpos += n * (tbl_idx_size(0x02) + tbl_idx_size(0x14)), // EventMap
                0x14 => tpos += n * (2 + str_idx_size + sz_td_or_ref),         // Event
                0x15 => {
                    // PropertyMap
                    for _ in 0..n {
                        let owner = read_idx(&data, &mut tpos, tbl_idx_size(0x02)) as usize;
                        property_map.push((owner, read_idx(&data, &mut tpos, tbl_idx_size(0x17)) as usize));
                    }
                }
                0x17 => {
                    // Property
                    for _ in 0..n {
                        tpos += 2;
                        property_names.push(read_cstr(&strings_heap, read_idx(&data, &mut tpos, str_idx_size) as usize));
                        tpos += blob_idx_size;
                    }
                }
                0x18 => tpos += n * (2 + tbl_idx_size(0x06) + sz_has_sem),     // MethodSemantics
                0x19 => tpos += n * (tbl_idx_size(0x02) + sz_mdef_or_ref * 2), // MethodImpl
                0x1A => tpos += n * str_idx_size,                              // ModuleRef
                0x1B => {
                    // TypeSpec
                    for _ in 0..n {
                        let sig_i = read_idx(&data, &mut tpos, blob_idx_size) as usize;
                        raw_type_specs.push(read_blob(&blob_heap, sig_i).to_vec());
                    }
                }
                0x1C => tpos += n * (2 + sz_mf + str_idx_size + tbl_idx_size(0x1A)), // ImplMap
                0x1D => {
                    // FieldRVA (initial data of array literals)
                    for _ in 0..n {
                        let rva = read_u32(&data, tpos);
                        tpos += 4;
                        raw_rvas.push((rva, read_idx(&data, &mut tpos, tbl_idx_size(0x04)) as usize));
                    }
                }
                0x20 => {
                    // Assembly
                    for i in 0..n {
                        tpos += 4 + 8 + 4 + blob_idx_size;
                        let name_i = read_idx(&data, &mut tpos, str_idx_size) as usize;
                        tpos += str_idx_size; // culture
                        if i == 0 {
                            let n = read_cstr(&strings_heap, name_i);
                            if !n.is_empty() {
                                assembly_name = n;
                            }
                        }
                    }
                }
                0x23 => {
                    // AssemblyRef
                    for _ in 0..n {
                        tpos += 8 + 4 + blob_idx_size;
                        let name_i = read_idx(&data, &mut tpos, str_idx_size) as usize;
                        tpos += str_idx_size + blob_idx_size; // culture, hash
                        assembly_refs.push(read_cstr(&strings_heap, name_i));
                    }
                }
                0x26 => tpos += n * (4 + str_idx_size + blob_idx_size), // File
                0x27 => tpos += n * (4 + 4 + str_idx_size * 2 + sz_impl), // ExportedType
                0x28 => tpos += n * (4 + 4 + str_idx_size + sz_impl),   // ManifestResource
                0x29 => {
                    // NestedClass
                    for _ in 0..n {
                        let nested = read_idx(&data, &mut tpos, tbl_idx_size(0x02)) as usize;
                        let enclosing = read_idx(&data, &mut tpos, tbl_idx_size(0x02)) as usize;
                        nested_classes.push((nested, enclosing));
                    }
                }
                0x2A => tpos += n * (2 + 2 + sz_type_or_mdef + str_idx_size), // GenericParam
                0x2B => {
                    // MethodSpec
                    for _ in 0..n {
                        let m = read_idx(&data, &mut tpos, sz_mdef_or_ref);
                        let inst = read_idx(&data, &mut tpos, blob_idx_size) as usize;
                        let tag = m & 1;
                        let row = m >> 1;
                        let tok = if tag == 0 {
                            0x0600_0000 | row
                        } else {
                            0x0A00_0000 | row
                        };
                        raw_method_specs.push((tok, inst));
                    }
                }
                0x2C => tpos += n * (tbl_idx_size(0x2A) + sz_td_or_ref), // GenericParamConstraint
                _ => return Err(format!("Unsupported metadata table 0x{:02X}", tid)),
            }
        }

        // Resolve TypeRef assembly names and nested TypeRef full names
        let orig_tr_names: Vec<String> = type_refs.iter().map(|t| t.full_name.clone()).collect();
        for i in 0..type_refs.len() {
            let mut chain = vec![type_refs[i].name.clone()];
            let mut scope = type_refs[i].resolution_scope;
            let mut hops = 0;
            while (scope & 3) == 3 && hops < 16 {
                let enc = (scope >> 2) as usize;
                if enc == 0 || enc > type_refs.len() {
                    break;
                }
                let enc_scope = type_refs[enc - 1].resolution_scope;
                if (enc_scope & 3) == 3 {
                    chain.push(type_refs[enc - 1].name.clone());
                } else {
                    chain.push(orig_tr_names[enc - 1].clone());
                }
                scope = enc_scope;
                hops += 1;
            }
            if chain.len() > 1 {
                chain.reverse();
                type_refs[i].full_name = chain.join("+");
            }
            if (scope & 3) == 2 {
                let row = (scope >> 2) as usize;
                if let Some(aname) = assembly_refs.get(row.wrapping_sub(1)) {
                    type_refs[i].assembly_name = aname.clone();
                }
            }
        }

        // Resolve nested class full names
        let mut enclosing_map: HashMap<usize, usize> = HashMap::new();
        for &(nested, enclosing) in &nested_classes {
            enclosing_map.insert(nested, enclosing);
        }
        let orig_names: Vec<String> = type_defs.iter().map(|t| t.full_name.clone()).collect();
        for i in 0..type_defs.len() {
            let mut chain = vec![type_defs[i].name.clone()];
            let mut cur = i + 1;
            while let Some(&enc) = enclosing_map.get(&cur) {
                cur = enc;
                if enc >= 1 && enc <= orig_names.len() {
                    if enclosing_map.contains_key(&enc) {
                        chain.push(type_defs[enc - 1].name.clone());
                    } else {
                        chain.push(orig_names[enc - 1].clone());
                    }
                }
            }
            if chain.len() > 1 {
                chain.reverse();
                type_defs[i].full_name = chain.join("+");
            }
        }

        // Compute field_end / method_end ranges for each TypeDef
        let total_fields = raw_fields.len();
        let total_methods = raw_methods.len();
        for i in 0..type_defs.len() {
            type_defs[i].field_end = if i + 1 < type_defs.len() {
                type_defs[i + 1].field_list
            } else {
                total_fields + 1
            };
            type_defs[i].method_end = if i + 1 < type_defs.len() {
                type_defs[i + 1].method_list
            } else {
                total_methods + 1
            };
        }

        // Decode TypeSpec names (best-effort for GenericInst like List<T>, ConcurrentDictionary<K,V>)
        let decode_td_or_ref = |coded: u32| -> String {
            let tag = coded & 3;
            let row = (coded >> 2) as usize;
            if row == 0 {
                return String::new();
            }
            match tag {
                0 => type_defs.get(row - 1).map(|t| t.full_name.clone()).unwrap_or_default(),
                1 => type_refs.get(row - 1).map(|t| t.full_name()).unwrap_or_default(),
                _ => String::new(),
            }
        };

        let mut type_specs = Vec::with_capacity(raw_type_specs.len());
        let mut type_spec_assemblies = Vec::with_capacity(raw_type_specs.len());
        let mut type_spec_args = Vec::with_capacity(raw_type_specs.len());
        for blob in &raw_type_specs {
            let full = decode_type(blob, &mut 0, &decode_td_or_ref);
            let args = generic_args(&full);
            let name = strip_args(&full).to_string();
            let spec_asm = if blob.first() == Some(&0x15) && blob.len() > 2 {
                let mut p = 2;
                let coded = read_compressed_uint(blob, &mut p) as u32;
                if (coded & 3) == 1 {
                    type_refs.get(((coded >> 2) as usize).wrapping_sub(1)).map(|t| t.assembly_name.clone()).unwrap_or_default()
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            type_specs.push(name);
            type_spec_assemblies.push(spec_asm);
            type_spec_args.push(args);
        }
        // From here on, encoded type tokens may also refer to TypeSpecs.
        let any_type = |coded: u32| -> String {
            if coded & 3 == 2 {
                type_specs.get(((coded >> 2) as usize).wrapping_sub(1)).cloned().unwrap_or_default()
            } else {
                decode_td_or_ref(coded)
            }
        };
        let mut interfaces: HashMap<String, Vec<String>> = HashMap::new();
        for (class, coded) in raw_impls {
            if let Some(td) = type_defs.get(class.wrapping_sub(1)) {
                interfaces.entry(td.full_name.clone()).or_default().push(any_type(coded));
            }
        }
        let method_specs: Vec<MethodSpec> = raw_method_specs
            .into_iter()
            .map(|(method_token, inst)| {
                let blob = read_blob(&blob_heap, inst);
                let mut p = 1;
                let n = if blob.len() > 1 { read_compressed_uint(blob, &mut p) } else { 0 };
                let type_args = (0..n).map(|_| decode_type(blob, &mut p, &decode_td_or_ref)).collect();
                MethodSpec { method_token, type_args }
            })
            .collect();
        let field_data: HashMap<usize, usize> =
            raw_rvas.iter().filter_map(|&(rva, f)| rva_to_off(rva).map(|o| (f.wrapping_sub(1), o))).collect();
        let mut properties = Vec::new();
        for (i, &(owner, first)) in property_map.iter().enumerate() {
            let end = property_map.get(i + 1).map(|p| p.1).unwrap_or(property_names.len() + 1);
            for p in first..end {
                properties.push((type_defs[owner - 1].full_name.clone(), property_names[p - 1].clone()));
            }
        }
        // Build FieldDefs with owner_type
        let mut field_defs = Vec::with_capacity(total_fields);
        let mut field_owners = vec![String::new(); total_fields];
        for td in &type_defs {
            for f in td.field_list..td.field_end {
                if f >= 1 && f <= total_fields {
                    field_owners[f - 1] = td.full_name.clone();
                }
            }
        }
        for (i, (flags, name, sig_i)) in raw_fields.into_iter().enumerate() {
            let type_name = decode_type(read_blob(&blob_heap, sig_i), &mut 1, &decode_td_or_ref);
            field_defs.push(FieldDef {
                index: i + 1,
                flags,
                name,
                owner_type: field_owners[i].clone(),
                type_name,
            });
        }

        // Build MethodDefs with owner_type and parsed IL body
        let mut method_owners = vec![String::new(); total_methods];
        for td in &type_defs {
            for m in td.method_list..td.method_end {
                if m >= 1 && m <= total_methods {
                    method_owners[m - 1] = td.full_name.clone();
                }
            }
        }
        let mut method_defs = Vec::with_capacity(total_methods);
        let param_starts: Vec<usize> = raw_methods.iter().map(|m| m.5).collect();
        for (i, (rva, flags, name, mut sig, sig_i, param_l)) in raw_methods.into_iter().enumerate() {
            let param_end = param_starts.get(i + 1).copied().unwrap_or(raw_params.len() + 1);
            let param_names = (param_l..param_end).filter_map(|p| raw_params.get(p.wrapping_sub(1))).filter(|p| p.0 > 0).map(|p| p.1.clone()).collect();
            decode_sig_types(read_blob(&blob_heap, sig_i), &mut sig, &decode_td_or_ref);
            let body = if rva != 0 {
                rva_to_off(rva).and_then(|off| {
                    parse_method_body(&data, off, &stand_alone_sigs, &decode_td_or_ref).map(Arc::new)
                })
            } else {
                None
            };
            method_defs.push(Arc::new(MethodDef {
                index: i + 1,
                rva,
                flags,
                name,
                owner_type: method_owners[i].clone(),
                param_names,
                sig,
                body,
            }));
        }

        // Build MemberRefs with resolved class name
        let mut member_refs = Vec::with_capacity(raw_member_refs.len());
        for (class_c, name, is_field, mut sig, sig_i) in raw_member_refs {
            let blob = read_blob(&blob_heap, sig_i);
            if is_field {
                sig.ret_type = decode_type(blob, &mut 1, &decode_td_or_ref);
            } else {
                decode_sig_types(blob, &mut sig, &decode_td_or_ref);
            }
            let tag = class_c & 7;
            let row = (class_c >> 3) as usize;
            let (class_name, class_assembly) = if row == 0 {
                (String::new(), String::new())
            } else {
                match tag {
                    0 => (type_defs.get(row - 1).map(|t| t.full_name.clone()).unwrap_or_default(), String::new()),
                    1 => type_refs.get(row - 1).map(|t| (t.full_name(), t.assembly_name.clone())).unwrap_or_default(),
                    4 => (
                        type_specs.get(row - 1).cloned().unwrap_or_default(),
                        type_spec_assemblies.get(row - 1).cloned().unwrap_or_default(),
                    ),
                    _ => (String::new(), String::new()),
                }
            };
            let class_args = if tag == 4 { type_spec_args.get(row.wrapping_sub(1)).cloned().unwrap_or_default() } else { Vec::new() };
            member_refs.push(Arc::new(MemberRef {
                class_coded: class_c,
                class_name,
                class_assembly,
                class_args,
                name,
                is_field,
                sig,
            }));
        }
        let custom_attrs = raw_attrs
            .into_iter()
            .map(|(parent, ctor, blob)| {
                let row = (ctor >> 3) as usize;
                let name = match ctor & 7 {
                    2 => method_defs.get(row - 1).map(|m: &Arc<MethodDef>| m.owner_type.clone()),
                    _ => member_refs.get(row - 1).map(|m: &Arc<MemberRef>| m.class_name.clone()),
                };
                (parent, name.unwrap_or_default(), read_blob(&blob_heap, blob).to_vec())
            })
            .collect();

        let mut type_by_name = HashMap::new();
        for (i, td) in type_defs.iter().enumerate() {
            type_by_name.insert(td.full_name.clone(), i);
        }

        Ok(Assembly {
            name: assembly_name,
            data,
            sections,
            strings_heap,
            us_heap,
            blob_heap,
            assembly_refs,
            type_refs,
            type_defs,
            field_defs,
            method_defs,
            member_refs,
            method_specs,
            type_specs,
            type_spec_assemblies,
            type_spec_args,
            interfaces,
            field_data,
            constants,
            custom_attrs,
            properties,
            type_by_name,
        })
    }

    pub fn read_user_string(&self, token: u32) -> String {
        let idx = (token & 0x00FF_FFFF) as usize;
        if idx >= self.us_heap.len() {
            return String::new();
        }
        let mut pos = idx;
        let len = read_compressed_uint(&self.us_heap, &mut pos);
        if len == 0 {
            return String::new();
        }
        // Last byte is terminal flag (0 or 1); UTF-16LE chars are (len - 1) / 2
        let byte_len = len.saturating_sub(1);
        let end = (pos + byte_len).min(self.us_heap.len());
        let slice = &self.us_heap[pos..end];
        let mut u16s = Vec::with_capacity(slice.len() / 2);
        let mut i = 0;
        while i + 1 < slice.len() {
            u16s.push(u16::from_le_bytes([slice[i], slice[i + 1]]));
            i += 2;
        }
        String::from_utf16_lossy(&u16s)
    }

    pub fn find_method(&self, type_name: &str, method_name: &str) -> Option<usize> {
        let &ti = self.type_by_name.get(type_name)?;
        let td = &self.type_defs[ti];
        for m in td.method_list..td.method_end {
            if let Some(md) = self.method_defs.get(m - 1) {
                if md.name == method_name {
                    return Some(m - 1);
                }
            }
        }
        None
    }

    pub fn resolve_type_token(&self, token: u32) -> String {
        self.resolve_type_token_with_asm(token).0
    }

    pub fn resolve_type_token_with_asm(&self, token: u32) -> (String, String) {
        let tbl = token >> 24;
        let row = (token & 0x00FF_FFFF) as usize;
        if row == 0 {
            return (String::new(), String::new());
        }
        match tbl {
            0x01 => self.type_refs.get(row - 1).map(|t| (t.full_name(), t.assembly_name.clone())).unwrap_or_default(),
            0x02 => (self.type_defs.get(row - 1).map(|t| t.full_name.clone()).unwrap_or_default(), String::new()),
            0x1B => (
                self.type_specs.get(row - 1).cloned().unwrap_or_default(),
                self.type_spec_assemblies.get(row - 1).cloned().unwrap_or_default(),
            ),
            _ => (String::new(), String::new()),
        }
    }
}

fn parse_method_body(
    data: &[u8],
    off: usize,
    stand_alone_sigs: &[Vec<u8>],
    name_of: &dyn Fn(u32) -> String,
) -> Option<MethodBody> {
    if off >= data.len() {
        return None;
    }
    let b0 = data[off];
    if (b0 & 0x03) == 0x02 {
        // Tiny header
        let code_size = (b0 >> 2) as usize;
        let start = off + 1;
        if start + code_size > data.len() {
            return None;
        }
        Some(MethodBody {
            max_stack: 8,
            code: data[start..start + code_size].to_vec(),
            local_count: 0,
            local_types: Vec::new(),
            eh_clauses: Vec::new(),
        })
    } else if (b0 & 0x03) == 0x03 {
        // Fat header
        if off + 12 > data.len() {
            return None;
        }
        let flags_and_size = read_u16(data, off);
        let flags = flags_and_size & 0x0FFF;
        let header_size = ((flags_and_size >> 12) as usize) * 4;
        let max_stack = read_u16(data, off + 2) as usize;
        let code_size = read_u32(data, off + 4) as usize;
        let local_sig_tok = read_u32(data, off + 8);
        let local_count = if (local_sig_tok >> 24) == 0x11 {
            let row = (local_sig_tok & 0x00FF_FFFF) as usize;
            if row >= 1 && row <= stand_alone_sigs.len() {
                parse_locals_count(&stand_alone_sigs[row - 1])
            } else {
                0
            }
        } else {
            0
        };
        let local_types = if local_count > 0 {
            let blob = &stand_alone_sigs[(local_sig_tok & 0x00FF_FFFF) as usize - 1];
            let mut p = 1;
            let _ = read_compressed_uint(blob, &mut p);
            (0..local_count).map(|_| decode_type(blob, &mut p, name_of)).collect()
        } else {
            Vec::new()
        };
        let start = off + header_size;
        if start + code_size > data.len() {
            return None;
        }
        let code = data[start..start + code_size].to_vec();
        let mut eh_clauses = Vec::new();
        if (flags & 0x08) != 0 {
            // MoreSects: EH table starts at 4-byte aligned offset after code
            let mut sec_off = (start + code_size + 3) & !3;
            while sec_off + 4 <= data.len() {
                let kind = data[sec_off];
                let is_eh = (kind & 0x3F) == 0x01;
                let is_fat = (kind & 0x40) != 0;
                let has_more = (kind & 0x80) != 0;
                if is_eh {
                    if is_fat {
                        let data_size = ((data[sec_off + 1] as usize)
                            | ((data[sec_off + 2] as usize) << 8)
                            | ((data[sec_off + 3] as usize) << 16))
                            as usize;
                        let count = data_size.saturating_sub(4) / 24;
                        let mut p = sec_off + 4;
                        for _ in 0..count {
                            if p + 24 > data.len() {
                                break;
                            }
                            eh_clauses.push(EhClause {
                                flags: read_u32(data, p),
                                try_offset: read_u32(data, p + 4) as usize,
                                try_length: read_u32(data, p + 8) as usize,
                                handler_offset: read_u32(data, p + 12) as usize,
                                handler_length: read_u32(data, p + 16) as usize,
                                class_token: read_u32(data, p + 20),
                            });
                            p += 24;
                        }
                        sec_off += data_size;
                    } else {
                        let data_size = data[sec_off + 1] as usize;
                        let count = data_size.saturating_sub(4) / 12;
                        let mut p = sec_off + 4;
                        for _ in 0..count {
                            if p + 12 > data.len() {
                                break;
                            }
                            eh_clauses.push(EhClause {
                                flags: read_u16(data, p) as u32,
                                try_offset: read_u16(data, p + 2) as usize,
                                try_length: data[p + 4] as usize,
                                handler_offset: read_u16(data, p + 5) as usize,
                                handler_length: data[p + 7] as usize,
                                class_token: read_u32(data, p + 8),
                            });
                            p += 12;
                        }
                        sec_off += data_size;
                    }
                } else {
                    break;
                }
                if !has_more {
                    break;
                }
            }
        }
        Some(MethodBody {
            max_stack,
            code,
            local_count,
            local_types,
            eh_clauses,
        })
    } else {
        None
    }
}
