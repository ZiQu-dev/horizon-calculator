//! Experience, beacons, building shapes, chunks, fuel and item counts.

use crate::types::*;
use std::collections::HashMap;

/// The highest level `xp` takes.
const MAX_LEVEL: u64 = 100_000;
const MAX_RADIUS: u64 = 1000;
/// A furnace takes this many ticks of fuel per item; blast furnaces and smokers burn fuel
/// twice as fast as they cook twice as fast, so the fuel per item is the same.
const SMELT_TICKS: u64 = 200;
/// The fuels `fuel` lists when none is named.
pub const COMMON_FUELS: &[&str] = &[
    "minecraft:coal",
    "minecraft:coal_block",
    "minecraft:lava_bucket",
    "minecraft:blaze_rod",
    "minecraft:dried_kelp_block",
    "minecraft:oak_planks",
];

fn value(n: u64) -> Arg {
    Arg::Value(num(n as f64))
}

/// An amount with its stacks when it fills at least one.
fn amount(n: u64, stack: u32) -> Arg {
    // Unstackable items have no stacks to speak of.
    if stack <= 1 || n < u64::from(stack) {
        value(n)
    } else {
        Arg::Value(format!("{} ({})", num(n as f64), describe(n, stack)))
    }
}

/// Vanilla's points from level `level` to the next (`Player.getXpNeededForNextLevel`).
fn next_level_cost(level: u64) -> u64 {
    match level {
        30.. => 112 + (level - 30) * 9,
        15.. => 37 + (level - 15) * 5,
        _ => 7 + level * 2,
    }
}

/// All the points it takes to reach `level` from 0.
fn points_at(level: u64) -> u64 {
    let l = level;
    match l {
        0..=16 => l * l + 6 * l,
        // The positive terms first: unsigned, and 9l² < 325l at level 32.
        17..=31 => (5 * l * l + 720 - 81 * l) / 2,
        _ => (9 * l * l + 4440 - 325 * l) / 2,
    }
}

/// The points from level `from`, `progress` (0..1) into it, to level `to`.
pub fn experience(from: f64, progress: f32, to: f64) -> Reply {
    let (from, to) = (count(from)?, count(to)?);
    if from > MAX_LEVEL || to > MAX_LEVEL {
        return Err(CalcError::new("too_big"));
    }
    let into = (f64::from(progress.clamp(0.0, 1.0)) * next_level_cost(from) as f64).round() as u64;
    let have = points_at(from) + into;
    let points = points_at(to).saturating_sub(have);
    let mut lines = vec![Line::new(
        "xp",
        vec![
            Arg::Input(from.to_string()),
            Arg::Input(to.to_string()),
            value(points),
        ],
    )];
    if points > 0 {
        // A bottle o' enchanting gives 3 to 11 points, 7 on average.
        lines.push(Line::new("xp_bottles", vec![value(points.div_ceil(7))]));
    }
    Ok(lines)
}

/// The blocks of `beacons` separate pyramids of `level` layers, and the ingots they take.
pub fn beacon(level: f64, beacons: f64) -> Reply {
    let (level, beacons) = (count(level)?, count(beacons)?);
    if !(1..=4).contains(&level) {
        return Err(CalcError::new("beacon_level"));
    }
    if beacons == 0 || beacons > 100_000 {
        return Err(CalcError::new("too_big"));
    }
    let blocks: u64 = (1..=level).map(|i| (2 * i + 1).pow(2)).sum::<u64>() * beacons;
    Ok(vec![
        Line::new(
            "beacon",
            vec![
                Arg::Input(beacons.to_string()),
                Arg::Input(level.to_string()),
                amount(blocks, 64),
            ],
        ),
        Line::new("beacon_ingots", vec![amount(blocks * 9, 64)]),
    ])
}

fn block(coordinate: f64) -> Result<i64, CalcError> {
    if !coordinate.is_finite() || coordinate.abs() > 3e7 {
        return Err(CalcError::new("not_finite"));
    }
    Ok(coordinate.floor() as i64)
}

/// The blocks in the box between two corners, both included, as `/fill` counts them.
pub fn area(a: [f64; 3], b: [f64; 3]) -> Reply {
    let mut size = [0u64; 3];
    for i in 0..3 {
        size[i] = block(a[i])?.abs_diff(block(b[i])?) + 1;
    }
    let volume = size
        .iter()
        .try_fold(1u64, |all, side| all.checked_mul(*side))
        .filter(|volume| *volume <= 1_000_000_000_000)
        .ok_or(CalcError::new("too_big"))?;
    Ok(vec![Line::new(
        "area",
        vec![
            Arg::Input(format!("{}x{}x{}", size[0], size[1], size[2])),
            amount(volume, 64),
        ],
    )])
}

