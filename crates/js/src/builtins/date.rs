//! Date (local time = UTC + vm tz offset, which the host sets).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::*;
use crate::vm::sym;

const MS_PER_DAY: f64 = 86_400_000.0;
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Minutes to add to UTC to get local time (host-settable).
pub static TZ_OFFSET_MIN: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(0);

fn tz_ms() -> f64 {
    TZ_OFFSET_MIN.load(core::sync::atomic::Ordering::Relaxed) as f64 * 60_000.0
}

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let dp = vm.new_object_with_proto(Some(op));
    vm.intr.date_proto = dp.0;
    let c = ctor(vm, "Date", 7, date_ctor, dp);
    method(vm, c, "now", 0, now);
    method(vm, c, "parse", 1, parse);
    method(vm, c, "UTC", 7, utc);
    // getters: data = field | 0x100 for UTC
    let getters: &[(&str, u32)] = &[
        ("getFullYear", 0),
        ("getMonth", 1),
        ("getDate", 2),
        ("getDay", 3),
        ("getHours", 4),
        ("getMinutes", 5),
        ("getSeconds", 6),
        ("getMilliseconds", 7),
        ("getYear", 8),
        ("getUTCFullYear", 0x100),
        ("getUTCMonth", 0x101),
        ("getUTCDate", 0x102),
        ("getUTCDay", 0x103),
        ("getUTCHours", 0x104),
        ("getUTCMinutes", 0x105),
        ("getUTCSeconds", 0x106),
        ("getUTCMilliseconds", 0x107),
    ];
    for (n, d) in getters {
        method_data(vm, dp, n, 0, get_field, *d);
    }
    let setters: &[(&str, u32, u32)] = &[
        ("setFullYear", 0, 3),
        ("setMonth", 1, 2),
        ("setDate", 2, 1),
        ("setHours", 4, 4),
        ("setMinutes", 5, 3),
        ("setSeconds", 6, 2),
        ("setMilliseconds", 7, 1),
        ("setUTCFullYear", 0x100, 3),
        ("setUTCMonth", 0x101, 2),
        ("setUTCDate", 0x102, 1),
        ("setUTCHours", 0x104, 4),
        ("setUTCMinutes", 0x105, 3),
        ("setUTCSeconds", 0x106, 2),
        ("setUTCMilliseconds", 0x107, 1),
    ];
    for (n, d, l) in setters {
        method_data(vm, dp, n, *l, set_field, *d);
    }
    method(vm, dp, "getTime", 0, get_time);
    method(vm, dp, "valueOf", 0, get_time);
    method(vm, dp, "setTime", 1, set_time);
    method(vm, dp, "getTimezoneOffset", 0, get_tz);
    method(vm, dp, "toISOString", 0, to_iso);
    method(vm, dp, "toJSON", 1, to_json);
    method_data(vm, dp, "toString", 0, to_str, 0);
    method_data(vm, dp, "toDateString", 0, to_str, 1);
    method_data(vm, dp, "toTimeString", 0, to_str, 2);
    method_data(vm, dp, "toUTCString", 0, to_str, 3);
    method_data(vm, dp, "toGMTString", 0, to_str, 3);
    method_data(vm, dp, "toLocaleString", 0, to_str, 4);
    method_data(vm, dp, "toLocaleDateString", 0, to_str, 5);
    method_data(vm, dp, "toLocaleTimeString", 0, to_str, 6);
    let tp = vm.new_native("[Symbol.toPrimitive]", 1, to_primitive, 0, false);
    vm.obj_mut(dp).props.insert(PropKey::Sym(sym::TO_PRIMITIVE), Prop::data(Value::Object(tp), CONFIGURABLE));
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// MakeDate from components (month 0-based, may overflow).
pub fn make_time(y: f64, mo: f64, d: f64, h: f64, mi: f64, s: f64, ms: f64) -> f64 {
    if !(y.is_finite() && mo.is_finite() && d.is_finite() && h.is_finite() && mi.is_finite() && s.is_finite() && ms.is_finite()) {
        return f64::NAN;
    }
    let ym = y + libm::floor(mo / 12.0);
    let mn = libm::fmod(mo, 12.0);
    let mn = if mn < 0.0 { mn + 12.0 } else { mn };
    let days = days_from_civil(ym as i64, mn as i64 + 1, 1) as f64 + (libm::trunc(d) - 1.0);
    let t = days * MS_PER_DAY + libm::trunc(h) * 3_600_000.0 + libm::trunc(mi) * 60_000.0 + libm::trunc(s) * 1000.0 + libm::trunc(ms);
    time_clip(t)
}

