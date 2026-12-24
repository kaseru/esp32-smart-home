//! 7" screen (1024x600 and wider): a grid of tiles like the Windows Start screen, 8 columns x 5
//! rows of 128x120 cells. The user picks a layout template (F, G) on the web page, may merge
//! neighbouring slots into a bigger one, and puts a tile in each slot: camera (5x3 = 640x360, the
//! sub-stream at its own size), widget tiles (switch, shutter, button group, sensor, contact, indoor), outdoor weather, clock with the lunar date,
//! system, automations, extra camera. Tiles point at widgets by their fixed id, like the rules.
//!
//! Stored as one JSON string in NVS ("app"/"grid"), applied live. The tiles of the templates not in
//! use are kept too ("grid_F", "grid_G"), so going back to a template brings its tiles back. Layouts of
//! the old templates A and E are turned into G and F when read (`upgrade`). Nothing saved yet = template G
//! filled with the widgets there are. The code does not depend on the chip: the S3 build draws it
//! off-screen for the preview on the web page (board "p4_7").

use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::font::{Font, FontOf, FONT_16, FONT_22, FONT_30, FONT_48, FONT_72};
use crate::gfx::*;
use crate::widgets::{self, Act, Kind, Widget};
use crate::theme::{self, Skin, Theme};
use crate::{air, cam, cambar, config, detail, icons, lcd, lunar, market, net, quotes, rules, sysmon, weather};

/// The tiles in a style.
#[path = "cards.rs"]
pub(crate) mod cards;

/// Screen size the grid is made for.
pub const SW: i32 = 1024;
pub const SH: i32 = 600;
/// One cell.
const CW: i32 = 128;
const CH: i32 = 120;
/// Inset of a tile inside its cells (half the gap between two tiles).
const GAP: i32 = 4;
const R: i32 = 14;
const NVS_KEY: &str = "grid";
/// Tiles of each template when it was last used, in the order of `TPLS`.
const KEPT_KEYS: [&str; 2] = ["grid_F", "grid_G"];
/// The same of the old templates: only read, for a template with nothing kept of its own.
const OLD_KEYS: [(&str, &str); 2] = [("E", "grid_E"), ("A", "grid_A")];
/// Buttons inside a tile, a little lighter than the tile.
pub const PANEL2: u16 = rgb(48, 56, 70);
/// Open door / motion: darker amber so white text stays readable.
const ALERT: u16 = rgb(196, 112, 0);
/// A tapped tile stays highlighted this long, or until its device reports back.
const PRESS_MS: u128 = 1500;

// ---------------------------------------------------------------- templates

/// A slot of a template, in cells: column, row, width, height.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    c: u8,
    r: u8,
    w: u8,
    h: u8,
}

const fn s(c: u8, r: u8, w: u8, h: u8) -> Slot {
    Slot { c, r, w, h }
}

/// F: big camera (6x4 = 768x480), four 2x1 tiles on the right, a row of 8 square buttons.
const TPL_F: [Slot; 13] = [
    s(0, 0, 6, 4),
    s(6, 0, 2, 1),
    s(6, 1, 2, 1),
    s(6, 2, 2, 1),
    s(6, 3, 2, 1),
    s(0, 4, 1, 1),
    s(1, 4, 1, 1),
    s(2, 4, 1, 1),
    s(3, 4, 1, 1),
    s(4, 4, 1, 1),
    s(5, 4, 1, 1),
    s(6, 4, 1, 1),
    s(7, 4, 1, 1),
];
/// G: small camera (5x3 = 640x360), single cells everywhere else: 3 columns on its right, 2 rows below.
const TPL_G: [Slot; 26] = {
    let mut t = [s(0, 0, 5, 3); 26];
    let mut i = 0;
    while i < 9 {
        t[1 + i] = s(5 + i as u8 % 3, i as u8 / 3, 1, 1);
        i += 1;
    }
    i = 0;
    while i < 16 {
        t[10 + i] = s(i as u8 % 8, 3 + i as u8 / 8, 1, 1);
        i += 1;
    }
    t
};

pub const TPLS: [&str; 2] = ["F", "G"];

fn slots(tpl: &str) -> &'static [Slot] {
    match tpl {
        "G" => &TPL_G,
        _ => &TPL_F,
    }
}

/// Templates there were up to v0.8.3. A: small camera, 3x1 and 3x2 on the right, 8 tall buttons.
const OLD_A: [Slot; 11] =
    [s(0, 0, 5, 3), s(5, 0, 3, 1), s(5, 1, 3, 2), s(0, 3, 1, 2), s(1, 3, 1, 2), s(2, 3, 1, 2), s(3, 3, 1, 2), s(4, 3, 1, 2), s(5, 3, 1, 2), s(6, 3, 1, 2), s(7, 3, 1, 2)];
/// E: big camera, two 2x2 on the right, 8 square buttons.
const OLD_E: [Slot; 11] = [s(0, 0, 6, 4), s(6, 0, 2, 2), s(6, 2, 2, 2), s(0, 4, 1, 1), s(1, 4, 1, 1), s(2, 4, 1, 1), s(3, 4, 1, 1), s(4, 4, 1, 1), s(5, 4, 1, 1), s(6, 4, 1, 1), s(7, 4, 1, 1)];

/// A layout stored with an old template looks the same in G or F with merged slots.
fn upgrade(l: &mut Layout) -> Result<(), String> {
    let (old, tpl): (&[Slot], _) = match l.tpl.as_str() {
        "A" => (&OLD_A, "G"),
        "E" => (&OLD_E, "F"),
        _ => return Ok(()),
    };
    let mut from = std::mem::take(&mut l.tiles);
    from.resize(old.len(), Tile::default());
    let placed = place(old, &from)?;
    let base = slots(tpl);
    l.tiles = vec![Tile::default(); base.len()];
    for ((mut t, o), p) in from.into_iter().zip(old).zip(placed) {
        // every old slot starts where a new one does
        let Some(i) = base.iter().position(|b| (b.c, b.r) == (o.c, o.r)) else { continue };
        t.s = p.map(|p| [p.w, p.h]).filter(|s| *s != [base[i].w, base[i].h]);
        l.tiles[i] = t;
    }
    l.tpl = tpl.into();
    Ok(())
}

/// Where the tiles go. A tile with a size of its own (`Tile::s`) takes the slots under it: they must
/// fill it exactly and get None. Err = a size that does not work out.
fn place(base: &[Slot], tiles: &[Tile]) -> Result<Vec<Option<Slot>>, String> {
    let mut out: Vec<Option<Slot>> = base.iter().copied().map(Some).collect();
    for (i, t) in tiles.iter().enumerate().take(base.len()) {
        let (Some([w, h]), Some(b)) = (t.s, out[i]) else { continue };
        let bad = || format!("Ô {}: không gộp được các ô này", i + 1);
        if w == 0 || h == 0 || w > 8 || h > 5 {
            return Err(bad());
        }
        let m = Slot { w, h, ..b };
        let mut area = 0;
        for (j, o) in base.iter().enumerate() {
            if !m.overlaps(o) {
                continue;
            }
            // the camera slot stays as it is
            if !m.contains(o) || o.is_cam() || out[j].is_none() {
                return Err(bad());
            }
            area += o.w * o.h;
        }
        if area != w * h {
            return Err(bad());
        }
        for (j, o) in base.iter().enumerate() {
            if m.contains(o) {
                out[j] = None;
            }
        }
        out[i] = Some(m);
    }
    Ok(out)
}

impl Slot {
    fn overlaps(&self, o: &Slot) -> bool {
        self.c < o.c + o.w && o.c < self.c + self.w && self.r < o.r + o.h && o.r < self.r + self.h
    }

    fn contains(&self, o: &Slot) -> bool {
        o.c >= self.c && o.r >= self.r && o.c + o.w <= self.c + self.w && o.r + o.h <= self.r + self.h
    }

    /// Big enough for the camera.
    fn is_cam(&self) -> bool {
        self.w >= 5 && self.h >= 3
    }

    /// Pixel rectangle of the slot's cells (x, y, w, h).
    fn cells(&self) -> (i32, i32, i32, i32) {
        (self.c as i32 * CW, self.r as i32 * CH, self.w as i32 * CW, self.h as i32 * CH)
    }

    /// The tile drawn in it, inset by half a gap.
    fn rect(&self) -> (i32, i32, i32, i32) {
        let (x, y, w, h) = self.cells();
        (x + GAP, y + GAP, w - 2 * GAP, h - 2 * GAP)
    }
}

// ---------------------------------------------------------------- tile kinds

struct KindInfo {
    t: &'static str,
    name: &'static str,
    /// Smallest slot (columns, rows).
    min: (u8, u8),
    /// Widget kind picked for it ("" = no widget).
    pick: &'static str,
    /// How many widgets (min, max).
    n: (usize, usize),
}

const fn k(t: &'static str, name: &'static str, min: (u8, u8), pick: &'static str, n: (usize, usize)) -> KindInfo {
    KindInfo { t, name, min, pick, n }
}

const KINDS: [KindInfo; 15] = [
    k("cam", "Camera", (5, 3), "", (0, 0)),
    k("sw", "Công tắc", (1, 1), "switch", (1, 1)),
    k("sh", "Rèm / cửa cuốn", (2, 1), "shutter", (1, 1)),
    k("grp", "Nhóm nút", (2, 2), "switch", (2, 6)),
    k("sen", "Cảm biến", (1, 1), "sensor", (1, 1)),
    k("dev", "Cảm biến tổng", (1, 1), "sensor", (2, 4)),
    k("con", "Cửa / chuyển động", (1, 1), "contact", (1, 1)),
    k("in", "Trong nhà", (2, 1), "sensor", (1, 4)),
    k("wx", "Thời tiết ngoài trời", (2, 1), "", (0, 0)),
    k("clk", "Giờ và lịch", (2, 1), "", (0, 0)),
    k("fx", "Tỷ giá, vàng, tiền ảo", (1, 1), "", (0, 0)),
    k("stk", "Chứng khoán", (1, 1), "", (0, 0)),
    k("sys", "Hệ thống", (2, 1), "", (0, 0)),
    k("rule", "Tự động", (2, 2), "", (0, 0)),
    k("cam2", "Camera phụ", (2, 2), "", (0, 0)),
];

fn kind_info(t: &str) -> Option<&'static KindInfo> {
    KINDS.iter().find(|k| k.t == t)
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Switch => "switch",
        Kind::Shutter => "shutter",
        Kind::Sensor => "sensor",
        Kind::Contact => "contact",
    }
}

// ---------------------------------------------------------------- layout

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tile {
    /// Kind (`KINDS`), "" = empty slot.
    #[serde(default)]
    pub t: String,
    /// Widget ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub w: Vec<String>,
    /// Extra camera: NVR channel (1-based).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ch: u8,
    /// Exchange rates, stock prices: the codes, in the order shown (market.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub c: Vec<String>,
    /// Exchange rates: the buying price is that of a transfer, not of cash.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tr: bool,
    /// Slots merged into this one: size in cells of the merged tile, whose top-left slot this is.
    /// The tiles of the slots it covers are kept, they come back when it is split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s: Option<[u8; 2]>,
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// The style picked for the whole screen (theme.rs).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Look {
    /// Style id ("A2").
    #[serde(default)]
    pub s: String,
    /// Light ground.
    #[serde(default)]
    pub light: bool,
    /// Tone id, "" = the style's own colours.
    #[serde(default)]
    pub tone: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub tpl: String,
    /// One per slot of the template.
    #[serde(default)]
    pub tiles: Vec<Tile>,
    /// Home coordinates for the weather (sent to Open-Meteo).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lat: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lon: Option<f64>,
    /// None = the look without a style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
}

impl Layout {
    /// Slot of every tile, None = covered by a merged one.
    fn slots(&self) -> Vec<Option<Slot>> {
        let base = slots(&self.tpl);
        place(base, &self.tiles).unwrap_or_else(|_| base.iter().copied().map(Some).collect())
    }

    /// A tile of kind `t` is on the screen.
    fn shows(&self, t: &str) -> bool {
        self.tiles.iter().zip(self.slots()).any(|(x, s)| x.t == t && s.is_some())
    }
}

