//! System.Drawing for classic sites: reading, scaling and saving pictures, and simple shapes and text.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use image::{imageops, ImageDecoder, ImageEncoder, Rgba, RgbaImage};

use crate::bcl::Ret;
use crate::value::Value;
use crate::vm::{throw, Vm};

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e)) } }; }
fn some(v: Value) -> Option<Ret> { Some(Ok(Some(v))) }
fn int(n: i32) -> Option<Ret> { some(Value::I4(n)) }
fn real(n: f64) -> Option<Ret> { some(Value::R8(n)) }
const VOID: Option<Ret> = Some(Ok(None));

type Pic = Mutex<RgbaImage>;
type R<T> = Result<T, String>;

// ---- Colours ----

const NAMED: &str = "aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc bisque ffe4c4 black 000000 blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50 cornflowerblue 6495ed cornsilk fff8dc crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 darkkhaki bdb76b darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000 darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff dimgray 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 forestgreen 228b22 fuchsia ff00ff gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 greenyellow adff2f honeydew f0fff0 hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa lavenderblush fff0f5 lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 lightcyan e0ffff lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgrey d3d3d3 lightgreen 90ee90 lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa lightskyblue 87cefa lightslategray 778899 lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 limegreen 32cd32 linen faf0e6 magenta ff00ff maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970 mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 palegoldenrod eee8aa palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd powderblue b0e0e6 purple 800080 red ff0000 rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 seagreen 2e8b57 seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee wheat f5deb3 white ffffff whitesmoke f5f5f5 yellow ffff00 yellowgreen 9acd32";

/// Colours are text here, as in the markup: a name, #RGB, #RRGGBB, or #AARRGGBB when not opaque.
fn rgba(v: &Value) -> Rgba<u8> {
    let t = v.to_display_string().trim().to_ascii_lowercase();
    if t.is_empty() { return Rgba([0; 4]); }
    if t == "transparent" { return Rgba([255, 255, 255, 0]); }
    let hex = match t.strip_prefix('#') {
        Some(h) if h.len() == 3 => h.chars().flat_map(|c| [c, c]).collect(),
        Some(h) => h.to_string(),
        None => { let mut p = NAMED.split(' '); let mut hit = String::new(); while let (Some(n), Some(h)) = (p.next(), p.next()) { if n == t { hit = h.into(); break; } } hit }
    };
    let n = u32::from_str_radix(&hex, 16).unwrap_or(0);
    let a = if hex.len() == 8 { (n >> 24) as u8 } else { 255 };
    Rgba([(n >> 16) as u8, (n >> 8) as u8, n as u8, a])
}

fn color_text(p: Rgba<u8>) -> Value {
    let [r, g, b, a] = p.0;
    Value::Str(match a { 255 => format!("#{:02X}{:02X}{:02X}", r, g, b).into(), _ => format!("#{:02X}{:02X}{:02X}{:02X}", a, r, g, b).into() })
}

fn color(name: &str, a: &[Value]) -> Option<Ret> {
    match name {
        "get_A" | "get_R" | "get_G" | "get_B" => { let c = rgba(a.first()?); some(Value::Enum("System.Byte".into(), c.0[match name { "get_R" => 0, "get_G" => 1, "get_B" => 2, _ => 3 }] as i64)) }
        "ToArgb" => { let [r, g, b, al] = rgba(a.first()?).0; int(u32::from_be_bytes([al, r, g, b]) as i32) }
        "FromArgb" if a.len() == 4 && a[0].as_i32() != 255 => some(color_text(Rgba([a[1].as_i32() as u8, a[2].as_i32() as u8, a[3].as_i32() as u8, a[0].as_i32() as u8]))),
        "FromArgb" if a.len() == 2 && a[1].is_str() => { let mut c = rgba(&a[1]); c.0[3] = a[0].as_i32() as u8; some(color_text(c)) }
        _ => None,
    }
}

// ---- Sizes, points and rectangles ----

fn shape(class: &str, names: &[&str], v: &[f64]) -> Value {
    let o = Value::managed(class);
    o.setf("$struct", Value::Bool(true));
    for (n, x) in names.iter().zip(v) { o.set(n, if class.ends_with('F') { Value::R8(*x) } else { Value::I4(*x as i32) }); }
    o
}

fn numbers(v: &Value) -> [f64; 4] { ["X", "Y", "Width", "Height"].map(|n| v.get(n).as_f64()) }

fn geometry(short: &str, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let names: &[&str] = if short.starts_with("Point") { &["X", "Y"] } else if short.starts_with("Size") { &["Width", "Height"] } else { &["X", "Y", "Width", "Height"] };
    match name {
        ".ctor" => {
            let mut v = Vec::new();
            for x in &a[1..] { if x.is_managed() { for n in ["X", "Y", "Width", "Height"] { if x.has(n) { v.push(x.get(n).as_f64()); } } } else { v.push(x.as_f64()); } }
            v.resize(names.len(), 0.0);
            some(shape(class, names, &v))
        }
        "get_Empty" => some(shape(class, names, &[0.0; 4][..names.len()])),
        "get_IsEmpty" => some(Value::Bool(names.iter().all(|n| a[0].get(n).as_f64() == 0.0))),
        "op_Implicit" | "op_Explicit" | "Round" | "Truncate" | "Ceiling" => {
            let target = if short.ends_with('F') || name == "op_Implicit" { format!("{}F", class.trim_end_matches('F')) } else { class.to_string() };
            let v: Vec<f64> = names.iter().map(|n| { let x = a[0].get(n).as_f64(); match name { "Round" => x.round(), "Ceiling" => x.ceil(), _ => x } }).collect();
            some(shape(&target, names, &v))
        }
        "op_Equality" | "Equals" => some(Value::Bool(names.iter().all(|n| a[0].get(n).as_f64() == a[1].get(n).as_f64()))),
        "op_Inequality" => some(Value::Bool(!names.iter().all(|n| a[0].get(n).as_f64() == a[1].get(n).as_f64()))),
        "get_Left" => some(a[0].get("X")),
        "get_Top" => some(a[0].get("Y")),
        "get_Right" | "get_Bottom" => { let (p, l) = if name == "get_Right" { ("X", "Width") } else { ("Y", "Height") }; let n = a[0].get(p).as_f64() + a[0].get(l).as_f64(); if short.ends_with('F') { real(n) } else { int(n as i32) } }
        n if n.starts_with("get_") => { let v = a.first()?.get(&n[4..]); some(if v.is_null() { if short.ends_with('F') { Value::R8(0.0) } else { Value::I4(0) } } else { v }) }
        n if n.starts_with("set_") => { a.first()?.set(&n[4..], a[1].clone()); VOID }
        _ => None,
    }
}

// ---- Formats ----

const FORMATS: [(&str, &str, &str); 10] = [
    ("MemoryBmp", "b96b3caa", "image/bmp"), ("Bmp", "b96b3cab", "image/bmp"), ("Emf", "b96b3cac", ""), ("Wmf", "b96b3cad", ""), ("Jpeg", "b96b3cae", "image/jpeg"),
    ("Png", "b96b3caf", "image/png"), ("Gif", "b96b3cb0", "image/gif"), ("Tiff", "b96b3cb1", "image/tiff"), ("Exif", "b96b3cb2", ""), ("Icon", "b96b3cb5", "image/x-icon"),
];