fn time_clip(t: f64) -> f64 {
    if !t.is_finite() || t > 8.64e15 || t < -8.64e15 {
        f64::NAN
    } else {
        libm::trunc(t) + 0.0
    }
}

/// (year, month0, day, weekday, h, m, s, ms)
fn fields(t: f64) -> (i64, i64, i64, i64, i64, i64, i64, i64) {
    let days = libm::floor(t / MS_PER_DAY) as i64;
    let msd = t as i64 - days * 86_400_000;
    let (y, m, d) = civil_from_days(days);
    let wd = (days + 4).rem_euclid(7);
    (y, m - 1, d, wd, msd / 3_600_000, (msd / 60_000) % 60, (msd / 1000) % 60, msd % 1000)
}

fn this_time(vm: &mut Vm, v: &Value) -> JsResult<(ObjId, f64)> {
    if let Value::Object(o) = v {
        if let ObjKind::Date(t) = vm.obj(*o).kind {
            return Ok((*o, t));
        }
    }
    vm.throw_type("this is not a Date object.")
}

fn now(vm: &mut Vm, _i: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(libm::floor(vm.now())))
}

pub fn parse_date(s: &str) -> f64 {
    let s = s.trim();
    // ISO 8601
    let b = s.as_bytes();
    let num = |a: usize, n: usize| -> Option<f64> {
        if a + n > b.len() {
            return None;
        }
        let t = &s[a..a + n];
        if t.bytes().all(|c| c.is_ascii_digit()) {
            t.parse::<f64>().ok()
        } else {
            None
        }
    };
    if b.len() >= 4 && (b[0].is_ascii_digit() || b[0] == b'+' || b[0] == b'-') {
        let (sign, ys, yl) = if b[0] == b'+' || b[0] == b'-' { (if b[0] == b'-' { -1.0 } else { 1.0 }, 1, 6) } else { (1.0, 0, 4) };
        if let Some(y) = num(ys, yl) {
            let mut i = ys + yl;
            let mut mo = 1.0;
            let mut d = 1.0;
            let (mut h, mut mi, mut sec, mut ms) = (0.0, 0.0, 0.0, 0.0);
            let mut date_only = true;
            let mut tz: Option<f64> = None;
            if i < b.len() && b[i] == b'-' {
                mo = num(i + 1, 2).unwrap_or(f64::NAN);
                i += 3;
                if i < b.len() && b[i] == b'-' {
                    d = num(i + 1, 2).unwrap_or(f64::NAN);
                    i += 3;
                }
            }
            if i < b.len() && (b[i] == b'T' || b[i] == b't' || b[i] == b' ') {
                date_only = false;
                h = num(i + 1, 2).unwrap_or(f64::NAN);
                if i + 3 < b.len() && b[i + 3] == b':' {
                    mi = num(i + 4, 2).unwrap_or(f64::NAN);
                    i += 6;
                } else {
                    i += 3;
                }
                if i < b.len() && b[i] == b':' {
                    sec = num(i + 1, 2).unwrap_or(f64::NAN);
                    i += 3;
                    if i < b.len() && (b[i] == b'.' || b[i] == b',') {
                        let st = i + 1;
                        let mut e = st;
                        while e < b.len() && b[e].is_ascii_digit() {
                            e += 1;
                        }
                        let frac = &s[st..e];
                        let f3: String = frac.chars().chain("000".chars()).take(3).collect();
                        ms = f3.parse::<f64>().unwrap_or(0.0);
                        i = e;
                    }
                }
                if i < b.len() {
                    if b[i] == b'Z' || b[i] == b'z' {
                        tz = Some(0.0);
                    } else if b[i] == b'+' || b[i] == b'-' {
                        let sg = if b[i] == b'-' { -1.0 } else { 1.0 };
                        let th = num(i + 1, 2).unwrap_or(0.0);
                        let tm = if i + 3 < b.len() && b[i + 3] == b':' { num(i + 4, 2).unwrap_or(0.0) } else { num(i + 3, 2).unwrap_or(0.0) };
                        tz = Some(sg * (th * 60.0 + tm));
                    }
                }
            }
            let t = make_time(sign * y, mo - 1.0, d, h, mi, sec, ms);
            if t.is_nan() {
                return f64::NAN;
            }
            return match tz {
                Some(off) => t - off * 60_000.0,
                None => {
                    if date_only {
                        t
                    } else {
                        t - tz_ms()
                    }
                }
            };
        }
    }
    // "Mon, 02 Jan 2006 15:04:05 GMT", "Jan 2, 2006", "2 January 2006 10:00" ...
    let lower = s.to_ascii_lowercase();
    let toks: Vec<&str> = lower.split(|c: char| c == ' ' || c == ',' || c == '/').filter(|t| !t.is_empty()).collect();
    let mut year = None;
    let mut month = None;
    let mut day = None;
    let (mut h, mut mi, mut sec) = (0.0, 0.0, 0.0);
    let mut utc = false;
    let mut nums: Vec<f64> = Vec::new();
    for t in &toks {
        if let Some(mi_) = MONTHS.iter().position(|m| t.starts_with(&m.to_ascii_lowercase())) {
            month = Some(mi_ as f64);
            continue;
        }
        if t.contains(':') {
            let p: Vec<f64> = t.split(':').map(|x| x.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<f64>().unwrap_or(0.0)).collect();
            h = *p.first().unwrap_or(&0.0);
            mi = *p.get(1).unwrap_or(&0.0);
            sec = *p.get(2).unwrap_or(&0.0);
            if t.ends_with("pm") && h < 12.0 {
                h += 12.0;
            }
            continue;
        }
        if *t == "gmt" || *t == "utc" || *t == "z" {
            utc = true;
            continue;
        }
        if *t == "pm" && h < 12.0 {
            h += 12.0;
            continue;
        }
        if let Ok(n) = t.trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse::<f64>() {
            nums.push(n);
        }
    }
    for n in nums {
        if n > 31.0 && year.is_none() {
            year = Some(n);
        } else if month.is_none() && n >= 1.0 && n <= 12.0 && day.is_some() {
            month = Some(n - 1.0);
        } else if day.is_none() {
            day = Some(n);
        } else if month.is_none() {
            month = Some(n - 1.0);
        } else if year.is_none() {
            year = Some(if n < 100.0 { n + 1900.0 } else { n });
        }
    }
    match (year, month, day) {
        (Some(y), Some(m), Some(d)) => {
            let t = make_time(y, m, d, h, mi, sec, 0.0);
            if utc {
                t
            } else {
                t - tz_ms()
            }
        }
        _ => f64::NAN,
    }
}

