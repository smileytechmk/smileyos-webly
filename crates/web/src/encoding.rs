//! Bytes -> text for web documents: BOM, HTTP charset, `<meta charset>`, then
//! UTF-8 (falling back to windows-1252). Knows the single-byte code pages the
//! region still uses: windows-1252 / latin1, windows-1251 (Cyrillic),
//! windows-1250 / iso-8859-2 (Central Europe).

use alloc::string::String;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Charset {
    Utf8,
    W1252,
    W1251,
    W1250,
}

const W1252_HI: [u16; 32] = [
    0x20AC, 0xFFFD, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0xFFFD, 0x017D, 0xFFFD,
    0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0xFFFD, 0x017E, 0x0178,
];

const W1251_HI: [u16; 64] = [
    0x0402, 0x0403, 0x201A, 0x0453, 0x201E, 0x2026, 0x2020, 0x2021, 0x20AC, 0x2030, 0x0409, 0x2039, 0x040A, 0x040C, 0x040B, 0x040F,
    0x0452, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0xFFFD, 0x2122, 0x0459, 0x203A, 0x045A, 0x045C, 0x045B, 0x045F,
    0x00A0, 0x040E, 0x045E, 0x0408, 0x00A4, 0x0490, 0x00A6, 0x00A7, 0x0401, 0x00A9, 0x0404, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x0407,
    0x00B0, 0x00B1, 0x0406, 0x0456, 0x0491, 0x00B5, 0x00B6, 0x00B7, 0x0451, 0x2116, 0x0454, 0x00BB, 0x0458, 0x0405, 0x0455, 0x0457,
];

const W1250_HI: [u16; 128] = [
    0x20AC, 0xFFFD, 0x201A, 0xFFFD, 0x201E, 0x2026, 0x2020, 0x2021, 0xFFFD, 0x2030, 0x0160, 0x2039, 0x015A, 0x0164, 0x017D, 0x0179,
    0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0xFFFD, 0x2122, 0x0161, 0x203A, 0x015B, 0x0165, 0x017E, 0x017A,
    0x00A0, 0x02C7, 0x02D8, 0x0141, 0x00A4, 0x0104, 0x00A6, 0x00A7, 0x00A8, 0x00A9, 0x015E, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x017B,
    0x00B0, 0x00B1, 0x02DB, 0x0142, 0x00B4, 0x00B5, 0x00B6, 0x00B7, 0x00B8, 0x0105, 0x015F, 0x00BB, 0x013D, 0x02DD, 0x013E, 0x017C,
    0x0154, 0x00C1, 0x00C2, 0x0102, 0x00C4, 0x0139, 0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E,
    0x0110, 0x0143, 0x0147, 0x00D3, 0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF,
    0x0155, 0x00E1, 0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7, 0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F,
    0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD, 0x0163, 0x02D9,
];

pub fn charset_from_label(label: &str) -> Option<Charset> {
    let l = label.trim().trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
    Some(match l.as_str() {
        "utf-8" | "utf8" | "unicode-1-1-utf-8" => Charset::Utf8,
        "windows-1252" | "cp1252" | "iso-8859-1" | "latin1" | "iso8859-1" | "us-ascii" | "ascii" | "iso-8859-15" | "l1" => Charset::W1252,
        "windows-1251" | "cp1251" | "x-cp1251" => Charset::W1251,
        "windows-1250" | "cp1250" | "iso-8859-2" | "latin2" | "x-cp1250" => Charset::W1250,
        _ => return None,
    })
}

fn find_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()].iter().zip(needle).all(|(a, b)| a.to_ascii_lowercase() == *b))
}

fn charset_after(hay: &[u8], at: usize) -> Option<Charset> {
    let mut i = at;
    while i < hay.len() && (hay[i] == b' ' || hay[i] == b'=' || hay[i] == b'"' || hay[i] == b'\'') {
        i += 1;
    }
    let s = i;
    while i < hay.len() && (hay[i].is_ascii_alphanumeric() || hay[i] == b'-' || hay[i] == b'_') {
        i += 1;
    }
    core::str::from_utf8(&hay[s..i]).ok().and_then(charset_from_label)
}

