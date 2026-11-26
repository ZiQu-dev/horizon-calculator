//! Piglin bartering with gold ingots: the vanilla 26.3 table and the two barter answers.

use crate::types::*;

/// One entry of the piglin barter table.
#[derive(Debug)]
pub struct Barter {
    pub name: &'static str,
    pub id: &'static str,
    pub weight: u32,
    pub min: u32,
    pub max: u32,
}

/// The vanilla 26.3 barter table. Each item's chance is its weight over the total weight.
pub const TABLE: &[Barter] = &[
    Barter {
        name: "soul_speed_book",
        id: "minecraft:book",
        weight: 5,
        min: 1,
        max: 1,
    },
    Barter {
        name: "soul_speed_boots",
        id: "minecraft:iron_boots",
        weight: 8,
        min: 1,
        max: 1,
    },
    Barter {
        name: "fire_resistance_potion",
        id: "minecraft:potion",
        weight: 8,
        min: 1,
        max: 1,
    },
    Barter {
        name: "fire_resistance_splash_potion",
        id: "minecraft:splash_potion",
        weight: 8,
        min: 1,
        max: 1,
    },
    Barter {
        name: "water_bottle",
        id: "minecraft:potion",
        weight: 10,
        min: 1,
        max: 1,
    },
    Barter {
        name: "iron_nugget",
        id: "minecraft:iron_nugget",
        weight: 10,
        min: 10,
        max: 36,
    },
    Barter {
        name: "ender_pearl",
        id: "minecraft:ender_pearl",
        weight: 10,
        min: 2,
        max: 4,
    },
    Barter {
        name: "dried_ghast",
        id: "minecraft:dried_ghast",
        weight: 10,
        min: 1,
        max: 1,
    },
    Barter {
        name: "string",
        id: "minecraft:string",
        weight: 20,
        min: 3,
        max: 9,
    },
    Barter {
        name: "quartz",
        id: "minecraft:quartz",
        weight: 20,
        min: 5,
        max: 12,
    },
    Barter {
        name: "obsidian",
        id: "minecraft:obsidian",
        weight: 40,
        min: 1,
        max: 1,
    },
    Barter {
        name: "crying_obsidian",
        id: "minecraft:crying_obsidian",
        weight: 40,
        min: 1,
        max: 3,
    },
    Barter {
        name: "fire_charge",
        id: "minecraft:fire_charge",
        weight: 40,
        min: 1,
        max: 1,
    },
    Barter {
        name: "leather",
        id: "minecraft:leather",
        weight: 40,
        min: 2,
        max: 4,
    },
    Barter {
        name: "soul_sand",
        id: "minecraft:soul_sand",
        weight: 40,
        min: 2,
        max: 8,
    },
    Barter {
        name: "nether_brick",
        id: "minecraft:nether_brick",
        weight: 40,
        min: 2,
        max: 8,
    },
    Barter {
        name: "spectral_arrow",
        id: "minecraft:spectral_arrow",
        weight: 40,
        min: 6,
        max: 12,
    },
    Barter {
        name: "gravel",
        id: "minecraft:gravel",
        weight: 40,
        min: 8,
        max: 16,
    },
    Barter {
        name: "blackstone",
        id: "minecraft:blackstone",
        weight: 40,
        min: 8,
        max: 16,
    },
];

/// Finds a barter by name, with or without the `minecraft:` prefix.
pub fn find(name: &str) -> Option<&'static Barter> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    TABLE.iter().find(|barter| barter.name == short)
}

/// Sum of all weights of the table.
fn total_weight() -> f64 {
    TABLE.iter().map(|barter| f64::from(barter.weight)).sum()
}

/// Chance that one gold ingot gives this barter.
fn chance(barter: &Barter) -> f64 {
    f64::from(barter.weight) / total_weight()
}

/// Average number of items one barter gives.
fn average(barter: &Barter) -> f64 {
    (f64::from(barter.min) + f64::from(barter.max)) / 2.0
}

/// Rounds up, but a value within 1e-9 above a whole number stays at that number.
fn ceil_tolerant(value: f64) -> f64 {
    (value - 1e-9).ceil().max(0.0)
}

/// Expected items from `gold` gold ingots, and the chance of at least one of this barter.
pub fn to_items(gold: f64, input: &str, name: &str) -> Reply {
    let gold_count = count(gold)?;
    let barter = find(name).ok_or_else(|| CalcError::with("unknown_barter", name))?;
    let p = chance(barter);
    let expected = gold_count as f64 * p * average(barter);
    let percent = (1.0 - (1.0 - p).powf(gold_count as f64)) * 100.0;
    let percent = (percent * 100.0).round() / 100.0;
    Ok(vec![
        Line::new(
            "barter_items",
            vec![
                Arg::Input(input.to_owned()),
                Arg::Value(num(expected)),
                Arg::Item(barter.id.to_owned()),
            ],
        ),
        Line::new("barter_chance", vec![Arg::Value(num(percent))]),
    ])
}