/// One object for each format, because code compares them.
fn format(vm: &mut Vm, name: &str) -> Value {
    let key = format!("$drawing:{}", name);
    if let Some(v) = vm.infos.get(&key) { return v.clone(); }
    let v = Value::managed("System.Drawing.Imaging.ImageFormat").with("Name", Value::str(name));
    vm.infos.insert(key, v.clone());
    v
}

fn guid(vm: &mut Vm, format: &str) -> Option<Ret> {
    let g = FORMATS.iter().find(|f| f.0 == format)?.1;
    Some(vm.external("System.Guid", ".ctor", vec![Value::Null, Value::str(format!("{}-0728-11d3-9d7b-0000f81ef32e", g))], None))
}

fn codec(name: &str) -> Value {
    let f = FORMATS.iter().find(|f| f.0 == name).unwrap();
    Value::managed("System.Drawing.Imaging.ImageCodecInfo").with("MimeType", Value::str(f.2)).with("$format", Value::str(name)).with("FormatDescription", Value::str(name.to_uppercase())).with("CodecName", Value::str(format!("Built-in {} Codec", name.to_uppercase())))
}

// ---- Reading and writing pictures ----

fn invalid<T>() -> R<T> { throw("System.ArgumentException", "Parameter is not valid.") }

fn load(vm: &mut Vm, class: &str, data: &[u8]) -> R<Value> {
    let (img, fmt, turn) = if data.starts_with(b"GIF8") {
        match gif_read(data) { Some(i) => (i, "Gif", 1), None => return invalid() }
    } else {
        let Ok(kind) = image::guess_format(data) else { return invalid() };
        let fmt = match kind { image::ImageFormat::Png => "Png", image::ImageFormat::Jpeg => "Jpeg", image::ImageFormat::Bmp => "Bmp", image::ImageFormat::Ico => "Icon", _ => return invalid() };
        let Ok(mut d) = image::ImageReader::with_format(std::io::Cursor::new(data), kind).into_decoder() else { return invalid() };
        let turn = d.orientation().map(|o| o.to_exif()).unwrap_or(1);
        match image::DynamicImage::from_decoder(d) { Ok(i) => (i.into_rgba8(), fmt, turn), Err(_) => return invalid() }
    };
    let b = bitmap(vm, class, img, fmt);
    b.setf("$orientation", Value::I4(turn as i32));
    Ok(b)
}

fn bitmap(_vm: &mut Vm, class: &str, img: RgbaImage, fmt: &str) -> Value {
    Value::managed(class).with_raw("$img", Value::native(Arc::new(Pic::new(img)))).with_raw("$format", Value::str(fmt)).with_raw("$dpi", Value::R8(96.0))
}

fn pic(v: &Value) -> R<Arc<Pic>> {
    match v.f("$img").as_native::<Pic>() { Some(p) => Ok(p), None if v.is_null() => throw("System.ArgumentNullException", "Value cannot be null.\r\nParameter name: image"), None => invalid() }
}

fn copy(v: &Value) -> R<RgbaImage> { Ok(pic(v)?.lock().unwrap().clone()) }

fn opaque(i: &RgbaImage) -> bool { i.pixels().all(|p| p.0[3] == 255) }

/// Blends with white, for formats that have no transparency.
fn flat(i: &RgbaImage) -> Vec<u8> {
    i.pixels().flat_map(|p| { let a = p.0[3] as u32; [0, 1, 2].map(|k| ((p.0[k] as u32 * a + 255 * (255 - a)) / 255) as u8) }).collect()
}

fn encode(i: &RgbaImage, fmt: &str, quality: u8) -> R<Vec<u8>> {
    let mut out = Vec::new();
    let (w, h) = i.dimensions();
    let rgb = image::ExtendedColorType::Rgb8;
    let done = match fmt {
        "Gif" => { out = gif_write(i); Ok(()) }
        "Jpeg" | "Exif" => image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100)).write_image(&flat(i), w, h, rgb),
        "Bmp" => image::codecs::bmp::BmpEncoder::new(&mut out).write_image(&flat(i), w, h, rgb),
        // A picture without a file format is saved as PNG.
        "Png" | "MemoryBmp" | "Icon" | "Emf" | "Wmf" => {
            let e = image::codecs::png::PngEncoder::new(&mut out);
            if opaque(i) { e.write_image(&flat(i), w, h, rgb) } else { e.write_image(i.as_raw(), w, h, image::ExtendedColorType::Rgba8) }
        }
        _ => return throw("System.NotSupportedException", format!("Pictures cannot be saved as {}.", fmt)),
    };
    match done { Ok(()) => Ok(out), Err(_) => throw("System.Runtime.InteropServices.ExternalException", "A generic error occurred in GDI+.") }
}

fn save(vm: &mut Vm, a: &[Value]) -> R<()> {
    let img = copy(&a[0])?;
    let mut fmt = a[0].f("$format").to_display_string();
    let mut quality = 75;
    if let Some(f) = a.get(2).filter(|f| f.is_managed()) { fmt = if f.has("$format") { f.gs("$format") } else { f.gs("Name") }; }
    for p in a.get(3).map(|p| p.get("Param").items()).unwrap_or_default() { if p.gs("Encoder") == "Quality" { quality = p.get("Value").as_i32().clamp(1, 100) as u8; } }
    let data = encode(&img, &fmt, quality)?;
    if a[1].is_str() {
        if std::fs::write(a[1].to_display_string(), data).is_err() { return throw("System.Runtime.InteropServices.ExternalException", "A generic error occurred in GDI+."); }
        return Ok(());
    }
    crate::io::write(vm, &a[1], &data)
}

