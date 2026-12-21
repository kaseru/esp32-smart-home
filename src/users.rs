//! Web accounts: a small table of users kept in NVS ("app"/"users"), each with a role.
//!
//! - admin: everything, on the LAN and through the Cloudflare Tunnel.
//! - user: sees and presses the widgets, nothing else (web.rs user_allowed).
//!
//! Each user also has a "remote" switch (on by default): off = signs in on the LAN only, never
//! through the tunnel (web.rs who / check_login).
//!
//! Passwords are never stored: only a salted, stretched hash (PBKDF2-HMAC-SHA256, one block,
//! ITER rounds; ~50 ms on the S3, which also slows guessing down). An empty table = no sign-in on
//! the LAN (the page warns) and no remote access at all. The table never loses its last admin.
//!
//! Older firmware had one admin account in the config (admin_user / admin_pass in plain text):
//! the first boot moves it here and blanks the password in the config.

use std::sync::Mutex;

use esp_idf_svc::sys::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config;

const NVS_KEY: &str = "users";
pub const MAX_USERS: usize = 10;
/// Bytes; also what the widget history keeps of a name (history.rs).
pub const NAME_MAX: usize = 24;
const PASS_MIN: usize = 6;
const PASS_MAX: usize = 64;
const ITER: u32 = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    User,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::User => "user",
        }
    }
    fn parse(s: &str) -> Option<Role> {
        match s {
            "admin" => Some(Role::Admin),
            "user" => Some(Role::User),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct User {
    /// 8 hex digits, never reused; session tokens carry it (session.rs).
    pub id: String,
    pub name: String,
    pub role: Role,
    /// May sign in through the Cloudflare Tunnel (missing in older tables = yes).
    #[serde(default = "yes")]
    pub remote: bool,
    salt: String,
    hash: String,
}

fn yes() -> bool {
    true
}

impl User {
    /// What signs this user's session tokens: changes with the password, so a new password signs
    /// every browser of the user out.
    pub fn token_key(&self) -> &str {
        &self.hash
    }
}

static USERS: Mutex<Vec<User>> = Mutex::new(Vec::new());

fn lock() -> std::sync::MutexGuard<'static, Vec<User>> {
    USERS.lock().unwrap_or_else(|e| e.into_inner())
}

fn random_hex(words: usize) -> String {
    (0..words).map(|_| format!("{:08x}", unsafe { esp_random() })).collect()
}

fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let rc = unsafe {
        mbedtls_md_hmac(
            mbedtls_md_info_from_type(mbedtls_md_type_t_MBEDTLS_MD_SHA256),
            key.as_ptr(),
            key.len(),
            msg.as_ptr(),
            msg.len(),
            out.as_mut_ptr(),
        )
    };
    if rc != 0 {
        // never matches anything stored
        for b in out.iter_mut() {
            *b = unsafe { esp_random() } as u8;
        }
    }
    out
}

