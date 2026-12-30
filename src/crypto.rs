//! System.Security.Cryptography: hashes, HMAC, AES, DES and TripleDES.
use aes::cipher::{generic_array::GenericArray, BlockDecrypt, BlockEncrypt, KeyInit};
use sha2::Digest;

use crate::bcl::Ret;
use crate::value::Value;
use crate::vm::{throw, Vm};

const NS: &str = "System.Security.Cryptography.";

fn md5(data: &[u8]) -> Vec<u8> {
    const S: [u32; 16] = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];
    let mut h = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 { m.push(0); }
    m.extend(((data.len() as u64) * 8).to_le_bytes());
    for b in m.chunks(64) {
        let w: Vec<u32> = b.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let [mut a, mut b, mut c, mut d] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 { 0 => (b & c | !b & d, i), 1 => (d & b | !d & c, (5 * i + 1) % 16), 2 => (b ^ c ^ d, (3 * i + 5) % 16), _ => (c ^ (b | !d), 7 * i % 16) };
            let k = (((i + 1) as f64).sin().abs() * 4294967296.0) as u32;
            let r = a.wrapping_add(f).wrapping_add(k).wrapping_add(w[g]).rotate_left(S[i / 16 * 4 + i % 4]);
            (a, d, c, b) = (d, c, b, b.wrapping_add(r));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d]) { *x = x.wrapping_add(y); }
    }
    h.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn hash(alg: &str, d: &[u8]) -> Option<Vec<u8>> {
    Some(match alg { "MD5" => md5(d), "SHA1" => sha1::Sha1::digest(d).to_vec(), "SHA256" => sha2::Sha256::digest(d).to_vec(), "SHA384" => sha2::Sha384::digest(d).to_vec(), "SHA512" => sha2::Sha512::digest(d).to_vec(), _ => return None })
}

pub fn hmac(alg: &str, key: &[u8], d: &[u8]) -> Option<Vec<u8>> {
    let block = if matches!(alg, "SHA384" | "SHA512") { 128 } else { 64 };
    let mut k = if key.len() > block { hash(alg, key)? } else { key.to_vec() };
    k.resize(block, 0);
    let pad = |x: u8| k.iter().map(|b| b ^ x).collect::<Vec<u8>>();
    let inner = hash(alg, &[pad(0x36), d.to_vec()].concat())?;
    hash(alg, &[pad(0x5c), inner].concat())
}

/// CipherMode: CBC 1, ECB 2. PaddingMode: None 1, PKCS7 2, Zeros 3.
pub fn aes_run(encrypt: bool, key: &[u8], iv: &[u8], mode: i32, padding: i32, data: &[u8]) -> Result<Vec<u8>, String> {
    let bad = |m: &str| throw::<Vec<u8>>("System.Security.Cryptography.CryptographicException", m);
    enum K { A(aes::Aes128), B(aes::Aes192), C(aes::Aes256) }
    // An IV of 8 bytes belongs to DES (8-byte key) or TripleDES.
    if iv.len() == 8 { return des_run(encrypt, key, iv, mode, padding, data); }
    let k = match key.len() { 16 => K::A(aes::Aes128::new(GenericArray::from_slice(key))), 24 => K::B(aes::Aes192::new(GenericArray::from_slice(key))), 32 => K::C(aes::Aes256::new(GenericArray::from_slice(key))), _ => return bad("Specified key is not a valid size for this algorithm.") };
    if mode == 1 && iv.len() != 16 { return bad("Specified initialization vector (IV) does not match the block size for this algorithm."); }
    if !matches!(mode, 1 | 2) { return bad("Specified cipher mode is not valid for this algorithm."); }
    let mut d = data.to_vec();
    if encrypt {
        let n = 16 - d.len() % 16;
        match padding { 2 => d.extend(std::iter::repeat(n as u8).take(n)), 3 if n < 16 => d.extend(std::iter::repeat(0).take(n)), _ => {} }
    }
    if d.len() % 16 != 0 { return bad(if encrypt { "Length of the data to encrypt is invalid." } else { "Length of the data to decrypt is invalid." }); }
    let mut last = iv.to_vec();
    for b in d.chunks_mut(16) {
        let input = b.to_vec();
        if encrypt && mode == 1 { for (x, y) in b.iter_mut().zip(&last) { *x ^= y; } }
        let g = GenericArray::from_mut_slice(b);
        match (&k, encrypt) { (K::A(k), true) => k.encrypt_block(g), (K::B(k), true) => k.encrypt_block(g), (K::C(k), true) => k.encrypt_block(g), (K::A(k), _) => k.decrypt_block(g), (K::B(k), _) => k.decrypt_block(g), (K::C(k), _) => k.decrypt_block(g) }
        if mode == 1 { if encrypt { last = b.to_vec(); } else { for (x, y) in b.iter_mut().zip(&last) { *x ^= y; } last = input; } }
    }
    if !encrypt && padding == 2 {
        let n = d.last().copied().unwrap_or(0) as usize;
        if n == 0 || n > 16 || n > d.len() || d[d.len() - n..].iter().any(|b| *b as usize != n) { return bad("Padding is invalid and cannot be removed."); }
        d.truncate(d.len() - n);
    }
    Ok(d)
}

