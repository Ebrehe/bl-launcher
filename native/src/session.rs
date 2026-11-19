//! Battlelog session without a browser: the cookies come from the sign-in window (login.rs)
//! once, are stored encrypted with Windows DPAPI (only this Windows user can read them), and
//! every request is plain HTTP. Login state, the active soldier and the `post-check-sum`
//! that POSTs need are read from the HTML of `/bf3/` (the ajax JSON doesn't carry them).

use std::path::PathBuf;
use std::time::Duration;

pub const BASE: &str = "https://battlelog.battlefield.com";
/// Battlelog sits behind Akamai's bot protection; a normal browser user agent is accepted.
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36 Edg/142.0.0.0";

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("com.bl.launcher.native")
}

fn cookie_file() -> PathBuf {
    data_dir().join("session.bin")
}

pub fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .user_agent(UA)
        .timeout(Duration::from_secs(20))
        .build()
        .expect("http client")
}

/* ---------- DPAPI ---------- */

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = if protect {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut out,
            )
        };
        if ok == 0 {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(v)
    }
}

pub fn save_cookies(header: &str) -> Result<(), String> {
    let enc = dpapi(header.as_bytes(), true).ok_or("Couldn't encrypt the session")?;
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    std::fs::write(cookie_file(), enc).map_err(|e| e.to_string())
}

pub fn load_cookies() -> Option<String> {
    let enc = std::fs::read(cookie_file()).ok()?;
    String::from_utf8(dpapi(&enc, false)?).ok()
}

pub fn forget() {
    let _ = std::fs::remove_file(cookie_file());
}

/* ---------- session ---------- */

#[derive(Clone, Debug)]
pub struct Session {
    pub cookie: String,
    pub checksum: String,
    pub persona_id: String,
    pub persona_name: String,
    pub username: String,
    /// The account's gravatar (profile picture), when it has one
    pub gravatar: String,
}

/// The JSON object that starts right after `key` in `text` (brace matching, strings aware).
fn json_object_after(text: &str, key: &str) -> Option<serde_json::Value> {
    let start = text.find(key)? + key.len();
    let rest = &text[start..];
    let open = rest.find('{')?;
    if rest[..open].trim().trim_start_matches(':').trim() != "" {
        return None;
    }
    let bytes = rest.as_bytes();
    let (mut depth, mut in_str, mut esc) = (0i32, false, false);
    for (i, &b) in bytes.iter().enumerate().skip(open) {
        if in_str {
            match (esc, b) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&rest[open..=i]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

fn string_after(text: &str, key: &str) -> Option<String> {
    let i = text.find(key)? + key.len();
    let rest = text[i..].trim_start().trim_start_matches(':').trim_start();
    let rest = rest.strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

/// Checks the cookies against Battlelog. Err when they no longer give a signed-in session.
pub fn check(http: &reqwest::blocking::Client, cookie: &str) -> Result<Session, String> {
    let html = http
        .get(format!("{BASE}/bf3/"))
        .header("Cookie", cookie)
        .send()
        .and_then(|r| r.text())
        .map_err(|e| format!("Couldn't reach Battlelog: {e}"))?;
    if !html.contains("\"isLoggedIn\":true") && !html.contains("\"isLoggedIn\": true") {
        return Err("Not signed in".into());
    }
    let checksum = string_after(&html, "\"postChecksum\"")
        .filter(|c| c.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or("No post-check-sum on the page")?;
    let persona = json_object_after(&html, "\"activePersona\"")
        .ok_or("This account has no Battlefield 3 soldier")?;
    let s = |v: &serde_json::Value| {
        v.as_str()
            .map(String::from)
            .or_else(|| v.as_u64().map(|n| n.to_string()))
            .unwrap_or_default()
    };
    Ok(Session {
        cookie: cookie.to_string(),
        checksum,
        persona_id: s(&persona["personaId"]),
        persona_name: s(&persona["personaName"]),
        username: string_after(&html, "\"username\"").unwrap_or_default(),
        gravatar: json_object_after(&html, "\"session\"").and_then(|v| v["user"]["gravatarMd5"].as_str().map(String::from)).or_else(|| string_after(&html, "\"gravatarMd5\"")).filter(|g| g.len() == 32 && g.chars().all(|c| c.is_ascii_hexdigit())).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_parsing() {
        let html = r#"S.globalContext = {"session": {"isLoggedIn":true, "postChecksum": "a1b2c3d4e5", "user": {"username":"PLAYER"}}, "staticContext": {"activePersona": {"personaId": "1000000000001", "personaName": "player", "x": "a{b}\"c"}}};"#;
        assert_eq!(
            string_after(html, "\"postChecksum\"").as_deref(),
            Some("a1b2c3d4e5")
        );
        assert_eq!(
            string_after(html, "\"username\"").as_deref(),
            Some("PLAYER")
        );
        let p = json_object_after(html, "\"activePersona\"").unwrap();
        assert_eq!(p["personaName"], "player");
        assert_eq!(p["x"], "a{b}\"c");
    }

    #[test]
    fn dpapi_round_trip() {
        let enc = dpapi(b"beaker.session.id=abc; ssoremember=1", true).unwrap();
        assert_ne!(enc, b"beaker.session.id=abc; ssoremember=1");
        assert_eq!(
            dpapi(&enc, false).unwrap(),
            b"beaker.session.id=abc; ssoremember=1"
        );
    }
}