/// How far a column at squared distance `used` from the axis reaches: the largest `k` with
/// `used + k² <= limit`, -1 outside.
fn reach(limit: i64, used: i64) -> i64 {
    if used > limit {
        -1
    } else {
        (limit - used).isqrt()
    }
}

/// `(filled, outline)` blocks of a circle (`ball` false) or sphere of `radius` around a
/// centre block: a block is inside when its centre is within `radius + 0.5`, and on the
/// outline when a block beside it (edge or face) is outside.
fn shape_blocks(radius: i64, ball: bool) -> (u64, u64) {
    // (r + 0.5)² floored; squared distances between block centres are whole numbers.
    let limit = radius * radius + radius;
    let rows = if ball { radius } else { 0 };
    let (mut filled, mut inner) = (0u64, 0u64);
    for x in -radius..=radius {
        for y in -rows..=rows {
            let depth = |x: i64, y: i64| reach(limit, x * x + y * y);
            let own = depth(x, y);
            if own < 0 {
                continue;
            }
            filled += 2 * own as u64 + 1;
            let mut covered = (own - 1).min(depth(x - 1, y)).min(depth(x + 1, y));
            if ball {
                covered = covered.min(depth(x, y - 1)).min(depth(x, y + 1));
            }
            if covered >= 0 {
                inner += 2 * covered as u64 + 1;
            }
        }
    }
    (filled, filled - inner)
}

pub fn shape(radius: f64, ball: bool) -> Reply {
    let radius = count(radius)?;
    if radius > MAX_RADIUS {
        return Err(CalcError::new("too_big"));
    }
    let (filled, outline) = shape_blocks(radius as i64, ball);
    Ok(vec![Line::new(
        if ball { "sphere" } else { "circle" },
        vec![
            Arg::Input(radius.to_string()),
            amount(outline, 64),
            amount(filled, 64),
        ],
    )])
}

/// The chunk, the place in it and the region file of the block at `x`, `z`.
pub fn chunk(x: f64, z: f64) -> Reply {
    let (x, z) = (block(x)?, block(z)?);
    let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
    Ok(vec![
        Line::new(
            "chunk",
            vec![
                Arg::Input(format!("{x} {z}")),
                Arg::Value(format!("{cx} {cz}")),
                Arg::Value(format!("{} {}", x.rem_euclid(16), z.rem_euclid(16))),
            ],
        ),
        Line::new(
            "region",
            vec![Arg::Value(format!(
                "r.{}.{}.mca",
                cx.div_euclid(32),
                cz.div_euclid(32)
            ))],
        ),
    ])
}

/// The fuel it takes to smelt `items`. `burn` gives a fuel's burn time in ticks; `named` is
/// the player's choice, else the common fuels are listed.
pub fn fuel(
    items: f64,
    input: &str,
    named: Option<&str>,
    burn: &dyn Fn(&str) -> Option<u32>,
    stack_size: &dyn Fn(&str) -> u32,
) -> Reply {
    let items = count(items)?;
    let fuels: Vec<&str> = match named {
        Some(id) => vec![id],
        None => COMMON_FUELS.to_vec(),
    };
    let mut lines = vec![Line::new("fuel_header", vec![Arg::Input(input.to_owned())])];
    for id in fuels {
        let Some(ticks) = burn(id).filter(|ticks| *ticks > 0) else {
            if named.is_some() {
                return Err(CalcError::with("not_fuel", id));
            }
            continue;
        };
        let needed = (items * SMELT_TICKS).div_ceil(u64::from(ticks));
        lines.push(Line::new(
            "fuel_row",
            vec![Arg::Item(id.to_owned()), amount(needed, stack_size(id))],
        ));
    }
    Ok(lines)
}