/// Picks bits, numbered from 1 at the highest of `width`.
fn pick(v: u64, width: u32, t: &[u8]) -> u64 { t.iter().fold(0, |r, b| r << 1 | (v >> (width - *b as u32)) & 1) }

fn des_keys(key: &[u8]) -> [u64; 16] {
    const PC1: [u8; 56] = [57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26, 18, 10, 2, 59, 51, 43, 35, 27, 19, 11, 3, 60, 52, 44, 36, 63, 55, 47, 39, 31, 23, 15, 7, 62, 54, 46, 38, 30, 22, 14, 6, 61, 53, 45, 37, 29, 21, 13, 5, 28, 20, 12, 4];
    const PC2: [u8; 48] = [14, 17, 11, 24, 1, 5, 3, 28, 15, 6, 21, 10, 23, 19, 12, 4, 26, 8, 16, 7, 27, 20, 13, 2, 41, 52, 31, 37, 47, 55, 30, 40, 51, 45, 33, 48, 44, 49, 39, 56, 34, 53, 46, 42, 50, 36, 29, 32];
    let k = pick(key.iter().fold(0, |r, b| r << 8 | *b as u64), 64, &PC1);
    let (mut c, mut d) = (k >> 28, k & 0xFFF_FFFF);
    std::array::from_fn(|i| {
        for _ in 0..if matches!(i, 0 | 1 | 8 | 15) { 1 } else { 2 } { c = (c << 1 | c >> 27) & 0xFFF_FFFF; d = (d << 1 | d >> 27) & 0xFFF_FFFF; }
        pick(c << 28 | d, 56, &PC2)
    })
}

fn des_block(b: u64, keys: &[u64; 16], encrypt: bool) -> u64 {
    const E: [u8; 48] = [32, 1, 2, 3, 4, 5, 4, 5, 6, 7, 8, 9, 8, 9, 10, 11, 12, 13, 12, 13, 14, 15, 16, 17, 16, 17, 18, 19, 20, 21, 20, 21, 22, 23, 24, 25, 24, 25, 26, 27, 28, 29, 28, 29, 30, 31, 32, 1];
    const P: [u8; 32] = [16, 7, 20, 21, 29, 12, 28, 17, 1, 15, 23, 26, 5, 18, 31, 10, 2, 8, 24, 14, 32, 27, 3, 9, 19, 13, 30, 6, 22, 11, 4, 25];
    const S: [&str; 8] = [
        "e4d12fb83a6c59070f74e2d1a6cb953841e8d62bfc973a50fc8249175b3ea06d", "f18e6b34972dc05a3d47f28ec01a69b50e7ba4d158c6932fd8a13f42b67c05 e9",
        "a09e63f51dc7b428d709346a285ecbf1d6498f30b12c5ae71ad069874fe3b52c", "7de3069a1285bc4fd8b56f03472c1ae9a690cb7df13e52843f06a1d8945bc72e",
        "2c417ab6853fd0e9eb2c47d150fa39864 21bad78f9c5630eb8c71e2d6f09a453", "c1af92680d34e75baf427c9561de0b389ef528c3704a1db6432c95fabe17608d",
        "4b2ef08d3c975a61d0b7491ae35c2f8614bdc37eaf680592 6bd814a7950fe23c", "d2846fb1a93e50c71fd8a374c56b0e927b419ce206adf3582 1e74a8dfc90356b",
    ];
    // The initial permutation takes every eighth bit from the end; the final one undoes it.
    let ip: [u8; 64] = std::array::from_fn(|i| [58, 60, 62, 64, 57, 59, 61, 63][i / 8] - 8 * (i % 8) as u8);
    let mut fp = [0u8; 64];
    for (i, b) in ip.iter().enumerate() { fp[*b as usize - 1] = i as u8 + 1; }
    let v = pick(b, 64, &ip);
    let (mut l, mut r) = (v >> 32, v & 0xFFFF_FFFF);
    for i in 0..16 {
        let x = pick(r, 32, &E) ^ keys[if encrypt { i } else { 15 - i }];
        let mut f = 0u64;
        for (n, s) in S.iter().enumerate() {
            let six = (x >> (42 - 6 * n)) & 63;
            let at = (((six >> 4) & 2 | six & 1) * 16 + ((six >> 1) & 15)) as usize;
            f = f << 4 | s.bytes().filter(|c| *c != b' ').nth(at).map(|c| (c as char).to_digit(16).unwrap() as u64).unwrap_or(0);
        }
        (l, r) = (r, l ^ pick(f, 32, &P));
    }
    pick(r << 32 | l, 64, &fp)
}

