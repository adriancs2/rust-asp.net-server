//! .NET composite, numeric and date formatting for the en-US culture.
use crate::datetime::{ticks_to_ymdhms, TICKS_PER_SEC};
use crate::decimal::Decimal;
use crate::value::{ObjData, Value};

pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];
pub const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub const TICKS_PER_DAY: i64 = 86_400 * TICKS_PER_SEC;

/// Double.ToString(): 15 significant digits, scientific notation from 1E+15.
pub fn double_to_string(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if v == 0.0 {
        return "0".into();
    }
    let e = format!("{:.14e}", v);
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let digits = digits.trim_end_matches('0');
    let body = if exp >= 15 || exp < -5 {
        let (a, b) = digits.split_at(1);
        let frac = if b.is_empty() { String::new() } else { format!(".{}", b) };
        format!("{}{}E{}{:02}", a, frac, if exp < 0 { '-' } else { '+' }, exp.abs())
    } else if exp < 0 {
        format!("0.{}{}", "0".repeat((-exp - 1) as usize), digits)
    } else {
        let n = exp as usize + 1;
        if digits.len() <= n { format!("{}{}", digits, "0".repeat(n - digits.len())) } else { format!("{}.{}", &digits[..n], &digits[n..]) }
    };
    if neg { format!("-{}", body) } else { body }
}