fn gif_read(d: &[u8]) -> Option<RgbaImage> {
    let word = |p: usize| Some(*d.get(p)? as usize | (*d.get(p + 1)? as usize) << 8);
    let (w, h) = (word(6)?, word(8)?);
    if w == 0 || h == 0 || w * h > 100_000_000 { return None; }
    let flags = *d.get(10)?;
    let table = |p: usize, f: u8| -> Option<(Vec<[u8; 3]>, usize)> { if f & 0x80 == 0 { return Some((vec![], p)); } let n = 2usize << (f & 7); Some((d.get(p..p + n * 3)?.chunks(3).map(|c| [c[0], c[1], c[2]]).collect(), p + n * 3)) };
    let (global, mut p) = table(13, flags)?;
    let mut clear = None;
    let mut out = RgbaImage::new(w as u32, h as u32);
    loop {
        match *d.get(p)? {
            0x21 => {
                if *d.get(p + 1)? == 0xF9 && *d.get(p + 3)? & 1 != 0 { clear = Some(*d.get(p + 6)?); }
                p += 2;
                loop { let n = *d.get(p)? as usize; p += n + 1; if n == 0 { break; } }
            }
            0x2C => {
                let (x, y, iw, ih, f) = (word(p + 1)?, word(p + 3)?, word(p + 5)?, word(p + 7)?, *d.get(p + 9)?);
                let (local, q) = table(p + 10, f)?;
                let colors = if local.is_empty() { &global } else { &local };
                let bits = *d.get(q)? as u32;
                p = q + 1;
                let mut data = Vec::new();
                loop { let n = *d.get(p)? as usize; if n == 0 { break; } data.extend_from_slice(d.get(p + 1..p + 1 + n).unwrap_or(&d[(p + 1).min(d.len())..])); p += n + 1; if p >= d.len() { break; } }
                let index = lzw_read(&data, bits, iw * ih)?;
                let rows: Vec<usize> = if f & 0x40 != 0 { [(0, 8), (4, 8), (2, 4), (1, 2)].iter().flat_map(|&(s, st)| (s..ih).step_by(st)).collect() } else { (0..ih).collect() };
                for (r, &row) in rows.iter().enumerate() {
                    for c in 0..iw {
                        let Some(&i) = index.get(r * iw + c) else { return Some(out) };
                        if Some(i) == clear || x + c >= w || y + row >= h { continue; }
                        let k = colors.get(i as usize).copied().unwrap_or([0; 3]);
                        out.put_pixel((x + c) as u32, (y + row) as u32, Rgba([k[0], k[1], k[2], 255]));
                    }
                }
                return Some(out);
            }
            _ => return None,
        }
    }
}

fn lzw_read(data: &[u8], min: u32, total: usize) -> Option<Vec<u8>> {
    if !(1..=11).contains(&min) { return None; }
    let (clear, end) = (1usize << min, (1usize << min) + 1);
    let mut dict: Vec<(usize, u8, u8)> = Vec::new(); // previous code, last byte, first byte
    let reset = |d: &mut Vec<(usize, u8, u8)>| { d.clear(); for i in 0..clear + 2 { d.push((usize::MAX, i as u8, i as u8)); } };
    reset(&mut dict);
    let (mut size, mut acc, mut n, mut last) = (min + 1, 0u32, 0u32, None::<usize>);
    let mut out = Vec::with_capacity(total);
    for &b in data {
        acc |= (b as u32) << n;
        n += 8;
        while n >= size {
            let code = (acc & ((1 << size) - 1)) as usize;
            acc >>= size;
            n -= size;
            if code == clear { reset(&mut dict); size = min + 1; last = None; continue; }
            if code == end || out.len() >= total { return Some(out); }
            if let Some(l) = last {
                if code > dict.len() { return Some(out); }
                let first = if code < dict.len() { dict[code].2 } else { dict[l].2 };
                if dict.len() < 4096 { let f = dict[l].2; dict.push((l, first, f)); }
            }
            if code >= dict.len() { return Some(out); }
            let from = out.len();
            let mut c = code;
            while c != usize::MAX { out.push(dict[c].1); c = dict[c].0; }
            out[from..].reverse();
            last = Some(code);
            if dict.len() == 1 << size && size < 12 { size += 1; }
        }
    }
    Some(out)
}

/// At most `max` colours: halves the box with the widest channel until there are enough.
fn palette(i: &RgbaImage, max: usize) -> (Vec<[u8; 3]>, HashMap<[u8; 3], u8>) {
    let mut count: HashMap<[u8; 3], u32> = HashMap::new();
    for p in i.pixels().filter(|p| p.0[3] >= 128) { *count.entry([p.0[0], p.0[1], p.0[2]]).or_insert(0) += 1; }
    let mut all: Vec<([u8; 3], u32)> = count.into_iter().collect();
    all.sort();
    let mut boxes = vec![all];
    let widest = |b: &Vec<([u8; 3], u32)>| (0..3).map(|c| { let v = b.iter().map(|x| x.0[c]); (v.clone().max().unwrap_or(0) - v.min().unwrap_or(0), c) }).max().unwrap();
    while boxes.len() < max {
        let Some((at, (_, ch))) = boxes.iter().enumerate().filter(|b| b.1.len() > 1).map(|(k, b)| (k, widest(b))).max_by_key(|x| x.1 .0) else { break };
        let mut b = boxes.swap_remove(at);
        b.sort_by_key(|x| x.0[ch]);
        let half = b.iter().map(|x| x.1 as u64).sum::<u64>() / 2;
        let mut seen = 0;
        let cut = b.iter().position(|x| { seen += x.1 as u64; seen > half }).unwrap_or(0).clamp(1, b.len() - 1);
        let tail = b.split_off(cut);
        boxes.push(b);
        boxes.push(tail);
    }
    let mut colors = Vec::new();
    let mut map = HashMap::new();
    for b in boxes.iter().filter(|b| !b.is_empty()) {
        let n: u64 = b.iter().map(|x| x.1 as u64).sum();
        for x in b { map.insert(x.0, colors.len() as u8); }
        colors.push([0, 1, 2].map(|c| (b.iter().map(|x| x.0[c] as u64 * x.1 as u64).sum::<u64>() / n) as u8));
    }
    (colors, map)
}

fn gif_write(i: &RgbaImage) -> Vec<u8> {
    let (w, h) = i.dimensions();
    let see_through = i.pixels().any(|p| p.0[3] < 128);
    let (mut colors, map) = palette(i, if see_through { 255 } else { 256 });
    let clear = colors.len().min(255) as u8;
    if see_through { colors.push([0; 3]); }
    let bits = (1..=8).find(|b| 1usize << b >= colors.len()).unwrap_or(8) as u32;
    colors.resize(1 << bits, [0; 3]);
    let mut o = b"GIF89a".to_vec();
    for n in [w, h] { o.extend((n as u16).to_le_bytes()); }
    o.extend([0x80 | 0x70 | (bits - 1) as u8, 0, 0]);
    for c in &colors { o.extend(c); }
    if see_through { o.extend([0x21, 0xF9, 4, 1, 0, 0, clear, 0]); }
    o.extend([0x2C, 0, 0, 0, 0]);
    for n in [w, h] { o.extend((n as u16).to_le_bytes()); }
    let min = bits.max(2);
    o.extend([0, min as u8]);
    let index = i.pixels().map(|p| if p.0[3] < 128 { clear } else { map.get(&[p.0[0], p.0[1], p.0[2]]).copied().unwrap_or(0) });
    for c in lzw_write(index, min).chunks(255) { o.push(c.len() as u8); o.extend(c); }
    o.extend([0, 0x3B]);
    o
}

