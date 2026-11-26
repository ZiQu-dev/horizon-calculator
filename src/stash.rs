//! Remembered containers of one world (SPEC2 section B): what the player saw in chests, barrels,
//! shulker boxes and ender chests, and the file it is kept in. Pure: `std` only.

use std::collections::BTreeMap;

/// Most containers kept; beyond this the entry with the oldest `seen` is evicted.
pub const MAX_CONTAINERS: usize = 2000;

const ENDER_CHEST: &str = "minecraft:ender_chest";

/// Where a container is: its dimension (empty for the ender chest) and block position.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
    pub dimension: String,
    pub pos: [i32; 3],
}

/// A container as last seen.
#[derive(Clone, Debug, PartialEq)]
pub struct Container {
    pub block: String,
    pub items: BTreeMap<String, u64>,
    /// Unix seconds.
    pub seen: u64,
}

/// A container holding some amount of the searched item.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub spot: Spot,
    pub block: String,
    pub count: u64,
    pub seen: u64,
}

/// The remembered containers of one world.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stash {
    pub containers: BTreeMap<Spot, Container>,
}

/// Whether a block id is something that holds items the player can look into.
pub fn is_storage(block: &str) -> bool {
    let Some(name) = block.strip_prefix("minecraft:") else {
        return false;
    };
    matches!(
        name,
        "chest"
            | "trapped_chest"
            | "ender_chest"
            | "barrel"
            | "hopper"
            | "dispenser"
            | "dropper"
            | "shulker_box"
    ) || name.ends_with("_shulker_box")
        || name.ends_with("_chest")
}

/// The other half of a double chest, as vanilla's `ChestBlock` connects them: a `left` chest
/// joins the neighbour clockwise of its facing, a `right` one the neighbour counter-clockwise.
pub fn partner(pos: [i32; 3], facing: &str, chest_type: &str) -> Option<[i32; 3]> {
    // Clockwise order, seen from above.
    const CLOCKWISE: [&str; 4] = ["north", "east", "south", "west"];
    let index = CLOCKWISE.iter().position(|side| *side == facing)?;
    let direction = match chest_type {
        "left" => CLOCKWISE[(index + 1) % 4],
        "right" => CLOCKWISE[(index + 3) % 4],
        _ => return None,
    };
    // north = -z, south = +z, east = +x, west = -x.
    let [dx, dz]: [i32; 2] = match direction {
        "north" => [0, -1],
        "east" => [1, 0],
        "south" => [0, 1],
        "west" => [-1, 0],
        _ => return None,
    };
    Some([pos[0].checked_add(dx)?, pos[1], pos[2].checked_add(dz)?])
}

/// The half of a double chest that is not its key: what an earlier single chest may still be
/// stored under. `clicked` is the half that was looked at.
pub fn spare_half(key: &Spot, clicked: [i32; 3], partner: Option<[i32; 3]>) -> Option<[i32; 3]> {
    partner.map(|partner| if partner == key.pos { clicked } else { partner })
}

/// The key a container is stored under. An ender chest is one inventory everywhere; a double
/// chest is keyed by its lower position, so both halves give the same key.
pub fn spot(dimension: &str, block: &str, pos: [i32; 3], other_half: Option<[i32; 3]>) -> Spot {
    if block == ENDER_CHEST {
        return Spot {
            dimension: String::new(),
            pos: [0, 0, 0],
        };
    }
    let pos = match other_half {
        Some(other) => pos.min(other),
        None => pos,
    };
    Spot {
        dimension: dimension.to_owned(),
        pos,
    }
}

