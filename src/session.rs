//! Browser sign-in that survives a reboot (same scheme as kaseru/camrelay's auth.rs).
//!
//! Session cookie `uid.issued.sig`: HMAC-SHA256 (mbedtls) over the user id (users.rs) and the
//! issue time, keyed with a random secret kept in NVS plus that user's password hash. So a reboot
//! or OTA keeps everybody signed in, while a new password signs that user's browsers out and a
//! deleted user's tokens stop working. The role is looked up in the user table on every request,
//! so a role change applies at once. Lives SESSION_SECS; the
//! page renews it at most daily on load (/api/session), so a browser in use stays signed in.
//!
//! "Remember sign-in": the browser also keeps a remember token `r.rand.issued.sig` in localStorage
//! `r.uid.rand.issued.sig` (never the password), valid REMEMBER_SECS. When the cookie is gone or expired the page trades
//! it on POST /api/login/remember for a new cookie and a new token (the old one is signed out).
//! Signing out a browser signs out its cookie and the remember token issued with it.
//!
//! Signed-out tokens are kept in RAM only (a reboot forgets them; the browser that signed out
//! deleted them anyway). Before SNTP has set the clock (just booted, or a LAN without internet)
//! token ages can't be checked: then only the signature is, and the remember token is not swapped.

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use esp_idf_svc::sys::*;

use crate::config;
use crate::users;

/// Cookie lifetime after it was issued (Max-Age too).
pub const SESSION_SECS: u64 = 7 * 24 * 3600;
const RENEW_AFTER: u64 = 24 * 3600;
/// Remember-token lifetime; the page swaps it for a new one at most daily while in use.
const REMEMBER_SECS: u64 = 365 * 24 * 3600;
/// Unix time below this = SNTP has not set the clock yet (2023-11).
const CLOCK_OK: u64 = 1_700_000_000;
const NVS_KEY: &str = "sess_key";
const MAX_REVOKED: usize = 64;
const MAX_LINKS: usize = 16;

struct State {
    secret: Option<[u8; 32]>,
    /// Signed-out tokens and when they would expire anyway (unix).
    revoked: Vec<(String, u64)>,
    /// Cookie -> the remember token issued with it.
    links: Vec<(String, String)>,
}

static ST: Mutex<State> = Mutex::new(State { secret: None, revoked: Vec::new(), links: Vec::new() });

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn random_hex(words: usize) -> String {
    (0..words).map(|_| format!("{:08x}", unsafe { esp_random() })).collect()
}

/// Constant-time comparison.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The device's signing secret: made once (true RNG, Wi-Fi is on) and kept in NVS.
fn secret(st: &mut State) -> [u8; 32] {
    if let Some(s) = st.secret {
        return s;
    }
    let parse = |h: &str| -> Option<[u8; 32]> {
        let mut s = [0u8; 32];
        for (i, b) in s.iter_mut().enumerate() {
            *b = u8::from_str_radix(h.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some(s)
    };
    let s = config::load_str(NVS_KEY).and_then(|h| parse(&h)).unwrap_or_else(|| {
        let h = random_hex(8);
        if !config::save_str(NVS_KEY, &h) {
            log::warn!("phiên đăng nhập: không lưu được khoá, khởi động lại sẽ phải đăng nhập lại");
        }
        parse(&h).unwrap_or_default()
    });
    st.secret = Some(s);
    s
}

fn sign(st: &mut State, uid: &str, body: &str) -> String {
    let Some(u) = users::by_id(uid) else {
        return random_hex(4); // deleted user: never valid
    };
    let mut key = secret(st).to_vec();
    key.extend_from_slice(u.token_key().as_bytes());
    let mut out = [0u8; 32];
    let rc = unsafe {
        mbedtls_md_hmac(
            mbedtls_md_info_from_type(mbedtls_md_type_t_MBEDTLS_MD_SHA256),
            key.as_ptr(),
            key.len(),
            body.as_ptr(),
            body.len(),
            out.as_mut_ptr(),
        )
    };
    if rc != 0 {
        // Never valid: a zero-filled signature would match any forged token.
        return random_hex(4);
    }
    hex(&out[..16])
}

fn signed(st: &mut State, uid: &str, body: String) -> String {
    let sig = sign(st, uid, &body);
    format!("{body}.{sig}")
}

/// User id and issue time of a valid, not signed-out token, or None.
fn check(st: &mut State, token: &str, remember: bool) -> Option<(String, u64)> {
    let (body, sig) = token.rsplit_once('.')?;
    let rest = if remember { body.strip_prefix("r.")? } else { body };
    let (uid, rest) = rest.split_once('.')?;
    if uid.len() != 8 || !same(sig, &sign(st, uid, body)) {
        return None;
    }
    let issued = if remember {
        let (rand, iss) = rest.split_once('.')?;
        if rand.len() != 8 {
            return None;
        }
        iss
    } else {
        rest
    };
    let issued = u64::from_str_radix(issued, 16).ok()?;
    let max_age = if remember { REMEMBER_SECS } else { SESSION_SECS };
    let t = now();
    if t >= CLOCK_OK && (issued < CLOCK_OK || t.saturating_sub(issued) > max_age || issued > t + 300) {
        return None;
    }
    if st.revoked.iter().any(|(r, _)| r == token) {
        return None;
    }
    Some((uid.to_string(), issued))
}

fn issued_of(token: &str) -> u64 {
    let mut it = token.rsplit('.');
    it.next();
    it.next().and_then(|s| u64::from_str_radix(s, 16).ok()).unwrap_or(0)
}

fn revoke(st: &mut State, token: &str, max_age: u64) {
    let t = now();
    if t >= CLOCK_OK {
        st.revoked.retain(|(_, exp)| *exp > t);
    }
    if st.revoked.len() >= MAX_REVOKED {
        st.revoked.remove(0);
    }
    st.revoked.push((token.to_string(), issued_of(token) + max_age));
}

fn unlink(st: &mut State, cookie: &str) -> Option<String> {
    let i = st.links.iter().position(|(c, _)| c == cookie)?;
    Some(st.links.remove(i).1)
}

fn link(st: &mut State, cookie: &str, remember: &str) {
    if let Some(old) = unlink(st, cookie).filter(|o| o != remember) {
        revoke(st, &old, REMEMBER_SECS);
    }
    if st.links.len() >= MAX_LINKS {
        st.links.remove(0);
    }
    st.links.push((cookie.to_string(), remember.to_string()));
}

fn lock() -> std::sync::MutexGuard<'static, State> {
    ST.lock().unwrap_or_else(|e| e.into_inner())
}

fn create_cookie(st: &mut State, uid: &str) -> String {
    signed(st, uid, format!("{uid}.{:x}", now()))
}

fn create_remember(st: &mut State, uid: &str) -> String {
    signed(st, uid, format!("r.{uid}.{}.{:x}", random_hex(1), now()))
}

/// `Set-Cookie` value for a session cookie.
pub fn set_cookie(token: &str) -> String {
    format!("sid={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={SESSION_SECS}")
}

/// The `sid` cookie of a request header line, if it looks like one of ours.
pub fn from_header(cookie: &str) -> Option<String> {
    cookie
        .split(';')
        .filter_map(|kv| kv.trim().strip_prefix("sid="))
        .find(|t| (1..=80).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_hexdigit() || b == b'.'))
        .map(str::to_string)
}