fn lzw_write(index: impl Iterator<Item = u8>, min: u32) -> Vec<u8> {
    let (clear, end) = (1u32 << min, (1u32 << min) + 1);
    let mut out = Vec::new();
    let (mut acc, mut n) = (0u32, 0u32);
    let mut put = |code: u32, size: u32, out: &mut Vec<u8>| { acc |= code << n; n += size; while n >= 8 { out.push(acc as u8); acc >>= 8; n -= 8; } if size == 0 && n > 0 { out.push(acc as u8); } };
    let mut dict: HashMap<(u32, u8), u32> = HashMap::new();
    let (mut size, mut next) = (min + 1, end + 1);
    put(clear, size, &mut out);
    let mut cur: Option<u32> = None;
    for b in index {
        let Some(c) = cur else { cur = Some(b as u32); continue };
        if let Some(&k) = dict.get(&(c, b)) { cur = Some(k); continue; }
        put(c, size, &mut out);
        if next == 4096 {
            put(clear, size, &mut out);
            dict.clear();
            size = min + 1;
            next = end + 1;
        } else {
            dict.insert((c, b), next);
            if next == 1 << size { size += 1; }
            next += 1;
        }
        cur = Some(b as u32);
    }
    if let Some(c) = cur { put(c, size, &mut out); }
    put(end, size, &mut out);
    put(0, 0, &mut out);
    out
}

// ---- Image and Bitmap ----

fn picture(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    const BITMAP: &str = "System.Drawing.Bitmap";
    let n = |i: usize| a.get(i).map(|v| v.as_i32()).unwrap_or(0);
    let size = |w: i32, h: i32| -> R<(u32, u32)> { if w <= 0 || h <= 0 { invalid() } else { Ok((w as u32, h as u32)) } };
    if let (".ctor" | "FromFile" | "FromStream", Some(src)) = (name, a.get(usize::from(name == ".ctor"))) {
        if src.is_str() {
            let path = src.to_display_string();
            let Ok(data) = std::fs::read(&path) else { return Some(throw("System.IO.FileNotFoundException", path)) };
            return Some(load(vm, BITMAP, &data).map(Some));
        }
        if src.f("$img").as_native::<Pic>().is_some() {
            let img = tri!(copy(src));
            let (w, h) = if a.len() == 3 && a[2].is_managed() { (a[2].get("Width").as_i32(), a[2].get("Height").as_i32()) } else if a.len() > 3 { (n(2), n(3)) } else { (img.width() as i32, img.height() as i32) };
            let (w, h) = tri!(size(w, h));
            let img = if img.dimensions() == (w, h) { img } else { imageops::resize(&img, w, h, imageops::FilterType::Triangle) };
            return some(bitmap(vm, BITMAP, img, "MemoryBmp"));
        }
        if src.is_managed() {
            let data = tri!(crate::io::read_all(vm, src));
            return Some(load(vm, BITMAP, &data).map(Some));
        }
        if name == ".ctor" {
            let (w, h) = tri!(size(n(1), n(2)));
            let b = bitmap(vm, BITMAP, RgbaImage::new(w, h), "MemoryBmp");
            if let Some(f) = a.get(3) { b.setf("$pixels", Value::I4(f.as_i32())); }
            return some(b);
        }
        return Some(throw("System.ArgumentNullException", "Value cannot be null.\r\nParameter name: stream"));
    }
    let this = a.first()?.clone();
    let p = match name { "Dispose" => return VOID, _ => tri!(pic(&this)) };
    let fmt = this.f("$format").to_display_string();
    match name {
        "get_Width" => int(p.lock().unwrap().width() as i32),
        "get_Height" => int(p.lock().unwrap().height() as i32),
        "get_Size" | "get_PhysicalDimension" => { let (w, h) = p.lock().unwrap().dimensions(); some(shape(if name == "get_Size" { "System.Drawing.Size" } else { "System.Drawing.SizeF" }, &["Width", "Height"], &[w as f64, h as f64])) }
        "get_HorizontalResolution" | "get_VerticalResolution" => some(this.f("$dpi")),
        "SetResolution" => { this.setf("$dpi", Value::R8(a[1].as_f64())); VOID }
        "get_RawFormat" => some(format(vm, &fmt)),
        "get_PixelFormat" => {
            let set = this.f("$pixels");
            let f = if !set.is_null() { set.as_i32() } else if fmt == "Gif" { 198_659 } else if fmt == "MemoryBmp" || !opaque(&p.lock().unwrap()) { 2_498_570 } else { 137_224 };
            some(Value::Enum("System.Drawing.Imaging.PixelFormat".into(), f as i64))
        }
        // Only the orientation of photos is kept.
        "get_PropertyIdList" => some(Value::array("System.Int32", if this.f("$orientation").as_i32() > 1 { vec![Value::I4(274)] } else { vec![] })),
        "get_PropertyItems" => some(Value::array("System.Drawing.Imaging.PropertyItem", vec![])),
        "GetPropertyItem" if n(1) == 274 && this.f("$orientation").as_i32() > 0 => some(Value::managed("System.Drawing.Imaging.PropertyItem").with("Id", Value::I4(274)).with("Len", Value::I4(2)).with("Type", Value::I4(3)).with("Value", crate::io::array(&[this.f("$orientation").as_i32() as u8, 0]))),
        "GetPropertyItem" => Some(throw("System.ArgumentException", "Property cannot be found.")),
        "SetPropertyItem" => { if a[1].get("Id").as_i32() == 274 { this.setf("$orientation", a[1].get("Value").items().first().cloned().unwrap_or(Value::I4(1))); } VOID }
        "RemovePropertyItem" => { this.setf("$orientation", Value::I4(1)); VOID }
        "Clone" => {
            let mut img = p.lock().unwrap().clone();
            if let Some(r) = a.get(1).filter(|r| r.is_managed()) { let [x, y, w, h] = numbers(r); let (w, h) = tri!(size(w as i32, h as i32)); img = imageops::crop_imm(&img, x as u32, y as u32, w, h).to_image(); }
            let b = bitmap(vm, class, img, &fmt);
            for k in ["$dpi", "$orientation", "$pixels"] { b.setf(k, this.f(k)); }
            some(b)
        }
        "GetThumbnailImage" => {
            let (w, h) = tri!(size(n(1), n(2)));
            let img = imageops::resize(&*p.lock().unwrap(), w, h, imageops::FilterType::Triangle);
            some(bitmap(vm, BITMAP, img, "MemoryBmp"))
        }
        "RotateFlip" => {
            let mut g = p.lock().unwrap();
            let img = match n(1) & 3 { 1 => imageops::rotate90(&*g), 2 => imageops::rotate180(&*g), 3 => imageops::rotate270(&*g), _ => g.clone() };
            *g = if n(1) & 4 != 0 { imageops::flip_horizontal(&img) } else { img };
            VOID
        }
        "GetPixel" | "SetPixel" => {
            let mut g = p.lock().unwrap();
            if n(1) < 0 || n(2) < 0 || n(1) as u32 >= g.width() || n(2) as u32 >= g.height() { return Some(throw("System.ArgumentOutOfRangeException", "Parameter must be positive and < Width.\r\nParameter name: x")); }
            if name == "GetPixel" { return some(color_text(*g.get_pixel(n(1) as u32, n(2) as u32))); }
            g.put_pixel(n(1) as u32, n(2) as u32, rgba(&a[3]));
            VOID
        }
        "MakeTransparent" => {
            let mut g = p.lock().unwrap();
            let c = match a.get(1) { Some(c) => rgba(c), None => { let h = g.height(); *g.get_pixel(0, h - 1) } };
            for q in g.pixels_mut().filter(|q| **q == c) { *q = Rgba([0; 4]); }
            VOID
        }
        "Save" => { tri!(save(vm, a)); VOID }
        "GetFrameCount" => int(1),
        "SelectActiveFrame" => int(0),
        "get_FrameDimensionsList" => some(Value::array("System.Guid", vec![])),
        _ => None,
    }
}