fn group(int: &str) -> String {
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn fixed(d: Decimal, digits: usize, grouped: bool) -> (bool, String) {
    let r = d.round(digits as u32, false);
    let s = r.to_string();
    let (neg, s) = match s.strip_prefix('-') {
        Some(x) => (true, x.to_string()),
        None => (false, s),
    };
    let (i, f) = s.split_once('.').unwrap_or((&s, ""));
    let i = if grouped { group(i) } else { i.to_string() };
    let out = if digits == 0 { i } else { format!("{}.{:0<w$}", i, f, w = digits) };
    (neg && r.mant() != 0, out)
}

fn is_custom(fmt: &str) -> bool {
    let mut c = fmt.chars();
    !(c.next().map(|x| x.is_ascii_alphabetic()).unwrap_or(false) && c.all(|x| x.is_ascii_digit()) && fmt.len() <= 3)
}

pub fn number(v: &Value, fmt: &str) -> String {
    let dec = match v {
        Value::Dec(d) => *d,
        Value::R8(f) => Decimal::from_f64(*f),
        other => Decimal::new(other.as_i64() as i128, 0),
    };
    if fmt.is_empty() {
        return plain(v);
    }
    if is_custom(fmt) {
        return custom_number(dec, fmt);
    }
    let kind = fmt.as_bytes()[0] as char;
    let prec: Option<usize> = fmt[1..].parse().ok();
    match kind.to_ascii_uppercase() {
        'C' => {
            let (neg, s) = fixed(dec, prec.unwrap_or(2), true);
            if neg { format!("(${})", s) } else { format!("${}", s) }
        }
        'N' | 'F' => {
            let (neg, s) = fixed(dec, prec.unwrap_or(2), kind.eq_ignore_ascii_case(&'N'));
            if neg { format!("-{}", s) } else { s }
        }
        'P' => {
            let (neg, s) = fixed(dec.mul(Decimal::new(100, 0)), prec.unwrap_or(2), true);
            format!("{}{} %", if neg { "-" } else { "" }, s)
        }
        'D' => {
            let n = v.as_i64();
            format!("{}{:0>w$}", if n < 0 { "-" } else { "" }, n.unsigned_abs(), w = prec.unwrap_or(1))
        }
        'X' => {
            let s = match v {
                Value::I8(n) => format!("{:X}", n),
                _ => format!("{:X}", v.as_i32()),
            };
            let s = format!("{:0>w$}", s, w = prec.unwrap_or(1));
            if kind == 'x' { s.to_lowercase() } else { s }
        }
        'E' => {
            let s = format!("{:.*e}", prec.unwrap_or(6), dec.to_f64());
            let (m, e) = s.split_once('e').unwrap();
            let e: i32 = e.parse().unwrap();
            format!("{}{}{}{:03}", m, kind, if e < 0 { '-' } else { '+' }, e.abs())
        }
        _ => plain(v),
    }
}

fn plain(v: &Value) -> String {
    match v {
        Value::R8(f) => double_to_string(*f),
        Value::Dec(d) => d.to_string(),
        other => other.as_i64().to_string(),
    }
}

fn custom_number(d: Decimal, fmt: &str) -> String {
    let sections: Vec<&str> = fmt.split(';').collect();
    let (f, d) = if d.mant() < 0 && sections.len() > 1 {
        (sections[1], d.neg())
    } else if d.mant() == 0 && sections.len() > 2 {
        (sections[2], d)
    } else {
        (sections[0], d)
    };
    let percent = f.contains('%');
    let d = if percent { d.mul(Decimal::new(100, 0)) } else { d };
    let is_digit = |c: char| c == '0' || c == '#';
    let point = f.find('.');
    let int_part = &f[..point.unwrap_or(f.len())];
    let frac_part = point.map(|p| &f[p + 1..]).unwrap_or("");
    let max_frac = frac_part.chars().filter(|c| is_digit(*c)).count();
    let min_frac = frac_part.rfind('0').map(|i| frac_part[..=i].chars().filter(|c| is_digit(*c)).count()).unwrap_or(0);
    let min_int = int_part.find('0').map(|i| int_part[i..].chars().filter(|c| is_digit(*c)).count()).unwrap_or(0);
    let grouped = int_part.contains(',');
    let (neg, s) = fixed(d, max_frac, false);
    let (i, fr) = s.split_once('.').unwrap_or((&s, ""));
    let i = if i == "0" && min_int == 0 { "" } else { i };
    let i = format!("{:0>w$}", i, w = min_int);
    let i = if grouped { group(&i) } else { i };
    let mut fr = fr.to_string();
    while fr.len() > min_frac && fr.ends_with('0') {
        fr.pop();
    }
    let first = f.find(is_digit).unwrap_or(f.len());
    let last = f.rfind(is_digit).map(|x| x + 1).unwrap_or(f.len());
    let clean = |s: &str| s.replace(['\'', '"', '\\'], "");
    let body = if fr.is_empty() { i } else { format!("{}.{}", i, fr) };
    format!("{}{}{}{}", if neg { "-" } else { "" }, clean(&f[..first]), body, clean(&f[last..]))
}

pub fn day_of_week(ticks: i64) -> usize {
    ((ticks / TICKS_PER_DAY + 1) % 7) as usize
}

pub fn ymd_to_ticks(y: i64, m: i64, d: i64) -> i64 {
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 306) * TICKS_PER_DAY
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// DateTime.ToString(format) for a value with a kind: "o", "K" and "z" show the offset.
pub fn date_kind(ticks: i64, kind: u8, fmt: &str) -> String {
    use crate::datetime::{to_utc, LOCAL, UTC};
    let minutes = |t: i64| (t - to_utc(t)) / (60 * TICKS_PER_SEC);
    let offset = |m: i64| format!("{}{:02}:{:02}", if m < 0 { '-' } else { '+' }, m.abs() / 60, m.abs() % 60);
    match fmt {
        "o" | "O" => format!("{}{}", date(ticks, "o"), match kind { UTC => "Z".into(), LOCAL => offset(minutes(ticks)), _ => String::new() }),
        "U" => date(if kind == UTC { ticks } else { to_utc(ticks) }, "F"),
        _ if fmt.len() > 1 && fmt.contains(['K', 'z']) => {
            let k = match kind { UTC => "Z".into(), LOCAL => offset(minutes(ticks)), _ => String::new() };
            let z = offset(if kind == UTC { 0 } else { minutes(ticks) });
            date(ticks, &fmt.replace('K', &format!("'{}'", k)).replace("zzz", &format!("'{}'", z)).replace("zz", &format!("'{}'", &z[..3])))
        }
        _ => date(ticks, fmt),
    }
}

/// DateTime.Parse with DateTimeStyles: a text with "Z" or an offset names a moment.
pub fn parse_date_styled(s: &str, styles: i32) -> Option<(i64, u8)> {
    use crate::datetime::{to_local, LOCAL, UTC};
    let s = s.trim();
    let (body, minutes) = if let Some(b) = s.strip_suffix('Z').or_else(|| s.strip_suffix(" GMT")) { (b, Some(0)) } else {
        let n = s.len();
        let b = s.as_bytes();
        if n > 16 && matches!(b[n - 6], b'+' | b'-') && b[n - 3] == b':' {
            let m = s[n - 5..n - 3].parse::<i64>().ok()? * 60 + s[n - 2..].parse::<i64>().ok()?;
            (&s[..n - 6], Some(if b[n - 6] == b'-' { -m } else { m }))
        } else { (s, None) }
    };
    let t = parse_date(body).or_else(|| parse_named(body))?;
    let utc = match minutes { Some(m) => Some(t - m * 60 * TICKS_PER_SEC), None if styles & 64 != 0 => Some(t), None if styles & 32 != 0 && styles & 16 != 0 => Some(crate::datetime::to_utc(t)), None => None };
    Some(match utc {
        None => (t, if styles & 32 != 0 { LOCAL } else { 0 }),
        Some(u) if styles & 16 != 0 || styles & 128 != 0 && minutes == Some(0) => (u, UTC),
        Some(u) => (to_local(u), LOCAL),
    })
}

/// DateTime.ParseExact with a custom format.
pub fn parse_exact(s: &str, fmt: &str) -> Option<i64> {
    let (t, f): (Vec<char>, Vec<char>) = (s.trim().chars().collect(), match fmt { "s" => "yyyy-MM-ddTHH:mm:ss", "u" => "yyyy-MM-dd HH:mm:ssZ", "o" | "O" => "yyyy-MM-ddTHH:mm:ss.FFFFFFFK", "r" | "R" => "ddd, dd MMM yyyy HH:mm:ss GMT", f if f.len() > 1 => f, _ => return None }.chars().collect());
    let (mut i, mut p) = (0, 0);
    let (mut y, mut mo, mut d, mut h, mut mi, mut sec, mut frac, mut pm) = (1i64, 1i64, 1i64, 0i64, 0i64, 0i64, 0i64, None);
    while i < f.len() {
        let c = f[i];
        let n = f[i..].iter().take_while(|x| **x == c).count();
        let mut number = |min: usize, max: usize| -> Option<(i64, usize)> {
            let k = t[p.min(t.len())..].iter().take(max).take_while(|c| c.is_ascii_digit()).count();
            if k < min { return None; }
            let v = t[p..p + k].iter().collect::<String>().parse().unwrap_or(0);
            p += k;
            Some((v, k))
        };
        match c {
            'y' => { let (v, k) = number(if n > 2 { 4 } else { n.min(2) }, if n > 2 { 4 } else { 2 })?; y = if k <= 2 && n <= 2 { v + if v < 30 { 2000 } else { 1900 } } else { v }; }
            'M' if n <= 2 => mo = number(n, 2)?.0,
            'd' if n <= 2 => d = number(n, 2)?.0,
            'H' | 'h' => h = number(n.min(2), 2)?.0,
            'm' => mi = number(n.min(2), 2)?.0,
            's' => sec = number(n.min(2), 2)?.0,
            'f' | 'F' => if let Some((v, k)) = number(if c == 'f' { n } else { 0 }, n) { frac = v * 10i64.pow(7 - k.min(7) as u32); },
            'M' | 'd' => {
                let word: String = t[p.min(t.len())..].iter().take_while(|c| c.is_alphabetic()).collect();
                if word.len() < 3 { return None; }
                if c == 'M' { mo = MONTHS.iter().position(|m| m[..3].eq_ignore_ascii_case(&word[..3]))? as i64 + 1; }
                p += word.chars().count();
            }
            't' => { pm = Some(t.get(p)?.eq_ignore_ascii_case(&'P')); p += n.min(2); }
            'K' | 'z' => { if t.get(p) == Some(&'Z') { p += 1; } else if matches!(t.get(p), Some('+' | '-')) { p = (p + 6).min(t.len()); } }
            '\'' | '"' => {
                let end = f[i + 1..].iter().position(|x| *x == c)?;
                for q in &f[i + 1..i + 1 + end] { if t.get(p) != Some(q) { return None; } p += 1; }
                i += end + 2;
                continue;
            }
            '\\' => { if t.get(p) != f.get(i + 1) { return None; } p += 1; i += 2; continue; }
            _ => { for _ in 0..n { if t.get(p) != Some(&c) && !(c == '/' && t.get(p) == Some(&'-')) { return None; } p += 1; } }
        }
        i += n;
    }
    if p != t.len() || !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) || h > 23 || mi > 59 || sec > 59 { return None; }
    if let Some(pm) = pm { h = h % 12 + if pm { 12 } else { 0 }; }
    Some(ymd_to_ticks(y, mo, d) + (h * 3600 + mi * 60 + sec) * TICKS_PER_SEC + frac)
}

