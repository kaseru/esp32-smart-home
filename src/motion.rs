//! Motion between small brightness maps (presence.rs). No hardware in here: `rustc --test src/motion.rs` runs
//! the checks at the bottom on the PC.

// used by the P4 build only
#![cfg_attr(not(esp32p4), allow(dead_code))]

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen {
    /// Taken as the new background, or nothing moved.
    Still,
    /// Enough cells changed in two pictures in a row.
    Motion,
    /// The whole picture changed at once (room light): the caller ignores pictures for a while.
    Light,
}

pub struct Motion {
    bg: Vec<f32>,
    /// Take the next picture as the background.
    fresh: bool,
    run: u8,
    /// Cells that differ from the background in the last picture.
    pub changed: u32,
    /// Biggest difference of one cell. Never exactly 0 with a live sensor (noise).
    pub diff: f32,
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len().max(1) as f32
}

impl Motion {
    pub fn new(cells: usize) -> Self {
        Motion { bg: vec![0.0; cells], fresh: true, run: 0, changed: 0, diff: 0.0 }
    }

    /// Forget the background (exposure or the panel's own light changed).
    pub fn reset(&mut self) {
        (self.fresh, self.run, self.changed) = (true, 0, 0);
    }

    /// A cell counts from a difference of `diff` (0..255), motion from `need` cells.
    pub fn feed(&mut self, cur: &[f32], diff: f32, need: u32) -> Seen {
        if self.fresh {
            self.bg.copy_from_slice(cur);
            self.reset();
            self.fresh = false;
            return Seen::Still;
        }
        // a small change of the overall light is taken out before comparing
        let shift = mean(cur) - mean(&self.bg);
        (self.changed, self.diff) = (0, 0.0);
        for (c, b) in cur.iter().zip(&self.bg) {
            let d = (c - b - shift).abs();
            self.changed += (d > diff) as u32;
            self.diff = self.diff.max(d);
        }
        if self.changed as usize > cur.len() * 7 / 10 || shift.abs() > 25.0 {
            self.reset();
            return Seen::Light;
        }
        self.run = if self.changed >= need { (self.run + 1).min(2) } else { 0 };
        // the first odd picture is kept out of the background, or it would show up as a change in the next one
        if self.run != 1 {
            for (b, c) in self.bg.iter_mut().zip(cur) {
                *b += (c - *b) / 8.0;
            }
        }
        if self.run >= 2 { Seen::Motion } else { Seen::Still }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const COLS: usize = 40;
    const ROWS: usize = 22;
    const MID: (f32, u32) = (9.0, 18);

    /// A room with some structure, +-2 of noise, plus a person `w` x `h` cells at column `x`.
    fn room(t: usize, person: Option<(usize, usize, usize)>, light: f32) -> Vec<f32> {
        (0..COLS * ROWS)
            .map(|i| {
                let (c, r) = (i % COLS, i / COLS);
                let noise = ((i * 7919 + t * 104_729) % 41) as f32 / 10.0 - 2.0;
                let base = 60.0 + (c * 13 % 50) as f32 + r as f32;
                let hit = person.is_some_and(|(x, w, h)| (x..x + w).contains(&c) && r >= ROWS - h);
                if hit { 40.0 + noise } else { base * light + noise }
            })
            .collect()
    }

    fn run(n: usize, f: impl Fn(usize) -> Vec<f32>) -> Vec<Seen> {
        let mut m = Motion::new(COLS * ROWS);
        (0..n).map(|t| m.feed(&f(t), MID.0, MID.1)).collect()
    }

    #[test]
    fn empty_room_is_still() {
        assert!(run(2000, |t| room(t, None, 1.0)).iter().all(|s| *s == Seen::Still));
    }

    #[test]
    fn walking_in_is_seen_within_a_second() {
        let v = run(40, |t| room(t, (t >= 20).then(|| ((t - 20) * 2, 6, 14)), 1.0));
        let at = v.iter().position(|s| *s == Seen::Motion).unwrap();
        assert!((20..25).contains(&at), "seen at picture {at}");
        assert!(v[..20].iter().all(|s| *s == Seen::Still));
    }

    #[test]
    fn one_odd_picture_is_not_motion() {
        assert!(run(60, |t| room(t, (t == 30).then_some((10, 6, 14)), 1.0)).iter().all(|s| *s == Seen::Still));
    }

    #[test]
    fn light_switch_is_not_motion() {
        for to in [0.4, 0.6, 1.6, 2.2] {
            let v = run(80, |t| room(t, None, if t < 40 { 1.0 } else { to }));
            assert!(v.iter().all(|s| *s != Seen::Motion), "light x{to}");
            assert_eq!(v[40], Seen::Light);
        }
    }

    #[test]
    fn slow_daylight_is_not_motion() {
        assert!(run(600, |t| room(t, None, 1.0 + t as f32 / 1500.0)).iter().all(|s| *s == Seen::Still));
    }
}