static LAYOUT: Mutex<Option<Layout>> = Mutex::new(None);
/// Template -> its tiles, for the templates used before (`KEPT_KEYS`). The one in force is in `LAYOUT`.
static KEPT: Mutex<BTreeMap<&'static str, Vec<Tile>>> = Mutex::new(BTreeMap::new());
/// Bumped on every change of the layout (full redraw).
static GEN: AtomicU32 = AtomicU32::new(0);
/// The camera tile covers the whole screen.
static ZOOM: AtomicBool = AtomicBool::new(false);
/// Zoom asked for by a tap, run by the next `draw`: 0 = none, 1 = open, 2 = close.
static ZOOM_REQ: AtomicU8 = AtomicU8::new(0);
/// The zoom animation runs: it alone draws, the camera task only hands it pictures (cam::native).
static ANIM: AtomicBool = AtomicBool::new(false);
/// The grid as it was when the camera opened, shown around the picture while it opens / closes.
/// Empty = closed, or opened without an animation.
static BEHIND: Mutex<Vec<u16>> = Mutex::new(Vec::new());
/// Tapped tile (slot, part, when) for the highlight.
static PRESS: Mutex<Option<(usize, usize, Instant)>> = Mutex::new(None);

fn tile(t: &str, w: Option<&Widget>) -> Tile {
    Tile { t: t.into(), w: w.map(|w| vec![w.id.clone()]).unwrap_or_default(), ..Tile::default() }
}

/// Nothing saved yet: template G, merged like the old A, with the camera, the clock, the first shutter (else the
/// weather) and the other widgets on the bottom row.
fn default_layout() -> Layout {
    let list = widgets::get();
    let mut tiles = vec![Tile::default(); OLD_A.len()];
    tiles[0] = tile("cam", None);
    tiles[1] = tile("clk", None);
    let shutter = list.iter().find(|w| w.kind == Kind::Shutter);
    tiles[2] = match shutter {
        Some(w) => tile("sh", Some(w)),
        None => tile("wx", None),
    };
    let mut n = 3;
    for w in list.iter().filter(|w| w.kind != Kind::Shutter && !w.id.is_empty()) {
        if n >= tiles.len() {
            break;
        }
        let t = match w.kind {
            Kind::Switch => "sw",
            Kind::Sensor => "sen",
            Kind::Contact => "con",
            Kind::Shutter => continue,
        };
        tiles[n] = tile(t, Some(w));
        n += 1;
    }
    let mut l = Layout { tpl: "A".into(), tiles, lat: None, lon: None, look: None };
    if let Err(e) = upgrade(&mut l) {
        log::error!("default grid layout: {e}");
    }
    l
}

/// Layout in force.
pub fn get() -> Layout {
    LAYOUT.lock().unwrap().clone().unwrap_or_else(default_layout)
}

/// Style of the screen, None = the look without one.
pub fn look() -> Option<Look> {
    LAYOUT.lock().unwrap().as_ref().and_then(|l| l.look.clone())
}

pub fn gen() -> u32 {
    GEN.load(Ordering::Relaxed)
}

/// Home coordinates, when set.
pub fn coords() -> Option<(f64, f64)> {
    let l = get();
    l.lat.zip(l.lon)
}

/// The layout has a weather tile.
pub fn uses_weather() -> bool {
    get().shows("wx")
}

/// Different codes on the tiles of kind `t` that are on the screen, in their order.
pub fn codes(t: &str) -> Vec<String> {
    let mut out = shown_codes(&get(), t);
    out.truncate(if t == "fx" { market::MAX_FX } else { market::MAX_STK });
    out
}

fn shown_codes(l: &Layout, t: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in l.tiles.iter().zip(l.slots()).filter(|(x, s)| x.t == t && s.is_some()).flat_map(|(x, _)| &x.c) {
        if !out.contains(c) {
            out.push(c.clone());
        }
    }
    out
}

pub fn load() {
    let l = config::load_str(NVS_KEY).and_then(|s| match serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()).and_then(|j| parse_stored(&j)) {
        Ok(l) => Some(l),
        Err(e) => {
            log::error!("stored grid layout invalid: {e}");
            None
        }
    });
    log::info!("grid layout: {}", l.as_ref().map_or("default".to_string(), |l| l.tpl.clone()));
    *LAYOUT.lock().unwrap() = l;
    let mut kept = KEPT.lock().unwrap();
    kept.clear();
    for (tpl, key) in TPLS.into_iter().zip(KEPT_KEYS).chain(OLD_KEYS) {
        let Some(s) = config::load_str(key) else { continue };
        match serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()).and_then(|t| parse_stored(&json!({ "tpl": tpl, "tiles": t }))) {
            Ok(l) => {
                if let Some(t) = TPLS.into_iter().find(|t| *t == l.tpl) {
                    kept.entry(t).or_insert(l.tiles);
                }
            }
            Err(e) => log::error!("stored tiles of template {tpl} invalid: {e}"),
        }
    }
    GEN.fetch_add(1, Ordering::Relaxed);
}

/// Check a layout sent by the web page.
fn parse(j: &Value) -> Result<Layout, String> {
    check(j, true)
}

/// Same for tiles placed earlier: a widget deleted since then must not cost the whole layout, its
/// tile just shows "Chưa gán".
fn parse_stored(j: &Value) -> Result<Layout, String> {
    check(j, false)
}

/// Check the tile of slot `i` and drop what its kind does not use. `list` = widgets that must exist.
fn check_tile(i: usize, t: &mut Tile, s: Slot, list: Option<&Vec<Widget>>) -> Result<(), String> {
    if t.t.is_empty() {
        *t = Tile { s: t.s, ..Tile::default() };
        return Ok(());
    }
    let k = kind_info(&t.t).ok_or(format!("Ô {}: loại thẻ không hợp lệ", i + 1))?;
    if s.w < k.min.0 || s.h < k.min.1 {
        return Err(format!("Ô {}: thẻ {} cần ô ít nhất {}×{}", i + 1, k.name, k.min.0, k.min.1));
    }
    if k.pick.is_empty() {
        t.w.clear();
    } else {
        if t.w.len() < k.n.0 || t.w.len() > k.n.1 {
            return Err(if k.n.0 == k.n.1 {
                format!("Ô {}: chọn {} widget", i + 1, k.n.0)
            } else {
                format!("Ô {}: chọn {} đến {} widget", i + 1, k.n.0, k.n.1)
            });
        }
        for id in t.w.iter().filter(|_| list.is_some()) {
            match list.into_iter().flatten().find(|w| &w.id == id) {
                Some(w) if kind_name(w.kind) == k.pick => {}
                Some(_) => return Err(format!("Ô {}: widget không đúng loại cho thẻ {}", i + 1, k.name)),
                None => return Err(format!("Ô {}: widget không còn", i + 1)),
            }
        }
    }
    if matches!(t.t.as_str(), "fx" | "stk") {
        let mut seen: Vec<String> = Vec::new();
        for c in &t.c {
            let c = c.trim().to_ascii_uppercase();
            if !market::valid(&t.t, &c) {
                return Err(format!("Ô {}: mã \"{}\" không hợp lệ", i + 1, fit(&FONT_16, &c, 120)));
            }
            if !seen.contains(&c) {
                seen.push(c);
            }
        }
        if seen.is_empty() {
            seen.push(market::default_code(&t.t).into());
        }
        let max = if t.t == "fx" { market::MAX_FX } else { market::MAX_STK };
        if seen.len() > max {
            return Err(format!("Ô {}: tối đa {max} mã", i + 1));
        }
        t.c = seen;
        t.tr &= t.t == "fx";
    } else {
        (t.c, t.tr) = (Vec::new(), false);
    }
    if t.t == "cam2" {
        if !(1..=64).contains(&t.ch) {
            return Err(format!("Ô {}: kênh camera phụ từ 1 đến 64", i + 1));
        }
    } else {
        t.ch = 0;
    }
    Ok(())
}

fn check(j: &Value, widgets_exist: bool) -> Result<Layout, String> {
    let mut l: Layout = serde_json::from_value(j.clone()).map_err(|e| format!("Bố cục không hợp lệ: {e}"))?;
    upgrade(&mut l)?;
    if !TPLS.contains(&l.tpl.as_str()) {
        return Err("Mẫu bố cục không hợp lệ".into());
    }
    let base = slots(&l.tpl);
    l.tiles.resize(base.len(), Tile::default());
    let list = widgets::get();
    let placed = place(base, &l.tiles)?;
    for (i, (t, s)) in l.tiles.iter_mut().zip(placed).enumerate() {
        match s {
            Some(s) => check_tile(i, t, s, widgets_exist.then_some(&list))?,
            // covered by a merged tile: only kept for later
            None => {
                t.s = None;
                if check_tile(i, t, base[i], None).is_err() {
                    *t = Tile::default();
                }
            }
        }
        if t.s == Some([base[i].w, base[i].h]) {
            t.s = None;
        }
    }
    match (l.lat, l.lon) {
        (None, None) => {}
        (Some(a), Some(o)) if (-90.0..=90.0).contains(&a) && (-180.0..=180.0).contains(&o) => {
            // 4 decimals = ~11 m, plenty for the weather and not more precise than needed
            l.lat = Some((a * 1e4).round() / 1e4);
            l.lon = Some((o * 1e4).round() / 1e4);
        }
        _ => return Err("Toạ độ không hợp lệ: vĩ độ từ -90 đến 90, kinh độ từ -180 đến 180".into()),
    }
    for (t, name, max) in [("fx", "loại tiền, vàng, bạc, tiền ảo", market::MAX_FX), ("stk", "mã chứng khoán", market::MAX_STK)] {
        let n = shown_codes(&l, t).len();
        if widgets_exist && n > max {
            return Err(format!("Cả màn tối đa {max} {name}, đang chọn {n}"));
        }
    }
    if let Some(Err(e)) = l.look.as_ref().map(theme::check) {
        if widgets_exist {
            return Err(e);
        }
        // stored by a firmware that had this style: the layout matters more
        log::error!("grid look: {e}");
        l.look = None;
    }
    Ok(l)
}