/// `Tue, 01 Dec 2026 10:00:00`, `1 December 2026`, `Dec 1, 2026 10:00 PM`
fn parse_named(s: &str) -> Option<i64> {
    let words: Vec<&str> = s.split([' ', ',']).filter(|w| !w.is_empty()).collect();
    let at = words.iter().position(|w| w.len() >= 3 && MONTHS.iter().any(|m| m.len() >= w.len() && m[..w.len()].eq_ignore_ascii_case(w)))?;
    let month = MONTHS.iter().position(|m| m[..3].eq_ignore_ascii_case(&words[at][..3]))? + 1;
    let day_before = at > 0 && words[at - 1].parse::<u32>().is_ok();
    let (day, year) = if day_before { (words[at - 1], *words.get(at + 1)?) } else { (*words.get(at + 1)?, *words.get(at + 2)?) };
    let rest = words[at + if day_before { 2 } else { 3 }..].join(" ");
    parse_date(format!("{}-{}-{} {}", year, month, day, rest).trim())
}

pub fn date(ticks: i64, fmt: &str) -> String {
    let std = match fmt {
        "" | "G" => "M/d/yyyy h:mm:ss tt",
        "d" => "M/d/yyyy",
        "D" => "dddd, MMMM d, yyyy",
        "f" => "dddd, MMMM d, yyyy h:mm tt",
        "F" | "U" => "dddd, MMMM d, yyyy h:mm:ss tt",
        "g" => "M/d/yyyy h:mm tt",
        "m" | "M" => "MMMM d",
        "s" => "yyyy-MM-ddTHH:mm:ss",
        "t" => "h:mm tt",
        "T" => "h:mm:ss tt",
        "u" => "yyyy-MM-dd HH:mm:ssZ",
        "y" | "Y" => "MMMM yyyy",
        "o" | "O" => "yyyy-MM-ddTHH:mm:ss.fffffff",
        "r" | "R" => "ddd, dd MMM yyyy HH:mm:ss 'GMT'",
        other => other,
    };
    let (y, mo, d, h, mi, s) = ticks_to_ymdhms(ticks);
    let c: Vec<char> = std.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        let n = c[i..].iter().take_while(|x| **x == ch).count();
        let two = |v: u32| if n >= 2 { format!("{:02}", v) } else { v.to_string() };
        match ch {
            'y' => out.push_str(&if n >= 3 { format!("{:0w$}", y, w = n) } else { format!("{:02}", y % 100) }),
            'M' => out.push_str(&match n {
                1 | 2 => two(mo),
                3 => MONTHS[mo as usize - 1][..3].to_string(),
                _ => MONTHS[mo as usize - 1].to_string(),
            }),
            'd' => out.push_str(&match n {
                1 | 2 => two(d),
                3 => DAYS[day_of_week(ticks)][..3].to_string(),
                _ => DAYS[day_of_week(ticks)].to_string(),
            }),
            'H' => out.push_str(&two(h)),
            'h' => out.push_str(&two(if h % 12 == 0 { 12 } else { h % 12 })),
            'm' => out.push_str(&two(mi)),
            's' => out.push_str(&two(s)),
            't' => out.push_str(if h < 12 { &"AM"[..n.min(2)] } else { &"PM"[..n.min(2)] }),
            'f' | 'F' => {
                let frac = format!("{:07}", ticks % TICKS_PER_SEC);
                let f = &frac[..n.min(7)];
                out.push_str(if ch == 'F' { f.trim_end_matches('0') } else { f });
            }
            '\'' | '"' => {
                i += 1;
                while i < c.len() && c[i] != ch {
                    out.push(c[i]);
                    i += 1;
                }
                i += 1;
                continue;
            }
            '\\' => {
                out.push(*c.get(i + 1).unwrap_or(&' '));
                i += 2;
                continue;
            }
            '%' => {
                i += 1;
                continue;
            }
            _ => {
                for _ in 0..n {
                    out.push(ch);
                }
            }
        }
        i += n;
    }
    out
}