// ---- Drawing ----

/// Row-major 2x3 matrix [a b c d e f]: x' = ax + cy + e, y' = bx + dy + f.
type Affine = [f64; 6];
const SAME: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn matrix(v: &Value) -> Affine { let i = v.f("$matrix").items(); if i.len() == 6 { std::array::from_fn(|k| i[k].as_f64()) } else { SAME } }
fn set_matrix(v: &Value, m: Affine) { v.setf("$matrix", Value::list(m.iter().map(|x| Value::R8(*x)).collect())); }
/// `m` first, then `n`.
fn then(m: Affine, n: Affine) -> Affine {
    [m[0] * n[0] + m[1] * n[2], m[0] * n[1] + m[1] * n[3], m[2] * n[0] + m[3] * n[2], m[2] * n[1] + m[3] * n[3], m[4] * n[0] + m[5] * n[2] + n[4], m[4] * n[1] + m[5] * n[3] + n[5]]
}
fn turned(deg: f64) -> Affine { let (s, c) = deg.to_radians().sin_cos(); [c, s, -s, c, 0.0, 0.0] }

fn blend(g: &mut RgbaImage, x: i64, y: i64, c: Rgba<u8>, cover: f64, replace: bool) {
    if x < 0 || y < 0 || x >= g.width() as i64 || y >= g.height() as i64 { return; }
    let d = g.get_pixel_mut(x as u32, y as u32);
    if replace && cover >= 1.0 { *d = c; return; }
    let a = c.0[3] as f64 / 255.0 * cover.clamp(0.0, 1.0);
    let da = d.0[3] as f64 / 255.0;
    let out = a + da * (1.0 - a);
    if out <= 0.0 { return; }
    for k in 0..3 { d.0[k] = ((c.0[k] as f64 * a + d.0[k] as f64 * da * (1.0 - a)) / out).round() as u8; }
    d.0[3] = (out * 255.0).round() as u8;
}

fn draw_image(g: &Value, src: &RgbaImage, from: [f64; 4], to: [f64; 4]) -> R<()> {
    let target = pic(&g.f("$target"))?;
    let mode = g.get("InterpolationMode").as_i32();
    let replace = g.get("CompositingMode").as_i32() == 1;
    let part;
    let (fx, fy) = (from[0].max(0.0) as u32, from[1].max(0.0) as u32);
    let (fw, fh) = ((from[2].round() as u32).min(src.width().saturating_sub(fx)), (from[3].round() as u32).min(src.height().saturating_sub(fy)));
    if fw == 0 || fh == 0 { return Ok(()); }
    let src = if (fx, fy, fw, fh) == (0, 0, src.width(), src.height()) { src } else { part = imageops::crop_imm(src, fx, fy, fw, fh).to_image(); &part };
    let (w, h) = (to[2].round().max(0.0) as u32, to[3].round().max(0.0) as u32);
    if w == 0 || h == 0 || w as u64 * h as u64 > 400_000_000 { return Ok(()); }
    let filter = match mode { 5 => imageops::FilterType::Nearest, 2 | 4 | 7 => imageops::FilterType::CatmullRom, _ => imageops::FilterType::Triangle };
    let scaled = if src.dimensions() == (w, h) { src.clone() } else { imageops::resize(src, w, h, filter) };
    let mut out = target.lock().unwrap();
    let m = matrix(g);
    if m[..4] == SAME[..4] {
        let (x0, y0) = ((to[0] + m[4]).round() as i64, (to[1] + m[5]).round() as i64);
        for (x, y, p) in scaled.enumerate_pixels() { blend(&mut out, x0 + x as i64, y0 + y as i64, *p, 1.0, replace); }
        return Ok(());
    }
    // Turned: look up the source of every pixel.
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-9 { return Ok(()); }
    for y in 0..out.height() {
        for x in 0..out.width() {
            let (px, py) = (x as f64 + 0.5 - m[4], y as f64 + 0.5 - m[5]);
            let (sx, sy) = ((px * m[3] - py * m[2]) / det - to[0], (py * m[0] - px * m[1]) / det - to[1]);
            if sx >= 0.0 && sy >= 0.0 && sx < w as f64 && sy < h as f64 { let p = *scaled.get_pixel(sx as u32, sy as u32); blend(&mut out, x as i64, y as i64, p, 1.0, replace); }
        }
    }
    Ok(())
}

/// Colour of a brush at a point.
fn paint(brush: &Value, x: f64, y: f64) -> Rgba<u8> {
    let c = rgba(&brush.get("Color"));
    if !brush.has("Color2") { return c; }
    let d = rgba(&brush.get("Color2"));
    let [bx, by, w, h] = numbers(&brush.get("Rectangle"));
    let (s, k) = brush.get("Angle").as_f64().to_radians().sin_cos();
    let span = (w * k).abs() + (h * s).abs();
    let t = if span == 0.0 { 0.0 } else { (((x - bx - w / 2.0) * k + (y - by - h / 2.0) * s) / span + 0.5).clamp(0.0, 1.0) };
    Rgba(std::array::from_fn(|i| (c.0[i] as f64 * (1.0 - t) + d.0[i] as f64 * t).round() as u8))
}

fn fill(g: &Value, brush: &Value, r: [f64; 4]) -> R<()> {
    let target = pic(&g.f("$target"))?;
    let mut out = target.lock().unwrap();
    let m = matrix(g);
    let replace = g.get("CompositingMode").as_i32() == 1;
    let (x0, y0) = ((r[0] + m[4]).round() as i64, (r[1] + m[5]).round() as i64);
    let (x1, y1) = ((x0 + r[2].round() as i64).min(out.width() as i64), (y0 + r[3].round() as i64).min(out.height() as i64));
    for y in y0.max(0)..y1 { for x in x0.max(0)..x1 { let c = paint(brush, x as f64, y as f64); blend(&mut out, x, y, c, 1.0, replace); } }
    Ok(())
}

fn line(g: &Value, pen: &Value, x0: f64, y0: f64, x1: f64, y1: f64) -> R<()> {
    let target = pic(&g.f("$target"))?;
    let mut out = target.lock().unwrap();
    let c = rgba(&pen.get("Color"));
    let wide = (pen.get("Width").as_f64().max(1.0).round() as i64).min(200);
    let (dash, gap) = match pen.get("DashStyle").as_i32() { 1 => (3, 1), 2 => (1, 1), 3 | 4 => (3, 1), _ => (1, 0) };
    let n = (x1 - x0).abs().max((y1 - y0).abs()).max(1.0) as i64;
    for i in 0..=n {
        if gap > 0 && (i / wide) % (dash + gap) >= dash { continue; }
        let t = i as f64 / n as f64;
        let (x, y) = ((x0 + (x1 - x0) * t).round() as i64, (y0 + (y1 - y0) * t).round() as i64);
        for k in 0..wide { let k = k - wide / 2; if (x1 - x0).abs() >= (y1 - y0).abs() { blend(&mut out, x, y + k, c, 1.0, false); } else { blend(&mut out, x + k, y, c, 1.0, false); } }
    }
    Ok(())
}

