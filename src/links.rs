//! Linked channels (e.g. a stereo pair): a change to one member of a group is copied to the others.
//!
//! The unit keeps links itself, as a link mask per channel in its preset image (+22 inputs,
//! +72 outputs): a channel on its own has its own bit, the main channel of a group has every
//! member's bit, the other members have 0. Linking is CHANNEL_COPY [main, member] + LINK
//! [main, mask] + LINK [member, 0], then a read of the unit. This program also sends every
//! change to each member, so linked channels stay equal whether or not the unit mirrors them.
//! Groups are kept per kind (inputs with inputs, outputs with outputs).
//! Channel numbers: 0..3 = In A..D, 4..7 = Out 1..4. `links[ch]` is the group id, 0 = not linked.
//!
//! What follows the link: level, mute, polarity and gate (inputs); level, mute, polarity, EQ,
//! crossover and dynamics (outputs). Name and routing stay per channel.
//! Delay is special (hardware-tested): the unit itself copies every delay write on a linked
//! output to the other members, but linking does not copy it (each side may keep its own until
//! one of them is changed). `mirror_delay` makes this program's state do the same.

use crate::model::DspState;
use serde_json::Value;

pub type Links = [u8; 8];

pub const IN_KEYS: [&str; 4] = ["gain_db", "mute", "phase_invert", "gate"];
pub const OUT_KEYS: [&str; 7] = ["gain_db", "mute", "phase_invert", "lowcut", "highcut", "peq", "comp"];

fn kind(ch: usize) -> (usize, &'static str, &'static [&'static str]) {
    if ch < 4 {
        (0, "inputs", &IN_KEYS)
    } else {
        (4, "outputs", &OUT_KEYS)
    }
}

/// The channels linked with `ch` (including `ch`), or just `[ch]`.
pub fn members(links: &Links, ch: usize) -> Vec<usize> {
    let g = links[ch];
    if g == 0 {
        return vec![ch];
    }
    let (base, _, _) = kind(ch);
    (base..base + 4).filter(|&c| links[c] == g).collect()
}

/// Link `b` to `a`'s group (making one if needed). Both must be the same kind.
#[cfg(test)]
pub fn join(links: &mut Links, a: usize, b: usize) -> Result<(), String> {
    if a >= 8 || b >= 8 || a == b {
        return Err("pick two different channels".into());
    }
    if (a < 4) != (b < 4) {
        return Err("only inputs with inputs, or outputs with outputs, can be linked".into());
    }
    leave(links, b);
    if links[a] == 0 {
        let used: Vec<u8> = links.to_vec();
        links[a] = (1..=8u8).find(|g| !used.contains(g)).unwrap_or(1);
    }
    links[b] = links[a];
    Ok(())
}

/// Take `ch` out of its group; a group left with one channel is dissolved.
#[cfg(test)]
pub fn leave(links: &mut Links, ch: usize) {
    let g = links[ch];
    if g == 0 {
        return;
    }
    links[ch] = 0;
    let rest: Vec<usize> = (0..8).filter(|&c| links[c] == g).collect();
    if rest.len() == 1 {
        links[rest[0]] = 0;
    }
}

fn leaves(v: &Value, path: String, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                leaves(x, format!("{path}/{k}"), out);
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                leaves(x, format!("{path}/{i}"), out);
            }
        }
        _ => out.push(path),
    }
}