pub fn timespan(t: i64) -> String {
    let a = t.unsigned_abs() as i64;
    let (d, r) = (a / TICKS_PER_DAY, a % TICKS_PER_DAY);
    let s = r / TICKS_PER_SEC;
    let f = r % TICKS_PER_SEC;
    let mut out = if t < 0 { "-".to_string() } else { String::new() };
    if d > 0 {
        out.push_str(&format!("{}.", d));
    }
    out.push_str(&format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60));
    if f > 0 {
        out.push_str(&format!(".{:07}", f));
    }
    out
}

/// TimeSpan.ToString(format): "c", "g", "G" or a custom pattern, which shows no sign.
pub fn timespan_as(t: i64, f: &str) -> String {
    let a = t.unsigned_abs() as i64;
    let (d, h, m, s, frac) = (a / TICKS_PER_DAY, a / (3600 * TICKS_PER_SEC) % 24, a / (60 * TICKS_PER_SEC) % 60, a / TICKS_PER_SEC % 60, a % TICKS_PER_SEC);
    let sign = if t < 0 { "-" } else { "" };
    match f {
        "" | "c" | "t" | "T" => return timespan(t),
        "g" => return format!("{}{}{}:{:02}:{:02}{}", sign, if d > 0 { format!("{}:", d) } else { String::new() }, h, m, s, if frac > 0 { format!(".{:07}", frac).trim_end_matches('0').to_string() } else { String::new() }),
        "G" => return format!("{}{}:{:02}:{:02}:{:02}.{:07}", sign, d, h, m, s, frac),
        _ => {}
    }
    let c: Vec<char> = f.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    while i < c.len() {
        let n = c[i..].iter().take_while(|x| **x == c[i]).count();
        match c[i] {
            'd' => out.push_str(&format!("{:0n$}", d)),
            'h' => out.push_str(&format!("{:0n$}", h)),
            'm' => out.push_str(&format!("{:0n$}", m)),
            's' => out.push_str(&format!("{:0n$}", s)),
            'f' | 'F' => { let t = &format!("{:07}", frac)[..n.min(7)]; out.push_str(if c[i] == 'F' { t.trim_end_matches('0') } else { t }); }
            '\\' => { if let Some(x) = c.get(i + 1) { out.push(*x); } i += 2; continue; }
            '%' => { i += 1; continue; }
            q @ ('\'' | '"') => { i += 1; while i < c.len() && c[i] != q { out.push(c[i]); i += 1; } i += 1; continue; }
            x => { out.push(x); i += 1; continue; }
        }
        i += n;
    }
    out
}

