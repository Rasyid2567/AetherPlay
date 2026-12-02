use std::io::Read;

use anyhow::{bail, Result};
use serde_json::Value;

/// Parsed YouTube Music browser cookie credentials ready for InnerTube `SAPISIDHASH` auth.
#[derive(Clone, PartialEq, Eq)]
pub struct ParsedYtmAuth {
    pub cookie: String,
    pub sapisid: String,
    pub authuser: String,
}

impl std::fmt::Debug for ParsedYtmAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParsedYtmAuth")
            .field("cookie", &"<redacted>")
            .field("sapisid", &"<redacted>")
            .field("authuser", &self.authuser)
            .finish()
    }
}

/// Computes lowercase hex SHA-1 digest per RFC 3174 (used for Google `SAPISIDHASH`).
pub fn sha1_hex(data: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in w[..16].iter_mut().enumerate() {
            let j = i * 4;
            *word = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    format!("{h0:08x}{h1:08x}{h2:08x}{h3:08x}{h4:08x}")
}

/// Computes SHA-256 digest per FIPS 180-4 (used for OAuth 2.0 PKCE `S256` challenge).
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4,
        0xab1c_5ed5, 0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe,
        0x9bdc_06a7, 0xc19b_f174, 0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f,
        0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da, 0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
        0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967, 0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc,
        0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85, 0xa2bf_e8a1, 0xa81a_664b,
        0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070, 0x19a4_c116,
        0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
        0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7,
        0xc671_78f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in w[..16].iter_mut().enumerate() {
            let j = i * 4;
            *word = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        let vals = [a, b, c, d, e, f, g, hh];
        for (hi, vi) in h.iter_mut().zip(vals) {
            *hi = hi.wrapping_add(vi);
        }
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// URL-safe unpadded Base64 encoding per RFC 4648 Section 5 (used by PKCE RFC 7636).
pub fn base64url_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((data.len() * 4 + 2) / 3);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);

        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        }
    }
    out
}

/// RFC 3986 percent-encoding keeping `A-Za-z0-9-_.~` unescaped.
pub fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

/// Decodes `application/x-www-form-urlencoded` or URI query percent escapes.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Encodes `(key, value)` pairs as `application/x-www-form-urlencoded`.
pub fn encode_form_params(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Reads `byte_len` cryptographically random bytes from `/dev/urandom` and encodes URL-safely.
pub fn random_url_token(byte_len: usize) -> String {
    let mut buf = vec![0u8; byte_len.max(16)];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .is_ok();
    if !ok {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0x5eed);
        let seed = format!("{now}:{}:{:p}", std::process::id(), &buf as *const Vec<u8>);
        let digest = sha256_bytes(seed.as_bytes());
        for (i, b) in buf.iter_mut().enumerate() {
            *b = digest[i % digest.len()];
        }
    }
    base64url_encode(&buf)
}

/// Generates a `(code_verifier, code_challenge)` pair for OAuth 2.0 PKCE `S256`.
pub fn generate_pkce_pair() -> (String, String) {
    let verifier = random_url_token(48);
    let challenge = base64url_encode(&sha256_bytes(verifier.as_bytes()));
    (verifier, challenge)
}

/// Builds Google InnerTube `Authorization: SAPISIDHASH <ts>_<sha1>` header value.
pub fn compute_sapisidhash(sapisid: &str, origin: &str, timestamp_secs: u64) -> String {
    let payload = format!("{timestamp_secs} {sapisid} {origin}");
    format!("SAPISIDHASH {timestamp_secs}_{}", sha1_hex(payload.as_bytes()))
}