impl Stash {
    /// Records what a container holds now. Returns `true` when the stash changed in anything but
    /// `seen`; the entry is removed when no items remain. A known other half of a double chest
    /// (a single chest that became one) is forgotten.
    pub fn remember(
        &mut self,
        spot: Spot,
        other_half: Option<[i32; 3]>,
        block: &str,
        items: BTreeMap<String, u64>,
        now: u64,
    ) -> bool {
        if !ok_dimension(&spot.dimension) || !valid_token(block) {
            return false;
        }
        let items = clean_items(items);
        let mut changed = false;
        if let Some(other) = other_half {
            let other_spot = Spot {
                dimension: spot.dimension.clone(),
                pos: other,
            };
            if other_spot != spot && self.containers.remove(&other_spot).is_some() {
                changed = true;
            }
        }
        if items.is_empty() {
            changed |= self.containers.remove(&spot).is_some();
        } else {
            let fresh = Container {
                block: block.to_owned(),
                items,
                seen: now,
            };
            let same = self
                .containers
                .get(&spot)
                .is_some_and(|old| old.block == fresh.block && old.items == fresh.items);
            changed |= !same;
            self.containers.insert(spot.clone(), fresh);
        }
        while self.containers.len() > MAX_CONTAINERS {
            let oldest = self
                .containers
                .iter()
                .filter(|(key, _)| **key != spot)
                .min_by(|a, b| a.1.seen.cmp(&b.1.seen).then_with(|| a.0.cmp(b.0)))
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else {
                break;
            };
            self.containers.remove(&oldest);
            changed = true;
        }
        changed
    }

    /// Drops a container. Returns whether there was one.
    pub fn forget(&mut self, spot: &Spot) -> bool {
        self.containers.remove(spot).is_some()
    }

    /// How many of `item` all remembered containers hold together.
    pub fn total(&self, item: &str) -> u64 {
        self.containers
            .values()
            .filter_map(|container| container.items.get(item))
            .fold(0, |sum, count| sum.saturating_add(*count))
    }

    /// Containers holding `item`: ender chest first, then this dimension by distance from `from`
    /// to each block centre, then the other dimensions by name and position.
    pub fn find(&self, item: &str, dimension: &str, from: [f64; 3]) -> Vec<Hit> {
        let mut ender = Vec::new();
        let mut here = Vec::new();
        let mut away = Vec::new();
        for (spot, container) in &self.containers {
            let count = container.items.get(item).copied().unwrap_or(0);
            if count == 0 {
                continue;
            }
            let hit = Hit {
                spot: spot.clone(),
                block: container.block.clone(),
                count,
                seen: container.seen,
            };
            if container.block == ENDER_CHEST {
                ender.push(hit);
            } else if spot.dimension == dimension {
                here.push((distance_sq(spot.pos, from), hit));
            } else {
                away.push(hit);
            }
        }
        here.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.spot.cmp(&b.1.spot)));
        let mut out = ender;
        out.extend(here.into_iter().map(|(_, hit)| hit));
        out.extend(away);
        out
    }

    /// One line per container: `<dim or -> <x> <y> <z> <block> <seen> <item>=<count>,...`.
    /// Entries that `parse` would not read back are left out.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for (spot, container) in &self.containers {
            if !ok_dimension(&spot.dimension) || !valid_token(&container.block) {
                continue;
            }
            let pairs: Vec<String> = container
                .items
                .iter()
                .filter(|(id, count)| **count > 0 && valid_token(id.as_str()))
                .map(|(id, count)| format!("{id}={count}"))
                .collect();
            if pairs.is_empty() {
                continue;
            }
            let dimension = if spot.dimension.is_empty() {
                "-"
            } else {
                spot.dimension.as_str()
            };
            let [x, y, z] = spot.pos;
            out.push_str(&format!(
                "{dimension} {x} {y} {z} {} {} {}\n",
                container.block,
                container.seen,
                pairs.join(",")
            ));
        }
        out
    }

    /// Reads `serialize`'s output. Malformed lines and `#` comments are skipped; no more than
    /// `MAX_CONTAINERS` containers are kept.
    pub fn parse(text: &str) -> Stash {
        let mut stash = Stash::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split_whitespace().collect();
            let &[dim, x, y, z, block, seen, items] = fields.as_slice() else {
                continue;
            };
            let dimension = if dim == "-" {
                String::new()
            } else {
                dim.to_owned()
            };
            let (Ok(x), Ok(y), Ok(z), Ok(seen)) = (
                x.parse::<i32>(),
                y.parse::<i32>(),
                z.parse::<i32>(),
                seen.parse::<u64>(),
            ) else {
                continue;
            };
            let Some(items) = parse_items(items) else {
                continue;
            };
            if !ok_dimension(&dimension) || !valid_token(block) {
                continue;
            }
            let spot = Spot {
                dimension,
                pos: [x, y, z],
            };
            if stash.containers.len() >= MAX_CONTAINERS && !stash.containers.contains_key(&spot) {
                continue;
            }
            stash.containers.insert(
                spot,
                Container {
                    block: block.to_owned(),
                    items,
                    seen,
                },
            );
        }
        stash
    }
}