pub fn parse_date(s: &str) -> Option<i64> {
    let s = s.trim().trim_end_matches('Z');
    let (date, time) = match s.find([' ', 'T']) {
        Some(i) if s[..i].contains(['/', '-']) => (&s[..i], s[i + 1..].trim()),
        _ => (s, ""),
    };
    let p: Vec<i64> = date.split(['/', '-']).map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let (y, m, d) = match p.as_slice() {
        [y, m, d] if *y > 31 => (*y, *m, *d),
        [m, d, y] => (if *y < 30 { y + 2000 } else if *y < 100 { y + 1900 } else { *y }, *m, *d),
        _ => return None,
    };
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) || !(1..=9999).contains(&y) {
        return None;
    }
    let mut ticks = ymd_to_ticks(y, m, d);
    if !time.is_empty() {
        let up = time.to_uppercase();
        let (clock, pm) = match up.strip_suffix("PM") {
            Some(x) => (x.trim().to_string(), Some(true)),
            None => match up.strip_suffix("AM") {
                Some(x) => (x.trim().to_string(), Some(false)),
                None => (up, None),
            },
        };
        let (clock, frac) = clock.split_once('.').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((clock, String::new()));
        let t: Vec<i64> = clock.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
        let mut h = *t.first()?;
        if let Some(pm) = pm {
            h = h % 12 + if pm { 12 } else { 0 };
        }
        ticks += (h * 3600 + t.get(1).copied().unwrap_or(0) * 60 + t.get(2).copied().unwrap_or(0)) * TICKS_PER_SEC;
        if !frac.is_empty() {
            ticks += format!("{:0<7}", frac)[..7].parse::<i64>().unwrap_or(0);
        }
    }
    Some(ticks)
}