/// Charset named by an HTTP `Content-Type` header, if any.
pub fn charset_from_content_type(ct: &str) -> Option<Charset> {
    let b = ct.as_bytes();
    find_ci(b, b"charset").and_then(|p| charset_after(b, p + 7))
}

/// Sniffs a `<meta charset=...>` / `<meta http-equiv content="...charset=...">` in the first KB.
pub fn sniff_meta(bytes: &[u8]) -> Option<Charset> {
    let head = &bytes[..bytes.len().min(4096)];
    let mut from = 0;
    while let Some(p) = find_ci(&head[from..], b"<meta") {
        let start = from + p;
        let end = head[start..].iter().position(|&c| c == b'>').map(|e| start + e).unwrap_or(head.len());
        let tag = &head[start..end];
        if let Some(c) = find_ci(tag, b"charset").and_then(|q| charset_after(tag, q + 7)) {
            return Some(c);
        }
        from = end;
        if from >= head.len() {
            break;
        }
    }
    None
}

pub fn decode_with(bytes: &[u8], cs: Charset) -> String {
    match cs {
        Charset::Utf8 => match core::str::from_utf8(bytes) {
            Ok(s) => String::from(s),
            Err(_) => String::from(String::from_utf8_lossy(bytes)),
        },
        _ => {
            let mut out = String::with_capacity(bytes.len() + bytes.len() / 4);
            for &b in bytes {
                out.push(single_byte(b, cs));
            }
            out
        }
    }
}

fn single_byte(b: u8, cs: Charset) -> char {
    if b < 0x80 {
        return b as char;
    }
    let cp = match cs {
        Charset::W1252 => {
            if b < 0xA0 {
                W1252_HI[(b - 0x80) as usize] as u32
            } else {
                b as u32
            }
        }
        Charset::W1251 => {
            if b >= 0xC0 {
                0x0410 + (b - 0xC0) as u32
            } else {
                W1251_HI[(b - 0x80) as usize] as u32
            }
        }
        Charset::W1250 => W1250_HI[(b - 0x80) as usize] as u32,
        Charset::Utf8 => b as u32,
    };
    char::from_u32(cp).unwrap_or('\u{FFFD}')
}

/// Decodes a document body: BOM > HTTP charset > meta charset > UTF-8 if valid > windows-1252.
pub fn decode(bytes: &[u8], content_type: &str) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return decode_with(&bytes[3..], Charset::Utf8);
    }
    let declared = charset_from_content_type(content_type).or_else(|| sniff_meta(bytes));
    match declared {
        Some(Charset::Utf8) | None => match core::str::from_utf8(bytes) {
            Ok(s) => String::from(s),
            Err(_) if declared.is_some() => String::from(String::from_utf8_lossy(bytes)),
            Err(_) => decode_with(bytes, Charset::W1252),
        },
        Some(cs) => decode_with(bytes, cs),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cyrillic_1251() {
        let s = decode(&[0xCC, 0xE0, 0xEA, 0xE5, 0xE4, 0xEE, 0xED, 0xE8, 0xBC, 0xE0], "text/html; charset=windows-1251");
        assert_eq!(s, "Македонија");
    }

    #[test]
    fn meta_sniff() {
        let html = b"<html><head><meta charset=\"windows-1250\"></head><body>\x9a</body></html>";
        assert!(decode(html, "text/html").contains('\u{161}'));
    }

    #[test]
    fn utf8_default() {
        assert_eq!(decode("Здраво".as_bytes(), ""), "Здраво");
        assert_eq!(decode(&[0x93, 0x68, 0x94], ""), "\u{201C}h\u{201D}");
    }
}