/// The file holding one world's containers, relative to the launcher's folder, or `None` when
/// there is nothing to tell worlds apart.
pub fn world_file(
    integrated_local: bool,
    save_folder: Option<&str>,
    address: Option<&str>,
) -> Option<String> {
    if integrated_local && let Some(folder) = save_folder.filter(|folder| !folder.is_empty()) {
        return Some(format!(
            "stash/local-{:016x}.txt",
            fnv1a64(folder.as_bytes())
        ));
    }
    let host = normalise_address(address?)?;
    Some(format!(
        "stash/server-{:016x}.txt",
        fnv1a64(host.as_bytes())
    ))
}

/// `account`'s own copy of a world's file: `stash/server-<h>-<uuid>.txt`.
pub fn account_file(world_file: &str, account: u128) -> String {
    let stem = world_file.strip_suffix(".txt").unwrap_or(world_file);
    format!("{stem}-{account:032x}.txt")
}

/// How long ago something was seen, in its largest whole unit.
pub fn age(seen: u64, now: u64) -> String {
    let secs = now.saturating_sub(seen);
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}min", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

/// A single id or name: non-empty, no whitespace, control characters, `,` or `=`.
fn valid_token(text: &str) -> bool {
    !text.is_empty()
        && !text
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == ',' || c == '=')
}

/// A dimension as written in the file: empty (the ender chest) or a token that is not `-` and
/// does not start a line as a comment.
fn ok_dimension(text: &str) -> bool {
    text.is_empty() || (valid_token(text) && text != "-" && !text.starts_with('#'))
}

/// Drops zero counts and ids that could not be written to the file.
fn clean_items(items: BTreeMap<String, u64>) -> BTreeMap<String, u64> {
    items
        .into_iter()
        .filter(|(id, count)| *count > 0 && valid_token(id))
        .collect()
}

/// `id=count,id=count`; `None` when malformed, duplicated or empty after dropping zeros.
fn parse_items(text: &str) -> Option<BTreeMap<String, u64>> {
    let mut map = BTreeMap::new();
    for pair in text.split(',') {
        let (id, count) = pair.split_once('=')?;
        if !valid_token(id) {
            return None;
        }
        let count: u64 = count.parse().ok()?;
        if map.insert(id.to_owned(), count).is_some() {
            return None;
        }
    }
    map.retain(|_, count| *count > 0);
    (!map.is_empty()).then_some(map)
}

/// Trimmed, lowercased, without a trailing `.` of the host and without the default port.
fn normalise_address(raw: &str) -> Option<String> {
    let lower = raw.trim().to_lowercase();
    let without_port = lower.strip_suffix(":25565").unwrap_or(lower.as_str());
    let host = without_port.strip_suffix('.').unwrap_or(without_port);
    (!host.is_empty()).then(|| host.to_owned())
}