/// IFormattable.ToString(format) for every primitive this runtime knows.
pub fn value(v: &Value, fmt: &str) -> Option<String> {
    Some(match v {
        Value::I4(_) | Value::I8(_) | Value::R8(_) | Value::Dec(_) => number(v, fmt),
        Value::Obj(o) => match &*o.lock().unwrap() {
            ObjData::DateTime(t, k) => date_kind(*t, *k, fmt),
            ObjData::TimeSpan(t) => timespan(*t),
            _ => return None,
        },
        _ => return None,
    })
}

/// Splits a composite format string and asks `arg` for every `{index,alignment:format}` item.
pub fn composite(fmt: &str, mut arg: impl FnMut(usize, &str) -> Result<String, String>) -> Result<String, String> {
    let c: Vec<char> = fmt.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '{' && c.get(i + 1) == Some(&'{') || c[i] == '}' && c.get(i + 1) == Some(&'}') {
            out.push(c[i]);
            i += 2;
        } else if c[i] == '{' {
            let end = c[i..].iter().position(|x| *x == '}').map(|p| p + i).ok_or("__MANAGED_EX__:System.FormatException|Input string was not in a correct format.")?;
            let item: String = c[i + 1..end].iter().collect();
            let (head, f) = item.split_once(':').unwrap_or((&item, ""));
            let (idx, align) = head.split_once(',').unwrap_or((head, "0"));
            let idx = idx.trim().parse().map_err(|_| "__MANAGED_EX__:System.FormatException|Input string was not in a correct format.".to_string())?;
            let s = arg(idx, f)?;
            let a: i32 = align.trim().parse().unwrap_or(0);
            let pad = (a.unsigned_abs() as usize).saturating_sub(s.chars().count());
            if a > 0 {
                out.push_str(&" ".repeat(pad));
            }
            out.push_str(&s);
            if a < 0 {
                out.push_str(&" ".repeat(pad));
            }
            i = end + 1;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    Ok(out)
}