/// POST /api/grid: the layout to use now, plus "kept" {template: tiles} = tiles edited on the web
/// page for other templates. Without "look" the style stays as it is, null = no style.
pub fn save(j: &Value) -> Result<(), String> {
    let mut l = parse(j)?;
    if j.get("look").is_none() {
        l.look = look();
    }
    let mut keep: Vec<(&'static str, Vec<Tile>)> = Vec::new();
    for (tpl, tiles) in j.get("kept").and_then(Value::as_object).into_iter().flatten() {
        let tpl = TPLS.into_iter().find(|t| t == tpl).ok_or("Mẫu bố cục không hợp lệ")?;
        let k = parse_stored(&json!({ "tpl": tpl, "tiles": tiles })).map_err(|e| format!("Mẫu {tpl}: {e}"))?;
        keep.push((tpl, k.tiles));
    }
    // the template being left keeps its tiles
    let old = get();
    if let Some(tpl) = TPLS.into_iter().find(|t| *t == old.tpl) {
        if tpl != l.tpl && !keep.iter().any(|(t, _)| *t == tpl) {
            keep.push((tpl, old.tiles));
        }
    }
    for (tpl, tiles) in keep {
        keep_tiles(tpl, tiles)?;
    }
    set(l)
}

/// Store the tiles of a template not in use (only when they changed, to spare the flash).
fn keep_tiles(tpl: &'static str, tiles: Vec<Tile>) -> Result<(), String> {
    let mut kept = KEPT.lock().unwrap();
    if kept.get(tpl) == Some(&tiles) {
        return Ok(());
    }
    let key = TPLS.iter().position(|t| *t == tpl).map(|i| KEPT_KEYS[i]).ok_or("Mẫu bố cục không hợp lệ")?;
    let s = serde_json::to_string(&tiles).map_err(|e| e.to_string())?;
    if !config::save_str(key, &s) {
        return Err("Lỗi lưu NVS".into());
    }
    kept.insert(tpl, tiles);
    Ok(())
}

/// Save a checked layout and apply it now.
fn set(l: Layout) -> Result<(), String> {
    let s = serde_json::to_string(&l).map_err(|e| e.to_string())?;
    if !config::save_str(NVS_KEY, &s) {
        return Err("Lỗi lưu NVS".into());
    }
    if !l.shows("cam") {
        ZOOM.store(false, Ordering::Relaxed);
    }
    *LAYOUT.lock().unwrap() = Some(l);
    GEN.fetch_add(1, Ordering::Relaxed);
    weather::kick();
    market::kick();
    Ok(())
}

/// GET /api/grid: layout in force, tiles kept for the other templates, templates, tile kinds, weather.
pub fn status_json() -> Value {
    let tpls: serde_json::Map<String, Value> =
        TPLS.iter().map(|t| (t.to_string(), Value::from(slots(t).iter().map(|s| json!([s.c, s.r, s.w, s.h])).collect::<Vec<_>>()))).collect();
    let kinds: Vec<Value> = KINDS.iter().map(|k| json!({ "t": k.t, "name": k.name, "min": [k.min.0, k.min.1], "pick": k.pick, "n": [k.n.0, k.n.1] })).collect();
    json!({
        "layout": get(),
        "kept": *KEPT.lock().unwrap(),
        "saved": LAYOUT.lock().unwrap().is_some(),
        "tpls": tpls,
        "kinds": kinds,
        "screen": [SW, SH],
        "wx": weather::status_json(),
        "market": market::status_json(),
        "styles": theme::status_json(),
    })
}

// ---------------------------------------------------------------- camera

/// The camera tile is shown full screen.
pub fn zoomed() -> bool {
    ZOOM.load(Ordering::Relaxed)
}

/// Where the live video goes (x, y, w, h): the whole screen when zoomed, else the camera tile;
/// None = the layout has no camera tile, or a full-screen page (detail.rs) covers it.
pub fn cam_rect(zoom: bool) -> Option<(i32, i32, i32, i32)> {
    if detail::is_open() {
        return None;
    }
    let l = get();
    let cam = l.tiles.iter().zip(l.slots()).find(|(t, _)| t.t == "cam").and_then(|(_, s)| s)?.cells();
    Some(if zoom { (0, 0, SW, SH) } else { cam })
}

type Rect = (i32, i32, i32, i32);
const FULL: Rect = (0, 0, SW, SH);
/// Length of the zoom animation.
const OPEN_MS: f32 = 360.0;
const CLOSE_MS: f32 = 300.0;

/// The zoom animation is drawing.
pub fn animating() -> bool {
    ANIM.load(Ordering::Acquire)
}

/// A tap asked to open / close the camera: `draw` must run now.
pub fn zoom_pending() -> bool {
    ZOOM_REQ.load(Ordering::Relaxed) != 0
}

/// Soft start, long soft landing.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0).powf(1.4)).powi(3)
}

/// `a` at p = 0, `b` at p = 1. The edges are interpolated, so each one only ever moves one way.
fn between(a: Rect, b: Rect, p: f32) -> Rect {
    let mix = |u: i32, v: i32| u + ((v - u) as f32 * p).round() as i32;
    let (x0, y0) = (mix(a.0, b.0), mix(a.1, b.1));
    (x0, y0, mix(a.0 + a.2, b.0 + b.2) - x0, mix(a.1 + a.3, b.1 + b.3) - y0)
}

/// One step of the zoom: the picture at `r`, the grid `behind` around it, into the hidden framebuffer.
#[derive(Clone, Copy)]
struct Step<'a> {
    behind: &'a [u16],
    pic: &'a cam::Native,
    r: Rect,
    /// The step that stays on view. The others may smear what is beside the picture where a picture row
    /// repeats: reading it for every row makes a step miss the panel's frame.
    last: bool,
}

/// Draw rows `y0..y1` of a step.
fn paint_rows(st: &mut crate::dsi::Strips, fb: &mut [u16], s: Step, y0: usize, y1: usize) {
    const W: usize = SW as usize;
    let r = s.r;
    let cover = crate::gfx::Cover::new(s.pic.w, s.pic.h, r.2, r.3);
    let (x0, x1) = (r.0 as usize, (r.0 + r.2) as usize);
    st.write(fb, W, y0, y1, |first, strip| {
        let mut last = usize::MAX; // source row on the strip row above
        for k in 0..strip.len() / W {
            let y = first + k;
            let (done, rest) = strip.split_at_mut(k * W);
            let (row, back) = (&mut rest[..W], &s.behind[y * W..][..W]);
            if (y as i32) < r.1 || y as i32 >= r.1 + r.3 {
                row.copy_from_slice(back);
                continue;
            }
            let sy = cover.src_row(y - r.1 as usize);
            if sy == last && !s.last {
                row.copy_from_slice(&done[(k - 1) * W..]);
                continue;
            }
            row[..x0].copy_from_slice(&back[..x0]);
            row[x1..].copy_from_slice(&back[x1..]);
            if sy == last {
                row[x0..x1].copy_from_slice(&done[(k - 1) * W..][x0..x1]);
            } else {
                cover.row(&s.pic.px, sy, &mut row[x0..x1]);
            }
            last = sy;
        }
    });
}

/// Draws half of every step on the other core: one core alone takes ~30 ms per step, two panel frames.
struct Helper {
    jobs: std::sync::mpsc::SyncSender<Half>,
    done: std::sync::mpsc::Receiver<()>,
}

/// A half step handed to the helper. Raw pointers because the thread outlives any borrow; `paint_step`
/// waits for `done` before it returns, so they stay valid while the helper uses them.
struct Half {
    fb: *mut u16,
    behind: (*const u16, usize),
    pic: *const cam::Native,
    r: Rect,
    last: bool,
    y: (usize, usize),
}
unsafe impl Send for Half {}

impl Helper {
    fn start() -> Option<Helper> {
        let mut st = crate::dsi::Strips::new()?;
        let (jobs, rx) = std::sync::mpsc::sync_channel::<Half>(1);
        let (tx, done) = std::sync::mpsc::sync_channel(1);
        // the decoder pauses meanwhile (cam.rs `offer`), so core 1 is free; ends when `jobs` is dropped
        crate::spawn_psram(c"zoom", 6 * 1024, ANIM_PRIO, Some(1), move || {
            while let Ok(h) = rx.recv() {
                // SAFETY: see `Half`; this half's rows are not touched by the main thread
                unsafe {
                    let fb = core::slice::from_raw_parts_mut(h.fb, (SW * SH) as usize);
                    let s = Step { behind: core::slice::from_raw_parts(h.behind.0, h.behind.1), pic: &*h.pic, r: h.r, last: h.last };
                    paint_rows(&mut st, fb, s, h.y.0, h.y.1);
                }
                let _ = tx.send(());
            }
        });
        Some(Helper { jobs, done })
    }
}

/// Priority of both drawing threads while the animation runs.
const ANIM_PRIO: u8 = 6;

/// Draw one step. Only the rows of `old` (where this buffer has the picture of two steps ago) and of
/// the new place are written.
fn paint_step(st: &mut crate::dsi::Strips, help: &Helper, fb: &mut [u16], s: Step, old: Rect) {
    let (y0, y1) = (old.1.min(s.r.1) as usize, (old.1 + old.3).max(s.r.1 + s.r.3) as usize);
    let mid = (y0 + y1) / 2;
    let half = Half { fb: fb.as_mut_ptr(), behind: (s.behind.as_ptr(), s.behind.len()), pic: s.pic, r: s.r, last: s.last, y: (y0, mid) };
    let sent = help.jobs.send(half).is_ok();
    paint_rows(st, fb, s, mid, y1);
    if sent {
        let _ = help.done.recv();
    } else {
        paint_rows(st, fb, s, y0, mid);
    }
}

/// Grow the camera tile to the whole screen, or shrink it back. The picture stands still meanwhile. Runs on
/// the main thread; every step is drawn out of sight and swapped in with the panel's frame.
fn animate(open: bool) {
    let tile = cam_rect(false).filter(|r| *r != FULL);
    let mut behind = BEHIND.lock().unwrap();
    let ready = open || behind.len() == (SW * SH) as usize;
    let ready = ready && cam::video();
    // no memory for the strips: the picture just jumps
    let strips = if ready { crate::dsi::Strips::new().zip(Helper::start()) } else { None };
    if let (Some(tile), Some((mut strips, help))) = (tile, strips) {
        let prio = unsafe { esp_idf_svc::sys::uxTaskPriorityGet(core::ptr::null_mut()) };
        unsafe { esp_idf_svc::sys::vTaskPrioritySet(core::ptr::null_mut(), ANIM_PRIO as u32) };
        ANIM.store(true, Ordering::Release);
        // one picture at full detail; key frames only (eco) = none soon: enlarge what is on view
        let first = cam::native(200);
        let pic = lcd::with(|s| {
            if open {
                *behind = s.fb().to_vec();
            }
            first.unwrap_or_else(|| {
                let (x, y, w, h) = if open { tile } else { FULL };
                let fb = s.fb();
                let px = (y..y + h).flat_map(|r| fb[(r * SW + x) as usize..][..w as usize].iter().copied()).collect();
                cam::Native { px, w, h }
            })
        });
        let (from, to, len) = if open { (tile, FULL, OPEN_MS) } else { (FULL, tile, CLOSE_MS) };
        // where the picture lies in the hidden buffer and in the one on view. The hidden one is unknown
        // at first: counted as covered, so the whole surroundings are copied once.
        let mut lies = [FULL, from];
        let t0 = Instant::now();
        let mut steps = 0;
        loop {
            if crate::sysui::owns_screen() {
                break; // a firmware update started
            }
            let done = lcd::with(|s| {
                s.begin_back(); // paces the loop
                let t = t0.elapsed().as_secs_f32() * 1000.0 / len;
                let r = between(from, to, ease(t));
                paint_step(&mut strips, &help, s.fb(), Step { behind: &behind, pic: &pic, r, last: t >= 1.0 }, lies[0]);
                s.flush_all();
                lies = [lies[1], r];
                t >= 1.0
            });
            steps += 1;
            if done {
                break;
            }
        }
        unsafe { esp_idf_svc::sys::vTaskPrioritySet(core::ptr::null_mut(), prio) };
        log::info!("grid: camera {}: {steps} steps in {} ms", if open { "opened" } else { "closed" }, t0.elapsed().as_millis());
    } else if !open {
        SHOWN.lock().unwrap().0 = u32::MAX; // no picture of the grid to go back to: draw it all
    }
    if !open {
        *behind = Vec::new();
    }
    ZOOM.store(open, Ordering::Relaxed);
    ANIM.store(false, Ordering::Release);
    cam::redraw(); // the camera area is as the animation left it
    cam::native_done();
}

// ---------------------------------------------------------------- text helpers

/// `t` cut with "…" to fit `max` px in font `f`.
pub fn fit(f: &FontOf, t: &str, max: i32) -> String {
    if f.text_width(t) <= max {
        return t.to_string();
    }
    let mut s = String::new();
    for ch in t.chars() {
        s.push(ch);
        if f.text_width(&s) + f.text_width("…") > max {
            s.pop();
            break;
        }
    }
    s.trim_end().to_string() + "…"
}

/// Up to `lines` lines of `t` within `max` px, cut at spaces; the last one ends with "…" when
/// there is more.
pub fn wrap(f: &FontOf, t: &str, max: i32, lines: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let words: Vec<&str> = t.split_whitespace().collect();
    for (n, w) in words.iter().enumerate() {
        let next = if cur.is_empty() { w.to_string() } else { format!("{cur} {w}") };
        if f.text_width(&next) <= max || cur.is_empty() {
            cur = next;
            continue;
        }
        if out.len() + 1 >= lines {
            // last line: keep the rest, `fit` cuts it with "…"
            cur = format!("{cur} {}", words[n..].join(" "));
            break;
        }
        out.push(std::mem::take(&mut cur));
        cur = w.to_string();
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out.truncate(lines);
    out.iter().map(|l| fit(f, l, max)).collect()
}

/// Only characters of the big digit fonts.
fn digits_only(t: &str) -> bool {
    t.chars().all(|c| "0123456789 :,.-+%°?–CW".contains(c))
}

/// Biggest font for value `t` within `max_w` x `max_h` (the digit fonts only for numbers).
fn big_font(t: &str, max_w: i32, max_h: i32) -> &'static Font {
    let fonts: [&'static Font; 5] = [&FONT_72, &FONT_48, &FONT_30, &FONT_22, &FONT_16];
    for f in fonts {
        let digit = std::ptr::eq(f, &FONT_72) || std::ptr::eq(f, &FONT_48);
        if digit && !digits_only(t) {
            continue;
        }
        if f.text_width(t) <= max_w && f.ascent as i32 <= max_h {
            return f;
        }
    }
    &FONT_16
}

/// Top of a text line whose ascent ends `bottom` px down (the line's baseline at `bottom`).
fn top_for_baseline(f: &Font, bottom: i32) -> i32 {
    bottom - f.ascent as i32
}

// ---------------------------------------------------------------- painting

fn card(c: &mut Canvas, r: (i32, i32, i32, i32), col: u16) {
    let (x, y, w, h) = r;
    c.round_rect(x, y, w, h, R, col);
}

fn pressed(slot: usize, part: usize) -> bool {
    PRESS.lock().unwrap().is_some_and(|(s, p, t)| s == slot && p == part && t.elapsed().as_millis() < PRESS_MS)
}

fn widget<'a>(list: &'a [Widget], id: &str) -> Option<&'a Widget> {
    list.iter().find(|w| w.id == id)
}

