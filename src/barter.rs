//! Piglin bartering with gold ingots: the answers, worked out from the barter loot table.
//! The table itself is the game's data and none of it is part of the mod: `lib.rs` reads it
//! from the player's own game when a single-player world opens, and keeps it in a file of the
//! mod for servers, which tell a client nothing about loot.

use crate::types::*;

/// One entry of the loot table, as its JSON says it.
#[derive(Debug, Default)]
pub struct Drop {
    pub item: String,
    pub weight: u32,
    /// How many one barter gives: `min..=max`.
    pub min: u32,
    pub max: u32,
    /// The potion a `set_potion` modifier puts in it.
    pub potion: Option<String>,
    /// What an `enchant_randomly` modifier enchants it with.
    pub enchantment: Option<String>,
}

/// One barter under the name the player types.
#[derive(Clone, Debug, PartialEq)]
pub struct Barter {
    pub name: String,
    pub id: String,
    pub weight: u32,
    pub min: u32,
    pub max: u32,
}

fn short(id: &str) -> &str {
    id.rsplit_once(':').map_or(id, |(_, path)| path)
}

/// The name to type: the item's own, told apart by its potion or enchantment
/// (`water_bottle`, `swiftness_potion`, `soul_speed_book`).
fn name_of(drop: &Drop) -> String {
    let item = short(&drop.item);
    match (&drop.potion, &drop.enchantment) {
        (Some(potion), _) if short(potion) == "water" && item == "potion" => {
            "water_bottle".to_owned()
        }
        (Some(potion), _) => format!("{}_{item}", short(potion)),
        // Armour goes by its kind: `soul_speed_boots`, whatever they are made of.
        (None, Some(enchantment)) => {
            let kind = item.rsplit_once('_').map_or(item, |(_, kind)| kind);
            format!("{}_{kind}", short(enchantment))
        }
        (None, None) => item.to_owned(),
    }
}

pub fn table(drops: Vec<Drop>) -> Vec<Barter> {
    drops
        .into_iter()
        .filter(|drop| drop.weight > 0 && drop.max > 0 && drop.min <= drop.max)
        .map(|drop| Barter {
            name: name_of(&drop),
            id: drop.item.clone(),
            weight: drop.weight,
            min: drop.min,
            max: drop.max,
        })
        .collect()
}

/// The saved form, one barter per line: `name id weight min max`.
pub fn serialize(table: &[Barter]) -> String {
    table
        .iter()
        .map(|b| format!("{} {} {} {} {}\n", b.name, b.id, b.weight, b.min, b.max))
        .collect()
}

/// The good lines of a saved table.
pub fn parse(text: &str) -> Vec<Barter> {
    text.lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let [name, id, weight, min, max] = words.as_slice() else {
                return None;
            };
            let barter = Barter {
                name: (*name).to_owned(),
                id: (*id).to_owned(),
                weight: weight.parse().ok()?,
                min: min.parse().ok()?,
                max: max.parse().ok()?,
            };
            (barter.weight > 0 && barter.max > 0 && barter.min <= barter.max).then_some(barter)
        })
        .collect()
}

pub fn find<'a>(table: &'a [Barter], name: &str) -> Option<&'a Barter> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    table.iter().find(|barter| barter.name == name)
}

/// The chance that one gold ingot gives this barter, and the items it then gives on average.
fn look_up<'a>(table: &'a [Barter], name: &str) -> Result<(&'a Barter, f64, f64), CalcError> {
    if table.is_empty() {
        return Err(CalcError::new("no_barter_table"));
    }
    let barter = find(table, name).ok_or_else(|| {
        let names = table.iter().map(|barter| barter.name.as_str());
        match crate::commands::closest(name, names) {
            Some(near) => CalcError {
                key: "unknown_barter_near",
                args: vec![name.to_owned(), near.to_owned()],
            },
            None => CalcError::with("unknown_barter", name),
        }
    })?;
    let total: f64 = table.iter().map(|entry| f64::from(entry.weight)).sum();
    let average = (f64::from(barter.min) + f64::from(barter.max)) / 2.0;
    Ok((barter, f64::from(barter.weight) / total, average))
}

/// How an answer names the barter: the game's item name, except where the item alone doesn't
/// say which one it is (a potion without its contents reads "Uncraftable Potion").
fn label(barter: &Barter) -> Arg {
    if barter.name == short(&barter.id) {
        Arg::Item(barter.id.clone())
    } else {
        Arg::Input(barter.name.clone())
    }
}

/// Expected items from `gold` gold ingots, and the chance of at least one of this barter.
pub fn to_items(table: &[Barter], gold: f64, input: &str, name: &str) -> Reply {
    let gold = count(gold)?;
    let (barter, chance, average) = look_up(table, name)?;
    let expected = gold as f64 * chance * average;
    let percent = (1.0 - (1.0 - chance).powf(gold as f64)) * 100.0;
    let percent = (percent * 100.0).round() / 100.0;
    Ok(vec![
        Line::new(
            "barter_items",
            vec![
                Arg::Input(input.to_owned()),
                Arg::Value(num(expected)),
                label(barter),
            ],
        ),
        Line::new("barter_chance", vec![Arg::Value(num(percent))]),
    ])
}