fn des_run(encrypt: bool, key: &[u8], iv: &[u8], mode: i32, padding: i32, data: &[u8]) -> Result<Vec<u8>, String> {
    let bad = |m: &str| throw::<Vec<u8>>("System.Security.Cryptography.CryptographicException", m);
    if !matches!(key.len(), 8 | 16 | 24) { return bad("Specified key is not a valid size for this algorithm."); }
    if !matches!(mode, 1 | 2) { return bad("Specified cipher mode is not valid for this algorithm."); }
    let mut parts: Vec<[u64; 16]> = key.chunks(8).map(des_keys).collect();
    if parts.len() == 2 { parts.push(parts[0]); }
    let turn = |b: u64| -> u64 {
        if parts.len() == 1 { return des_block(b, &parts[0], encrypt); }
        if encrypt { des_block(des_block(des_block(b, &parts[0], true), &parts[1], false), &parts[2], true) } else { des_block(des_block(des_block(b, &parts[2], false), &parts[1], true), &parts[0], false) }
    };
    let mut d = data.to_vec();
    if encrypt { let n = 8 - d.len() % 8; match padding { 2 => d.extend(std::iter::repeat(n as u8).take(n)), 3 if n < 8 => d.extend(std::iter::repeat(0).take(n)), _ => {} } }
    if d.len() % 8 != 0 { return bad(if encrypt { "Length of the data to encrypt is invalid." } else { "Length of the data to decrypt is invalid." }); }
    let word = |b: &[u8]| u64::from_be_bytes(b.try_into().unwrap());
    let mut last = if mode == 1 { word(iv) } else { 0 };
    for b in d.chunks_mut(8) {
        let x = word(b);
        let y = if encrypt { turn(x ^ last) } else { turn(x) ^ last };
        if mode == 1 { last = if encrypt { y } else { x }; }
        b.copy_from_slice(&y.to_be_bytes());
    }
    if !encrypt && padding == 2 && !d.is_empty() {
        let n = d[d.len() - 1] as usize;
        if n == 0 || n > 8 || d[d.len() - n..].iter().any(|b| *b as usize != n) { return bad("Bad Data.\r\n"); }
        d.truncate(d.len() - n);
    }
    Ok(d)
}

fn bytes(v: &Value) -> Vec<u8> { v.items().iter().map(|b| b.as_i32() as u8).collect() }
fn array(b: &[u8]) -> Value { Value::array("System.Byte", b.iter().map(|x| Value::I4(*x as i32)).collect()) }
fn random(n: usize) -> Vec<u8> { (0..n).map(|_| rand::random::<u8>()).collect() }

fn new_hash(alg: &str) -> Value { let h = Value::managed(&format!("{}{}", NS, alg)); h.setf("$alg", Value::str(alg)); h.setf("$data", array(&[])); h }