// ---- Text ----

fn font_file(family: &str, bold: bool, italic: bool) -> Option<Arc<fontdue::Font>> {
    static FONTS: Mutex<Vec<(String, Option<Arc<fontdue::Font>>)>> = Mutex::new(Vec::new());
    let f = family.to_ascii_lowercase();
    let base = match f.as_str() { "times new roman" | "times" | "serif" => "times", "courier new" | "courier" | "monospace" => "cour", "verdana" => "verdana", "tahoma" => "tahoma", "georgia" => "georgia", "trebuchet ms" => "trebuc", "comic sans ms" => "comic", "impact" => "impact", "segoe ui" => "segoeui", "consolas" => "consola", _ => "arial" };
    let tail = match (bold, italic) { (true, true) => if base == "verdana" || base == "georgia" || base == "segoeui" || base == "consola" { "z" } else { "bi" }, (true, false) => if base == "georgia" || base == "verdana" || base == "segoeui" || base == "consola" { "b" } else { "bd" }, (false, true) => "i", _ => "" };
    let name = format!("{}{}", base, tail);
    let mut l = FONTS.lock().unwrap();
    if let Some(x) = l.iter().find(|x| x.0 == name) { return x.1.clone(); }
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let font = [name.clone(), base.to_string(), "arial".into()].iter().find_map(|n| std::fs::read(dir.join(format!("{}.ttf", n))).ok()).and_then(|d| fontdue::Font::from_bytes(d, fontdue::FontSettings::default()).ok()).map(Arc::new);
    l.push((name, font.clone()));
    font
}

struct Mask { w: usize, h: usize, cover: Vec<u8> }

/// The text as a coverage mask. `px` is the font size in pixels.
fn text(t: &str, family: &str, style: i32, px: f64) -> Mask {
    let Some(f) = font_file(family, style & 1 != 0, style & 2 != 0) else { return Mask { w: 0, h: 0, cover: vec![] } };
    let px = px.clamp(1.0, 2000.0) as f32;
    let m = f.horizontal_line_metrics(px).unwrap_or(fontdue::LineMetrics { ascent: px, descent: 0.0, line_gap: 0.0, new_line_size: px * 1.2 });
    let lines: Vec<&str> = t.lines().collect();
    let width = lines.iter().map(|l| l.chars().map(|c| f.metrics(c, px).advance_width).sum::<f32>()).fold(0.0, f32::max).ceil() as usize + 2;
    let step = (m.ascent - m.descent).ceil();
    let h = step as usize * lines.len().max(1);
    let mut cover = vec![0u8; width * h];
    for (n, l) in lines.iter().enumerate() {
        let (mut x, base) = (0.0f32, n as f32 * step + m.ascent);
        for c in l.chars() {
            let (g, bits) = f.rasterize(c, px);
            let (gx, gy) = ((x + g.xmin as f32).round() as i64, (base - g.ymin as f32 - g.height as f32).round() as i64);
            for (i, b) in bits.iter().enumerate() {
                let (cx, cy) = (gx + (i % g.width) as i64, gy + (i / g.width) as i64);
                if cx >= 0 && cy >= 0 && (cx as usize) < width && (cy as usize) < h { let d = &mut cover[cy as usize * width + cx as usize]; *d = (*d).max(*b); }
            }
            x += g.advance_width;
        }
    }
    Mask { w: width, h, cover }
}

fn font_of(v: &Value) -> (String, i32, f64) {
    let fam = v.get("FontFamily");
    let name = if fam.is_managed() { fam.gs("Name") } else { fam.to_display_string() };
    // Points unless the unit is a pixel.
    let size = v.get("Size").as_f64();
    (name, v.get("Style").as_i32(), if v.get("Unit").as_i32() == 2 { size } else { size * 96.0 / 72.0 })
}

/// Where text starts in a box, by StringAlignment (0 near, 1 centre, 2 far).
fn aligned(fmt: Option<&Value>, r: [f64; 4], w: f64, h: f64) -> (f64, f64) {
    let at = |k: &str, from: f64, room: f64, need: f64| match fmt.map(|f| f.get(k).as_i32()).unwrap_or(0) { 1 => from + (room - need) / 2.0, 2 => from + room - need, _ => from };
    (at("Alignment", r[0], r[2], w), at("LineAlignment", r[1], r[3], h))
}

fn draw_mask(g: &Value, brush: &Value, m: &Mask, x: f64, y: f64) -> R<()> {
    let target = pic(&g.f("$target"))?;
    let mut out = target.lock().unwrap();
    let t = matrix(g);
    for (i, c) in m.cover.iter().enumerate().filter(|c| *c.1 > 0) {
        let (px, py) = (x + (i % m.w) as f64, y + (i / m.w) as f64);
        let (qx, qy) = (px * t[0] + py * t[2] + t[4], px * t[1] + py * t[3] + t[5]);
        blend(&mut out, qx.round() as i64, qy.round() as i64, paint(brush, qx, qy), *c as f64 / 255.0, false);
    }
    Ok(())
}

/// Text of a path, bent so that its bounds fill the four points of Warp: top left, top right, bottom left, bottom right.
fn fill_path(g: &Value, brush: &Value, path: &Value) -> R<()> {
    for part in path.f("$parts").items() {
        let m = text(&part.gs("Text"), &part.gs("Family"), part.get("Style").as_i32(), part.get("Size").as_f64());
        let (x, y) = (part.get("X").as_f64(), part.get("Y").as_f64());
        let quad: Vec<(f64, f64)> = path.f("$quad").items().iter().map(|p| (p.get("X").as_f64(), p.get("Y").as_f64())).collect();
        if quad.len() < 4 {
            let own = matrix(path);
            let turn = Value::managed("System.Drawing.Graphics").with_raw("$target", g.f("$target"));
            set_matrix(&turn, then(own, matrix(g)));
            draw_mask(&turn, brush, &m, x, y)?;
            continue;
        }
        let [bx, by, bw, bh] = numbers(&path.f("$bounds"));
        if bw <= 0.0 || bh <= 0.0 { continue; }
        let target = pic(&g.f("$target"))?;
        let mut out = target.lock().unwrap();
        // Several samples for each pixel leave no holes where the text grows.
        let mut sum: HashMap<(i64, i64), f64> = HashMap::new();
        for (i, c) in m.cover.iter().enumerate().filter(|c| *c.1 > 0) {
            for s in 0..4 {
                let (px, py) = (x + (i % m.w) as f64 + (s % 2) as f64 * 0.5, y + (i / m.w) as f64 + (s / 2) as f64 * 0.5);
                let (u, v) = ((px - bx) / bw, (py - by) / bh);
                let mix = |f: fn(&(f64, f64)) -> f64| f(&quad[0]) * (1.0 - u) * (1.0 - v) + f(&quad[1]) * u * (1.0 - v) + f(&quad[2]) * (1.0 - u) * v + f(&quad[3]) * u * v;
                let k = (mix(|p| p.0).round() as i64, mix(|p| p.1).round() as i64);
                let e = sum.entry(k).or_insert(0.0);
                *e = e.max(*c as f64 / 255.0);
            }
        }
        for ((qx, qy), c) in sum { blend(&mut out, qx, qy, paint(brush, qx as f64, qy as f64), c, false); }
    }
    Ok(())
}