/// The widget's source is up and the device answers.
fn up(w: &Widget) -> bool {
    widgets::link_up(w) && !widgets::zgw_offline(w)
}

// Type scale by tile height: a one-row tile (1x1, 2x1, 112 px) gets the small label font and values
// up to FONT_30, a two-row tile the bigger label and values up to FONT_48, taller ones up to FONT_72.

/// Font of a tile's label (widget name, shutter title) for a tile `h` high.
fn label_font(h: i32) -> &'static Font {
    if h < 150 {
        &FONT_16
    } else {
        &FONT_22
    }
}

/// Tallest value (digit ascent) a tile `h` high shows.
fn value_max(h: i32) -> i32 {
    if h < 150 {
        FONT_30.ascent as i32
    } else if h < 300 {
        FONT_48.ascent as i32
    } else {
        FONT_72.ascent as i32
    }
}

/// Font of a short word value ("Bật", "Mở") for a tile `h` high.
fn word_font(h: i32) -> &'static Font {
    if h < 150 {
        &FONT_22
    } else {
        &FONT_30
    }
}

/// Name of the widget in the top-left corner, up to `lines` lines. Returns the y under it.
fn name(c: &mut Canvas, r: (i32, i32, i32, i32), t: &str, col: u16, lines: usize) -> i32 {
    let (x, y, w, h) = r;
    let f = label_font(h);
    let mut ty = y + if h < 150 { 10 } else { 8 };
    for l in wrap(f, t, w - 24, lines) {
        c.text(f, x + 12, ty, &l, col);
        ty += f.line_height as i32 - 2;
    }
    ty
}

/// Icon and name of the widget at the top of a tile. Tall narrow tiles have the name under the
/// icon, the others beside it. `value_h` = height of the value at the bottom.
fn head(c: &mut Canvas, r: (i32, i32, i32, i32), w: &Widget, icon_col: u16, col: u16, value_h: i32) {
    let (x, y, tw, th) = r;
    let ch = icons::of(w).ch;
    let f = label_font(th);
    let lh = f.line_height as i32 - 2;
    let tall = th >= 150;
    if tall && tw < 200 {
        icons::badge(c, x + 12, y + 12, 56, ch, icon_col);
        let ty = y + 12 + 56 + 6;
        let lines = ((y + th - 12 - value_h - ty) / lh).clamp(1, 3);
        for (i, l) in wrap(f, &w.name, tw - 20, lines as usize).iter().enumerate() {
            c.text(f, x + 12, ty + i as i32 * lh, l, col);
        }
        return;
    }
    let lines = name_lines(th, value_h);
    let cut = |l: &[String]| l.iter().any(|l| l.ends_with('…'));
    let mut s = if tall { 56 } else if tw >= 200 { 38 } else { 30 };
    let mut gap = if tall || tw >= 200 { 10 } else { 7 };
    let mut names = wrap(f, &w.name, tw - 16 - s - gap, lines);
    let plain = s == 30 && cut(&names);
    if plain {
        // long name in a 1x1 tile: the icon without its square leaves more room
        (s, gap) = (20, 5);
        names = wrap(f, &w.name, tw - 14 - s - gap, lines);
    }
    let top = y + if tall { 12 } else { 10 };
    if plain {
        icons::draw(c, x + 10 + s / 2, top + lh / 2 + 1, 20, ch, icon_col);
    } else {
        icons::badge(c, x + 10, top, s, ch, icon_col);
    }
    // one or two lines: centred on the icon
    let block = names.len() as i32 * lh;
    let mut ty = if plain { top } else { top + ((s - block) / 2).max(-2) };
    for l in &names {
        c.text(f, x + 10 + s + gap, ty, l, col);
        ty += lh;
    }
}

/// Lines of the name that fit above a value of height `value_h` in a tile `h` high.
fn name_lines(h: i32, value_h: i32) -> usize {
    (((h - 20 - value_h) / (label_font(h).line_height as i32 - 2)).max(1) as usize).min(3)
}

fn paint_empty(c: &mut Canvas, r: (i32, i32, i32, i32)) {
    let (x, y, w, h) = r;
    c.round_rect(x, y, w, h, R, PANEL);
    c.round_rect(x + 2, y + 2, w - 4, h - 4, R - 2, BG);
}

/// A tile whose widget was deleted.
fn paint_unset(c: &mut Canvas, r: (i32, i32, i32, i32), kind: &str) {
    card(c, r, PANEL);
    let (x, y, w, h) = r;
    name(c, r, kind, MUTED, 2);
    c.text(&FONT_16, x + 12, y + h - 12 - FONT_16.line_height as i32, &fit(&FONT_16, "Chưa gán", w - 24), MUTED);
}

fn paint_switch(c: &mut Canvas, r: (i32, i32, i32, i32), w: &Widget, hl: bool) {
    let (x, y, tw, th) = r;
    let ok = up(w);
    let on = widgets::is_on(w) == Some(true);
    let bg = if !ok {
        PANEL
    } else if hl {
        ACCENT
    } else if on {
        GREEN
    } else {
        PANEL
    };
    card(c, r, bg);
    let (fg, sub) = if bg == PANEL { (WHITE, MUTED) } else { (BLACK, BLACK) };
    let (st, f): (&str, &Font) = if !ok {
        ("Mất kết nối", &FONT_16)
    } else {
        (
            match widgets::is_on(w) {
                Some(true) => "Bật",
                Some(false) => "Tắt",
                None => "–",
            },
            word_font(th),
        )
    };
    let icon_col = match (ok, bg == PANEL) {
        (false, _) => MUTED,
        (true, true) => icons::of(w).col,
        (true, false) => BLACK,
    };
    head(c, r, w, icon_col, sub, f.line_height as i32);
    c.text(f, x + 12, y + th - 10 - f.line_height as i32, &fit(f, st, tw - 24), if ok { fg } else { MUTED });
}

fn paint_contact(c: &mut Canvas, r: (i32, i32, i32, i32), w: &Widget) {
    let (x, y, tw, th) = r;
    let ok = up(w);
    let on = ok && widgets::is_on(w) == Some(true);
    card(c, r, if on { ALERT } else { PANEL });
    let sub = if on { WHITE } else { MUTED };
    let t = widgets::text(w);
    let f: &Font = if !ok || t.chars().count() > 10 || word_font(th).text_width(&t) > tw - 24 { label_font(th) } else { word_font(th) };
    let icon_col = if !ok { MUTED } else if on { WHITE } else { icons::of(w).col };
    head(c, r, w, icon_col, sub, f.line_height as i32);
    c.text(f, x + 12, y + th - 10 - f.line_height as i32, &fit(f, &t, tw - 24), if ok { WHITE } else { MUTED });
}

fn paint_sensor(c: &mut Canvas, r: (i32, i32, i32, i32), w: &Widget) {
    let (x, y, tw, th) = r;
    card(c, r, PANEL);
    let num = widgets::number(w).filter(|_| up(w)).map(widgets::fmt_num);
    let Some(num) = num else {
        let t = widgets::text(w);
        let f = word_font(th);
        head(c, r, w, MUTED, MUTED, f.line_height as i32);
        c.text(f, x + 12, y + th - 12 - f.line_height as i32, &fit(f, &t, tw - 24), MUTED);
        return;
    };
    let unit = widgets::unit(w).to_string();
    // the unit in the digit font when it can, else in the normal font next to the number
    let joined = if unit.starts_with('°') || unit.starts_with('%') { format!("{num}{unit}") } else { num.clone() };
    let rest = if joined == num && !unit.is_empty() { unit.clone() } else { String::new() };
    let uf = label_font(th);
    let rest_w = if rest.is_empty() { 0 } else { uf.text_width(&rest) + 6 };
    let max_h = (th - 20 - (uf.line_height as i32 - 2)).min(value_max(th));
    let f = big_font(&joined, tw - 24 - rest_w, max_h);
    head(c, r, w, icons::of(w).col, MUTED, f.ascent as i32);
    let base = y + th - 12;
    let wv = c.text(f, x + 12, top_for_baseline(f, base), &joined, WHITE);
    if !rest.is_empty() {
        c.text(uf, x + 12 + wv + 6, top_for_baseline(uf, base), &fit(uf, &rest, tw - 30 - wv), MUTED);
    }
}

/// Open / stop / close buttons of a shutter tile (x, y, w, h): they fill the tile under the name.
fn shutter_btn(r: (i32, i32, i32, i32), i: usize) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = r;
    let head = 10 + label_font(h).line_height as i32 + 6;
    let bh = (h - head - 10).max(36);
    let bw = (w - 24 - 2 * 8) / 3;
    (x + 12 + i as i32 * (bw + 8), y + h - 10 - bh, bw, bh)
}

/// Name and three buttons. No position: the shutters don't report it reliably, so the tile shows
/// only "Mất kết nối" when the device is gone.
fn paint_shutter(c: &mut Canvas, r: (i32, i32, i32, i32), slot: usize, w: &Widget) {
    let (x, y, tw, _) = r;
    let ok = up(w);
    card(c, r, PANEL);
    let st = if ok { "" } else { "Mất kết nối" };
    let lf = label_font(r.3);
    let stw = if st.is_empty() { 0 } else { FONT_16.text_width(st).min(tw / 2) + 12 };
    let icon = icons::of(w);
    let is = if r.3 < 150 { 20 } else { 26 };
    icons::draw(c, x + 12 + is / 2, y + 10 + lf.line_height as i32 / 2, is, icon.ch, if ok { icon.col } else { MUTED });
    c.text(lf, x + 12 + is + 6, y + 10, &fit(lf, &w.name, tw - 30 - is - stw), WHITE);
    if !st.is_empty() {
        c.text(&FONT_16, x + tw - stw, y + 10 + lf.ascent as i32 - FONT_16.ascent as i32, &fit(&FONT_16, st, stw - 12), MUTED);
    }
    const LABEL: [&str; 3] = ["Mở", "Dừng", "Đóng"];
    let accent = [GREEN, AMBER, RED];
    for i in 0..3 {
        let (bx, by, bw, bh) = shutter_btn(r, i);
        let hl = ok && pressed(slot, i);
        c.round_rect(bx, by, bw, bh, 10, if hl { accent[i] } else { PANEL2 });
        let fg = if !ok {
            MUTED
        } else if hl {
            BLACK
        } else {
            WHITE
        };
        let cx = bx + bw / 2;
        // low buttons (2x1 tile): the symbol alone; tall ones: a bigger symbol over the word
        let label = bh >= 72;
        let label_y = by + bh - 8 - FONT_16.line_height as i32;
        let icon_y = if label { by + (label_y - by) / 2 + 2 } else { by + bh / 2 };
        let s = if bh >= 120 { 14 } else { 9 };
        match i {
            0 => c.triangle_up(cx, icon_y, s, fg),
            1 => c.fill(cx - s * 5 / 9, icon_y - s * 5 / 9, s * 10 / 9, s * 10 / 9, fg),
            _ => c.triangle_down(cx, icon_y, s, fg),
        }
        if label {
            c.text_center(&FONT_16, cx, label_y, LABEL[i], fg);
        }
    }
}