/// FNV-1a, 64 bit.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Squared distance from `from` to the centre of the block at `pos`.
fn distance_sq(pos: [i32; 3], from: [f64; 3]) -> f64 {
    let mut sum = 0.0;
    for axis in 0..3 {
        let delta = f64::from(pos[axis]) + 0.5 - from[axis];
        sum += delta * delta;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHEST: &str = "minecraft:chest";
    const OVERWORLD: &str = "minecraft:overworld";

    fn items(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
        pairs
            .iter()
            .map(|(id, count)| ((*id).to_owned(), *count))
            .collect()
    }

    fn overworld(x: i32, y: i32, z: i32) -> Spot {
        Spot {
            dimension: OVERWORLD.to_owned(),
            pos: [x, y, z],
        }
    }

    /// Deterministic pseudo-random numbers for the fuzz loops.
    struct Lcg(u64);

    impl Lcg {
        fn draw(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }

        fn below(&mut self, n: usize) -> usize {
            (self.draw() % n as u64) as usize
        }
    }

    #[test]
    fn fnv1a_matches_published_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn storage_blocks_are_chests_barrels_and_boxes_only() {
        for block in [
            "minecraft:chest",
            "minecraft:trapped_chest",
            "minecraft:ender_chest",
            "minecraft:barrel",
            "minecraft:hopper",
            "minecraft:dispenser",
            "minecraft:dropper",
            "minecraft:shulker_box",
            "minecraft:red_shulker_box",
            "minecraft:copper_chest",
            "minecraft:waxed_exposed_copper_chest",
        ] {
            assert!(is_storage(block), "{block}");
        }
        for block in [
            "minecraft:furnace",
            "minecraft:oak_chest_boat",
            "minecraft:chest_minecart",
            "minecraft:chiseled_bookshelf",
            "chest",
            "mod:chest",
        ] {
            assert!(!is_storage(block), "{block}");
        }
    }

    #[test]
    fn partner_follows_vanilla_chest_connection() {
        let p = [10, 64, 10];
        let cases: [(&str, &str, [i32; 3]); 8] = [
            ("north", "left", [11, 64, 10]),
            ("north", "right", [9, 64, 10]),
            ("east", "left", [10, 64, 11]),
            ("east", "right", [10, 64, 9]),
            ("south", "left", [9, 64, 10]),
            ("south", "right", [11, 64, 10]),
            ("west", "left", [10, 64, 9]),
            ("west", "right", [10, 64, 11]),
        ];
        for (facing, kind, want) in cases {
            assert_eq!(partner(p, facing, kind), Some(want), "{facing} {kind}");
        }
    }

    #[test]
    fn partner_is_mutual_and_rejects_bad_input() {
        let p = [-3, 70, 8];
        for facing in ["north", "east", "south", "west"] {
            let other_kind = |kind: &str| if kind == "left" { "right" } else { "left" };
            for kind in ["left", "right"] {
                let there = partner(p, facing, kind).expect("a partner");
                assert_eq!(
                    partner(there, facing, other_kind(kind)),
                    Some(p),
                    "{facing} {kind}"
                );
            }
            assert_eq!(partner(p, facing, "single"), None);
        }
        assert_eq!(partner(p, "up", "left"), None);
        assert_eq!(partner([i32::MAX, 0, 0], "north", "left"), None);
        assert_eq!(partner([i32::MIN, 0, 0], "north", "right"), None);
    }

    #[test]
    fn both_halves_of_a_double_chest_share_one_spot() {
        let east_half = spot(OVERWORLD, CHEST, [4, 70, 3], Some([3, 70, 3]));
        let west_half = spot(OVERWORLD, CHEST, [3, 70, 3], Some([4, 70, 3]));
        assert_eq!(east_half, overworld(3, 70, 3));
        assert_eq!(west_half, overworld(3, 70, 3));
        let north = spot(OVERWORLD, CHEST, [5, 70, 5], Some([5, 70, 4]));
        assert_eq!(north, overworld(5, 70, 4));
        assert_eq!(spot(OVERWORLD, CHEST, [1, 2, 3], None), overworld(1, 2, 3));
    }

    #[test]
    fn ender_chest_is_one_spot_everywhere() {
        let ender = "minecraft:ender_chest";
        assert_eq!(
            spot("minecraft:the_nether", ender, [9, 9, 9], None),
            Spot {
                dimension: String::new(),
                pos: [0, 0, 0],
            }
        );
    }

    #[test]
    fn remember_reports_only_observable_changes() {
        let mut stash = Stash::default();
        let chest = overworld(0, 64, 0);
        assert!(stash.remember(
            chest.clone(),
            None,
            CHEST,
            items(&[("minecraft:stone", 2)]),
            10
        ));
        assert!(!stash.remember(
            chest.clone(),
            None,
            CHEST,
            items(&[("minecraft:stone", 2)]),
            20
        ));
        assert_eq!(stash.containers[&chest].seen, 20);
        assert!(stash.remember(
            chest.clone(),
            None,
            CHEST,
            items(&[("minecraft:stone", 3)]),
            30
        ));
        assert!(stash.remember(
            chest.clone(),
            None,
            "minecraft:barrel",
            items(&[("minecraft:stone", 3)]),
            31
        ));
        assert!(stash.remember(
            chest.clone(),
            None,
            CHEST,
            items(&[("minecraft:stone", 0)]),
            40
        ));
        assert!(stash.containers.is_empty());
        assert!(!stash.remember(
            chest.clone(),
            None,
            CHEST,
            items(&[("minecraft:stone", 0)]),
            50
        ));
    }

    #[test]
    fn remember_drops_zero_counts_and_unwritable_ids() {
        let mut stash = Stash::default();
        let chest = overworld(1, 1, 1);
        stash.remember(
            chest.clone(),
            None,
            CHEST,
            items(&[
                ("minecraft:ok", 4),
                ("minecraft:zero", 0),
                ("minecraft:a b", 1),
                ("x,y", 2),
                ("p=q", 3),
            ]),
            5,
        );
        assert_eq!(
            stash.containers[&chest].items,
            items(&[("minecraft:ok", 4)])
        );
    }

    #[test]
    fn remember_rejects_unwritable_dimension_or_block() {
        let mut stash = Stash::default();
        let bad_dimension = Spot {
            dimension: "a b".to_owned(),
            pos: [0, 0, 0],
        };
        assert!(!stash.remember(
            bad_dimension,
            None,
            CHEST,
            items(&[("minecraft:stone", 1)]),
            1
        ));
        assert!(!stash.remember(
            overworld(0, 0, 0),
            None,
            "",
            items(&[("minecraft:stone", 1)]),
            1
        ));
        assert!(stash.containers.is_empty());
    }

    #[test]
    fn remember_forgets_a_single_chest_that_became_a_double_one() {
        let mut stash = Stash::default();
        stash.remember(
            overworld(4, 70, 3),
            None,
            CHEST,
            items(&[("minecraft:stone", 1)]),
            1,
        );
        let pair = spot(OVERWORLD, CHEST, [4, 70, 3], Some([3, 70, 3]));
        assert!(stash.remember(
            pair,
            Some([4, 70, 3]),
            CHEST,
            items(&[("minecraft:gold", 5)]),
            2
        ));
        assert!(!stash.containers.contains_key(&overworld(4, 70, 3)));
        assert_eq!(stash.containers.len(), 1);
        assert!(stash.containers.contains_key(&overworld(3, 70, 3)));
    }

    #[test]
    fn forget_reports_whether_something_was_there() {
        let mut stash = Stash::default();
        let chest = overworld(2, 2, 2);
        stash.remember(
            chest.clone(),
            None,
            CHEST,
            items(&[("minecraft:stone", 1)]),
            1,
        );
        assert!(stash.forget(&chest));
        assert!(!stash.forget(&chest));
    }

    #[test]
    fn eviction_takes_the_oldest_seen_and_never_the_new_entry() {
        let mut stash = Stash::default();
        for i in 0..MAX_CONTAINERS as i32 {
            // seen falls as the position rises, so the oldest is the last one written.
            let seen = 10_000 - i as u64;
            stash.remember(
                overworld(i, 0, 0),
                None,
                CHEST,
                items(&[("minecraft:stone", 1)]),
                seen,
            );
        }
        assert_eq!(stash.containers.len(), MAX_CONTAINERS);
        assert!(stash.remember(
            overworld(9999, 0, 0),
            None,
            CHEST,
            items(&[("minecraft:stone", 1)]),
            20_000
        ));
        assert_eq!(stash.containers.len(), MAX_CONTAINERS);
        assert!(stash.containers.contains_key(&overworld(9999, 0, 0)));
        assert!(!stash.containers.contains_key(&overworld(1999, 0, 0)));
        assert!(stash.containers.contains_key(&overworld(0, 0, 0)));
    }

    #[test]
    fn eviction_ties_go_to_the_smallest_spot_and_spare_the_new_one() {
        let mut stash = Stash::default();
        for i in 0..MAX_CONTAINERS as i32 {
            stash.remember(
                overworld(i, 0, 0),
                None,
                CHEST,
                items(&[("minecraft:stone", 1)]),
                5,
            );
        }
        // Seen 1 is the oldest of all, but it is the entry just written.
        assert!(stash.remember(
            overworld(9999, 0, 0),
            None,
            CHEST,
            items(&[("minecraft:stone", 1)]),
            1
        ));
        assert_eq!(stash.containers.len(), MAX_CONTAINERS);
        assert!(stash.containers.contains_key(&overworld(9999, 0, 0)));
        assert!(!stash.containers.contains_key(&overworld(0, 0, 0)));
        assert!(stash.containers.contains_key(&overworld(1, 0, 0)));
    }

    #[test]
    fn find_orders_ender_then_nearby_then_other_dimensions() {
        let mut stash = Stash::default();
        let diamond = |pairs: &[(&str, u64)]| items(pairs);
        stash.remember(
            spot("", "minecraft:ender_chest", [9, 9, 9], None),
            None,
            "minecraft:ender_chest",
            diamond(&[("minecraft:diamond", 5)]),
            1,
        );
        stash.remember(
            overworld(0, 0, 0),
            None,
            CHEST,
            diamond(&[("minecraft:diamond", 2)]),
            1,
        );
        stash.remember(
            overworld(10, 64, 10),
            None,
            CHEST,
            diamond(&[("minecraft:diamond", 1)]),
            1,
        );
        stash.remember(
            overworld(1, 1, 1),
            None,
            CHEST,
            diamond(&[("minecraft:iron", 3)]),
            1,
        );
        let nether = |x: i32| Spot {
            dimension: "minecraft:the_nether".to_owned(),
            pos: [x, 0, 0],
        };
        stash.remember(
            nether(-5),
            None,
            CHEST,
            diamond(&[("minecraft:diamond", 9)]),
            1,
        );
        stash.remember(
            nether(-100),
            None,
            CHEST,
            diamond(&[("minecraft:diamond", 4)]),
            1,
        );
        stash.remember(
            Spot {
                dimension: "minecraft:the_end".to_owned(),
                pos: [50, 0, 0],
            },
            None,
            CHEST,
            diamond(&[("minecraft:diamond", 3)]),
            1,
        );

        let hits = stash.find("minecraft:diamond", OVERWORLD, [10.0, 64.0, 10.0]);
        let got: Vec<(&str, [i32; 3], u64)> = hits
            .iter()
            .map(|hit| (hit.spot.dimension.as_str(), hit.spot.pos, hit.count))
            .collect();
        assert_eq!(
            got,
            vec![
                ("", [0, 0, 0], 5),
                (OVERWORLD, [10, 64, 10], 1),
                (OVERWORLD, [0, 0, 0], 2),
                ("minecraft:the_end", [50, 0, 0], 3),
                ("minecraft:the_nether", [-100, 0, 0], 4),
                ("minecraft:the_nether", [-5, 0, 0], 9),
            ]
        );
        assert_eq!(stash.total("minecraft:diamond"), 24);
        assert!(
            stash
                .find("minecraft:gold", OVERWORLD, [0.0, 0.0, 0.0])
                .is_empty()
        );
    }

    #[test]
    fn serialize_writes_the_documented_line() {
        let mut stash = Stash::default();
        stash.remember(
            spot("", "minecraft:ender_chest", [9, 9, 9], None),
            None,
            "minecraft:ender_chest",
            items(&[("minecraft:diamond", 5)]),
            1,
        );
        stash.remember(
            overworld(3, 64, -7),
            None,
            CHEST,
            items(&[("minecraft:stone", 2), ("minecraft:dirt", 10)]),
            1234,
        );
        assert_eq!(
            stash.serialize(),
            "- 0 0 0 minecraft:ender_chest 1 minecraft:diamond=5\n\
             minecraft:overworld 3 64 -7 minecraft:chest 1234 minecraft:dirt=10,minecraft:stone=2\n"
        );
        assert_eq!(Stash::parse(&stash.serialize()), stash);
    }

    #[test]
    fn parse_skips_malformed_lines_and_comments() {
        let text = "\
# saved by an older build
minecraft:overworld 1 2 3 minecraft:chest 5 minecraft:stone=2
minecraft:overworld 4 2 3 minecraft:chest 5 minecraft:stone=0
minecraft:overworld 5 2 3 minecraft:chest 5 minecraft:stone=2=3
minecraft:overworld 6 2 3 minecraft:chest 5 minecraft:stone=2,minecraft:stone=3
minecraft:overworld 7 2 3 minecraft:chest -5 minecraft:stone=2
minecraft:overworld 8 2 minecraft:chest 5 minecraft:stone=2
minecraft:overworld 9 2 3 minecraft:chest 5 minecraft:stone=2 extra
minecraft:overworld 1.5 2 3 minecraft:chest 5 minecraft:stone=2
minecraft:overworld 10 2 3 minecraft:chest 5 =2
minecraft:overworld 11 2 3 minecraft:chest 5 minecraft:stone=
- 0 0 0 minecraft:barrel 9 minecraft:diamond=1
";
        let stash = Stash::parse(text);
        assert_eq!(stash.containers.len(), 2);
        assert_eq!(stash.containers[&overworld(1, 2, 3)].seen, 5);
        assert_eq!(
            stash.containers[&overworld(1, 2, 3)].items,
            items(&[("minecraft:stone", 2)])
        );
        let barrel = &stash.containers[&Spot {
            dimension: String::new(),
            pos: [0, 0, 0],
        }];
        assert_eq!(barrel.block, "minecraft:barrel");
        assert_eq!(barrel.items, items(&[("minecraft:diamond", 1)]));
    }

    #[test]
    fn parse_keeps_at_most_max_containers() {
        let mut text = String::new();
        for i in 0..MAX_CONTAINERS + 5 {
            text.push_str(&format!(
                "minecraft:overworld {i} 0 0 minecraft:chest 1 minecraft:stone=1\n"
            ));
        }
        assert_eq!(Stash::parse(&text).containers.len(), MAX_CONTAINERS);
    }

    fn check_reparse(text: &str) {
        let stash = Stash::parse(text);
        for container in stash.containers.values() {
            assert!(!container.items.is_empty());
            assert!(container.items.values().all(|count| *count > 0));
        }
        assert_eq!(Stash::parse(&stash.serialize()), stash, "{text:?}");
    }

    #[test]
    fn hostile_text_never_panics_and_reserializes_exactly() {
        let pieces: [&str; 22] = [
            "minecraft:chest",
            "-",
            "minecraft:overworld",
            "#",
            "=",
            ",",
            "  ",
            "\n",
            "\t",
            "1",
            "-7",
            "99999999999999999999999",
            "minecraft:stone=3",
            "minecraft:dirt=0",
            "é",
            "\u{0}",
            "minecraft:x=",
            "=5",
            "2147483648",
            "# comment",
            "\r",
            "minecraft:barrel 4 4 4",
        ];
        let mut rng = Lcg(0x5eed_1234);
        for _ in 0..500 {
            let mut text = String::new();
            for _ in 0..rng.below(40) {
                text.push_str(pieces[rng.below(pieces.len())]);
                text.push(match rng.below(4) {
                    0 => ' ',
                    1 => '\n',
                    _ => '\t',
                });
            }
            check_reparse(&text);
        }
        for _ in 0..200 {
            let length = rng.below(300);
            let text: String = (0..length)
                .map(|_| char::from(rng.below(128) as u8))
                .collect();
            check_reparse(&text);
        }
    }

    #[test]
    fn world_files_are_told_apart_by_folder_or_normalised_address() {
        assert_eq!(world_file(true, Some(""), None), None);
        assert_eq!(world_file(false, None, None), None);
        assert_eq!(world_file(false, None, Some("  ")), None);
        assert_eq!(world_file(false, None, Some(":25565")), None);
        assert_eq!(
            world_file(true, Some("saves/New World"), None),
            Some(format!(
                "stash/local-{:016x}.txt",
                fnv1a64(b"saves/New World")
            ))
        );
        let server = format!("stash/server-{:016x}.txt", fnv1a64(b"play.example.com"));
        assert_eq!(
            world_file(false, None, Some("Play.Example.com.:25565")),
            Some(server.clone())
        );
        assert_eq!(
            world_file(false, None, Some("play.example.com")),
            Some(server)
        );
        assert_eq!(
            world_file(false, None, Some("play.example.com:25566")),
            Some(format!(
                "stash/server-{:016x}.txt",
                fnv1a64(b"play.example.com:25566")
            ))
        );
    }

    #[test]
    fn age_uses_the_largest_whole_unit() {
        assert_eq!(age(100, 100), "0s");
        assert_eq!(age(100, 159), "59s");
        assert_eq!(age(100, 160), "1min");
        assert_eq!(age(0, 3599), "59min");
        assert_eq!(age(0, 3600), "1h");
        assert_eq!(age(0, 86_399), "23h");
        assert_eq!(age(0, 86_400), "1d");
        assert_eq!(age(0, 259_200), "3d");
        assert_eq!(age(500, 100), "0s");
    }

    #[test]
    fn a_chest_that_became_double_is_not_counted_twice_from_either_half() {
        let iron = |n| BTreeMap::from([("minecraft:iron_ingot".to_owned(), n)]);
        for (clicked, partner) in [([0, 64, 0], [1, 64, 0]), ([1, 64, 0], [0, 64, 0])] {
            let mut memory = Stash::default();
            // Both positions once held a single chest.
            for pos in [clicked, partner] {
                let single = spot("w", "minecraft:chest", pos, None);
                memory.remember(single, None, "minecraft:chest", iron(5), 1);
            }
            let key = spot("w", "minecraft:chest", clicked, Some(partner));
            let spare = spare_half(&key, clicked, Some(partner));
            memory.remember(key, spare, "minecraft:chest", iron(64), 2);
            assert_eq!(memory.total("minecraft:iron_ingot"), 64, "{clicked:?}");
        }
    }

    #[test]
    fn two_accounts_on_one_server_keep_separate_memories() {
        let world = world_file(false, None, Some("play.example.com")).unwrap();
        let (one, two) = (account_file(&world, 1), account_file(&world, 2));
        assert_ne!(one, two);
        assert!(
            one.starts_with("stash/server-") && one.ends_with("01.txt"),
            "{one}"
        );
    }
}