/// Copy every linked setting that changed between `before` and `after` on some (not all)
/// members of a group to the other members. When every member changed (a whole snapshot was
/// loaded, an undo), nothing is forced.
pub fn sync(before: &DspState, after: &mut DspState, links: &Links) -> bool {
    if links.iter().all(|&g| g == 0) {
        return false;
    }
    let (Ok(bv), Ok(mut av)) = (serde_json::to_value(before), serde_json::to_value(&*after)) else {
        return false;
    };
    let mut changed_any = false;
    let mut done = [false; 9];
    for ch in 0..8 {
        let g = links[ch] as usize;
        if g == 0 || done[g] {
            continue;
        }
        done[g] = true;
        let group = members(links, ch);
        if group.len() < 2 {
            continue;
        }
        let (base, list, keys) = kind(ch);
        let mut paths = Vec::new();
        for key in keys {
            if let Some(v) = bv.pointer(&format!("/{list}/{}/{key}", group[0] - base)) {
                leaves(v, format!("/{key}"), &mut paths);
            }
        }
        for path in paths {
            let at = |v: &Value, c: usize| v.pointer(&format!("/{list}/{}{path}", c - base)).cloned();
            let changed: Vec<usize> = group.iter().copied().filter(|&c| at(&bv, c) != at(&av, c)).collect();
            if changed.is_empty() || changed.len() == group.len() {
                continue;
            }
            let Some(new) = at(&av, changed[0]) else { continue };
            for &c in &group {
                if let Some(slot) = av.pointer_mut(&format!("/{list}/{}{path}", c - base)) {
                    if *slot != new {
                        *slot = new.clone();
                        changed_any = true;
                    }
                }
            }
        }
    }
    if changed_any {
        if let Ok(s) = serde_json::from_value(av) {
            *after = s;
            return true;
        }
    }
    false
}

/// What the unit does with a delay write on a linked output: every member of the group gets the
/// new value. Several members changed at once to different values: the first one wins (this
/// program then sends that value to all of them, so the unit ends the same). Returns whether
/// anything was changed.
pub fn mirror_delay(before: &DspState, after: &mut DspState, links: &Links) -> bool {
    let mut changed_any = false;
    let mut done = [false; 9];
    for ch in 4..8 {
        let g = links[ch] as usize;
        if g == 0 || done[g] {
            continue;
        }
        done[g] = true;
        let group = members(links, ch);
        let Some(&first) = group.iter().find(|&&c| before.outputs[c - 4].delay_ms != after.outputs[c - 4].delay_ms) else { continue };
        let v = after.outputs[first - 4].delay_ms;
        for &c in &group {
            if after.outputs[c - 4].delay_ms != v {
                after.outputs[c - 4].delay_ms = v;
                changed_any = true;
            }
        }
    }
    changed_any
}

/// Make every other member of `ch`'s group equal to `ch` in the linked settings.
pub fn copy_from(s: &mut DspState, links: &Links, ch: usize) {
    let (base, list, keys) = kind(ch);
    let Ok(mut v) = serde_json::to_value(&*s) else { return };
    for c in members(links, ch) {
        if c == ch {
            continue;
        }
        for key in keys {
            let src = v.pointer(&format!("/{list}/{}/{key}", ch - base)).cloned();
            if let (Some(src), Some(dst)) = (src, v.pointer_mut(&format!("/{list}/{}/{key}", c - base))) {
                *dst = src;
            }
        }
    }
    if let Ok(n) = serde_json::from_value(v) {
        *s = n;
    }
}

/// Group ids from the unit's link masks (inputs, then outputs).
pub fn from_masks(s: &DspState) -> Links {
    let mut lk = [0u8; 8];
    let mut next = 1u8;
    for (base, masks) in [(0usize, s.inputs.iter().map(|i| i.link_mask).collect::<Vec<_>>()), (4, s.outputs.iter().map(|o| o.link_mask).collect())] {
        for (c, &m) in masks.iter().enumerate() {
            if m.count_ones() > 1 && m & (1 << c) != 0 {
                for b in 0..4 {
                    if m & (1 << b) != 0 && lk[base + b] == 0 {
                        lk[base + b] = next;
                    }
                }
                next += 1;
            }
        }
    }
    // a group the masks left with one channel is no group
    for g in 1..next {
        if lk.iter().filter(|&&x| x == g).count() < 2 {
            for x in lk.iter_mut().filter(|x| **x == g) {
                *x = 0;
            }
        }
    }
    lk
}

/// The main channel of `ch`'s group on the unit (the one whose mask holds every member).
pub fn main_of(masks: &[u8; 4], c: usize) -> usize {
    (0..4).find(|&m| masks[m].count_ones() > 1 && masks[m] & (1 << c) != 0).unwrap_or(c)
}