/// Cell `i` of `n` in a button group (x, y, w, h).
fn group_cell(r: (i32, i32, i32, i32), n: usize, i: usize) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = r;
    let cols = if n <= 2 { n.max(1) } else if w >= 360 || n == 3 { 3.min(n) } else { 2 };
    let rows = n.div_ceil(cols);
    let (cw, ch) = ((w - 16 - 6 * (cols as i32 - 1)) / cols as i32, (h - 16 - 6 * (rows as i32 - 1)) / rows as i32);
    let (cc, rr) = ((i % cols) as i32, (i / cols) as i32);
    (x + 8 + cc * (cw + 6), y + 8 + rr * (ch + 6), cw, ch)
}

fn paint_group(c: &mut Canvas, r: (i32, i32, i32, i32), slot: usize, ids: &[String], list: &[Widget]) {
    card(c, r, PANEL);
    for (i, id) in ids.iter().enumerate() {
        let (bx, by, bw, bh) = group_cell(r, ids.len(), i);
        let Some(w) = widget(list, id) else {
            c.round_rect(bx, by, bw, bh, 10, PANEL2);
            c.text(&FONT_16, bx + 8, by + 6, &fit(&FONT_16, "Chưa gán", bw - 16), MUTED);
            continue;
        };
        let ok = up(w);
        let on = widgets::is_on(w) == Some(true);
        let bg = if !ok {
            PANEL2
        } else if pressed(slot, i) {
            ACCENT
        } else if on {
            GREEN
        } else {
            PANEL2
        };
        c.round_rect(bx, by, bw, bh, 10, bg);
        let (fg, sub) = if bg == PANEL2 { (WHITE, MUTED) } else { (BLACK, BLACK) };
        let lines = if bh >= 80 { 2 } else { 1 };
        let mut ty = by + 6;
        for l in wrap(&FONT_16, &w.name, bw - 16, lines) {
            c.text(&FONT_16, bx + 8, ty, &l, sub);
            ty += FONT_16.line_height as i32;
        }
        let st = if !ok {
            "Mất kết nối"
        } else {
            match widgets::is_on(w) {
                Some(true) => "Bật",
                Some(false) => "Tắt",
                None => "–",
            }
        };
        let f: &Font = if ok && bh >= 64 { &FONT_22 } else { &FONT_16 };
        c.text(f, bx + 8, by + bh - 6 - f.line_height as i32, &fit(f, st, bw - 16), if ok { fg } else { MUTED });
        let is = if bh >= 80 { 26 } else { 20 };
        if ok && f.text_width(st) + is + 24 <= bw && bh >= 48 {
            let icon = icons::of(w);
            icons::draw(c, bx + bw - 8 - is / 2, by + bh - 6 - f.line_height as i32 / 2, is, icon.ch, if bg == PANEL2 { icon.col } else { BLACK });
        }
    }
}

/// Indoor tile: 1–4 sensors of a room, one per row (one sensor = like a sensor tile).
fn paint_indoor(c: &mut Canvas, r: (i32, i32, i32, i32), ids: &[String], list: &[Widget]) {
    if ids.len() == 1 {
        if let Some(w) = widget(list, &ids[0]) {
            return paint_sensor(c, r, w);
        }
    }
    let (x, y, tw, th) = r;
    card(c, r, PANEL);
    let n = ids.len().max(1) as i32;
    let row = (th - 16) / n;
    let vf: &Font = if row >= 44 {
        &FONT_30
    } else if row >= 30 {
        &FONT_22
    } else {
        &FONT_16
    };
    for (i, id) in ids.iter().enumerate() {
        let ry = y + 8 + i as i32 * row;
        let (label, value, ok) = match widget(list, id) {
            Some(w) => (w.name.clone(), widgets::text(w), up(w)),
            None => ("Chưa gán".to_string(), String::new(), false),
        };
        let vw = vf.text_width(&value).min(tw / 2);
        c.text(vf, x + tw - 12 - vw, ry + (row - vf.line_height as i32) / 2, &fit(vf, &value, vw), if ok { WHITE } else { MUTED });
        let mut lx = x + 12;
        if let Some(w) = widget(list, id) {
            let icon = icons::of(w);
            icons::draw(c, lx + 10, ry + row / 2, 20, icon.ch, if ok { icon.col } else { MUTED });
            lx += 26;
        }
        c.text(&FONT_16, lx, ry + (row - FONT_16.line_height as i32) / 2, &fit(&FONT_16, &label, x + tw - 24 - vw - lx), MUTED);
    }
}

/// Words shared by all names at their end ("Nhiệt độ T3", "Độ ẩm T3" -> "T3"), else at their
/// start; None = nothing in common. Second: the rest of every name.
fn shared_name(names: &[&str]) -> Option<(String, Vec<String>)> {
    let words: Vec<Vec<&str>> = names.iter().map(|n| n.split_whitespace().collect()).collect();
    let min = words.iter().map(Vec::len).min()?;
    let same = |at: &dyn Fn(&Vec<&str>, usize) -> String| (0..min).take_while(|&i| words.iter().all(|w| at(w, i) == at(&words[0], i))).count();
    let end = same(&|w, i| w[w.len() - 1 - i].to_lowercase());
    if end > 0 {
        let cut = |w: &Vec<&str>| w[..w.len() - end].join(" ");
        return Some((words[0][words[0].len() - end..].join(" "), words.iter().map(cut).collect()));
    }
    let start = same(&|w, i| w[i].to_lowercase());
    (start > 0).then(|| (words[0][..start].join(" "), words.iter().map(|w| w[start..].join(" ")).collect()))
}

/// All readings of one device (temperature + humidity…): what the names share as the title, then
/// every value with its icon.
fn paint_device(c: &mut Canvas, r: (i32, i32, i32, i32), ids: &[String], list: &[Widget]) {
    let (x, y, tw, th) = r;
    let ws: Vec<&Widget> = ids.iter().filter_map(|id| widget(list, id)).collect();
    if ws.is_empty() {
        return paint_unset(c, r, "Cảm biến tổng");
    }
    card(c, r, PANEL);
    let names: Vec<&str> = ws.iter().map(|w| w.name.as_str()).collect();
    let (title, labels) = shared_name(&names).unwrap_or(("Cảm biến".into(), names.iter().map(|n| n.to_string()).collect()));
    let mut first = title.chars();
    let title: String = first.next().into_iter().flat_map(char::to_uppercase).chain(first).collect();
    let lf = label_font(th);
    c.text(lf, x + 12, y + 8, &fit(lf, &title, tw - 24), MUTED);
    let top = y + 8 + lf.line_height as i32 + 2;
    let (bh, n) = (y + th - 8 - top, ws.len() as i32);
    if !ws.iter().any(|w| up(w)) {
        c.text(&FONT_16, x + 12, top + (bh - FONT_16.line_height as i32) / 2, &fit(&FONT_16, "Mất kết nối", tw - 24), MUTED);
        return;
    }
    // low tiles: side by side as far as they fit; tall ones: under each other, wide ones in pairs
    let cols = if th < 150 { (tw / 120).clamp(1, n) } else if tw >= 360 { 2 } else { 1 };
    // 3 in 2 columns leave a hole, never 4 in 3
    let cols = if n == 4 && cols == 3 { 2 } else { cols };
    let rows = (n + cols - 1) / cols;
    let pad = if tw < 200 { 8 } else { 12 };
    let (cw, ch) = ((tw - 2 * pad) / cols, bh / rows);
    let big = ch >= 80 && cw >= 170;
    let is = if big { 56 } else if ch >= 36 && cw >= 110 { 26 } else { 20 };
    let gap = if big { 12 } else { 6 };
    let room = cw - is - gap - if cols > 1 { 6 } else { 0 };
    // tall cells also say what is measured, above the value
    let lh = if big { FONT_16.line_height as i32 } else { 0 };
    // the thermometer says it is a temperature: "21,5°" can be bigger than "21,5°C"
    let texts: Vec<String> = ws.iter().map(|w| if up(w) { widgets::text(w).replace("°C", "°") } else { "–".into() }).collect();
    // one size for all values: the one the longest needs
    let max_h = (ch - lh).min(value_max(th));
    let f = texts.iter().map(|t| big_font(t, room, max_h)).min_by_key(|f| f.ascent).unwrap_or(&FONT_16);
    // the digits fill the ascent from about 26 % down
    let digits = f.ascent as i32 * 74 / 100;
    for (i, (w, text)) in ws.iter().zip(&texts).enumerate() {
        let (cx, mid) = (x + pad + i as i32 % cols * cw, top + i as i32 / cols * ch + ch / 2);
        let icon = icons::of(w);
        let (icol, col) = if up(w) { (icon.col, WHITE) } else { (MUTED, MUTED) };
        if big {
            icons::badge(c, cx, mid - is / 2, is, icon.ch, icol);
        } else {
            icons::draw(c, cx + is / 2, mid, is, icon.ch, icol);
        }
        let tx = cx + is + gap;
        let dy = mid - (lh + digits) / 2;
        if big {
            c.text(&FONT_16, tx, dy - 4, &fit(&FONT_16, &labels[i], room), MUTED);
        }
        c.text(f, tx, dy + lh + digits - f.ascent as i32, &fit(f, text, room), col);
    }
}

/// Weather icon about `s` px wide centred on (cx, cy); `bg` = colour behind it (for the moon).
fn wx_icon(c: &mut Canvas, cx: i32, cy: i32, s: i32, code: u8, day: bool, bg: u16) {
    const SUN: u16 = rgb(255, 196, 40);
    const MOON: u16 = rgb(226, 232, 240);
    const CLOUD: u16 = rgb(200, 208, 220);
    const DARK_CLOUD: u16 = rgb(140, 150, 166);
    const DROP: u16 = rgb(90, 170, 255);
    let sky = |c: &mut Canvas, x: i32, y: i32, r: i32| {
        if day {
            c.disc(x, y, r, SUN);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let (dx, dy) = ((a.cos() * r as f32 * 1.55) as i32, (a.sin() * r as f32 * 1.55) as i32);
                c.disc(x + dx, y + dy, (r / 5).max(2), SUN);
            }
        } else {
            c.disc(x, y, r, MOON);
            c.disc(x + r / 2, y - r / 3, r, bg);
        }
    };
    let cloud = |c: &mut Canvas, x: i32, y: i32, s: i32, col: u16| {
        c.disc(x - s * 18 / 100, y + s * 4 / 100, s * 17 / 100, col);
        c.disc(x + s * 2 / 100, y - s * 7 / 100, s * 23 / 100, col);
        c.disc(x + s * 22 / 100, y + s * 5 / 100, s * 16 / 100, col);
        c.round_rect(x - s * 36 / 100, y + s * 2 / 100, s * 74 / 100, s * 19 / 100, s * 9 / 100, col);
    };
    let drops = |c: &mut Canvas, x: i32, y: i32, s: i32, n: i32| {
        for k in 0..n {
            let dx = x - s * 20 / 100 + k * s * 20 / 100;
            for j in 0..s * 18 / 100 {
                c.fill(dx - j / 3, y + j, 3, 1, DROP);
            }
        }
    };
    match code {
        0 => sky(c, cx, cy, s * 24 / 100),
        1 | 2 => {
            sky(c, cx - s * 14 / 100, cy - s * 12 / 100, s * 18 / 100);
            cloud(c, cx + s * 6 / 100, cy + s * 8 / 100, s * 80 / 100, CLOUD);
        }
        45 | 48 => {
            for k in 0..3 {
                c.round_rect(cx - s * 36 / 100 + (k % 2) * s * 8 / 100, cy - s * 18 / 100 + k * s * 16 / 100, s * 64 / 100, s * 8 / 100, s * 4 / 100, CLOUD);
            }
        }
        51..=67 | 80..=82 => {
            if (80..=82).contains(&code) {
                sky(c, cx - s * 16 / 100, cy - s * 18 / 100, s * 15 / 100);
            }
            cloud(c, cx, cy - s * 10 / 100, s, CLOUD);
            drops(c, cx, cy + s * 16 / 100, s, if code >= 61 { 3 } else { 2 });
        }
        95..=99 => {
            cloud(c, cx, cy - s * 10 / 100, s, DARK_CLOUD);
            // lightning bolt
            let (bx, by) = (cx - s * 4 / 100, cy + s * 10 / 100);
            for j in 0..s * 30 / 100 {
                let off = if j < s * 15 / 100 { -j / 2 } else { -(s * 15 / 100) / 2 + (j - s * 15 / 100) / 2 - s * 4 / 100 };
                c.fill(bx + off + s * 6 / 100, by + j, (s * 8 / 100).max(3), 1, SUN);
            }
        }
        _ => cloud(c, cx, cy, s, CLOUD),
    }
}