/// A browser just signed in with the password: its cookie, and a remember token if asked.
pub fn sign_in(uid: &str, remember: bool) -> (String, Option<String>) {
    let mut st = lock();
    let cookie = create_cookie(&mut st, uid);
    let r = remember.then(|| {
        let r = create_remember(&mut st, uid);
        link(&mut st, &cookie, &r);
        r
    });
    (cookie, r)
}

/// The user of a valid session cookie.
pub fn cookie_user(token: &str) -> Option<users::User> {
    let (uid, _) = check(&mut lock(), token, false)?;
    users::by_id(&uid)
}

/// Sliding expiry: a valid cookie older than a day gets a new one (the old one is signed out
/// and its remember token moves over).
pub fn renew(token: &str) -> Option<String> {
    let mut st = lock();
    let (uid, issued) = check(&mut st, token, false)?;
    let t = now();
    if t < CLOCK_OK || t.saturating_sub(issued) <= RENEW_AFTER {
        return None;
    }
    let new = create_cookie(&mut st, &uid);
    revoke(&mut st, token, SESSION_SECS);
    if let Some(r) = unlink(&mut st, token) {
        st.links.push((new.clone(), r));
    }
    Some(new)
}

/// Sign in with a remember token: its user, a new cookie and remember token (the old token
/// signed out). None when the token is expired, signed out, forged, its user deleted or not
/// allowed here.
/// `allow`: whether this user may sign in from where the request came (remote switch).
pub fn use_remember(token: &str, old_cookie: Option<&str>, allow: impl Fn(&users::User) -> bool) -> Option<(users::User, String, String)> {
    let mut st = lock();
    let (uid, _) = check(&mut st, token, true)?;
    let user = users::by_id(&uid).filter(|u| allow(u))?;
    // The page's daily swap: requests already on their way still carry the old cookie, so it is
    // not signed out (it ages out); only the token stops belonging to it.
    if let Some(c) = old_cookie {
        unlink(&mut st, c);
    }
    let cookie = create_cookie(&mut st, &uid);
    // Unset clock: a new token would carry a 1970 issue time and die once SNTP sets the clock.
    let r = if now() >= CLOCK_OK {
        revoke(&mut st, token, REMEMBER_SECS);
        create_remember(&mut st, &uid)
    } else {
        token.to_string()
    };
    link(&mut st, &cookie, &r);
    Some((user, cookie, r))
}

/// Sign out a browser: its cookie and the remember token issued with it.
pub fn sign_out(cookie: &str) {
    let mut st = lock();
    if check(&mut st, cookie, false).is_none() {
        return;
    }
    revoke(&mut st, cookie, SESSION_SECS);
    if let Some(r) = unlink(&mut st, cookie) {
        revoke(&mut st, &r, REMEMBER_SECS);
    }
}