/// Parses pasted YouTube Music browser cookies, raw HTTP headers, `curl` command, or `ytmusicapi` JSON.
pub fn parse_ytm_cookie_input(raw: &str) -> Result<ParsedYtmAuth> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Paste your YouTube Music Cookie header or Copy-as-cURL output first.");
    }

    let mut cookie_opt: Option<String> = None;
    let mut authuser = "0".to_string();

    if trimmed.starts_with('{') {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) {
            for (k, v) in map {
                let lk = k.to_ascii_lowercase();
                if lk == "cookie" {
                    if let Some(s) = v.as_str() {
                        cookie_opt = Some(s.to_string());
                    }
                } else if lk == "x-goog-authuser" || lk == "authuser" {
                    if let Some(s) = v.as_str() {
                        let t = s.trim();
                        if !t.is_empty() {
                            authuser = t.to_string();
                        }
                    } else if let Some(n) = v.as_u64() {
                        authuser = n.to_string();
                    }
                }
            }
        }
    } else if looks_like_curl(trimmed) {
        let joined = join_curl_continuations(trimmed);
        let tokens = tokenize_shell_args(&joined);
        let mut i = 0;
        while i < tokens.len() {
            let tok = &tokens[i];
            if tok == "-H" || tok == "--header" {
                if let Some(h) = tokens.get(i + 1) {
                    parse_header_line(h, &mut cookie_opt, &mut authuser);
                }
                i += 2;
                continue;
            }
            if let Some(h) = tok.strip_prefix("--header=") {
                parse_header_line(h, &mut cookie_opt, &mut authuser);
            } else if tok == "-b" || tok == "--cookie" {
                if let Some(c) = tokens.get(i + 1) {
                    if c.contains('=') {
                        cookie_opt = Some(c.clone());
                    }
                }
                i += 2;
                continue;
            } else if let Some(c) = tok.strip_prefix("--cookie=") {
                if c.contains('=') {
                    cookie_opt = Some(c.to_string());
                }
            }
            i += 1;
        }
    } else if trimmed.contains('\n') {
        let mut prev_header_name: Option<String> = None;
        for raw_line in trimmed.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(name) = prev_header_name.take() {
                if !line.starts_with(':') {
                    if name == "cookie" {
                        cookie_opt = Some(line.to_string());
                        continue;
                    } else if name == "x-goog-authuser" && !line.is_empty() {
                        authuser = line.to_string();
                        continue;
                    }
                }
            }
            if line.eq_ignore_ascii_case("cookie") || line.eq_ignore_ascii_case("cookie:") {
                prev_header_name = Some("cookie".to_string());
                continue;
            }
            if line.eq_ignore_ascii_case("x-goog-authuser")
                || line.eq_ignore_ascii_case("x-goog-authuser:")
            {
                prev_header_name = Some("x-goog-authuser".to_string());
                continue;
            }
            parse_header_line(line, &mut cookie_opt, &mut authuser);
        }
    } else {
        let line = if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("cookie") {
                v.trim()
            } else {
                trimmed
            }
        } else {
            trimmed
        };
        cookie_opt = Some(line.to_string());
    }

    let cookie_raw = cookie_opt.unwrap_or_else(|| trimmed.to_string());
    let cookie = clean_cookie_string(&cookie_raw);
    let sapisid = extract_sapisid(&cookie).ok_or_else(|| {
        anyhow::anyhow!(
            "No SAPISID or __Secure-3PAPISID cookie found. Sign in to music.youtube.com first, then copy the Cookie header or Copy as cURL from DevTools Network."
        )
    })?;

    Ok(ParsedYtmAuth {
        cookie,
        sapisid,
        authuser,
    })
}

fn looks_like_curl(s: &str) -> bool {
    let lower = s.trim_start().to_ascii_lowercase();
    lower.starts_with("curl ") || lower.starts_with("curl\t")
}

fn join_curl_continuations(s: &str) -> String {
    let normalized = s.replace("\r\n", "\n");
    normalized.replace("\\\n", " ")
}

fn tokenize_shell_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if c == '$' && i + 1 < chars.len() && chars[i + 1] == '\'' {
            in_token = true;
            i += 2;
            while i < chars.len() && chars[i] != '\'' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    cur.push(chars[i + 1]);
                    i += 2;
                } else {
                    cur.push(chars[i]);
                    i += 1;
                }
            }
            i += 1;
            continue;
        }
        if c == '\'' {
            in_token = true;
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                cur.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_token = true;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    cur.push(chars[i + 1]);
                    i += 2;
                } else {
                    cur.push(chars[i]);
                    i += 1;
                }
            }
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            if in_token {
                out.push(std::mem::take(&mut cur));
                in_token = false;
            }
            i += 1;
            continue;
        }
        in_token = true;
        cur.push(c);
        i += 1;
    }

    if in_token {
        out.push(cur);
    }
    out
}