/// The same on a full-screen page: the icon of the style where one is picked.
#[allow(clippy::too_many_arguments)]
pub fn sky_icon(c: &mut Canvas, k: &Skin, cx: i32, cy: i32, s: i32, code: u8, day: bool, bg: u16) {
    match k.theme {
        Some(t) if s >= 60 => t.icon(c, cx, cy, theme::Icons::SkyBig, cards::sky(code, day), t.pal.page.icon),
        Some(t) => t.icon(c, cx, cy, theme::Icons::Sky, cards::sky(code, day), t.pal.page.icon),
        None => wx_icon(c, cx, cy, s, code, day, bg),
    }
}

/// "16:00" of a local time.
pub fn hhmm(local: i64) -> String {
    let m = local.rem_euclid(86_400) / 60;
    format!("{:02}:{:02}", m / 60, m % 60)
}

pub fn deg(v: f32) -> String {
    format!("{}°", v.round() as i32)
}

fn paint_weather(c: &mut Canvas, r: (i32, i32, i32, i32)) {
    let (x, y, tw, th) = r;
    card(c, r, PANEL);
    let Some(_) = coords() else {
        c.text(&FONT_22, x + 12, y + 8, "Thời tiết", MUTED);
        c.text(&FONT_22, x + 12, y + th / 2 - 6, &fit(&FONT_22, "Chưa đặt vị trí", tw - 24), WHITE);
        c.text(&FONT_16, x + 12, y + th / 2 + 22, &fit(&FONT_16, "Nhập toạ độ trên trang web", tw - 24), MUTED);
        return;
    };
    let Some(w) = weather::get() else {
        let e = weather::error();
        c.text(&FONT_22, x + 12, y + 8, "Thời tiết", MUTED);
        let msg = if e.is_empty() { "Đang lấy thời tiết…".to_string() } else { e };
        let mut ty = y + 40;
        for l in wrap(&FONT_16, &msg, tw - 24, ((th - 48) / FONT_16.line_height as i32).max(1) as usize) {
            c.text(&FONT_16, x + 12, ty, &l, MUTED);
            ty += FONT_16.line_height as i32;
        }
        return;
    };
    let stale = w.old || !weather::error().is_empty();
    // the air quality has the place of the time, which matters once the reading is old
    let q = air::now().filter(|_| !stale);
    let old = format!("cập nhật {}", weather::taken(&w));
    let asc = FONT_16.ascent as i32;
    let air_col = |q: air::Air| quotes::PLAIN_AIR[q.level()];
    let big = tw >= 360 && th >= 220;
    if th < 150 {
        // one row (2x1, 3x1): a big icon over the whole height, a big temperature beside it; the sky
        // and high / low under it (2 columns) or to its right (3 columns)
        let wide = tw >= 360;
        let icon = if wide { 124 } else { 108 };
        let iw = icon * 78 / 100;
        wx_icon(c, x + 10 + iw / 2, y + th / 2, icon, w.code, w.day, PANEL);
        let tx = x + 10 + iw + 12;
        let line = if stale { old.clone() } else { format!("{} – {}", deg(w.lo), deg(w.hi)) };
        let col = if stale { AMBER } else { MUTED };
        let lh = FONT_16.line_height as i32;
        if wide {
            let tf = &FONT_72;
            let tww = c.text(tf, tx, y + (th - tf.ascent as i32 * 118 / 100) / 2, &deg(w.temp), WHITE);
            let sx = tx + tww + 12;
            let sw = x + tw - 10 - sx;
            let f = |t: &str| if FONT_22.text_width(t) <= sw { &FONT_22 } else { &FONT_16 };
            let lines = [(weather::describe(w.code), WHITE), (line.as_str(), col)];
            let total: i32 = lines.iter().map(|(t, _)| f(t).line_height as i32 + 2).sum();
            let mut ly = y + (th - total - if q.is_some() { lh } else { 0 }) / 2;
            for (t, col) in lines {
                c.text(f(t), sx, ly, &fit(f(t), t, sw), col);
                ly += f(t).line_height as i32 + 2;
            }
            if let Some(q) = q {
                quotes::air(c, &FONT_16, sx, ly + asc, q.level(), &q.short(), air_col(q));
            }
        } else {
            let tf = &FONT_48;
            let sw = x + tw - 8 - tx;
            c.text(tf, tx, y + 10 - tf.ascent as i32 * 18 / 100, &deg(w.temp), WHITE);
            c.text(&FONT_16, tx, y + th - 10 - 2 * lh, &fit(&FONT_16, weather::describe(w.code), sw), WHITE);
            c.text(&FONT_16, tx, y + th - 10 - lh, &fit(&FONT_16, &line, sw), col);
            if let Some(q) = q {
                let t = q.short();
                quotes::air(c, &FONT_16, x + 10 + (iw - FONT_16.text_width(&t) - quotes::FACE) / 2, y + th - 10 - lh + asc, q.level(), &t, air_col(q));
            }
        }
        return;
    }
    let lh = FONT_16.line_height as i32;
    let foot = y + th - 8 - lh;
    // rain chance for the next hours between `top` and the last line: a bar per hour
    let rain = |c: &mut Canvas, top: i32| {
        let colw = (tw - 24) / w.rain.len().max(1) as i32;
        let max = foot - 2 - lh - top;
        for (i, (h, p)) in w.rain.iter().enumerate() {
            let cx = x + 12 + i as i32 * colw + colw / 2;
            let bh = (max * *p as i32 / 100).max(2);
            c.text_center(&FONT_16, cx, top + max - bh - lh, &format!("{p}%"), if *p >= 50 { WHITE } else { MUTED });
            c.round_rect(cx - 8, top + max - bh, 16, bh, 4, rgb(90, 170, 255));
            c.text_center(&FONT_16, cx, foot + 4 - lh, &format!("{h}h"), MUTED);
        }
    };
    let air = format!("Độ ẩm {}%, gió {} km/h", w.hum, w.wind.round() as i32);
    let tf = &FONT_72;
    // over the hours of the rain there is no line for the air quality: it goes right of another one
    let right = |c: &mut Canvas, ly: i32| {
        if let Some(q) = q {
            let t = q.short();
            quotes::air(c, &FONT_16, x + tw - 12 - FONT_16.text_width(&t) - quotes::FACE, ly + asc, q.level(), &t, air_col(q));
        }
    };
    if big {
        let icon = 96;
        wx_icon(c, x + 10 + icon / 2, y + 12 + icon / 2, icon, w.code, w.day, PANEL);
        let tx = x + 20 + icon;
        let top = y + 4;
        let tww = c.text(tf, tx, top - tf.ascent as i32 * 20 / 100, &deg(w.temp), WHITE);
        let (sx, sw) = (tx + tww + 12, x + tw - 12 - tx - tww - 12);
        let hilo = format!("Cao {}, thấp {}", deg(w.hi), deg(w.lo));
        c.text(&FONT_22, sx, top + 18, &fit(&FONT_22, weather::describe(w.code), sw), WHITE);
        c.text(&FONT_16, sx, top + 50, &fit(&FONT_16, &hilo, sw), MUTED);
        c.text(&FONT_16, x + 12, y + 12 + icon + 6, &fit(&FONT_16, &air, tw - 24), WHITE);
        right(c, y + 12 + icon + 6);
        rain(c, y + 12 + icon + 34);
    } else {
        // 2 columns, 2 rows or more: icon and temperature side by side, the rest in lines under them
        let icon = 116;
        let iw = icon * 78 / 100;
        wx_icon(c, x + 12 + iw / 2, y + 58, icon, w.code, w.day, PANEL);
        c.text(tf, x + 12 + iw + 14, y + 58 - tf.ascent as i32 * 59 / 100, &deg(w.temp), WHITE);
        let mut ly = y + 110;
        c.text(&FONT_22, x + 12, ly, &fit(&FONT_22, weather::describe(w.code), tw - 24), WHITE);
        ly += FONT_22.line_height as i32 + 2;
        c.text(&FONT_16, x + 12, ly, &fit(&FONT_16, &format!("Cao {}, thấp {}", deg(w.hi), deg(w.lo)), tw - 24), WHITE);
        ly += lh;
        c.text(&FONT_16, x + 12, ly, &fit(&FONT_16, &air, tw - 24), MUTED);
        if th >= 330 {
            right(c, ly - lh);
            rain(c, ly + lh + 14);
        }
    }
    if let Some(q) = q {
        if !big && th < 330 {
            quotes::air(c, &FONT_16, x + 12, foot + asc - 4, q.level(), &q.short(), air_col(q));
        }
    } else {
        c.text(&FONT_16, x + 12, foot, &fit(&FONT_16, &old, tw - 24), if stale { AMBER } else { MUTED });
    }
}

pub const WEEKDAY: [&str; 7] = ["Thứ Hai", "Thứ Ba", "Thứ Tư", "Thứ Năm", "Thứ Sáu", "Thứ Bảy", "Chủ nhật"];

/// Text with every digit in a cell as wide as the widest one, so a running clock does not shift.
/// Returns the width.
pub fn clock_text(c: &mut Canvas, f: &FontOf, x: i32, y: i32, t: &str, col: u16) -> i32 {
    let cell = f.text_width("4");
    let mut cx = x;
    for ch in t.chars() {
        let mut b = [0u8; 4];
        let s: &str = ch.encode_utf8(&mut b);
        let w = f.text_width(s);
        let adv = if ch.is_ascii_digit() { cell } else { w };
        c.text(f, cx + (adv - w) / 2, y, s, col);
        cx += adv;
    }
    cx - x
}

/// Two digits on a card of a flip clock: the lower half a little darker, a gap across the middle.
fn flip_card(c: &mut Canvas, r: (i32, i32, i32, i32), f: &Font, v: i64) {
    const TOP: u16 = rgb(58, 67, 84);
    const LOW: u16 = rgb(46, 54, 68);
    let (x, y, w, h) = r;
    let mid = y + h / 2;
    // each half has only its own colour under its smooth corners
    c.round_rect(x, y, w, mid + 10 - y, 10, TOP);
    c.round_rect(x, mid, w, y + h - mid, 10, LOW);
    c.fill(x, mid, w, 10, LOW);
    // the digits fill the ascent from about 26 % down
    let cell = f.text_width("4");
    let ty = y + h / 2 - f.ascent as i32 * 63 / 100;
    clock_text(c, f, x + w / 2 - cell, ty, &format!("{v:02}"), WHITE);
    c.fill(x, mid - 1, w, 2, PANEL);
    // hinges
    c.fill(x, mid - 5, 3, 10, PANEL);
    c.fill(x + w - 3, mid - 5, 3, 10, PANEL);
}

/// Leaf of a tear-off calendar: weekday on red, the day, the month.
fn calendar_leaf(c: &mut Canvas, r: (i32, i32, i32, i32), f: &Font, wd: usize, dd: i64, mm: i64) {
    const PAPER: u16 = rgb(240, 243, 247);
    const HEAD: u16 = rgb(222, 58, 50);
    const INK: u16 = rgb(24, 28, 36);
    const INK2: u16 = rgb(96, 104, 118);
    let (x, y, w, h) = r;
    let lh = FONT_16.line_height as i32;
    let head = lh + 3;
    c.round_rect(x, y, w, head + 10, 10, HEAD);
    c.round_rect(x, y + head, w, h - head, 10, PAPER);
    c.fill(x, y + head, w, 10, PAPER);
    let day = WEEKDAY[wd];
    let day = if FONT_16.text_width(day) <= w - 6 { day } else { ["T2", "T3", "T4", "T5", "T6", "T7", "CN"][wd] };
    c.text_center(&FONT_16, x + w / 2, y + 1, day, WHITE);
    let month = y + h - lh - 3;
    c.text_center(&FONT_16, x + w / 2, month, &format!("Th {mm}"), INK2);
    let mid = (y + head + month) / 2 + 1;
    c.text_center(f, x + w / 2, mid - f.ascent as i32 * 63 / 100, &dd.to_string(), if wd == 6 { HEAD } else { INK });
}