fn date_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if info.new_target.is_undefined() {
        let t = vm.now();
        return Ok(Value::string(format_date(t, 0)));
    }
    let t = if args.is_empty() {
        libm::floor(vm.now())
    } else if args.len() == 1 {
        let v = match &args[0] {
            Value::Object(o) => match vm.obj(*o).kind {
                ObjKind::Date(t) => Value::Number(t),
                _ => vm.to_primitive(&args[0], None)?,
            },
            v => v.clone(),
        };
        match v {
            Value::String(s) => parse_date(s.as_str()),
            v => time_clip(vm.to_number(&v)?),
        }
    } else {
        let mut n = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        for (i, a) in args.iter().take(7).enumerate() {
            n[i] = vm.to_number(a)?;
        }
        let y = libm::trunc(n[0]);
        let y = if (0.0..=99.0).contains(&y) { 1900.0 + y } else { y };
        make_time(y, n[1], n[2], n[3], n[4], n[5], n[6]) - tz_ms()
    };
    let proto = vm.proto_from_ctor(&info.new_target, vm.intr.date_proto)?;
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::Date(t), Some(proto)))))
}

fn parse(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = to_str_arg(vm, args, 0)?;
    Ok(Value::Number(parse_date(s.as_str())))
}

fn utc(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut n = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (i, a) in args.iter().take(7).enumerate() {
        n[i] = vm.to_number(a)?;
    }
    let y = libm::trunc(n[0]);
    let y = if (0.0..=99.0).contains(&y) { 1900.0 + y } else { y };
    Ok(Value::Number(make_time(y, n[1], n[2], n[3], n[4], n[5], n[6])))
}

fn get_field(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let (_, t) = this_time(vm, &info.this)?;
    if t.is_nan() {
        return Ok(Value::Number(f64::NAN));
    }
    let local = info.data & 0x100 == 0;
    let t = if local { t + tz_ms() } else { t };
    let f = fields(t);
    let v = match info.data & 0xff {
        0 => f.0,
        1 => f.1,
        2 => f.2,
        3 => f.3,
        4 => f.4,
        5 => f.5,
        6 => f.6,
        7 => f.7,
        _ => f.0 - 1900,
    };
    Ok(Value::Number(v as f64))
}