fn graphics(name: &str, a: &[Value]) -> Option<Ret> {
    if name == "FromImage" { tri!(pic(a.first()?)); return some(Value::managed("System.Drawing.Graphics").with_raw("$target", a[0].clone())); }
    let g = a.first()?.clone();
    let f = |i: usize| a.get(i).map(|v| v.as_f64()).unwrap_or(0.0);
    let rect = |i: usize| if a.get(i).map(|v| v.is_managed()).unwrap_or(false) { numbers(&a[i]) } else { [f(i), f(i + 1), f(i + 2), f(i + 3)] };
    match name {
        "Clear" => { let c = rgba(&a[1]); for p in tri!(pic(&g.f("$target"))).lock().unwrap().pixels_mut() { *p = c; } VOID }
        "DrawImage" => {
            let src = tri!(copy(&a[1]));
            let whole = [0.0, 0.0, src.width() as f64, src.height() as f64];
            let mut to = rect(2);
            let from = if a.get(3).map(|v| v.is_managed()).unwrap_or(false) { rect(3) } else if a[2].is_managed() && a.len() >= 7 { [f(3), f(4), f(5), f(6)] } else { whole };
            if to[2] == 0.0 && (a.len() == 3 && !a[2].has("Width") || a.len() == 4) { to[2] = whole[2]; to[3] = whole[3]; }
            tri!(draw_image(&g, &src, from, to));
            VOID
        }
        "DrawImageUnscaled" => { let src = tri!(copy(&a[1])); let whole = [0.0, 0.0, src.width() as f64, src.height() as f64]; tri!(draw_image(&g, &src, whole, [f(2), f(3), whole[2], whole[3]])); VOID }
        "FillRectangle" => { tri!(fill(&g, &a[1], rect(2))); VOID }
        "DrawLine" => { let (p, q) = if a[2].is_managed() { let (p, q) = (numbers(&a[2]), numbers(&a[3])); ((p[0], p[1]), (q[0], q[1])) } else { ((f(2), f(3)), (f(4), f(5))) }; tri!(line(&g, &a[1], p.0, p.1, q.0, q.1)); VOID }
        "DrawRectangle" => {
            let [x, y, w, h] = rect(2);
            for (x0, y0, x1, y1) in [(x, y, x + w, y), (x + w, y, x + w, y + h), (x + w, y + h, x, y + h), (x, y + h, x, y)] { tri!(line(&g, &a[1], x0, y0, x1, y1)); }
            VOID
        }
        "DrawString" => {
            let (family, style, px) = font_of(&a[2]);
            let m = text(&a[1].to_display_string(), &family, style, px);
            let (r, fmt) = if a[4].is_managed() { (numbers(&a[4]), a.get(5)) } else { ([f(4), f(5), 0.0, 0.0], a.get(6)) };
            let fmt = if r[2] > 0.0 { fmt } else { None };
            let (x, y) = aligned(fmt, r, m.w as f64, m.h as f64);
            tri!(draw_mask(&g, &a[3], &m, x, y));
            VOID
        }
        "MeasureString" => { let (family, style, px) = font_of(&a[2]); let m = text(&a[1].to_display_string(), &family, style, px); some(shape("System.Drawing.SizeF", &["Width", "Height"], &[m.w as f64 + px / 3.0, m.h as f64])) }
        "FillPath" => { tri!(fill_path(&g, &a[1], &a[2])); VOID }
        "TranslateTransform" => { set_matrix(&g, then([1.0, 0.0, 0.0, 1.0, f(1), f(2)], matrix(&g))); VOID }
        "RotateTransform" => { set_matrix(&g, then(turned(f(1)), matrix(&g))); VOID }
        "ScaleTransform" => { set_matrix(&g, then([f(1), 0.0, 0.0, f(2), 0.0, 0.0], matrix(&g))); VOID }
        "ResetTransform" => { set_matrix(&g, SAME); VOID }
        "Dispose" | "Flush" => VOID,
        "get_DpiX" | "get_DpiY" => real(96.0),
        n if n.starts_with("set_") => { g.set(&n[4..], a[1].clone()); VOID }
        n if n.starts_with("get_") => some(g.get(&n[4..])),
        _ => None,
    }
}

fn path(name: &str, a: &[Value]) -> Option<Ret> {
    if name == ".ctor" { return some(Value::managed("System.Drawing.Drawing2D.GraphicsPath").with_raw("$parts", Value::list(vec![]))); }
    let this = a.first()?;
    match name {
        "AddString" => {
            let part = Value::managed("System.Object").with("Text", Value::str(a[1].to_display_string())).with("Family", Value::str(a[2].gs("Name"))).with("Style", a[3].clone()).with("Size", a[4].clone());
            let m = text(&a[1].to_display_string(), &a[2].gs("Name"), a[3].as_i32(), a[4].as_f64());
            let (x, y) = aligned(a.get(6), numbers(&a[5]), m.w as f64, m.h as f64);
            this.f("$parts").edit_items(|l| l.push(part.with("X", Value::R8(x)).with("Y", Value::R8(y))));
            VOID
        }
        "AddPath" => { let more = a[1].f("$parts").items(); this.f("$parts").edit_items(|l| l.extend(more)); set_matrix(this, matrix(&a[1])); VOID }
        "Transform" => { set_matrix(this, then(matrix(this), matrix(&a[1]))); VOID }
        "Warp" => { this.setf("$quad", Value::list(a[1].items())); this.setf("$bounds", a[2].clone()); VOID }
        "Reset" => { this.f("$parts").edit_items(|l| l.clear()); VOID }
        "Dispose" => VOID,
        _ => None,
    }
}

