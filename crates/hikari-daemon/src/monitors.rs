//! Choosing the monitor for "switch monitors", "move to the left screen" and
//! the like.

use hikari_core::ipc::{MoveTarget, Screen};

/// The monitor `target` names, seen from `current` (where the HUD is, or
/// would open). `Here` is not handled: it needs the pointer.
pub fn pick(screens: &[Screen], current: Option<&Screen>, target: MoveTarget) -> Result<Screen, String> {
    let mut order: Vec<&Screen> = screens.iter().collect();
    order.sort_by_key(|s| (s.x, s.y));
    if order.is_empty() {
        return Err("I can't see any monitors.".into());
    }
    let centre = |s: &Screen| s.x as i64 + s.width_px as i64 / 2;
    let at = current.and_then(|c| order.iter().position(|s| s.id == c.id));
    let only_one = order.len() == 1;
    let found = match target {
        MoveTarget::Next | MoveTarget::Here => {
            if only_one {
                return Err("There's only one monitor.".into());
            }
            Some(order[at.map_or(0, |i| (i + 1) % order.len())])
        }
        MoveTarget::Left | MoveTarget::Right => {
            if only_one {
                return Err("There's only one monitor.".into());
            }
            let from = current.map_or(i64::MIN / 2, centre);
            let side = |s: &&&Screen| if target == MoveTarget::Left { centre(s) < from } else { centre(s) > from };
            let nearest = order.iter().filter(side).min_by_key(|s| (centre(s) - from).abs()).copied();
            if nearest.is_none() {
                let side = if target == MoveTarget::Left { "left" } else { "right" };
                return Err(format!("There's no monitor to the {side}."));
            }
            nearest
        }
        MoveTarget::Number(n) => match (n as usize).checked_sub(1).and_then(|i| order.get(i)) {
            Some(s) => Some(*s),
            _ if only_one => return Err("There's only one monitor.".into()),
            _ => return Err(format!("There are only {} monitors.", order.len())),
        },
        MoveTarget::Internal => order.iter().find(|s| s.internal).copied(),
        MoveTarget::External => {
            // Prefer one the HUD is not already on.
            let external = || order.iter().filter(|s| !s.internal);
            external().find(|s| Some(s.id.as_str()) != current.map(|c| c.id.as_str())).or(external().next()).copied()
        }
    };
    found.cloned().ok_or_else(|| match target {
        MoveTarget::Internal => "I can't find a laptop screen.".into(),
        _ => "There's no external monitor.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(id: &str, x: i32, width: u32, internal: bool) -> Screen {
        Screen {
            id: id.into(),
            connector: id.into(),
            label: id.into(),
            internal,
            x,
            y: 0,
            width_px: width,
            height_px: 1080,
            scale: 1.0,
            refresh_mhz: 60_000,
        }
    }

    fn desk() -> Vec<Screen> {
        // Listed out of order on purpose: the laptop on the left, a 4K monitor right.
        vec![screen("DP-1", 1920, 3840, false), screen("eDP-1", 0, 1920, true)]
    }

    #[test]
    fn next_goes_round() {
        let s = desk();
        assert_eq!(pick(&s, Some(&s[1]), MoveTarget::Next).unwrap().id, "DP-1");
        assert_eq!(pick(&s, Some(&s[0]), MoveTarget::Next).unwrap().id, "eDP-1");
        // Not knowing where it is, start from the left.
        assert_eq!(pick(&s, None, MoveTarget::Next).unwrap().id, "eDP-1");
    }

    #[test]
    fn sides_numbers_and_kinds() {
        let s = desk();
        assert_eq!(pick(&s, Some(&s[1]), MoveTarget::Right).unwrap().id, "DP-1");
        assert_eq!(pick(&s, Some(&s[0]), MoveTarget::Left).unwrap().id, "eDP-1");
        assert_eq!(pick(&s, Some(&s[1]), MoveTarget::Left).unwrap_err(), "There's no monitor to the left.");
        assert_eq!(pick(&s, None, MoveTarget::Number(1)).unwrap().id, "eDP-1");
        assert_eq!(pick(&s, None, MoveTarget::Number(2)).unwrap().id, "DP-1");
        assert_eq!(pick(&s, None, MoveTarget::Number(3)).unwrap_err(), "There are only 2 monitors.");
        assert_eq!(pick(&s, None, MoveTarget::Internal).unwrap().id, "eDP-1");
        assert_eq!(pick(&s, Some(&s[1]), MoveTarget::External).unwrap().id, "DP-1");
    }

    #[test]
    fn one_monitor_says_so() {
        let s = vec![screen("eDP-1", 0, 1920, true)];
        assert_eq!(pick(&s, Some(&s[0]), MoveTarget::Next).unwrap_err(), "There's only one monitor.");
        assert_eq!(pick(&s, None, MoveTarget::External).unwrap_err(), "There's no external monitor.");
        assert_eq!(pick(&s, None, MoveTarget::Number(2)).unwrap_err(), "There's only one monitor.");
    }
}