/// Gold ingots needed, on average, for `amount` items of this barter.
pub fn to_gold(amount: f64, input: &str, name: &str) -> Reply {
    let amount_count = count(amount)?;
    let barter = find(name).ok_or_else(|| CalcError::with("unknown_barter", name))?;
    // Expected items per gold ingot is weight * average / total, kept as one division.
    let per_gold_numerator = f64::from(barter.weight) * average(barter);
    let gold = ceil_tolerant(amount_count as f64 * total_weight() / per_gold_numerator);
    let whole = gold as u64;
    Ok(vec![Line::new(
        "barter_gold",
        vec![
            Arg::Input(input.to_owned()),
            Arg::Item(barter.id.to_owned()),
            Arg::Value(num(gold)),
            Arg::Value(describe(whole, 64)),
        ],
    )])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(line: &Line, index: usize) -> &str {
        match &line.args[index] {
            Arg::Value(text) | Arg::Input(text) | Arg::Item(text) => text,
        }
    }

    #[test]
    fn table_has_19_entries_and_weights_sum_to_469() {
        // 5 + 8 + 8 + 8 + 10 + 10 + 10 + 10 + 20 + 20 + 9 * 40
        assert_eq!(TABLE.len(), 19);
        let sum: u32 = TABLE.iter().map(|barter| barter.weight).sum();
        assert_eq!(sum, 469);
        assert_eq!(total_weight(), 469.0);
    }

    #[test]
    fn find_accepts_name_with_or_without_prefix() {
        let plain = find("gravel").expect("gravel is in the table");
        let prefixed = find("minecraft:gravel").expect("prefixed gravel is found");
        assert_eq!(plain.weight, 40);
        assert_eq!((plain.min, plain.max), (8, 16));
        assert!(std::ptr::eq(plain, prefixed));
        assert_eq!(
            find("water_bottle").map(|barter| barter.id),
            Some("minecraft:potion")
        );
        assert!(find("dirt").is_none());
    }

    #[test]
    fn to_items_gives_expected_count_for_ten_gold_of_gravel() {
        // 10 * (40 / 469) * 12 = 4800 / 469 = 10.23454..., shown with 4 decimals
        let lines = to_items(10.0, "10", "gravel").expect("valid barter");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].key, "barter_items");
        assert_eq!(value(&lines[0], 0), "10");
        assert_eq!(value(&lines[0], 1), "10.2345");
        assert_eq!(value(&lines[0], 2), "minecraft:gravel");
    }

    #[test]
    fn to_items_chance_for_one_gold_is_the_weight_share() {
        // 40 / 469 = 8.5287...%, rounded to 2 decimals
        let lines = to_items(1.0, "1", "gravel").expect("valid barter");
        assert_eq!(lines[1].key, "barter_chance");
        assert_eq!(value(&lines[1], 0), "8.53");
    }

    #[test]
    fn to_items_zero_gold_gives_zero() {
        let lines = to_items(0.0, "0", "string").expect("valid barter");
        assert_eq!(value(&lines[0], 1), "0");
        assert_eq!(value(&lines[1], 0), "0");
    }

    #[test]
    fn to_gold_exact_multiple_does_not_round_up() {
        // 480 gravel: 480 * 469 / 480 = 469 gold exactly, 469 = 7 stacks + 21
        let lines = to_gold(480.0, "480", "gravel").expect("valid barter");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].key, "barter_gold");
        assert_eq!(value(&lines[0], 0), "480");
        assert_eq!(value(&lines[0], 1), "minecraft:gravel");
        assert_eq!(value(&lines[0], 2), "469");
        assert_eq!(value(&lines[0], 3), "7 st + 21");
    }

    #[test]
    fn to_gold_rounds_partial_gold_up() {
        // 1 gravel: 1 * 469 / 480 = 0.977 gold, so one gold ingot
        let lines = to_gold(1.0, "1", "gravel").expect("valid barter");
        assert_eq!(value(&lines[0], 2), "1");
        assert_eq!(value(&lines[0], 3), "1");
    }

    #[test]
    fn to_gold_double_multiple_is_938() {
        // 960 * 469 / 480 = 938 exactly, 938 = 14 stacks + 42
        let lines = to_gold(960.0, "960", "gravel").expect("valid barter");
        assert_eq!(value(&lines[0], 2), "938");
        assert_eq!(value(&lines[0], 3), "14 st + 42");
    }

    #[test]
    fn ceil_tolerance_keeps_whole_numbers_and_rounds_real_fractions() {
        assert_eq!(ceil_tolerant(3.0 + 1e-12), 3.0);
        assert_eq!(ceil_tolerant(3.0000001), 4.0);
        assert_eq!(ceil_tolerant(0.0), 0.0);
    }

    #[test]
    fn unknown_barter_and_bad_counts_are_errors() {
        let err = to_items(1.0, "1", "dirt").expect_err("dirt is not bartered");
        assert_eq!(err.key, "unknown_barter");
        assert_eq!(err.args, vec!["dirt".to_string()]);
        let err = to_gold(1.5, "1.5", "gravel").expect_err("1.5 is not a count");
        assert_eq!(err.key, "not_a_count");
    }

    #[test]
    fn huge_amount_does_not_panic() {
        assert!(to_gold(1e12, "1e12", "gravel").is_ok());
        assert!(to_items(1e12, "1e12", "blackstone").is_ok());
    }
}