/// Everything piglins give, likeliest first, under the names the other barter commands take.
pub fn list(table: &[Barter]) -> Reply {
    if table.is_empty() {
        return Err(CalcError::new("no_barter_table"));
    }
    let total: f64 = table.iter().map(|entry| f64::from(entry.weight)).sum();
    let mut entries: Vec<&Barter> = table.iter().collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.weight));
    let mut lines = vec![Line::new("barter_header", Vec::new())];
    lines.extend(entries.into_iter().map(|entry| {
        let percent = (f64::from(entry.weight) / total * 10_000.0).round() / 100.0;
        let amount = if entry.min == entry.max {
            entry.min.to_string()
        } else {
            format!("{}-{}", entry.min, entry.max)
        };
        Line::new(
            "barter_row",
            vec![
                Arg::Input(entry.name.clone()),
                Arg::Value(num(percent)),
                Arg::Input(amount),
            ],
        )
    }));
    Ok(lines)
}

/// Gold ingots needed, on average, for `amount` items of this barter.
pub fn to_gold(table: &[Barter], amount: f64, input: &str, name: &str) -> Reply {
    let amount = count(amount)?;
    let (barter, chance, average) = look_up(table, name)?;
    // A whole answer must not round up for a rounding error's sake.
    let gold = (amount as f64 / (chance * average) - 1e-9).ceil().max(0.0);
    Ok(vec![Line::new(
        "barter_gold",
        vec![
            Arg::Input(input.to_owned()),
            label(barter),
            Arg::Value(num(gold)),
            Arg::Value(describe(gold as u64, 64)),
        ],
    )])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drop(item: &str, weight: u32, min: u32, max: u32) -> Drop {
        Drop {
            item: format!("minecraft:{item}"),
            weight,
            min,
            max,
            ..Drop::default()
        }
    }

    /// A made-up table: weights add up to 10.
    fn made_up() -> Vec<Barter> {
        table(vec![
            drop("apple", 1, 2, 4),
            drop("stick", 9, 1, 1),
            drop("nothing", 0, 1, 1),
        ])
    }

    fn texts(reply: Reply) -> Vec<String> {
        reply
            .unwrap()
            .into_iter()
            .flat_map(|line| line.args)
            .map(|arg| match arg {
                Arg::Input(t) | Arg::Value(t) | Arg::Item(t) => t,
            })
            .collect()
    }

    #[test]
    fn gold_gives_its_share_times_the_average_stack() {
        // 1 in 10 barters is apples, 3 at a time: 20 gold give 6 on average.
        let got = texts(to_items(&made_up(), 20.0, "20", "apple"));
        assert_eq!(got[..3], ["20", "6", "minecraft:apple"]);
        // 1 - 0.9^20 = 87.84 %.
        assert_eq!(got[3], "87.84");
    }

    #[test]
    fn gold_needed_rounds_up_but_not_an_exact_answer() {
        assert_eq!(texts(to_gold(&made_up(), 6.0, "6", "apple"))[2], "20");
        assert_eq!(
            texts(to_gold(&made_up(), 7.0, "7", "minecraft:apple"))[2],
            "24"
        );
        assert_eq!(texts(to_gold(&made_up(), 0.0, "0", "apple"))[2], "0");
    }

    #[test]
    fn potions_and_enchanted_things_get_names_that_tell_them_apart() {
        let mut water = drop("potion", 1, 1, 1);
        water.potion = Some("minecraft:water".to_owned());
        let mut splash = drop("splash_potion", 1, 1, 1);
        splash.potion = Some("minecraft:luck".to_owned());
        let mut boots = drop("golden_boots", 1, 1, 1);
        boots.enchantment = Some("minecraft:mending".to_owned());
        let names: Vec<String> = table(vec![water, splash, boots])
            .into_iter()
            .map(|barter| barter.name)
            .collect();
        assert_eq!(
            names,
            ["water_bottle", "luck_splash_potion", "mending_boots"]
        );
    }

    #[test]
    fn a_potion_is_named_by_what_was_typed() {
        let mut water = drop("potion", 1, 1, 1);
        water.potion = Some("minecraft:water".to_owned());
        let reply = to_gold(&table(vec![water]), 1.0, "1", "water_bottle").unwrap();
        assert_eq!(reply[0].args[1], Arg::Input("water_bottle".to_owned()));
    }

    #[test]
    fn a_saved_table_comes_back_without_its_broken_lines() {
        let table = made_up();
        let mut text = serialize(&table);
        text.push_str("gravel minecraft:gravel 0 1 1\nhalf a line\nx y 1 9 2\n");
        assert_eq!(parse(&text), table);
    }

    #[test]
    fn the_list_puts_the_likeliest_first() {
        let table = table(vec![drop("rare", 1, 1, 1), drop("common", 3, 2, 4)]);
        let lines = list(&table).unwrap();
        let row = |name: &str, percent: &str, amount: &str| {
            vec![
                Arg::Input(name.into()),
                Arg::Value(percent.into()),
                Arg::Input(amount.into()),
            ]
        };
        assert_eq!(lines[1].args, row("common", "75", "2-4"));
        assert_eq!(lines[2].args, row("rare", "25", "1"));
    }

    #[test]
    fn a_missing_table_and_an_unknown_name_are_told_apart() {
        let error = |reply: Reply| reply.unwrap_err().key;
        assert_eq!(error(to_gold(&[], 1.0, "1", "apple")), "no_barter_table");
        assert_eq!(
            error(to_items(&made_up(), 1.0, "1", "nothing")),
            "unknown_barter"
        );
        assert_eq!(
            error(to_items(&made_up(), 1.5, "1.5", "apple")),
            "not_a_count"
        );
    }
}