/// How many of `item` the player carries: all told, and how many of those sit in shulker
/// boxes and bundles.
pub fn carried(
    item: &str,
    loose: &HashMap<String, u64>,
    all: &HashMap<String, u64>,
    stack_size: u32,
) -> Reply {
    let total = all.get(item).copied().unwrap_or(0);
    let packed = total.saturating_sub(loose.get(item).copied().unwrap_or(0));
    let mut lines = vec![Line::new(
        "count",
        vec![Arg::Item(item.to_owned()), amount(total, stack_size)],
    )];
    if packed > 0 {
        lines.push(Line::new("count_packed", vec![amount(packed, stack_size)]));
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(reply: Reply) -> Vec<(&'static str, Vec<String>)> {
        reply
            .unwrap()
            .into_iter()
            .map(|line| {
                let args = line
                    .args
                    .into_iter()
                    .map(|arg| match arg {
                        Arg::Input(t) | Arg::Value(t) | Arg::Item(t) => t,
                    })
                    .collect();
                (line.key, args)
            })
            .collect()
    }

    #[test]
    fn experience_matches_the_known_vanilla_totals() {
        // Level 30 is 1,395 points from nothing, level 50 is 5,345.
        assert_eq!(values(experience(0.0, 0.0, 30.0))[0].1[2], "1,395");
        assert_eq!(values(experience(0.0, 0.0, 50.0))[0].1[2], "5,345");
        assert_eq!(values(experience(0.0, 0.0, 30.0))[1].1[0], "200");
        // Halfway through level 0 (7 points, 4 held) to level 1.
        assert_eq!(values(experience(0.0, 0.5, 1.0))[0].1[2], "3");
        assert_eq!(values(experience(30.0, 0.0, 10.0)).len(), 1);
    }

    #[test]
    fn the_closed_form_agrees_with_adding_level_after_level() {
        let mut total = 0;
        for level in 0..200 {
            assert_eq!(points_at(level), total, "level {level}");
            total += next_level_cost(level);
        }
    }

    #[test]
    fn beacon_pyramids() {
        for (level, blocks) in [(1, "9"), (2, "34"), (3, "83"), (4, "164")] {
            let got = values(beacon(f64::from(level), 1.0));
            assert!(got[0].1[2].starts_with(blocks), "{got:?}");
        }
        assert_eq!(values(beacon(4.0, 2.0))[1].1[0], "2,952 (1 SB + 19 st + 8)");
        assert_eq!(beacon(5.0, 1.0).unwrap_err().key, "beacon_level");
    }

    #[test]
    fn a_box_includes_both_corners() {
        let got = values(area([0.0, 64.0, 0.0], [-1.0, 64.0, 9.5]));
        assert_eq!(got[0].1, ["2x1x10", "20"]);
        assert_eq!(area([0.0; 3], [3e7; 3]).unwrap_err().key, "too_big");
    }

    #[test]
    fn shapes_match_a_block_by_block_count() {
        for ball in [false, true] {
            for r in 0..12i64 {
                let inside = |x: i64, y: i64, z: i64| {
                    let d = ((x * x + y * y + z * z) as f64).sqrt();
                    d <= r as f64 + 0.5 && (ball || y == 0)
                };
                let (mut filled, mut outline) = (0, 0);
                for x in -r..=r {
                    for y in -r..=r {
                        for z in -r..=r {
                            if !inside(x, y, z) {
                                continue;
                            }
                            filled += 1;
                            let mut open = !inside(x - 1, y, z)
                                || !inside(x + 1, y, z)
                                || !inside(x, y, z - 1)
                                || !inside(x, y, z + 1);
                            if ball {
                                open |= !inside(x, y - 1, z) || !inside(x, y + 1, z);
                            }
                            outline += u64::from(open);
                        }
                    }
                }
                assert_eq!(
                    shape_blocks(r, ball),
                    (filled, outline),
                    "r {r} ball {ball}"
                );
            }
        }
    }

    #[test]
    fn the_largest_sphere_is_still_quick_to_count() {
        let (filled, outline) = shape_blocks(1000, true);
        assert!(outline < filled && filled > 4_000_000_000);
    }

    #[test]
    fn chunks_and_regions_floor_below_zero() {
        let got = values(chunk(-1.0, 512.0));
        assert_eq!(got[0].1, ["-1 512", "-1 32", "15 0"]);
        assert_eq!(got[1].1, ["r.-1.1.mca"]);
    }

    #[test]
    fn fuel_rounds_up_and_skips_what_does_not_burn() {
        let burn = |id: &str| match id {
            "minecraft:coal" => Some(1600),
            "minecraft:lava_bucket" => Some(20_000),
            _ => None,
        };
        let got = values(fuel(65.0, "65", None, &burn, &|_| 64));
        assert_eq!(got.len(), 3);
        assert_eq!(got[1].1, ["minecraft:coal", "9"]);
        assert_eq!(got[2].1, ["minecraft:lava_bucket", "1"]);
        let error = fuel(1.0, "1", Some("minecraft:dirt"), &burn, &|_| 64).unwrap_err();
        assert_eq!(error.key, "not_fuel");
    }

    #[test]
    fn carried_items_say_how_many_are_packed_away() {
        let loose = HashMap::from([("minecraft:stone".to_owned(), 10)]);
        let all = HashMap::from([("minecraft:stone".to_owned(), 138)]);
        let got = values(carried("minecraft:stone", &loose, &all, 64));
        assert_eq!(got[0].1[1], "138 (2 st + 10)");
        assert_eq!(got[1].1[0], "128 (2 st)");
        assert_eq!(values(carried("minecraft:dirt", &loose, &all, 64)).len(), 1);
    }
}