fn parse_header_line(line: &str, cookie_opt: &mut Option<String>, authuser: &mut String) {
    let trimmed = line.trim();
    if trimmed.starts_with(':') {
        return;
    }
    if let Some((name, val)) = trimmed.split_once(':') {
        let key = name.trim().to_ascii_lowercase();
        let value = val.trim();
        if key == "cookie" && !value.is_empty() {
            *cookie_opt = Some(value.to_string());
        } else if key == "x-goog-authuser" && !value.is_empty() {
            *authuser = value.to_string();
        }
    }
}

fn clean_cookie_string(raw: &str) -> String {
    let mut s = raw.trim().replace(['\r', '\n'], " ");
    if let Some(rest) = s
        .strip_prefix("Cookie:")
        .or_else(|| s.strip_prefix("cookie:"))
    {
        s = rest.trim().to_string();
    }
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        s = s[1..s.len() - 1].to_string();
    }
    s.trim().to_string()
}

fn extract_sapisid(cookie: &str) -> Option<String> {
    let mut secure_3p: Option<String> = None;
    let mut plain_sapisid: Option<String> = None;
    let mut secure_1p: Option<String> = None;

    for part in cookie.split(';') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if val.is_empty() {
            continue;
        }
        match key {
            "__Secure-3PAPISID" => secure_3p = Some(val.to_string()),
            "SAPISID" => plain_sapisid = Some(val.to_string()),
            "__Secure-1PAPISID" => secure_1p = Some(val.to_string()),
            _ => {}
        }
    }

    secure_3p.or(plain_sapisid).or(secure_1p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_rfc3174_vectors() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            sha1_hex(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            sha1_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn sha256_and_pkce_vectors() {
        let abc = sha256_bytes(b"abc");
        let hex: String = abc.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        // RFC 7636 Appendix B test vector
        let verifier = b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = base64url_encode(&sha256_bytes(verifier));
        assert_eq!(challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");

        let (v, c) = generate_pkce_pair();
        assert!(v.len() >= 43 && v.len() <= 128);
        assert!(!c.contains('=') && !c.contains('+') && !c.contains('/'));
    }

    #[test]
    fn sapisidhash_format_matches_spec() {
        let got = compute_sapisidhash("my_sapisid", "https://music.youtube.com", 1_700_000_000);
        let expected_digest = sha1_hex(b"1700000000 my_sapisid https://music.youtube.com");
        assert_eq!(got, format!("SAPISIDHASH 1700000000_{expected_digest}"));
    }

    #[test]
    fn parses_raw_cookie_headers_curl_and_json() {
        let raw = parse_ytm_cookie_input("Cookie: HSID=aaa; SAPISID=sapi_1; __Secure-3PAPISID=sapi_3p")
            .unwrap();
        assert_eq!(raw.sapisid, "sapi_3p");
        assert_eq!(raw.authuser, "0");

        let headers = parse_ytm_cookie_input(
            "Accept: */*\nX-Goog-AuthUser: 2\nCookie: SID=xyz; SAPISID=sapi_hdr\n",
        )
        .unwrap();
        assert_eq!(headers.sapisid, "sapi_hdr");
        assert_eq!(headers.authuser, "2");

        let curl = parse_ytm_cookie_input(
            "curl 'https://music.youtube.com/youtubei/v1/browse' \\\n  -H 'x-goog-authuser: 1' \\\n  -b 'SAPISID=sapi_curl; PREF=f6=400'",
        )
        .unwrap();
        assert_eq!(curl.sapisid, "sapi_curl");
        assert_eq!(curl.authuser, "1");

        let json_in = parse_ytm_cookie_input(
            r#"{"Cookie": "__Secure-3PAPISID=sapi_json; SID=1", "X-Goog-AuthUser": "3"}"#,
        )
        .unwrap();
        assert_eq!(json_in.sapisid, "sapi_json");
        assert_eq!(json_in.authuser, "3");

        assert!(parse_ytm_cookie_input("HSID=only_other_cookie").is_err());
    }
}