/// Masks after taking channel `c` (0..3 within its kind) out of its group.
pub fn mask_leave(masks: &mut [u8; 4], c: usize) {
    let main = main_of(masks, c);
    let group = if main == c && masks[c].count_ones() <= 1 { 1 << c } else { masks[main] };
    let rest = group & !(1 << c);
    masks[c] = 1 << c;
    if rest == 0 {
        return;
    }
    if rest.count_ones() == 1 {
        let only = rest.trailing_zeros() as usize;
        masks[only] = 1 << only;
    } else {
        // the lowest remaining member becomes (or stays) the main
        let new_main = if main != c { main } else { rest.trailing_zeros() as usize };
        for b in 0..4 {
            if rest & (1 << b) != 0 {
                masks[b] = if b == new_main { rest } else { 0 };
            }
        }
    }
}

/// Masks after adding channel `b` to `a`'s group (`a`'s main stays the main).
pub fn mask_join(masks: &mut [u8; 4], a: usize, b: usize) {
    mask_leave(masks, b);
    let main = main_of(masks, a);
    let group = if masks[main].count_ones() > 1 { masks[main] } else { 1 << a };
    masks[main] = group | 1 << b;
    masks[b] = 0;
}

pub fn label(ch: usize) -> String {
    if ch < 4 {
        format!("In {}", ["A", "B", "C", "D"][ch])
    } else {
        format!("Out {}", ch - 3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_pair_follows() {
        let mut links = [0u8; 8];
        join(&mut links, 4, 5).unwrap();
        let before = DspState::default();
        let mut after = before.clone();
        after.outputs[0].gain_db = -6.0;
        after.outputs[0].peq[2].gain_db = 3.0;
        after.outputs[0].delay_ms = 1.0;
        assert!(sync(&before, &mut after, &links));
        assert_eq!(after.outputs[1].gain_db, -6.0);
        assert_eq!(after.outputs[1].peq[2].gain_db, 3.0);
        assert_eq!(after.outputs[1].delay_ms, 0.0, "sync itself leaves delay alone");
        assert!(mirror_delay(&before, &mut after, &links));
        assert_eq!(after.outputs[1].delay_ms, 1.0, "the unit copies a delay write to the linked output");
        assert_eq!(after.outputs[2].delay_ms, 0.0);
        // several at once, different values: the first changed one wins
        let mut many = before.clone();
        many.outputs[0].delay_ms = 1.0;
        many.outputs[1].delay_ms = 2.0;
        many.outputs[2].delay_ms = 0.5;
        mirror_delay(&before, &mut many, &links);
        assert_eq!([many.outputs[0].delay_ms, many.outputs[1].delay_ms, many.outputs[2].delay_ms], [1.0, 1.0, 0.5]);
        assert_eq!(after.outputs[2].gain_db, before.outputs[2].gain_db);
        // both changed (snapshot): nothing forced
        let mut both = before.clone();
        both.outputs[0].gain_db = -1.0;
        both.outputs[1].gain_db = -2.0;
        sync(&before, &mut both, &links);
        assert_eq!((both.outputs[0].gain_db, both.outputs[1].gain_db), (-1.0, -2.0));
        leave(&mut links, 5);
        assert_eq!(links, [0; 8]);
        assert!(join(&mut links, 0, 4).is_err());
    }

    #[test]
    fn unit_masks() {
        let mut m = [1u8, 2, 4, 8];
        mask_join(&mut m, 0, 1);
        assert_eq!(m, [3, 0, 4, 8]);
        mask_join(&mut m, 1, 2);
        assert_eq!(m, [7, 0, 0, 8]);
        mask_leave(&mut m, 0);
        assert_eq!(m, [1, 6, 0, 8]);
        mask_leave(&mut m, 2);
        assert_eq!(m, [1, 2, 4, 8]);
        let mut s = DspState::default();
        s.outputs[0].link_mask = 3;
        s.outputs[1].link_mask = 0;
        let lk = from_masks(&s);
        assert_eq!(&lk[4..], &[1, 1, 0, 0]);
        assert_eq!(&lk[..4], &[0, 0, 0, 0]);
    }
}
