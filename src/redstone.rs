//! Redstone timing and comparator helpers: hopper clocks, repeater delays and the
//! fewest items that give each comparator signal.

use crate::types::*;

/// A hopper pair passes at most this many items (256 s).
const CLOCK_MAX_ITEMS: f64 = 320.0;
/// Repeater delays above this many ticks are refused.
const REPEATER_MAX_TICKS: f64 = 1e9;

/// Containers a comparator reads, with their slot counts. Crafter is left out on purpose:
/// its real signal counts filled and disabled slots.
pub const CONTAINERS: &[(&str, u32)] = &[
    ("chest", 27),
    ("barrel", 27),
    ("trapped_chest", 27),
    ("shulker_box", 27),
    ("double_chest", 54),
    ("dropper", 9),
    ("dispenser", 9),
    ("hopper", 5),
    ("hopper_minecart", 5),
    ("brewing_stand", 5),
    ("furnace", 3),
    ("blast_furnace", 3),
    ("smoker", 3),
];

/// Items per hopper clock period: the time rounded up to whole items, each taking 0.8 s.
pub fn hopper_clock(seconds: f64, input: &str) -> Reply {
    if seconds.is_nan() || seconds <= 0.0 {
        return Err(CalcError::new("bad_time"));
    }
    // A time too short to round to an item still needs one item.
    let items = (seconds * 1.25 - 1e-9).ceil().max(1.0);
    if items > CLOCK_MAX_ITEMS {
        return Err(CalcError::new("clock_too_long"));
    }
    let period = items * 0.8;
    Ok(vec![Line::new(
        "hopper_clock",
        vec![
            Arg::Input(input.to_owned()),
            Arg::Value(num(items)),
            Arg::Value(num(period)),
        ],
    )])
}

/// Repeaters for a delay: one redstone tick is 0.1 s, a repeater holds up to 4 ticks.
pub fn repeater(seconds: f64, input: &str) -> Reply {
    if seconds.is_nan() || seconds <= 0.0 {
        return Err(CalcError::new("bad_time"));
    }
    // A delay too short to round to a tick still needs one tick.
    let ticks_f = (seconds * 10.0 - 1e-9).ceil().max(1.0);
    if ticks_f > REPEATER_MAX_TICKS {
        return Err(CalcError::new("not_finite"));
    }
    let ticks = ticks_f as u64;
    let repeaters = ticks.div_ceil(4);
    let last = ticks - 4 * (repeaters - 1);
    let delay = ticks as f64 / 10.0;
    Ok(vec![Line::new(
        "repeaters",
        vec![
            Arg::Input(input.to_owned()),
            Arg::Value(num(repeaters as f64)),
            Arg::Value(num(last as f64)),
            Arg::Value(num(delay)),
        ],
    )])
}

/// The fewest items giving `signal` in a container holding `total` items (stack size times
/// slots), or None. The signal is 0 for no items and 1 + floor(14n/total) otherwise.
fn fewest_items(signal: u64, total: u64) -> Option<u64> {
    if signal == 0 {
        return Some(0);
    }
    // floor(14n/total) == signal-1  <=>  (signal-1)*total <= 14n < signal*total
    let low = ((signal - 1) * total).div_ceil(14).max(1);
    (low <= total && 14 * low < signal * total).then_some(low)
}