/// Pens, brushes, fonts and other small objects that only carry values.
fn plain(vm: &mut Vm, short: &str, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    if name == ".ctor" {
        let o = Value::managed(class);
        let set = |names: &[&str]| for (n, v) in names.iter().zip(&a[1..]) { o.set(n, v.clone()); };
        match short {
            "Pen" => { if a[1].is_managed() { o.set("Color", a[1].get("Color")); } else { set(&["Color"]); } o.set("Width", a.get(2).cloned().unwrap_or(Value::R8(1.0))); }
            "SolidBrush" => set(&["Color"]),
            "Drawing2D.LinearGradientBrush" => set(&["Rectangle", "Color", "Color2", "Angle"]),
            "Drawing2D.HatchBrush" => set(&["HatchStyle", "Color", "BackgroundColor"]),
            "Font" => {
                if a[1].is_managed() && a[1].has("FontFamily") { o.set("FontFamily", a[1].get("FontFamily")); o.set("Size", a[1].get("Size")); o.set("Style", a[2].clone()); return some(o); }
                let family = if a[1].is_str() { Value::managed("System.Drawing.FontFamily").with("Name", a[1].clone()) } else { a[1].clone() };
                set(&["FontFamily", "Size", "Style", "Unit"]);
                o.set("FontFamily", family);
            }
            "FontFamily" => set(&["Name"]),
            "Imaging.EncoderParameters" => { let n = a.get(1).map(|v| v.as_i32()).unwrap_or(1).max(0); o.set("Param", Value::array("System.Drawing.Imaging.EncoderParameter", vec![Value::Null; n as usize])); }
            "Imaging.EncoderParameter" => set(&["Encoder", "Value"]),
            "Imaging.ColorMatrix" => set(&["Matrix"]),
            "Drawing2D.Matrix" => { let m: Vec<f64> = a[1..].iter().map(|v| v.as_f64()).collect(); if m.len() == 6 { set_matrix(&o, std::array::from_fn(|k| m[k])); } }
            _ => {}
        }
        return some(o);
    }
    let x = |i: usize| a.get(i).map(|v| v.as_f64()).unwrap_or(0.0);
    match (short, name) {
        ("Brushes", n) => return some(Value::managed("System.Drawing.SolidBrush").with("Color", Value::str(n.strip_prefix("get_")?))),
        ("Pens", n) => return some(Value::managed("System.Drawing.Pen").with("Color", Value::str(n.strip_prefix("get_")?)).with("Width", Value::R8(1.0))),
        ("Imaging.ImageCodecInfo", "GetImageEncoders" | "GetImageDecoders") => return some(Value::array(class, ["Bmp", "Jpeg", "Gif", "Png"].iter().map(|n| codec(n)).collect())),
        ("Imaging.ImageCodecInfo", "get_FormatID") => return guid(vm, &a[0].gs("$format")),
        ("Imaging.ImageFormat", "get_Guid") => return guid(vm, &a[0].gs("Name")),
        ("Imaging.ImageFormat", "ToString") => return some(a[0].get("Name")),
        ("Imaging.ImageFormat", "Equals") => return some(Value::Bool(a[0].gs("Name") == a[1].gs("Name"))),
        ("Imaging.ImageFormat", n) if a.is_empty() => { let n = FORMATS.iter().find(|f| Some(f.0) == n.strip_prefix("get_"))?.0; return some(format(vm, n)); }
        ("FontFamily", "get_Families") => return some(Value::array(class, ["Arial", "Courier New", "Georgia", "Tahoma", "Times New Roman", "Verdana"].iter().map(|n| Value::managed(class).with("Name", Value::str(*n))).collect())),
        ("FontFamily", "get_GenericSansSerif" | "get_GenericSerif" | "get_GenericMonospace") => return some(Value::managed(class).with("Name", Value::str(match name { "get_GenericSerif" => "Times New Roman", "get_GenericMonospace" => "Courier New", _ => "Microsoft Sans Serif" }))),
        ("Font", "get_Name") => return some(a[0].get("FontFamily").get("Name")),
        ("Font", "get_SizeInPoints") => return some(a[0].get("Size")),
        ("Drawing2D.Matrix", "Rotate") => { set_matrix(&a[0], then(turned(x(1)), matrix(&a[0]))); return VOID; }
        ("Drawing2D.Matrix", "Translate") => { set_matrix(&a[0], then([1.0, 0.0, 0.0, 1.0, x(1), x(2)], matrix(&a[0]))); return VOID; }
        ("Drawing2D.Matrix", "Scale") => { set_matrix(&a[0], then([x(1), 0.0, 0.0, x(2), 0.0, 0.0], matrix(&a[0]))); return VOID; }
        ("Imaging.ImageAttributes", _) => return VOID,
        (_, "Dispose") => return VOID,
        _ => {}
    }
    let this = a.first()?;
    if let Some(p) = name.strip_prefix("get_") { return some(this.get(p)); }
    if let Some(p) = name.strip_prefix("set_") { this.set(p, a[1].clone()); return VOID; }
    None
}

/// Static fields.
pub fn field(class: &str, name: &str) -> Option<Value> {
    match (class, name) {
        ("System.Drawing.Imaging.Encoder", n) => Some(Value::str(n)),
        ("System.Drawing.Size" | "System.Drawing.SizeF", "Empty") => Some(shape(class, &["Width", "Height"], &[0.0; 2])),
        ("System.Drawing.Point" | "System.Drawing.PointF", "Empty") => Some(shape(class, &["X", "Y"], &[0.0; 2])),
        ("System.Drawing.Rectangle" | "System.Drawing.RectangleF", "Empty") => Some(shape(class, &["X", "Y", "Width", "Height"], &[0.0; 4])),
        _ => None,
    }
}

pub fn dispatch(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<Ret> {
    let short = class.strip_prefix("System.Drawing.")?;
    match short {
        "Color" => color(name, a),
        "ColorTranslator" => None,
        "Image" | "Bitmap" => picture(vm, class, name, a),
        "Graphics" => graphics(name, a),
        "Drawing2D.GraphicsPath" => path(name, a),
        "Size" | "SizeF" | "Point" | "PointF" | "Rectangle" | "RectangleF" => geometry(short, class, name, a),
        _ => plain(vm, short, class, name, a),
    }
}

/// OctreeQuantizer reduces the colours through pointers; saving as GIF does that here.
pub fn quantize(vm: &mut Vm, a: &[Value]) -> Ret {
    let img = copy(&a[1])?;
    Ok(Some(bitmap(vm, "System.Drawing.Bitmap", img, "Gif")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gif_round_trip() {
        // 40,000 pixels with a repeating and a noisy part fill the code table more than once.
        let img = RgbaImage::from_fn(200, 200, |x, y| if x < 20 { Rgba([0, 0, 0, 0]) } else { Rgba([(x * 7 % 6 * 50) as u8, (y * x % 5 * 60) as u8, ((x ^ y) % 4 * 80) as u8, 255]) });
        let back = gif_read(&gif_write(&img)).unwrap();
        assert_eq!(back.dimensions(), (200, 200));
        assert!(img.pixels().zip(back.pixels()).all(|(a, b)| a == b));
    }

    #[test]
    fn gif_reduces_colours() {
        let img = RgbaImage::from_fn(64, 64, |x, y| Rgba([(x * 4) as u8, (y * 4) as u8, 128, 255]));
        let back = gif_read(&gif_write(&img)).unwrap();
        assert!(img.pixels().zip(back.pixels()).all(|(a, b)| (0..3).all(|k| a.0[k].abs_diff(b.0[k]) < 24)));
    }

    #[test]
    fn colours() {
        assert_eq!(rgba(&Value::str("Red")).0, [255, 0, 0, 255]);
        assert_eq!(rgba(&Value::str("#80010203")).0, [1, 2, 3, 128]);
        assert_eq!(rgba(&Value::str("Transparent")).0[3], 0);
    }
}