/// Seconds: a bar that fills up over the minute, the number at its end.
fn seconds_bar(c: &mut Canvas, x: i32, cy: i32, w: i32, sec: i32) {
    let bw = w - FONT_16.text_width("44") - 8;
    c.round_rect(x, cy - 3, bw, 6, 3, PANEL2);
    c.round_rect(x, cy - 3, (bw * sec / 59).max(6), 6, 3, ACCENT);
    clock_text(c, &FONT_16, x + bw + 8, cy - FONT_16.ascent as i32 * 63 / 100, &format!("{sec:02}"), MUTED);
}

/// Flip clock with a tear-off calendar leaf and the lunar date.
fn paint_clock(c: &mut Canvas, r: (i32, i32, i32, i32)) {
    let (x, y, tw, th) = r;
    card(c, r, PANEL);
    let Some(now) = rules::local_now() else {
        c.text(&FONT_48, x + 12, y + 4, "--:--", MUTED);
        c.text(&FONT_16, x + 12, y + th - 10 - FONT_16.line_height as i32, &fit(&FONT_16, "Chưa có giờ mạng", tw - 24), MUTED);
        return;
    };
    let (yy, mm, dd, wd) = lunar::civil(now);
    let lu = lunar::from_solar(dd, mm, yy);
    let mark = match lu.day {
        1 => Some("Mùng 1"),
        15 => Some("Rằm"),
        _ => None,
    };
    let leap = if lu.leap { " nhuận" } else { "" };
    let lunar_short = match mark {
        Some(m) => format!("{m} tháng {}{leap}", lu.month),
        None => format!("{}/{}{leap} âm lịch", lu.day, lu.month),
    };
    let lunar_col = if mark.is_some() { AMBER } else { MUTED };
    let (hour, min, sec) = (now.rem_euclid(86_400) / 3600, now.rem_euclid(3600) / 60, now.rem_euclid(60) as i32);
    let wide = tw >= 360;
    let tall = th >= 220;
    let p = if tall || wide { 10 } else { 8 };
    let leaf_w = if tall || wide { 80 } else { 62 };
    // the two cards with the colon between them: beside the leaf, above it in a tall tile
    let gap = if wide { 18 } else { 12 };
    let long = !tall && tw >= 480; // four columns and more: the date in words between time and leaf
    let time_w = if tall {
        tw - 2 * p
    } else if long {
        250
    } else {
        tw - 3 * p - leaf_w
    };
    let card_w = (time_w - gap) / 2;
    let card_h = if tall { (th - 128).min(card_w * 5 / 4).min(140) } else { 56 };
    // a very tall tile: the whole group in the middle
    let y0 = if tall { y + (th - 128 - card_h) / 2 } else { y };
    let f: &Font = if card_w >= 2 * FONT_72.text_width("4") { &FONT_72 } else { &FONT_48 };
    flip_card(c, (x + p, y0 + p, card_w, card_h), f, hour);
    flip_card(c, (x + p + card_w + gap, y0 + p, card_w, card_h), f, min);
    let (cx, cy) = (x + p + card_w + gap / 2, y0 + p + card_h / 2);
    let dot = if sec % 2 == 0 { WHITE } else { MUTED };
    let (dr, dy) = if tall { (4, 16) } else { (3, 9) };
    c.disc(cx, cy - dy, dr, dot);
    c.disc(cx, cy + dy, dr, dot);
    let bar_y = y0 + p + card_h + 12;
    seconds_bar(c, x + p, bar_y, time_w, sec);
    let lh = FONT_16.line_height as i32;
    if !tall {
        c.text(&FONT_16, x + p, y + th - 5 - lh, &fit(&FONT_16, &lunar_short, time_w), lunar_col);
        if long {
            let tx = x + p + time_w + 24;
            let w = x + tw - p - leaf_w - 16 - tx;
            let date = format!("{dd}/{mm}/{yy}");
            let words = format!("{}, {date}", WEEKDAY[wd as usize]);
            let line = if FONT_22.text_width(&words) <= w { words } else { date };
            let f: &Font = if FONT_22.text_width(&line) <= w { &FONT_22 } else { &FONT_16 };
            c.text(f, tx, y + th / 2 + 2 - f.line_height as i32, &fit(f, &line, w), WHITE);
            c.text(&FONT_16, tx, y + th / 2 + 6, &fit(&FONT_16, &format!("Năm {}", lu.year_name()), w), MUTED);
        }
        calendar_leaf(c, (x + tw - p - leaf_w, y + p, leaf_w, th - 2 * p), if wide { &FONT_48 } else { &FONT_30 }, wd as usize, dd as i64, mm as i64);
        return;
    }
    let ly = bar_y + 12;
    let lh_leaf = 84;
    calendar_leaf(c, (x + p, ly, leaf_w, lh_leaf), &FONT_30, wd as usize, dd as i64, mm as i64);
    let tx = x + p + leaf_w + 12;
    let w = x + tw - p - tx;
    let date = format!("{dd}/{mm}/{yy}");
    let df: &Font = if FONT_22.text_width(&date) <= w { &FONT_22 } else { &FONT_16 };
    let lines = [(date, df, WHITE), (lunar_short, &FONT_16, lunar_col), (format!("Năm {}", lu.year_name()), &FONT_16, MUTED)];
    let total: i32 = lines.iter().map(|(_, f, _)| f.line_height as i32).sum();
    let mut ty = ly + (lh_leaf - total) / 2;
    for (t, f, col) in lines {
        c.text(f, tx, ty, &fit(f, &t, w), col);
        ty += f.line_height as i32;
    }
}

fn paint_system(c: &mut Canvas, r: (i32, i32, i32, i32)) {
    let (x, y, tw, th) = r;
    card(c, r, PANEL);
    let m = sysmon::get();
    let rssi = net::rssi();
    let rows: [(&str, String, bool); 5] = [
        ("Wi-Fi", if rssi == 0 { "mất kết nối".into() } else { format!("{rssi} dBm") }, rssi == 0 || rssi < -75),
        ("CPU", format!("{}% / {}%", m.cpu[0], m.cpu[1]), m.cpu[0] > 90 || m.cpu[1] > 90),
        ("RAM", format!("{} KB trống", m.ram_free >> 10), m.ram_free < 20 * 1024),
        ("Chip", if m.temp_c.is_nan() { "–".into() } else { format!("{:.0}°C", m.temp_c) }, !m.temp_c.is_nan() && m.temp_c > 70.0),
        ("Camera", format!("{} fps", widgets::fmt_num(cam::fps() as f64)), false),
    ];
    let lh = ((th - 12) / rows.len() as i32).min(FONT_22.line_height as i32);
    let f: &Font = if lh >= FONT_22.line_height as i32 { &FONT_22 } else { &FONT_16 };
    let y0 = y + (th - lh * rows.len() as i32) / 2;
    for (i, (k, v, bad)) in rows.iter().enumerate() {
        let ry = y0 + i as i32 * lh;
        c.text(f, x + 12, ry, k, MUTED);
        let vw = f.text_width(v).min(tw - 24 - 70);
        c.text(f, x + tw - 12 - vw, ry, &fit(f, v, vw), if *bad { AMBER } else { WHITE });
    }
}

/// Row `i` of the automation tile (x, y, w, h); the title takes the first row.
fn rule_row(r: (i32, i32, i32, i32), i: usize) -> (i32, i32, i32, i32) {
    let (x, y, w, _) = r;
    (x + 8, y + 42 + i as i32 * 38, w - 16, 34)
}

fn rule_rows(r: (i32, i32, i32, i32)) -> usize {
    ((r.3 - 42 - 6) / 38).max(0) as usize
}

fn paint_rules(c: &mut Canvas, r: (i32, i32, i32, i32), slot: usize) {
    let (x, y, tw, th) = r;
    card(c, r, PANEL);
    c.text(&FONT_22, x + 12, y + 8, "Tự động", MUTED);
    let list = rules::get();
    if list.is_empty() {
        c.text(&FONT_16, x + 12, y + th / 2, &fit(&FONT_16, "Chưa có kịch bản", tw - 24), MUTED);
        return;
    }
    let n = rule_rows(r);
    for (i, ru) in list.iter().enumerate().take(n) {
        let (rx, ry, rw, rh) = rule_row(r, i);
        let hl = pressed(slot, i);
        c.round_rect(rx, ry, rw, rh, 8, if hl { ACCENT } else { PANEL2 });
        let (pill, col) = if ru.on { ("Bật", GREEN) } else { ("Tắt", BG) };
        let pw = FONT_16.text_width("Bật").max(FONT_16.text_width("Tắt")) + 16;
        c.round_rect(rx + rw - 6 - pw, ry + 5, pw, rh - 10, (rh - 10) / 2, col);
        c.text_center(&FONT_16, rx + rw - 6 - pw / 2, ry + (rh - FONT_16.line_height as i32) / 2, pill, if ru.on { BLACK } else { MUTED });
        c.text(&FONT_16, rx + 10, ry + (rh - FONT_16.line_height as i32) / 2, &fit(&FONT_16, &ru.name, rw - 26 - pw), if hl { BLACK } else { WHITE });
    }
    if list.len() > n {
        c.text(&FONT_16, x + tw - 12 - FONT_16.text_width("…"), y + 10, "…", MUTED);
    }
}

fn paint_cam2(c: &mut Canvas, r: (i32, i32, i32, i32), slot: usize, ch: u8) {
    let (x, y, tw, th) = r;
    card(c, r, if pressed(slot, 0) { ACCENT } else { PANEL });
    // camera glyph: body + lens
    let (cx, cy) = (x + tw / 2, y + th / 2 - 18);
    c.round_rect(cx - 30, cy - 18, 60, 36, 8, PANEL2);
    c.disc(cx, cy, 11, MUTED);
    c.disc(cx, cy, 6, PANEL2);
    c.text_center(&FONT_22, cx, cy + 26, &format!("Kênh {ch}"), WHITE);
    c.text_center(&FONT_16, cx, cy + 54, &fit(&FONT_16, "Chạm để xem kênh này", tw - 24), MUTED);
}

fn paint_cam(c: &mut Canvas, cells: (i32, i32, i32, i32), frame: Option<&[u16]>) {
    let (x, y, w, h) = cells;
    match frame {
        Some(px) => c.blit(x, y, w, h, px),
        None if net::ap_active() => {
            // not on the home Wi-Fi yet: how to reach the setup page, in the biggest tile
            c.fill(x, y, w, h, BLACK);
            let cx = x + w / 2;
            let mut ty = y + h / 2 - 110;
            c.text_center(&FONT_30, cx, ty, "Cài đặt qua điện thoại", ACCENT);
            ty += 56;
            for (k, v) in [("Nối Wi-Fi", net::ap_ssid()), ("Mật khẩu", net::AP_PASS.to_string()), ("Mở trình duyệt", net::ap_url())] {
                c.text_center(&FONT_16, cx, ty, k, MUTED);
                c.text_center(&FONT_22, cx, ty + 24, &fit(&FONT_22, &v, w - 40), WHITE);
                ty += 62;
            }
        }
        None => {
            c.fill(x, y, w, h, BLACK);
            let msg = if cam::state() == cam::CamState::Playing { "Chưa có hình camera".to_string() } else { cam::message() };
            c.text_center(&FONT_22, x + w / 2, y + h / 2 - 14, &fit(&FONT_22, &msg, w - 40), MUTED);
        }
    }
}

/// The bar with the camera's name on the camera at `r`.
fn paint_bar(c: &mut Canvas, r: Rect) {
    if let Some(b) = cambar::bar() {
        b.draw(c, r);
    }
}

/// Colour between the tiles.
fn ground(th: Option<&Theme>) -> u16 {
    th.map_or(BG, |t| t.pal.bg)
}