/// PBKDF2-HMAC-SHA256, first (only) block, as hex.
fn derive(pass: &str, salt: &str) -> String {
    let mut msg = salt.as_bytes().to_vec();
    msg.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac(pass.as_bytes(), &msg);
    let mut acc = u;
    for _ in 1..ITER {
        u = hmac(pass.as_bytes(), &u);
        acc.iter_mut().zip(u.iter()).for_each(|(a, b)| *a ^= b);
    }
    acc.iter().map(|b| format!("{b:02x}")).collect()
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn new_user(name: &str, role: Role, pass: &str, list: &[User]) -> User {
    let id = loop {
        let id = random_hex(1);
        if !list.iter().any(|u| u.id == id) {
            break id;
        }
    };
    let salt = random_hex(4);
    let hash = derive(pass, &salt);
    User { id, name: name.to_string(), role, remote: true, salt, hash }
}

fn save(list: &[User]) -> bool {
    config::save_str(NVS_KEY, &serde_json::to_string(list).unwrap_or_default())
}

/// At boot, after config::load (main task: writes NVS when moving the old admin account).
pub fn load() {
    let saved = config::load_str(NVS_KEY).and_then(|s| serde_json::from_str::<Vec<User>>(&s).ok());
    let list = match saved {
        Some(l) => l,
        None => {
            let c = config::get();
            if c.admin_pass.is_empty() {
                Vec::new()
            } else {
                let name = if c.admin_user.trim().is_empty() { "admin" } else { c.admin_user.trim() };
                let u = new_user(&clip(name), Role::Admin, &c.admin_pass, &[]);
                let l = vec![u];
                if save(&l) {
                    config::update(|c| c.admin_pass.clear());
                    config::save();
                    log::warn!("tài khoản: đã chuyển tài khoản quản trị cũ vào bảng người dùng");
                }
                l
            }
        }
    };
    log::info!("tài khoản: {} người dùng", list.len());
    *lock() = list;
}

fn clip(s: &str) -> String {
    let mut end = s.len().min(NAME_MAX);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// No account yet: the LAN page is open, remote access is off.
pub fn is_empty() -> bool {
    lock().is_empty()
}

pub fn by_id(id: &str) -> Option<User> {
    lock().iter().find(|u| u.id == id).cloned()
}

/// The user with this name (case-insensitive), password not checked.
pub fn by_name(name: &str) -> Option<User> {
    lock().iter().find(|u| u.name.eq_ignore_ascii_case(name.trim())).cloned()
}

/// The user with this name and password (name: case-insensitive).
pub fn check(name: &str, pass: &str) -> Option<User> {
    let u = lock().iter().find(|u| u.name.eq_ignore_ascii_case(name.trim())).cloned();
    match u {
        Some(u) => same(&derive(pass, &u.salt), &u.hash).then_some(u),
        None => {
            derive(pass, "0000000000000000"); // same time as a known name
            None
        }
    }
}

/// For the admin page: [{"id", "name", "role", "me"}].
pub fn list_json(me: &str) -> Value {
    Value::Array(lock().iter().map(|u| json!({ "id": u.id, "name": u.name, "role": u.role.name(), "remote": u.remote, "me": u.id == me })).collect())
}

fn check_name(name: &str, list: &[User], skip: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Nhập tên đăng nhập".into());
    }
    if name.len() > NAME_MAX {
        return Err(format!("Tên đăng nhập tối đa {NAME_MAX} ký tự"));
    }
    if name.chars().any(|c| c.is_control() || c == ':') {
        return Err("Tên đăng nhập có ký tự không dùng được".into());
    }
    if list.iter().any(|u| u.id != skip && u.name.eq_ignore_ascii_case(name)) {
        return Err(format!("Đã có người dùng tên {name}"));
    }
    Ok(name.to_string())
}

fn check_pass(p: &str) -> Result<(), String> {
    let n = p.chars().count();
    if n < PASS_MIN {
        return Err(format!("Mật khẩu tối thiểu {PASS_MIN} ký tự"));
    }
    if p.len() > PASS_MAX {
        return Err(format!("Mật khẩu tối đa {PASS_MAX} ký tự"));
    }
    Ok(())
}

/// Admin page: {"op": "add", "name", "role", "pass", "remote"?} | {"op": "edit", "id", "name"?,
/// "role"?, "pass"? ("" = keep), "remote"?} | {"op": "del", "id"}. Writes NVS: call from the web server task.
pub fn apply(j: &Value) -> Result<(), String> {
    let s = |k: &str| j.get(k).and_then(|v| v.as_str());
    let role = match s("role") {
        Some(r) => Some(Role::parse(r).ok_or("Vai trò không hợp lệ")?),
        None => None,
    };
    let mut list = lock().clone();
    match s("op").unwrap_or("") {
        "add" => {
            if list.len() >= MAX_USERS {
                return Err(format!("Tối đa {MAX_USERS} người dùng"));
            }
            let name = check_name(s("name").unwrap_or(""), &list, "")?;
            let pass = s("pass").unwrap_or("");
            check_pass(pass)?;
            let mut u = new_user(&name, role.unwrap_or(Role::User), pass, &list);
            if let Some(r) = j.get("remote").and_then(|v| v.as_bool()) {
                u.remote = r;
            }
            list.push(u);
        }
        "edit" => {
            let id = s("id").unwrap_or("");
            let i = list.iter().position(|u| u.id == id).ok_or("Không có người dùng này")?;
            if let Some(n) = s("name") {
                list[i].name = check_name(n, &list, id)?;
            }
            if let Some(r) = role {
                list[i].role = r;
            }
            if let Some(r) = j.get("remote").and_then(|v| v.as_bool()) {
                list[i].remote = r;
            }
            if let Some(p) = s("pass").filter(|p| !p.is_empty()) {
                check_pass(p)?;
                list[i].salt = random_hex(4);
                list[i].hash = derive(p, &list[i].salt);
            }
        }
        "del" => {
            let id = s("id").unwrap_or("");
            let i = list.iter().position(|u| u.id == id).ok_or("Không có người dùng này")?;
            list.remove(i);
        }
        _ => return Err("Thao tác không hợp lệ".into()),
    }
    // also: the first user is an admin, and the last admin can't be deleted (an empty table
    // would open the LAN page to everybody again)
    if !list.iter().any(|u| u.role == Role::Admin) {
        return Err("Phải còn ít nhất một người dùng quản trị".into());
    }
    if !save(&list) {
        return Err("Lỗi lưu NVS".into());
    }
    *lock() = list;
    crate::tunnel::account_changed();
    Ok(())
}