/// The algorithm behind a class name such as `SHA256CryptoServiceProvider` or `HMACSHA1`.
fn algorithm(class: &str) -> Option<&'static str> {
    let c = class.strip_prefix(NS).unwrap_or(class).to_ascii_uppercase();
    let c = c.strip_prefix("HMAC").unwrap_or(&c);
    ["MD5", "SHA1", "SHA256", "SHA384", "SHA512"].into_iter().find(|a| c.replace('-', "").strip_prefix(a).map(|r| matches!(r, "" | "MANAGED" | "CNG" | "CRYPTOSERVICEPROVIDER")).unwrap_or(false))
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, args: &[Value]) -> Option<Ret> {
    macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
    let some = |v: Value| Some(Ok(Some(v)));
    let void = || Some(Ok(None));
    let short = class.strip_prefix(NS)?;
    let this = args.first().cloned().unwrap_or(Value::Null);
    match short {
        "HashAlgorithm" | "KeyedHashAlgorithm" | "HMAC" if name == "Create" => return algorithm(&if args.is_empty() { "SHA1".into() } else { this.to_display_string() }).map(|a| Ok(Some(new_hash(a)))),
        "HashAlgorithmName" => return match name { ".ctor" => { let v = Value::managed(class).with("Name", args[1].clone()); if let Value::Ref(_) = this { tri!(vm.write_ref(&this, v)); void() } else { some(v) } } "get_Name" | "ToString" => if this.is_str() { some(this) } else { some(this.get("Name")) }, n if n.starts_with("get_") => some(Value::managed(class).with("Name", Value::str(&n[4..]))), _ => None },
        "KeySizes" => return name.strip_prefix("get_").map(|p| Ok(Some(this.get(p)))),
        "RNGCryptoServiceProvider" | "RandomNumberGenerator" => return match name {
            ".ctor" | "Create" => some(Value::managed("System.Security.Cryptography.RandomNumberGenerator")),
            "GetBytes" | "GetNonZeroBytes" if this.is_managed() || args.len() == 2 => { let nz = name == "GetNonZeroBytes"; args[1].edit_items(|l| for b in l.iter_mut() { let mut r = rand::random::<u8>(); while nz && r == 0 { r = rand::random(); } *b = Value::I4(r as i32); }); void() }
            "Dispose" if this.is_managed() => void(),
            _ => None,
        },
        _ => {}
    }
    if let Some(alg) = algorithm(class) {
        if name == "Create" { return if args.is_empty() { some(new_hash(alg)) } else { algorithm(&this.to_display_string()).map(|a| Ok(Some(new_hash(a)))) }; }
        if name == ".ctor" {
            let h = new_hash(alg);
            if short.starts_with("HMAC") { h.setf("$key", args.get(1).cloned().unwrap_or_else(|| array(&random(64)))); }
            return some(h);
        }
    }
    let alg = this.f("$alg").to_display_string();
    if this.is_managed() && !alg.is_empty() {
        let finish = |d: &[u8]| { let k = this.f("$key"); let r = if k.is_null() { hash(&alg, d) } else { hmac(&alg, &bytes(&k), d) }.unwrap_or_default(); let v = array(&r); this.setf("$hash", v.clone()); v };
        return match name {
            "ComputeHash" => {
                let src = &args[1];
                let d = if let Some(b) = src.f("$bytes").as_native::<std::sync::Mutex<Vec<u8>>>() { let b = b.lock().unwrap(); b[(src.f("$pos").as_i64().max(0) as usize).min(b.len())..].to_vec() } else { bytes(src) };
                let d = if args.len() == 4 { let (o, n) = (args[2].as_i32() as usize, args[3].as_i32() as usize); d.get(o..o + n).map(|x| x.to_vec()).unwrap_or_default() } else { d };
                some(finish(&d))
            }
            "TransformBlock" | "TransformFinalBlock" => {
                let part: Vec<Value> = args[1].items().into_iter().skip(args[2].as_i32() as usize).take(args[3].as_i32() as usize).collect();
                this.f("$data").edit_items(|l| l.extend(part.iter().cloned()));
                if name == "TransformBlock" { return some(args[3].clone()); }
                finish(&bytes(&this.f("$data")));
                some(Value::array("System.Byte", part))
            }
            "get_Hash" => some(this.f("$hash")),
            "get_HashSize" => some(Value::I4(hash(&alg, &[])?.len() as i32 * 8)),
            "get_Key" => some(this.f("$key")),
            "set_Key" => { this.setf("$key", args[1].clone()); void() }
            "Initialize" | "Clear" | "Dispose" => { this.setf("$data", array(&[])); void() }
            _ => None,
        };
    }
    if matches!(short, "Aes" | "AesManaged" | "AesCryptoServiceProvider" | "AesCng" | "Rijndael" | "RijndaelManaged") && matches!(name, "Create" | ".ctor") {
        let a = Value::managed("System.Security.Cryptography.AesManaged");
        for (k, v) in [("KeySize", 256), ("BlockSize", 128), ("Mode", 1), ("Padding", 2)] { a.set(k, Value::I4(v)); }
        return some(a);
    }
    if matches!(short, "DES" | "DESCryptoServiceProvider" | "TripleDES" | "TripleDESCryptoServiceProvider" | "TripleDESCng") && matches!(name, "Create" | ".ctor") {
        let a = Value::managed(if short.starts_with("DES") { "System.Security.Cryptography.DESCryptoServiceProvider" } else { "System.Security.Cryptography.TripleDESCryptoServiceProvider" });
        for (k, v) in [("KeySize", if short.starts_with("DES") { 64 } else { 192 }), ("BlockSize", 64), ("Mode", 1), ("Padding", 2)] { a.set(k, Value::I4(v)); }
        return some(a);
    }
    let block = if this.gi("BlockSize") == 64 { 8 } else { 16 };
    if this.ftype().ends_with("DESCryptoServiceProvider") {
        let sizes: &[i32] = if this.ftype().contains("Triple") { &[128, 192] } else { &[64] };
        match name {
            "set_Key" if !sizes.contains(&(args[1].items().len() as i32 * 8)) => return Some(throw("System.Security.Cryptography.CryptographicException", "Specified key is not a valid size for this algorithm.")),
            "set_Key" => { this.set("Key", args[1].clone()); this.set("KeySize", Value::I4(args[1].items().len() as i32 * 8)); return void(); }
            "ValidKeySize" => return some(Value::Bool(sizes.contains(&args[1].as_i32()))),
            "get_LegalKeySizes" => { let k = Value::managed("System.Security.Cryptography.KeySizes"); for (n, v) in [("MinSize", sizes[0]), ("MaxSize", sizes[sizes.len() - 1]), ("SkipSize", if sizes.len() > 1 { 64 } else { 0 })] { k.set(n, Value::I4(v)); } return some(Value::array("System.Security.Cryptography.KeySizes", vec![k])); }
            _ => {}
        }
    }
    if matches!(this.ftype().as_str(), "System.Security.Cryptography.AesManaged" | "System.Security.Cryptography.DESCryptoServiceProvider" | "System.Security.Cryptography.TripleDESCryptoServiceProvider") {
        let need = |p: &str, n: usize| { let v = this.get(p); if v.is_null() { let v = array(&random(n)); this.set(p, v.clone()); v } else { v } };
        return match name {
            "GenerateKey" => { this.set("Key", array(&random(this.gi("KeySize") as usize / 8))); void() }
            "GenerateIV" => { this.set("IV", array(&random(block))); void() }
            "get_Key" => some(need("Key", this.gi("KeySize") as usize / 8)),
            "get_IV" => some(need("IV", block)),
            "set_Key" => { let n = args[1].items().len(); if !matches!(n, 16 | 24 | 32) { return Some(throw("System.Security.Cryptography.CryptographicException", "Specified key is not a valid size for this algorithm.")); } this.set("Key", args[1].clone()); this.set("KeySize", Value::I4(n as i32 * 8)); void() }
            "get_LegalKeySizes" | "get_LegalBlockSizes" => { let k = Value::managed("System.Security.Cryptography.KeySizes"); let (a, b, s) = if name == "get_LegalKeySizes" { (128, 256, 64) } else { (128, 128, 0) }; for (n, v) in [("MinSize", a), ("MaxSize", b), ("SkipSize", s)] { k.set(n, Value::I4(v)); } some(Value::array("System.Security.Cryptography.KeySizes", vec![k])) }
            "ValidKeySize" => some(Value::Bool(matches!(args[1].as_i32(), 128 | 192 | 256))),
            "CreateEncryptor" | "CreateDecryptor" => {
                let t = Value::managed("System.Security.Cryptography.ICryptoTransform");
                t.setf("$enc", Value::Bool(name == "CreateEncryptor"));
                t.setf("$key", if args.len() == 3 { args[1].clone() } else { need("Key", this.gi("KeySize") as usize / 8) });
                t.setf("$iv", if args.len() == 3 { args[2].clone() } else { need("IV", block) });
                t.setf("$mode", this.get("Mode"));
                t.setf("$pad", this.get("Padding"));
                some(t)
            }
            "Clear" | "Dispose" => { this.set("Key", Value::Null); void() }
            n if n.starts_with("get_") => some(this.get(&n[4..])),
            n if n.starts_with("set_") => { this.set(&n[4..], args[1].clone()); void() }
            _ => None,
        };
    }
    let run = |t: &Value, d: &[u8]| aes_run(t.f("$enc").as_bool(), &bytes(&t.f("$key")), &bytes(&t.f("$iv")), t.f("$mode").as_i32(), t.f("$pad").as_i32(), d);
    match (short, name) {
        ("ICryptoTransform", "TransformFinalBlock") => { let d = bytes(&args[1]); let (o, n) = (args[2].as_i32() as usize, args[3].as_i32() as usize); some(array(&tri!(run(&this, &d[o..o + n])))) }
        ("ICryptoTransform", "get_InputBlockSize" | "get_OutputBlockSize") => some(Value::I4(bytes(&this.f("$iv")).len() as i32)),
        // The whole text is processed in one step: when it is flushed, or when a reading stream is opened.
        ("CryptoStream", ".ctor") => {
            let (target, t, write) = (args[1].clone(), args[2].clone(), args[3].as_i32() == 1);
            let mut d = Vec::new();
            if !write {
                loop {
                    let b = array(&[0; 4096]);
                    let n = tri!(vm.call_method(&target, "Read", vec![b.clone(), Value::I4(0), Value::I4(4096)])).as_i32().max(0) as usize;
                    if n == 0 { break; }
                    d.extend(&bytes(&b)[..n]);
                }
                d = tri!(run(&t, &d));
            }
            let s = Value::managed(class);
            s.setf("$bytes", Value::native(std::sync::Arc::new(std::sync::Mutex::new(d))));
            s.setf("$pos", Value::I8(0));
            s.setf("$target", target);
            s.setf("$transform", if write { t } else { Value::Null });
            some(s)
        }
        ("CryptoStream", "FlushFinalBlock") => { tri!(flush(vm, &this)); void() }
        _ => None,
    }
}