/// For each stack size 64, 16 and 1: the fewest items that give a comparator `signal`.
pub fn signal_to_items(container: &str, signal: f64) -> Reply {
    let bare = container.strip_prefix("minecraft:").unwrap_or(container);
    let Some(&(name, slots)) = CONTAINERS.iter().find(|entry| entry.0 == bare) else {
        return Err(CalcError::with("unknown_container", container));
    };
    let rounded = signal.round();
    if !signal.is_finite() || (signal - rounded).abs() > 1e-6 || !(0.0..=15.0).contains(&rounded) {
        return Err(CalcError::new("signal_range"));
    }
    let wanted = rounded as u64;

    let mut lines = vec![Line::new(
        "signal_header",
        vec![Arg::Value(wanted.to_string()), Arg::Input(name.to_owned())],
    )];
    for stack in [64u32, 16, 1] {
        let total = u64::from(stack) * u64::from(slots);
        let value = match fewest_items(wanted, total) {
            None => "-".to_owned(),
            Some(n) => {
                let mut text = num(n as f64);
                if n >= u64::from(stack) && stack > 1 {
                    text.push_str(&format!(" ({})", describe(n, stack)));
                }
                text
            }
        };
        lines.push(Line::new(
            "signal_row",
            vec![Arg::Value(stack.to_string()), Arg::Value(value)],
        ));
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{describe, num};

    fn values(line: &Line) -> Vec<String> {
        line.args
            .iter()
            .map(|arg| match arg {
                Arg::Input(s) | Arg::Value(s) | Arg::Item(s) => s.clone(),
            })
            .collect()
    }

    fn lines(reply: Reply) -> Vec<Line> {
        reply.expect("expected a reply")
    }

    /// The comparator formula from the spec, written out in full.
    fn brute_signal(n: u64, total: u64) -> u64 {
        if n == 0 { 0 } else { 1 + 14 * n / total }
    }

    #[test]
    fn hopper_clock_hand_values() {
        // 1 s * 1.25 = 1.25 -> 2 items -> 1.6 s period
        let one = lines(hopper_clock(1.0, "1")).remove(0);
        assert_eq!(one.key, "hopper_clock");
        assert_eq!(values(&one), ["1", "2", "1.6"]);
        // 0.8 s * 1.25 = 1 item exactly -> 0.8 s
        assert_eq!(
            values(&lines(hopper_clock(0.8, "0.8"))[0]),
            ["0.8", "1", "0.8"]
        );
        // 4 s * 1.25 = 5 items -> 4 s
        assert_eq!(values(&lines(hopper_clock(4.0, "4"))[0]), ["4", "5", "4"]);
    }

    #[test]
    fn hopper_clock_rejects_bad_times_and_long_clocks() {
        assert_eq!(hopper_clock(0.0, "0"), Err(CalcError::new("bad_time")));
        assert_eq!(hopper_clock(-2.0, "-2"), Err(CalcError::new("bad_time")));
        assert_eq!(hopper_clock(f64::NAN, "x"), Err(CalcError::new("bad_time")));
        // 256 s is exactly 320 items; 256.01 s needs 321
        assert_eq!(
            values(&lines(hopper_clock(256.0, "256"))[0]),
            ["256", "320", "256"]
        );
        assert_eq!(
            hopper_clock(256.01, "256.01"),
            Err(CalcError::new("clock_too_long"))
        );
    }

    #[test]
    fn repeater_hand_values() {
        // 0.1 s = 1 tick -> 1 repeater on 1 tick
        assert_eq!(
            values(&lines(repeater(0.1, "0.1"))[0]),
            ["0.1", "1", "1", "0.1"]
        );
        // 0.5 s = 5 ticks -> 2 repeaters, the last on 1 tick
        assert_eq!(
            values(&lines(repeater(0.5, "0.5"))[0]),
            ["0.5", "2", "1", "0.5"]
        );
        // 1 s = 10 ticks -> 3 repeaters, the last on 2 ticks
        assert_eq!(values(&lines(repeater(1.0, "1"))[0]), ["1", "3", "2", "1"]);
        // 1.3 s = 13 ticks -> 4 repeaters, the last on 1 tick
        assert_eq!(
            values(&lines(repeater(1.3, "1.3"))[0]),
            ["1.3", "4", "1", "1.3"]
        );
    }

    #[test]
    fn repeater_rejects_bad_times_and_huge_delays() {
        assert_eq!(repeater(0.0, "0"), Err(CalcError::new("bad_time")));
        assert_eq!(repeater(-1.0, "-1"), Err(CalcError::new("bad_time")));
        // 1e8 s = 1e9 ticks: 250,000,000 repeaters, the last on 4 ticks
        assert_eq!(
            values(&lines(repeater(1e8, "1e8"))[0]),
            ["1e8", "250,000,000", "4", "100,000,000"]
        );
        assert_eq!(repeater(1e8 + 1.0, "x"), Err(CalcError::new("not_finite")));
    }

    #[test]
    fn signal_to_items_matches_brute_force_for_every_container_stack_and_signal() {
        for &(name, slots) in CONTAINERS {
            for stack in [64u32, 16, 1] {
                let total = u64::from(stack) * u64::from(slots);
                for signal in 0..=15u64 {
                    let expected_value =
                        match (0..=total).find(|&n| brute_signal(n, total) == signal) {
                            None => "-".to_owned(),
                            Some(n) => {
                                let mut text = num(n as f64);
                                if n >= u64::from(stack) && stack > 1 {
                                    text.push_str(&format!(" ({})", describe(n, stack)));
                                }
                                text
                            }
                        };
                    let reply = lines(signal_to_items(name, signal as f64));
                    assert_eq!(reply.len(), 4, "{name} signal {signal}");
                    assert_eq!(reply[0].key, "signal_header");
                    assert_eq!(values(&reply[0]), [signal.to_string(), name.to_owned()]);
                    let row = match stack {
                        64 => 1,
                        16 => 2,
                        _ => 3,
                    };
                    assert_eq!(reply[row].key, "signal_row");
                    assert_eq!(
                        values(&reply[row]),
                        [stack.to_string(), expected_value],
                        "{name} stack {stack} signal {signal}"
                    );
                }
            }
        }
    }

    #[test]
    fn signal_to_items_hand_values() {
        // chest: 27 slots. Signal 15 at stack 64 needs all 1728 items (1 shulker box).
        let chest = lines(signal_to_items("chest", 15.0));
        assert_eq!(values(&chest[1]), ["64", "1,728 (1 SB)"]);
        assert_eq!(values(&chest[2]), ["16", "432 (1 SB)"]);
        assert_eq!(values(&chest[3]), ["1", "27"]);
        // Signal 8 with single items: floor(14n/27) = 7 first at n = 14
        assert_eq!(
            values(&lines(signal_to_items("chest", 8.0))[3]),
            ["1", "14"]
        );
        // hopper: 5 slots. Signal 15 at stack 64 is 320 items (5 stacks)
        let hopper = lines(signal_to_items("hopper", 15.0));
        assert_eq!(values(&hopper[1]), ["64", "320 (5 st)"]);
        assert_eq!(values(&hopper[2]), ["16", "80 (5 st)"]);
        // furnace with 1-item stacks has 3 slots: signal 1 can never happen
        let furnace = lines(signal_to_items("furnace", 1.0));
        assert_eq!(values(&furnace[1]), ["64", "1"]);
        assert_eq!(values(&furnace[3]), ["1", "-"]);
        // signal 0 is always an empty container
        assert_eq!(
            values(&lines(signal_to_items("hopper", 0.0))[1]),
            ["64", "0"]
        );
    }

    #[test]
    fn signal_to_items_accepts_prefix_and_refuses_bad_input() {
        let prefixed = lines(signal_to_items("minecraft:chest", 1.0));
        assert_eq!(values(&prefixed[0]), ["1", "chest"]);
        assert_eq!(
            signal_to_items("crafter", 1.0),
            Err(CalcError::with("unknown_container", "crafter"))
        );
        assert_eq!(
            signal_to_items("minecraft:crafter", 1.0),
            Err(CalcError::with("unknown_container", "minecraft:crafter"))
        );
        assert_eq!(
            signal_to_items("chest", 16.0),
            Err(CalcError::new("signal_range"))
        );
        assert_eq!(
            signal_to_items("chest", -1.0),
            Err(CalcError::new("signal_range"))
        );
        assert_eq!(
            signal_to_items("chest", 2.5),
            Err(CalcError::new("signal_range"))
        );
    }
}