fn set_field(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, t) = this_time(vm, &info.this)?;
    let local = info.data & 0x100 == 0;
    let field = info.data & 0xff;
    let base = if t.is_nan() { if field == 0 { 0.0 } else { return Ok(Value::Number(f64::NAN)) } } else { t };
    let lt = if local { base + tz_ms() } else { base };
    let f = fields(lt);
    let mut c = [f.0 as f64, f.1 as f64, f.2 as f64, f.4 as f64, f.5 as f64, f.6 as f64, f.7 as f64];
    let start = match field {
        0 => 0,
        1 => 1,
        2 => 2,
        4 => 3,
        5 => 4,
        6 => 5,
        _ => 6,
    };
    let maxn = match field {
        0 => 3,
        1 => 2,
        2 => 1,
        4 => 4,
        5 => 3,
        6 => 2,
        _ => 1,
    };
    for i in 0..maxn {
        if let Some(a) = args.get(i) {
            if start + i < 7 {
                c[start + i] = vm.to_number(a)?;
            }
        }
    }
    let mut nt = make_time(c[0], c[1], c[2], c[3], c[4], c[5], c[6]);
    if local {
        nt -= tz_ms();
    }
    vm.obj_mut(o).kind = ObjKind::Date(nt);
    Ok(Value::Number(nt))
}

fn get_time(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(this_time(vm, &info.this)?.1))
}

fn set_time(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, _) = this_time(vm, &info.this)?;
    let t = time_clip(vm.to_number(&arg(args, 0))?);
    vm.obj_mut(o).kind = ObjKind::Date(t);
    Ok(Value::Number(t))
}

fn get_tz(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let _ = this_time(vm, &info.this)?;
    Ok(Value::Number(-(TZ_OFFSET_MIN.load(core::sync::atomic::Ordering::Relaxed) as f64)))
}

pub fn iso_string(t: f64) -> String {
    let f = fields(t);
    let y = if (0..=9999).contains(&f.0) { format!("{:04}", f.0) } else { format!("{}{:06}", if f.0 < 0 { "-" } else { "+" }, f.0.abs()) };
    format!("{}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", y, f.1 + 1, f.2, f.4, f.5, f.6, f.7)
}

fn to_iso(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let (_, t) = this_time(vm, &info.this)?;
    if t.is_nan() {
        return vm.throw_range("Invalid time value");
    }
    Ok(Value::string(iso_string(t)))
}

fn to_json(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let (_, t) = this_time(vm, &info.this)?;
    if t.is_nan() {
        return Ok(Value::Null);
    }
    Ok(Value::string(iso_string(t)))
}

fn tz_label() -> String {
    let m = TZ_OFFSET_MIN.load(core::sync::atomic::Ordering::Relaxed);
    let sign = if m < 0 { '-' } else { '+' };
    let a = m.abs();
    format!("GMT{}{:02}{:02}", sign, a / 60, a % 60)
}

fn format_date(t: f64, kind: u32) -> String {
    if t.is_nan() {
        return String::from("Invalid Date");
    }
    if kind == 3 {
        let f = fields(t);
        return format!("{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT", DAYS[f.3 as usize], f.2, MONTHS[f.1 as usize], f.0, f.4, f.5, f.6);
    }
    let f = fields(t + tz_ms());
    match kind {
        1 => format!("{} {} {:02} {:04}", DAYS[f.3 as usize], MONTHS[f.1 as usize], f.2, f.0),
        2 => format!("{:02}:{:02}:{:02} {}", f.4, f.5, f.6, tz_label()),
        4 => format!("{}/{}/{}, {}:{:02}:{:02} {}", f.1 + 1, f.2, f.0, if f.4 % 12 == 0 { 12 } else { f.4 % 12 }, f.5, f.6, if f.4 < 12 { "AM" } else { "PM" }),
        5 => format!("{}/{}/{}", f.1 + 1, f.2, f.0),
        6 => format!("{}:{:02}:{:02} {}", if f.4 % 12 == 0 { 12 } else { f.4 % 12 }, f.5, f.6, if f.4 < 12 { "AM" } else { "PM" }),
        _ => format!("{} {} {:02} {:04} {:02}:{:02}:{:02} {}", DAYS[f.3 as usize], MONTHS[f.1 as usize], f.2, f.0, f.4, f.5, f.6, tz_label()),
    }
}

fn to_str(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let (_, t) = this_time(vm, &info.this)?;
    Ok(Value::string(format_date(t, info.data)))
}

fn to_primitive(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let hint = to_str_arg(vm, args, 0)?;
    let Value::Object(o) = info.this.clone() else { return vm.throw_type("not an object") };
    let order: [Atom; 2] = if hint.as_str() == "number" { [a::VALUE_OF, a::TO_STRING] } else { [a::TO_STRING, a::VALUE_OF] };
    for m in order {
        let f = vm.get(o, PropKey::Atom(m))?;
        if vm.is_callable(&f) {
            let r = vm.call(&f, info.this.clone(), &[])?;
            if !r.is_object() {
                return Ok(r);
            }
        }
    }
    vm.throw_type("Cannot convert object to primitive value")
}