/// Encrypts or decrypts what was written to a CryptoStream and passes it on. Later calls do nothing.
pub fn flush(vm: &mut Vm, s: &Value) -> Result<(), String> {
    let t = s.f("$transform");
    if t.is_null() { return Ok(()); }
    s.setf("$transform", Value::Null);
    let d = s.f("$bytes").as_native::<std::sync::Mutex<Vec<u8>>>().map(|b| b.lock().unwrap().clone()).unwrap_or_default();
    let out = aes_run(t.f("$enc").as_bool(), &bytes(&t.f("$key")), &bytes(&t.f("$iv")), t.f("$mode").as_i32(), t.f("$pad").as_i32(), &d)?;
    vm.call_method(&s.f("$target"), "Write", vec![array(&out), Value::I4(0), Value::I4(out.len() as i32)]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{:02x}", x)).collect() }

    #[test]
    fn des_known_answers() {
        let k = [0x13, 0x34, 0x57, 0x79, 0x9B, 0xBC, 0xDF, 0xF1];
        let d = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
        assert_eq!(hex(&des_run(true, &k, &[0; 8], 2, 1, &d).unwrap()), "85e813540f0ab405");
        // NIST SP 800-67, three different keys
        let k3 = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0x01, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0x01, 0x23];
        let c = des_run(true, &k3, &[7; 8], 1, 2, b"some longer text").unwrap();
        assert_eq!(des_run(false, &k3, &[7; 8], 1, 2, &c).unwrap(), b"some longer text");
        assert_eq!(hex(&des_run(true, &k3, &[0; 8], 2, 1, b"The qufc").unwrap()), "a826fd8ce53b855f");
    }

    #[test]
    fn known_answers() {
        assert_eq!(hex(&md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(&md5(b"The quick brown fox jumps over the lazy dog")), "9e107d9d372bb6826bd81d3542a419d6");
        assert_eq!(hex(&hash("SHA1", b"abc").unwrap()), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&hmac("SHA256", b"key", b"The quick brown fox jumps over the lazy dog").unwrap()), "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8");
        // FIPS-197, appendix C.3
        let key: Vec<u8> = (0..32).collect();
        let plain: Vec<u8> = (0..16).map(|i| i * 0x11).collect();
        assert_eq!(hex(&aes_run(true, &key, &[], 2, 1, &plain).unwrap()), "8ea2b7ca516745bfeafc49904b496089");
        let c = aes_run(true, &key, &[7; 16], 1, 2, b"some text over one block").unwrap();
        assert_eq!(aes_run(false, &key, &[7; 16], 1, 2, &c).unwrap(), b"some text over one block");
        assert_eq!(algorithm("System.Security.Cryptography.HMACSHA256"), Some("SHA256"));
        assert_eq!(algorithm("System.Security.Cryptography.SHA1CryptoServiceProvider"), Some("SHA1"));
    }
}