/// Paint tile `i` into its slot `sl`, in style `th`. `frame` = the camera picture at the camera slot's size.
fn paint_slot(c: &mut Canvas, th: Option<&Theme>, l: &Layout, i: usize, sl: Slot, list: &[Widget], frame: Option<&[u16]>) {
    let r = sl.rect();
    let t = &l.tiles[i];
    let first = t.w.first().and_then(|id| widget(list, id));
    let kname = kind_info(&t.t).map_or("", |k| k.name);
    if let Some(th) = th {
        cards::paint(c, th, l, kname, i, sl.cells(), list, frame);
        if t.t == "cam" {
            paint_bar(c, sl.cells());
        }
        return;
    }
    match t.t.as_str() {
        "" => paint_empty(c, r),
        "cam" => {
            paint_cam(c, sl.cells(), frame);
            paint_bar(c, sl.cells());
        }
        "sw" => match first {
            Some(w) => paint_switch(c, r, w, pressed(i, 0)),
            None => paint_unset(c, r, kname),
        },
        "con" => match first {
            Some(w) => paint_contact(c, r, w),
            None => paint_unset(c, r, kname),
        },
        "sen" => match first {
            Some(w) => paint_sensor(c, r, w),
            None => paint_unset(c, r, kname),
        },
        "sh" => match first {
            Some(w) => paint_shutter(c, r, i, w),
            None => paint_unset(c, r, kname),
        },
        "grp" => paint_group(c, r, i, &t.w, list),
        "dev" => paint_device(c, r, &t.w, list),
        "in" => paint_indoor(c, r, &t.w, list),
        "wx" => paint_weather(c, r),
        "clk" => paint_clock(c, r),
        "fx" | "stk" => {
            card(c, r, PANEL);
            let k = quotes::Face { small: FONT_16, text: FONT_22, value: FONT_30, big: FONT_48, fg: WHITE, muted: MUTED, alert: AMBER, line: PANEL2, trend: quotes::PLAIN };
            quotes::tile(c, &k, r, (sl.w as i32, sl.h as i32), &t.t, &t.c, t.tr);
        }
        "sys" => paint_system(c, r),
        "rule" => paint_rules(c, r, i),
        "cam2" => paint_cam2(c, r, i, t.ch),
        _ => paint_unset(c, r, "Thẻ lạ"),
    }
}

/// The whole screen off-screen (web preview). `frame` = camera picture at the camera slot's size,
/// or at the full screen size when `zoom`.
pub fn paint(c: &mut Canvas, frame: Option<&[u16]>, zoom: bool) {
    let l = get();
    let list = widgets::get();
    let (w, h) = (c.w, c.h);
    if detail::is_open() {
        return detail::paint(c);
    }
    if zoom {
        paint_cam(c, (0, 0, w, h), frame);
        paint_bar(c, (0, 0, w, h));
        return;
    }
    let th = theme::current();
    c.fill(0, 0, w, h, ground(th.as_deref()));
    for (i, s) in l.slots().into_iter().enumerate() {
        if let Some(s) = s {
            paint_slot(c, th.as_deref(), &l, i, s, &list, frame);
        }
    }
}

// ---------------------------------------------------------------- real screen

/// What tile `i` shows, hashed: the tile is redrawn only when this changes.
fn content_key(th: Option<&Theme>, l: &Layout, i: usize, list: &[Widget]) -> u64 {
    let mut h = DefaultHasher::new();
    th.and_then(|th| cards::beside(th, l, i, list)).hash(&mut h);
    let t = &l.tiles[i];
    t.hash(&mut h);
    for part in 0..6 {
        pressed(i, part).hash(&mut h);
    }
    for id in &t.w {
        match widget(list, id) {
            Some(w) => (&w.name, widgets::text(w), widgets::is_on(w), up(w), icons::of(w)).hash(&mut h),
            None => "-".hash(&mut h),
        }
    }
    match t.t.as_str() {
        "clk" => rules::local_now().hash(&mut h),
        // an old reading is replaced by the forecast of the hour
        "fx" | "stk" => market::key(&t.t).hash(&mut h),
        "wx" => (air::key(), weather::gen(), rules::local_now().map(|t| t / 3600), coords().map(|(a, o)| ((a * 1e4) as i64, (o * 1e4) as i64))).hash(&mut h),
        "sys" => (cam::now_ms() / 5000).hash(&mut h),
        "rule" => rules::get().iter().for_each(|r| (&r.name, r.on).hash(&mut h)),
        "cam" => (cam::state() as u8, cam::message(), net::ap_active(), cambar::bar().map(|b| b.gen)).hash(&mut h),
        _ => {}
    }
    h.finish()
}

/// Layout generation and content key of every tile on the real screen.
static SHOWN: Mutex<(u32, Vec<u64>)> = Mutex::new((u32::MAX, Vec::new()));

/// Another screen covered the grid: the next `draw` paints all of it.
pub fn invalidate() {
    SHOWN.lock().unwrap().0 = u32::MAX;
    detail::invalidate();
}

/// True once per new second while a clock is on the screen: the main loop draws right then, so
/// the seconds run evenly instead of at the 500 ms beat.
pub fn second_tick() -> bool {
    static SEC: AtomicU32 = AtomicU32::new(0);
    let Some(now) = rules::local_now() else { return false };
    if SEC.swap(now as u32, Ordering::Relaxed) == now as u32 {
        return false;
    }
    detail::is_open() || (!zoomed() && get().shows("clk"))
}

/// Main loop (every 500 ms and after a touch): redraw the tiles whose content changed. The
/// camera tile is left to the camera task while the video plays.
pub fn draw() {
    if detail::draw() {
        return; // a full-screen page covers the grid
    }
    cambar::tick();
    match ZOOM_REQ.swap(0, Ordering::Relaxed) {
        1 if !zoomed() => animate(true),
        2 if zoomed() => animate(false),
        _ => {}
    }
    let video = cam::video();
    if zoomed() {
        if video {
            return; // the camera task owns the whole screen
        }
        *BEHIND.lock().unwrap() = Vec::new();
        ZOOM.store(false, Ordering::Relaxed);
        SHOWN.lock().unwrap().0 = u32::MAX;
    }
    let l = get();
    let list = widgets::get();
    let th = theme::current(); // unpacked here after a change, before the screen is taken
    let th = th.as_deref();
    let mut shown = SHOWN.lock().unwrap();
    let full = shown.0 != gen() || shown.1.len() != l.tiles.len();
    if full {
        *shown = (gen(), vec![0; l.tiles.len()]);
    }
    lcd::with(|scr| {
        if full {
            let mut c = scr.canvas();
            let (w, h) = (c.w, c.h);
            c.fill(0, 0, w, h, ground(th));
        }
        for (i, sl) in l.slots().into_iter().enumerate() {
            let Some(sl) = sl else { continue };
            if l.tiles[i].t == "cam" && video {
                continue;
            }
            let key = content_key(th, &l, i, &list);
            if !full && shown.1[i] == key {
                continue;
            }
            shown.1[i] = key;
            let (x, y, w, h) = sl.cells();
            if !full && (l.tiles[i].t == "clk" || th.is_some() && l.tiles[i].t != "cam") {
                // composed off-screen, as the 7" panel shows the framebuffer itself and would flash
                // the empty card: at least the clock, every second
                let mut px = vec![ground(th); (w * h) as usize];
                let off = Slot { c: 0, r: 0, ..sl };
                paint_slot(&mut Canvas { px: &mut px, w, h }, th, &l, i, off, &list, None);
                scr.canvas().blit(x, y, w, h, &px);
            } else {
                paint_slot(&mut scr.canvas(), th, &l, i, sl, &list, None);
            }
            if l.tiles[i].t == "cam" {
                cam::redraw(); // the video may just have started: its next picture covers this again
            }
            if !full {
                scr.flush(x, y, w, h);
            }
        }
        if full {
            scr.flush_all();
            cam::redraw(); // the camera tile was filled too
        }
    });
}

// ---------------------------------------------------------------- touch

pub fn inside(x: i32, y: i32, r: (i32, i32, i32, i32)) -> bool {
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

fn press(slot: usize, part: usize) {
    *PRESS.lock().unwrap() = Some((slot, part, Instant::now()));
}

fn run(list: &[Widget], id: &str, a: Act) {
    let Some(i) = list.iter().position(|w| w.id == id) else { return };
    if let Err(e) = widgets::run(i, a) {
        log::warn!("grid: {} {a:?}: {e}", list[i].name);
    }
}

/// Horizontal swipe on the grid: the next (`dir` > 0) or previous camera.
pub fn swipe(dir: i32) {
    if let Some(ch) = cam_rect(zoomed()).and_then(|_| cambar::beside(dir)) {
        cam::view(ch);
    }
}

/// Tap at (x, y) on the grid (touch panel or the web preview).
pub fn tap(x: i32, y: i32) {
    if detail::tap(x, y) {
        return;
    }
    if let Some(ch) = cam_rect(zoomed()).and_then(|r| cambar::beside(cambar::hit(r, x, y)?)) {
        return cam::view(ch);
    }
    // a tap on the real 7" panel is animated by the main loop; elsewhere (preview) it is just set
    let real = crate::board::hw().panel() == crate::board::Panel::Dsi;
    if real && zoomed() {
        ZOOM_REQ.store(2, Ordering::Relaxed);
        return;
    }
    if ZOOM.swap(false, Ordering::Relaxed) {
        SHOWN.lock().unwrap().0 = u32::MAX; // back to the grid: draw it all
        return;
    }
    let l = get();
    let list = widgets::get();
    let Some((i, s)) = l.slots().into_iter().enumerate().find_map(|(i, s)| s.filter(|s| inside(x, y, s.cells())).map(|s| (i, s))) else { return };
    let t = &l.tiles[i];
    let r = s.rect();
    // where the buttons are in the style on the screen
    let th = theme::current();
    let th = th.as_deref();
    match t.t.as_str() {
        "cam" => {
            if cam::video() {
                if real {
                    ZOOM_REQ.store(1, Ordering::Relaxed);
                } else {
                    ZOOM.store(true, Ordering::Relaxed);
                }
            }
        }
        "sw" => {
            if let Some(id) = t.w.first() {
                press(i, 0);
                run(&list, id, Act::Toggle);
            }
        }
        "sh" => {
            let Some(id) = t.w.first() else { return };
            let pad = 6;
            if let Some(b) = (0..3).find(|&b| {
                let (bx, by, bw, bh) = th.map_or_else(|| shutter_btn(r, b), |th| cards::shutter_btn(th, s.cells(), b));
                inside(x, y, (bx - pad, by - pad, bw + 2 * pad, bh + 2 * pad))
            }) {
                press(i, b);
                run(&list, id, [Act::Open, Act::Stop, Act::Close][b]);
            }
        }
        "grp" => {
            let n = t.w.len();
            if let Some(b) = (0..n).find(|&b| inside(x, y, th.map_or_else(|| group_cell(r, n, b), |th| cards::group_cell(th, s.cells(), n, b)))) {
                press(i, b);
                run(&list, &t.w[b], Act::Toggle);
            }
        }
        "rule" => {
            let mut all = rules::get();
            let n = if th.is_some() { cards::rule_rows(s.cells()) } else { rule_rows(r) }.min(all.len());
            if let Some(b) = (0..n).find(|&b| inside(x, y, if th.is_some() { cards::rule_row(s.cells(), b) } else { rule_row(r, b) })) {
                press(i, b);
                all[b].on = !all[b].on;
                let (name, on) = (all[b].name.clone(), all[b].on);
                match rules::set(all) {
                    Ok(()) => log::info!("grid: rule {name} {}", if on { "on" } else { "off" }),
                    Err(e) => log::warn!("grid: rule {name}: {e}"),
                }
            }
        }
        "cam2" => {
            press(i, 0);
            let (_, ok) = config::apply_and_save(&json!({ "nvr_channel": t.ch }));
            if !ok {
                log::warn!("grid: camera channel {} not saved", t.ch);
            }
            cambar::set_view(0);
            cam::restart();
        }
        "clk" => detail::open(detail::Page::Calendar),
        "wx" => detail::open(detail::Page::Weather),
        // what the tile shows first
        "fx" => detail::open(match t.c.first().map(|c| market::group(c)) {
            Some("metal") => detail::Page::Metals,
            Some("coin") => detail::Page::Coins,
            _ => detail::Page::Rates,
        }),
        "stk" => detail::open(detail::Page::Shares),
        _ => {}
    }
}
