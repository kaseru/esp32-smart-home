//! Vietnamese lunar calendar (Hồ Ngọc Đức's algorithm, time zone UTC+7), computed on the device:
//! no network, no outside service. Checked against the Vietnamese calendar for Tết 2024–2027 and
//! the leap 6th month of 2025.

use std::f64::consts::PI;

/// Vietnam, hours from UTC.
const TZ: f64 = 7.0;

/// A day of the lunar calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lunar {
    pub day: u8,
    pub month: u8,
    pub year: i32,
    /// The month is the leap ("nhuận") repeat of `month`.
    pub leap: bool,
}

const CAN: [&str; 10] = ["Giáp", "Ất", "Bính", "Đinh", "Mậu", "Kỷ", "Canh", "Tân", "Nhâm", "Quý"];
const CHI: [&str; 12] = ["Tý", "Sửu", "Dần", "Mão", "Thìn", "Tỵ", "Ngọ", "Mùi", "Thân", "Dậu", "Tuất", "Hợi"];

impl Lunar {
    /// Can chi name of the lunar year ("Đinh Mùi").
    pub fn year_name(&self) -> String {
        format!("{} {}", CAN[(self.year + 6).rem_euclid(10) as usize], CHI[(self.year + 8).rem_euclid(12) as usize])
    }

    /// Can chi name of the lunar month ("Canh Tý"); a leap month has the name of the month before.
    pub fn month_name(&self) -> String {
        let m = self.month as i32;
        format!("{} {}", CAN[(self.year * 12 + m + 3).rem_euclid(10) as usize], CHI[(m + 1).rem_euclid(12) as usize])
    }

    /// The day after this one, whose Julian day number is `jdn`. The full computation runs only
    /// where a month can end, so going through a month of days is cheap.
    pub fn next(self, jdn: i64) -> Lunar {
        if self.day < 29 {
            return Lunar { day: self.day + 1, ..self };
        }
        let (y, m, d, _) = from_jd(jdn);
        from_solar(d, m, y)
    }
}

/// Can chi name of the day with Julian day number `jdn`.
pub fn day_name(jdn: i64) -> String {
    format!("{} {}", CAN[(jdn + 9).rem_euclid(10) as usize], CHI[(jdn + 1).rem_euclid(12) as usize])
}

/// Gregorian (year, month, day, weekday 0 = Monday) of a Julian day number.
pub fn from_jd(jdn: i64) -> (i32, u32, u32, u8) {
    civil((jdn - 2_440_588) * 86_400)
}

/// Julian day number of a Gregorian date.
pub fn jd(d: i64, m: i64, y: i64) -> i64 {
    let a = (14 - m) / 12;
    let y = y + 4800 - a;
    let m = m + 12 * a - 3;
    d + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32045
}

/// Julian date of the k-th new moon after 1900-01-01.
fn new_moon(k: f64) -> f64 {
    let t = k / 1236.85;
    let (t2, t3) = (t * t, t * t * t);
    let dr = PI / 180.0;
    let mut jd1 = 2415020.75933 + 29.53058868 * k + 0.0001178 * t2 - 0.000000155 * t3;
    jd1 += 0.00033 * ((166.56 + 132.87 * t - 0.009173 * t2) * dr).sin();
    let m = 359.2242 + 29.10535608 * k - 0.0000333 * t2 - 0.00000347 * t3;
    let mpr = 306.0253 + 385.81691806 * k + 0.0107306 * t2 + 0.00001236 * t3;
    let f = 21.2964 + 390.67050646 * k - 0.0016528 * t2 - 0.00000239 * t3;
    let mut c1 = (0.1734 - 0.000393 * t) * (m * dr).sin() + 0.0021 * (2.0 * dr * m).sin();
    c1 = c1 - 0.4068 * (mpr * dr).sin() + 0.0161 * (dr * 2.0 * mpr).sin();
    c1 -= 0.0004 * (dr * 3.0 * mpr).sin();
    c1 = c1 + 0.0104 * (dr * 2.0 * f).sin() - 0.0051 * (dr * (m + mpr)).sin();
    c1 = c1 - 0.0074 * (dr * (m - mpr)).sin() + 0.0004 * (dr * (2.0 * f + m)).sin();
    c1 = c1 - 0.0004 * (dr * (2.0 * f - m)).sin() + 0.0006 * (dr * (2.0 * f + mpr)).sin();
    c1 = c1 + 0.0010 * (dr * (2.0 * f - mpr)).sin() + 0.0005 * (dr * (2.0 * mpr + m)).sin();
    let dt = if t < -11.0 {
        0.001 + 0.000839 * t + 0.0002261 * t2 - 0.00000845 * t3 - 0.000000081 * t * t3
    } else {
        -0.000278 + 0.000265 * t + 0.000262 * t2
    };
    jd1 + c1 - dt
}

/// Day number (local) of the k-th new moon.
fn nm_day(k: i64) -> i64 {
    (new_moon(k as f64) + 0.5 + TZ / 24.0).floor() as i64
}

/// Sun longitude at local midnight of day `jdn`, in 30° sectors 0..=11.
fn sun_sector(jdn: i64) -> i64 {
    let t = (jdn as f64 - 2451545.5 - TZ / 24.0) / 36525.0;
    let t2 = t * t;
    let dr = PI / 180.0;
    let m = 357.52910 + 35999.05030 * t - 0.0001559 * t2 - 0.00000048 * t * t2;
    let l0 = 280.46645 + 36000.76983 * t + 0.0003032 * t2;
    let mut dl = (1.914600 - 0.004817 * t - 0.000014 * t2) * (dr * m).sin();
    dl += (0.019993 - 0.000101 * t) * (dr * 2.0 * m).sin() + 0.000290 * (dr * 3.0 * m).sin();
    let mut l = (l0 + dl) * dr;
    l -= PI * 2.0 * (l / (PI * 2.0)).floor();
    (l / PI * 6.0).floor() as i64
}

/// Day number of the start of the 11th lunar month of year `y` (the one holding the winter solstice).
fn month11(y: i64) -> i64 {
    let off = (jd(31, 12, y) - 2415021) as f64;
    let k = (off / 29.530588853).floor() as i64;
    let nm = nm_day(k);
    if sun_sector(nm) >= 9 {
        nm_day(k - 1)
    } else {
        nm
    }
}

/// Which month after the 11th month starting on `a11` is the leap month.
fn leap_offset(a11: i64) -> i64 {
    let k = ((a11 as f64 - 2415021.076998695) / 29.530588853 + 0.5).floor() as i64;
    let mut i = 1;
    let mut arc = sun_sector(nm_day(k + i));
    loop {
        let last = arc;
        i += 1;
        arc = sun_sector(nm_day(k + i));
        if !(arc != last && i < 14) {
            break;
        }
    }
    i - 1
}

/// Lunar date of the Gregorian date `d`/`m`/`y` (Vietnam).
pub fn from_solar(d: u32, m: u32, y: i32) -> Lunar {
    let (y, dn) = (y as i64, jd(d as i64, m as i64, y as i64));
    let k = ((dn as f64 - 2415021.076998695) / 29.530588853).floor() as i64;
    let mut month_start = nm_day(k + 1);
    if month_start > dn {
        month_start = nm_day(k);
    }
    let mut a11 = month11(y);
    let mut b11 = a11;
    let mut ly;
    if a11 >= month_start {
        ly = y;
        a11 = month11(y - 1);
    } else {
        ly = y + 1;
        b11 = month11(y + 1);
    }
    let day = dn - month_start + 1;
    let diff = ((month_start - a11) as f64 / 29.0).floor() as i64;
    let mut leap = false;
    let mut lm = diff + 11;
    if b11 - a11 > 365 {
        let lo = leap_offset(a11);
        if diff >= lo {
            lm = diff + 10;
            leap = diff == lo;
        }
    }
    if lm > 12 {
        lm -= 12;
    }
    if lm >= 11 && diff < 4 {
        ly -= 1;
    }
    Lunar { day: day as u8, month: lm as u8, year: ly as i32, leap }
}

/// Gregorian (year, month, day, weekday 0 = Monday) of a local time in seconds since 1970.
pub fn civil(local: i64) -> (i32, u32, u32, u8) {
    let days = local.div_euclid(86_400);
    let wd = ((days + 3) % 7) as u8;
    // Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as i32;
    (y, m, d, wd)
}
