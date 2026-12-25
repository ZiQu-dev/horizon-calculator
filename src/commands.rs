//! Command lines without the game: splitting them, the "numbers in, lines out" commands and
//! the decisions around them. The game is behind [`World`], so all of it is tested.

use crate::types::*;
use crate::{barter, coords, craft, custom, expr, farm, redstone, stash, tools, track, units};
use std::collections::HashMap;

pub const HISTORY_KEPT: usize = 200;

/// What a command line may start with after `/calc`; each is also registered for completion.
pub const SUBCOMMANDS: &[&str] = &[
    "help",
    "variables",
    "history",
    "set",
    "unset",
    "custom",
    "share",
    "track",
    "untrack",
    "project",
    "find",
    "stash",
    "hud",
    "itemtostack",
    "stacktoitem",
    "itemtosb",
    "sbtoitem",
    "storage",
    "allaystorage",
    "rates",
    "random",
    "nether",
    "overworld",
    "dist",
    "secondstohopperclock",
    "secondstorepeater",
    "signaltoitems",
    "barter",
    "craft",
    "craftinv",
    "count",
    "fuel",
    "xp",
    "beacon",
    "area",
    "circle",
    "sphere",
    "chunk",
];

/// The usage line of a command: plain syntax, the same in every language.
pub fn usage_line(name: &str) -> String {
    let rest = match name {
        "set" => "<name> <expression>",
        "unset" => "<name>",
        "custom" => {
            "add <name> <body with [params]> | run <name> <values...> | list | remove <name>"
        }
        "itemtostack" | "stacktoitem" | "itemtosb" | "sbtoitem" => "<number> [x16|x1]",
        "storage" => "<items per hour> | <hopper speed> <items per hour>",
        "allaystorage" => "<items per hour>",
        "rates" => "<items> <seconds>",
        "random" => "<max> | <min> <max>",
        "nether" | "overworld" => "[x z] | [x y z]",
        "dist" => "[3d] x y z [x y z]  (2D: x z [x z])",
        "secondstohopperclock" | "secondstorepeater" => "<seconds>",
        "signaltoitems" => "<container> <signal>",
        "barter" => "togold <amount> <item> | toitem <gold> <item> | list",
        "craft" | "track" => "<item> [amount] | <item> <depth> <amount>",
        "craftinv" => "<item> [depth]",
        "count" | "find" => "<item>",
        "untrack" => "[item]",
        "project" => "save <name> | load <name> | delete <name> | list | plan",
        "stash" => "[clear]",
        "hud" => "tl | tr | bl | br | compact | full",
        "fuel" => "<items to smelt> [fuel item]",
        "xp" => "<level> | <from level> <to level>",
        "beacon" => "<layers 1-4> [beacons]",
        "area" => "x y z [x y z]",
        "circle" | "sphere" => "<radius>",
        "chunk" => "[x z]",
        _ => "",
    };
    format!("/calc {name} {rest}")
}

pub fn usage(name: &str) -> CalcError {
    CalcError::with("usage", usage_line(name))
}

/// What the commands ask the game.
pub trait World {
    fn eval(&self, input: &str, stack_size: u32) -> Result<f64, CalcError>;
    /// The player's feet, `None` outside a world.
    fn position(&self) -> Option<[f64; 3]>;
    /// The player's level and the progress into it.
    fn experience(&self) -> Option<(u32, f32)>;
    /// Items by id; `packed` also counts what shulker boxes and bundles hold.
    fn inventory(&self, packed: bool) -> HashMap<String, u64>;
    fn recipe_book(&self) -> craft::Book;
    fn stack_size(&self, item: &str) -> u32;
    fn is_item(&self, item: &str) -> bool;
    /// A fuel's burn time in ticks.
    fn burn_time(&self, item: &str) -> Option<u32>;
    fn seed(&self) -> u64;
    /// The piglin barter table from the game's data, empty where it can't be read.
    fn barter_table(&self) -> Vec<barter::Barter>;
}

/// The words of a command line; spaces inside parentheses don't split.
pub fn words(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, None);
    for (i, c) in line.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if c.is_whitespace() && depth <= 0 {
            if let Some(from) = start.take() {
                out.push(&line[from..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(from) = start {
        out.push(&line[from..]);
    }
    out
}

/// `text` without its first `n` words; `parts` must be [`words`] of `text`.
pub fn after<'a>(text: &'a str, parts: &[&'a str], n: usize) -> &'a str {
    match parts.get(n) {
        Some(word) => &text[word.as_ptr() as usize - text.as_ptr() as usize..],
        None => "",
    }
}

/// `piston`, `Piston` or `minecraft:piston` as a full id.
pub fn item_id(word: &str) -> String {
    let word = word.to_ascii_lowercase();
    if word.contains(':') {
        word
    } else {
        format!("minecraft:{word}")
    }
}

/// How many single-letter changes (a swap of neighbours counts as one) turn `a` into `b`.
fn typos(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![(0..=b.len()).collect::<Vec<_>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let change = rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let mut best = change.min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

/// The name nearest to a mistyped `word`, if one is near enough to be what was meant.
pub fn closest<'a>(word: &str, names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let word: String = word.to_lowercase().chars().take(64).collect();
    let allowed = (word.chars().count() / 3).min(3);
    names
        .into_iter()
        .map(|name| (typos(&word, name), name))
        .filter(|(distance, _)| *distance <= allowed)
        .min()
        .map(|(_, name)| name)
}

/// The full id of the item `word` names, or an error that offers the one probably meant.
pub fn known_item(world: &dyn World, word: &str) -> Result<String, CalcError> {
    let id = item_id(word);
    if world.is_item(&id) {
        return Ok(id);
    }
    let (book, carried) = (world.recipe_book(), world.inventory(true));
    let names = book
        .items()
        .chain(carried.keys().map(String::as_str))
        .map(|name| name.strip_prefix("minecraft:").unwrap_or(name));
    let typed = id.strip_prefix("minecraft:").unwrap_or(&id);
    Err(match closest(typed, names) {
        Some(near) => CalcError {
            key: "unknown_item_near",
            args: vec![word.to_owned(), near.to_owned()],
        },
        None => CalcError::with("unknown_item", word),
    })
}

/// A result as the clipboard gets it: no thousands separators, so it pastes into an
/// expression or a command.
pub fn plain(value: f64) -> String {
    let text = num(value);
    if text.contains('e') {
        text
    } else {
        text.replace(',', "")
    }
}

/// The calculation in a chat message such as `=2*64`, if it is one to keep from the server.
/// `ok` says whether an input evaluates. Text that is none (`=)`, `=D`, `=-)`, a sentence
/// such as `=3 days left`) is sent as typed.
pub fn chat_calculation<'a>(message: &'a str, ok: &dyn Fn(&str) -> bool) -> Option<&'a str> {
    let input = message.strip_prefix('=')?.trim();
    if ok(input) {
        return Some(input);
    }
    // A broken calculation starts with a number: show its error instead of sending it.
    let numeric = input
        .trim_start_matches(|c: char| "-(√∛∜ ".contains(c))
        .starts_with(|c: char| c.is_ascii_digit());
    let sentence = input.contains(' ')
        && input
            .split_whitespace()
            .any(|word| word.chars().count() > 1 && word.chars().all(char::is_alphabetic));
    (numeric && !sentence).then_some(input)
}

/// Whether a key pressed over an item may be taken from the screen: not where it could be
/// text, in an anvil's name box or, for a plain character, the creative search.
pub fn may_take_key(screen: &str, menu: Option<&str>, key: &str, modifiers: u32) -> bool {
    let types = key
        .strip_prefix("key.keyboard.")
        .is_some_and(|name| name.chars().count() == 1 || name == "space");
    // Control, alt and the system key make no text.
    let plain = modifiers & !1 == 0;
    match screen {
        "inventory" => menu != Some("minecraft:anvil"),
        "creative" => !(types && plain),
        _ => false,
    }
}

/// What the track key over an item asks for: one more than is carried already, and one more
/// again each time. A goal of what the player holds would be reached at once.
pub fn hovered_amount(tracked: Option<u64>, carried: u64) -> u64 {
    tracked.unwrap_or(0).max(carried).saturating_add(1)
}

/// `input<TAB>result` per line, oldest first; the newest [`HISTORY_KEPT`] of the good ones.
pub fn parse_history(text: &str) -> Vec<(String, f64)> {
    let mut entries: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let (input, value) = line.rsplit_once('\t')?;
            Some((input.to_owned(), value.parse().ok()?))
        })
        .collect();
    let extra = entries.len().saturating_sub(HISTORY_KEPT);
    entries.drain(..extra);
    entries
}

/// Refuses a body the evaluator can't read, by calling it with ones. Errors that depend on
/// the values (a division by zero, a factorial of a fraction) are left for the real call.
pub fn check_body(store: &custom::Store, name: &str) -> Result<(), CalcError> {
    let Some(function) = store.functions.get(name) else {
        return Ok(());
    };
    let call = format!("{name}({})", vec!["1"; function.params.len()].join(","));
    let vars = Vars {
        player: Some([1.0; 4]),
        user: store.vars.clone(),
        ..Vars::default()
    };
    match expr::eval(&call, &vars, &store.functions) {
        Err(error) if ["syntax", "unknown_name", "arity", "too_deep"].contains(&error.key) => {
            Err(error)
        }
        _ => Ok(()),
    }
}

/// The most places `find` lists.
const FIND_ROWS: usize = 8;

/// Where the remembered containers hold `item`, nearest first, as seen from `from` in
/// `dimension`.
pub fn find_lines(
    memory: &stash::Stash,
    item: &str,
    dimension: &str,
    from: [f64; 3],
    now: u64,
) -> Vec<Line> {
    let hits = memory.find(item, dimension, from);
    let id = || Arg::Item(item.to_owned());
    if hits.is_empty() {
        return vec![Line::new("find_none", vec![id()])];
    }
    let number = |n: u64| Arg::Value(num(n as f64));
    let mut lines = vec![Line::new(
        "find_header",
        vec![id(), number(memory.total(item))],
    )];
    for hit in hits.iter().take(FIND_ROWS) {
        let age = Arg::Input(stash::age(hit.seen, now));
        let [x, y, z] = hit.spot.pos;
        let position = Arg::Value(format!("{x} {y} {z}"));
        let block = Arg::Item(hit.block.clone());
        // The ender chest has no place: it is wherever the player opens one.
        lines.push(if hit.spot.dimension.is_empty() {
            Line::new("find_ender", vec![number(hit.count), age])
        } else if hit.spot.dimension == dimension {
            Line::new("find_row", vec![number(hit.count), block, position, age])
        } else {
            let elsewhere = hit.spot.dimension.trim_start_matches("minecraft:");
            Line::new(
                "find_elsewhere",
                vec![
                    number(hit.count),
                    block,
                    Arg::Input(elsewhere.to_owned()),
                    position,
                    age,
                ],
            )
        });
    }
    if hits.len() > FIND_ROWS {
        lines.push(Line::new(
            "find_more",
            vec![number((hits.len() - FIND_ROWS) as u64)],
        ));
    }
    lines
}

/// `<item> [amount]` or `<item> <depth> <amount>`, CalcMod's order.
pub fn craft_arguments(
    world: &dyn World,
    name: &str,
    args: &[&str],
) -> Result<track::Goal, CalcError> {
    let eval = |input: &str| count(world.eval(input, 64)?);
    let (item, depth, amount) = match args {
        [item] => (item, 1, 1),
        [item, amount] => (item, 1, eval(amount)?),
        [item, depth, amount] => (item, eval(depth)?, eval(amount)?),
        _ => return Err(usage(name)),
    };
    Ok(track::Goal {
        item: known_item(world, item)?,
        amount,
        depth: depth.clamp(1, 16) as u32,
    })
}

/// The commands that are numbers in, lines out. `rest` is everything after the command's
/// name and `args` its [`words`].
pub fn run(world: &dyn World, name: &str, rest: &str, args: &[&str]) -> Reply {
    let eval = |input: &str| world.eval(input, 64);
    let here = || {
        world
            .position()
            .ok_or_else(|| CalcError::with("no_player", name))
    };
    match name {
        "itemtostack" | "stacktoitem" | "itemtosb" | "sbtoitem" => {
            let (input, size) = match args.split_last() {
                Some((&flag @ ("x1" | "x16" | "x64"), before)) if !before.is_empty() => {
                    let cut = rest.trim_end().len() - flag.len();
                    (rest[..cut].trim_end(), flag[1..].parse().unwrap_or(64))
                }
                _ => (rest, 64),
            };
            if input.is_empty() {
                return Err(usage(name));
            }
            let value = world.eval(input, size)?;
            match name {
                "itemtostack" => units::item_to_stack(value, input, size),
                "stacktoitem" => units::stack_to_item(value, input, size),
                "itemtosb" => units::item_to_sb(value, input, size),
                _ => units::sb_to_item(value, input, size),
            }
        }
        "storage" => match args {
            [rate] => farm::sorters(eval(rate)?, rate, 1.0),
            [speed, rate] => farm::sorters(eval(rate)?, rate, eval(speed)?),
            _ => Err(usage(name)),
        },
        "allaystorage" if !rest.is_empty() => farm::allays(world.eval(rest, 1)?, rest),
        "rates" => match args {
            [items, seconds] => farm::rates(eval(items)?, eval(seconds)?, items, seconds),
            _ => Err(usage(name)),
        },
        "random" => {
            let (min, max) = match args {
                [max] => (0.0, eval(max)?),
                ["minmax", min, max] | [min, max] => (eval(min)?, eval(max)?),
                _ => return Err(usage(name)),
            };
            farm::random(min, max, world.seed())
        }
        "nether" | "overworld" => {
            let pos = match args {
                [] => here()?,
                // The height doesn't change through a portal; outside a world it is 0.
                [x, z] => [
                    eval(x)?,
                    world.position().map_or(0.0, |p| p[1].floor()),
                    eval(z)?,
                ],
                [x, y, z] => [eval(x)?, eval(y)?, eval(z)?],
                _ => return Err(usage(name)),
            };
            if name == "nether" {
                coords::nether(pos)
            } else {
                coords::overworld(pos)
            }
        }
        "dist" => {
            let (three_d, args) = match args {
                ["3d", tail @ ..] => (true, tail),
                _ => (false, args),
            };
            let flat = |x: &str, z: &str| Ok::<_, CalcError>([eval(x)?, 0.0, eval(z)?]);
            let full =
                |x: &str, y: &str, z: &str| Ok::<_, CalcError>([eval(x)?, eval(y)?, eval(z)?]);
            let (a, b) = match args {
                [x, z] if !three_d => (here()?, flat(x, z)?),
                [x, y, z] => (here()?, full(x, y, z)?),
                [x, z, x2, z2] if !three_d => (flat(x, z)?, flat(x2, z2)?),
                [x, y, z, x2, y2, z2] => (full(x, y, z)?, full(x2, y2, z2)?),
                _ => return Err(usage(name)),
            };
            coords::distance(a, b, three_d)
        }
        "secondstohopperclock" if !rest.is_empty() => redstone::hopper_clock(eval(rest)?, rest),
        "secondstorepeater" if !rest.is_empty() => redstone::repeater(eval(rest)?, rest),
        "signaltoitems" => match args {
            [container, signal @ ..] if !signal.is_empty() => {
                redstone::signal_to_items(container, eval(&signal.join(" "))?)
            }
            _ => Err(usage(name)),
        },
        "barter" => match args {
            ["togold", amount, item] => {
                barter::to_gold(&world.barter_table(), eval(amount)?, amount, item)
            }
            ["toitem", gold, item] => {
                barter::to_items(&world.barter_table(), eval(gold)?, gold, item)
            }
            ["list"] => barter::list(&world.barter_table()),
            _ => Err(usage(name)),
        },
        "craft" => {
            let goal = craft_arguments(world, name, args)?;
            let have = world.inventory(true);
            let plan = craft::plan(
                &world.recipe_book(),
                &goal.item,
                goal.amount,
                goal.depth,
                &have,
            )?;
            Ok(craft::plan_lines(&plan, &goal.item, goal.amount, &|id| {
                world.stack_size(id)
            }))
        }
        "craftinv" => {
            // "How many can I make" counts whole chains, from logs to the tool.
            let (item, depth) = match args {
                [item] => (item, 16),
                [item, depth] => (item, count(eval(depth)?)?.clamp(1, 16) as u32),
                _ => return Err(usage(name)),
            };
            let item = known_item(world, item)?;
            let book = world.recipe_book();
            if !book.has(&item) {
                return Err(CalcError::with("no_recipe", item));
            }
            let most = craft::max_craftable(&book, &item, depth, &world.inventory(true));
            Ok(craft::max_lines(&item, most, world.stack_size(&item)))
        }
        "count" => match args {
            [item] => {
                let item = known_item(world, item)?;
                tools::carried(
                    &item,
                    &world.inventory(false),
                    &world.inventory(true),
                    world.stack_size(&item),
                )
            }
            _ => Err(usage(name)),
        },
        "fuel" => {
            // The last word is the fuel when it names an item; else it ends the expression.
            let (input, named) = match args.split_last() {
                Some((last, before)) if !before.is_empty() && world.is_item(&item_id(last)) => {
                    let cut = rest.trim_end().len() - last.len();
                    (rest[..cut].trim_end(), Some(item_id(last)))
                }
                _ => (rest, None),
            };
            if input.is_empty() {
                return Err(usage(name));
            }
            tools::fuel(
                eval(input)?,
                input,
                named.as_deref(),
                &|id| world.burn_time(id),
                &|id| world.stack_size(id),
            )
        }
        "xp" => {
            let (level, progress) = world.experience().unwrap_or((0, 0.0));
            match args {
                [to] => tools::experience(f64::from(level), progress, eval(to)?),
                [from, to] => tools::experience(eval(from)?, 0.0, eval(to)?),
                _ => Err(usage(name)),
            }
        }
        "beacon" => match args {
            [level] => tools::beacon(eval(level)?, 1.0),
            [level, beacons] => tools::beacon(eval(level)?, eval(beacons)?),
            _ => Err(usage(name)),
        },
        "area" => {
            let point =
                |x: &str, y: &str, z: &str| Ok::<_, CalcError>([eval(x)?, eval(y)?, eval(z)?]);
            match args {
                [x, y, z] => tools::area(here()?, point(x, y, z)?),
                [x, y, z, x2, y2, z2] => tools::area(point(x, y, z)?, point(x2, y2, z2)?),
                _ => Err(usage(name)),
            }
        }
        "circle" | "sphere" if !rest.is_empty() => tools::shape(eval(rest)?, name == "sphere"),
        "chunk" => match args {
            [] => {
                let [x, _, z] = here()?;
                tools::chunk(x, z)
            }
            [x, z] => tools::chunk(eval(x)?, eval(z)?),
            _ => Err(usage(name)),
        },
        _ => Err(usage(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A world with a player at -40.5 72 3.5, level 5, some items and the torch recipe.
    struct Fake {
        player: bool,
    }

    impl World for Fake {
        fn eval(&self, input: &str, stack_size: u32) -> Result<f64, CalcError> {
            let vars = Vars {
                stack_size,
                ..Vars::default()
            };
            expr::eval(input, &vars, &Default::default())
        }
        fn position(&self) -> Option<[f64; 3]> {
            self.player.then_some([-40.5, 72.0, 3.5])
        }
        fn experience(&self) -> Option<(u32, f32)> {
            self.player.then_some((5, 0.0))
        }
        fn inventory(&self, packed: bool) -> HashMap<String, u64> {
            let coal = if packed { 70 } else { 6 };
            HashMap::from([
                ("minecraft:coal".to_owned(), coal),
                ("minecraft:stick".to_owned(), 3),
            ])
        }
        fn recipe_book(&self) -> craft::Book {
            let one = |id: &str| vec![format!("minecraft:{id}")];
            craft::Book::new(vec![craft::PlanRecipe {
                output: "minecraft:torch".to_owned(),
                count: 4,
                ingredients: vec![one("coal"), one("stick")],
            }])
        }
        fn stack_size(&self, _: &str) -> u32 {
            64
        }
        fn is_item(&self, item: &str) -> bool {
            let names = ["coal", "dirt", "stick", "torch"];
            names.iter().any(|name| item == item_id(name))
        }
        fn burn_time(&self, item: &str) -> Option<u32> {
            (item == "minecraft:coal").then_some(1600)
        }
        fn barter_table(&self) -> Vec<barter::Barter> {
            let drop = |item: &str| barter::Drop {
                item: format!("minecraft:{item}"),
                weight: 1,
                min: 1,
                max: 1,
                ..barter::Drop::default()
            };
            barter::table(vec![drop("gravel"), drop("string")])
        }
        fn seed(&self) -> u64 {
            7
        }
    }

    fn ask(line: &str) -> Reply {
        let parts = words(line);
        run(
            &Fake { player: true },
            parts[0],
            after(line, &parts, 1),
            &parts[1..],
        )
    }

    /// The first line's key and arguments.
    fn first(line: &str) -> (&'static str, Vec<String>) {
        let reply = ask(line).unwrap_or_else(|error| panic!("{line}: {error:?}"));
        let args = reply[0]
            .args
            .iter()
            .map(|arg| match arg {
                Arg::Input(t) | Arg::Value(t) | Arg::Item(t) => t.clone(),
            })
            .collect();
        (reply[0].key, args)
    }

    #[test]
    fn words_keep_parentheses_together() {
        let line = "rates  (3 * (sb + 1))  60 ";
        let parts = words(line);
        assert_eq!(parts, ["rates", "(3 * (sb + 1))", "60"]);
        assert_eq!(after(line, &parts, 2), "60 ");
        assert_eq!(after(line, &parts, 3), "");
        // Unbalanced text splits without panicking: the stray `)` is cancelled by the `(`.
        assert_eq!(words(") ( zł 1"), [")", "(", "zł", "1"]);
    }

    #[test]
    fn the_stack_size_flag_changes_the_variables_too() {
        // `stack` follows the flag: 3 stacks of 16 are 48 items.
        assert_eq!(
            first("itemtostack 3*stack x16").1,
            ["3*stack", "16", "3", "0"]
        );
        assert_eq!(first("itemtostack 3*stack").1, ["3*stack", "64", "3", "0"]);
        assert_eq!(first("itemtostack 100 x1 ").1[1], "1");
        assert_eq!(ask("itemtostack").unwrap_err().key, "usage");
    }

    #[test]
    fn distance_forms() {
        // Two numbers are x z, measured from the player.
        assert_eq!(first("dist -41 100").1[2], "97");
        assert_eq!(first("dist 0 0 3 4").1[2], "5");
        // Without 3d the height is ignored; with it, it counts.
        assert_eq!(first("dist 0 0 0 3 12 4").1[2], "5");
        assert_eq!(
            first("dist 3d 0 0 0 3 12 4"),
            (
                "distance_3d",
                vec!["0 0 0".into(), "3 12 4".into(), "13".into()]
            )
        );
        assert_eq!(ask("dist 3d 1 2").unwrap_err().key, "usage");
    }

    #[test]
    fn portals_use_the_player_when_asked_nothing() {
        // -40.5 is block -41, which is Nether block -6.
        assert_eq!(first("nether").1, ["-41 72 3", "-6 72 0"]);
        assert_eq!(first("nether 800 -80").1, ["800 72 -80", "100 72 -10"]);
        let nowhere = Fake { player: false };
        assert_eq!(
            run(&nowhere, "nether", "", &[]).unwrap_err().key,
            "no_player"
        );
        assert!(run(&nowhere, "nether", "8 8", &["8", "8"]).is_ok());
    }

    #[test]
    fn crafting_counts_the_inventory() {
        let goal =
            craft_arguments(&Fake { player: true }, "craft", &["Torch", "2", "2*4"]).unwrap();
        assert_eq!(
            goal,
            track::Goal {
                item: "minecraft:torch".into(),
                amount: 8,
                depth: 2
            }
        );
        assert_eq!(first("craftinv torch").1[1], "12");
        assert!(
            ask("craft torch 8")
                .unwrap()
                .iter()
                .any(|l| l.key == "craft_ready")
        );
        assert_eq!(ask("craft torch 1 2 3").unwrap_err().key, "usage");
    }

    #[test]
    fn a_mistyped_item_is_told_apart_from_one_that_cannot_be_made() {
        let error = |line: &str| ask(line).unwrap_err();
        for command in ["craft", "craftinv", "count"] {
            let near = error(&format!("{command} Troch"));
            assert_eq!(near.key, "unknown_item_near", "{command}");
            assert_eq!(near.args, ["Troch", "torch"]);
        }
        assert_eq!(error("craft netherite").key, "unknown_item");
        assert_eq!(error("craft create:troch").key, "unknown_item");
        // Too short to guess from, and a real item without a recipe.
        assert_eq!(error("craft xy").key, "unknown_item");
        assert_eq!(error("craft dirt").key, "no_recipe");
    }

    #[test]
    fn the_nearest_name_wins_and_far_ones_are_not_offered() {
        let names = ["iron_ingot", "iron_nugget", "diamond", "gold_ingot"];
        let near = |word| closest(word, names);
        assert_eq!(near("iron_ignot"), Some("iron_ingot"));
        assert_eq!(near("diamonds"), Some("diamond"));
        assert_eq!(near("Dimond"), Some("diamond"));
        assert_eq!(near("emerald"), None);
        assert_eq!(near(""), None);
    }

    #[test]
    fn counting_separates_what_is_packed() {
        let reply = ask("count coal").unwrap();
        assert_eq!(reply[0].args[1], Arg::Value("70 (1 st + 6)".into()));
        assert_eq!(reply[1].args[0], Arg::Value("64 (1 st)".into()));
    }

    #[test]
    fn fuel_takes_a_trailing_fuel_name_or_lists_the_common_ones() {
        let named = ask("fuel 2*64 coal").unwrap();
        assert_eq!(named[0].args[0], Arg::Input("2*64".into()));
        assert_eq!(named[1].args[1], Arg::Value("16".into()));
        assert_eq!(ask("fuel 10 dirt").unwrap_err().key, "not_fuel");
        // A last word that is no item belongs to the expression.
        assert_eq!(first("fuel 2 * stack").1, ["2 * stack"]);
        assert_eq!(ask("fuel coal").unwrap_err().key, "unknown_name");
    }

    #[test]
    fn xp_starts_at_the_players_level_or_a_given_one() {
        // Level 5 is 55 points, level 10 is 160.
        assert_eq!(first("xp 10").1, ["5", "10", "105"]);
        assert_eq!(first("xp 0 10").1, ["0", "10", "160"]);
    }

    #[test]
    fn every_subcommand_has_a_usage_or_needs_none() {
        let bare = ["help", "variables", "history", "share"];
        for name in SUBCOMMANDS {
            let has = usage_line(name).trim_end() != format!("/calc {name}");
            assert_eq!(has, !bare.contains(name), "{name}");
        }
    }

    #[test]
    fn no_command_panics_on_junk() {
        let junk = [
            "",
            "x16",
            "x1",
            "3d",
            "( ( (",
            "zł √ ∜",
            "1 2 3 4 5 6 7",
            "-1",
            "1e308 1e308",
            "togold",
            "minmax",
            "coal",
        ];
        for name in SUBCOMMANDS {
            for rest in junk {
                let _ = run(&Fake { player: true }, name, rest, &words(rest));
                let _ = run(&Fake { player: false }, name, rest, &words(rest));
            }
        }
    }

    #[test]
    fn only_calculations_stay_off_the_server() {
        let ok = |input: &str| expr::eval(input, &Vars::default(), &Default::default()).is_ok();
        for kept in ["=2+2", "= 2 * sb", "=pi", "=2+", "=2*stak", "=-(1/0)"] {
            assert!(chat_calculation(kept, &ok).is_some(), "{kept}");
        }
        for sent in [
            "=)",
            "=D",
            "=-)",
            "=(",
            "=",
            "=hello",
            "=3 days left",
            "=2 dni później",
            "2+2",
        ] {
            assert_eq!(chat_calculation(sent, &ok), None, "{sent}");
        }
    }

    #[test]
    fn history_keeps_the_newest_good_lines() {
        let mut text: String = (0..250).map(|i| format!("{i}+0\t{i}\n")).collect();
        text.push_str("broken line\n2\tnot a number\n");
        let history = parse_history(&text);
        assert_eq!(history.len(), HISTORY_KEPT);
        assert_eq!(history.first().unwrap().1, 50.0);
        assert_eq!(history.last().unwrap().1, 249.0);
    }

    #[test]
    fn a_function_body_is_checked_when_saved() {
        let check = |body: &str| {
            let mut store = custom::Store::default();
            store.add_function("f", body)?;
            check_body(&store, "f")
        };
        assert!(check("[a]*9").is_ok());
        assert!(check("1+1").is_ok());
        assert!(check("1/([a]-1)").is_ok());
        assert_eq!(check("[a]*").unwrap_err().key, "syntax");
        assert_eq!(check("[a]*nope").unwrap_err().key, "unknown_name");
        assert_eq!(check("f([a])").unwrap_err().key, "too_deep");
    }

    #[test]
    fn copied_results_have_no_separators() {
        assert_eq!(plain(1_234_567.5), "1234567.5");
        assert_eq!(item_id("Piston"), "minecraft:piston");
        assert_eq!(item_id("create:cogwheel"), "create:cogwheel");
    }

    /// A language file's text for `key`: these files hold one `"key": "text"` per line.
    fn translation<'a>(file: &'a str, key: &str) -> Option<&'a str> {
        let start = format!("\"{key}\": \"");
        file.lines()
            .find_map(|line| line.trim().strip_prefix(&start))
    }

    fn remembered() -> stash::Stash {
        let mut memory = stash::Stash::default();
        let mut put = |dimension: &str, block: &str, x: i32, count: u64| {
            let spot = stash::spot(dimension, block, [x, 64, 0], None);
            let items = std::collections::BTreeMap::from([("minecraft:coal".to_owned(), count)]);
            memory.remember(spot, None, block, items, 100);
        };
        put("minecraft:the_nether", "minecraft:barrel", 1, 3);
        put("minecraft:overworld", "minecraft:chest", 90, 5);
        put("minecraft:overworld", "minecraft:chest", 10, 7);
        put("minecraft:overworld", "minecraft:ender_chest", 500, 11);
        memory
    }

    #[test]
    fn find_lists_the_ender_chest_then_the_nearest_then_other_dimensions() {
        let lines = find_lines(
            &remembered(),
            "minecraft:coal",
            "minecraft:overworld",
            [0.0, 64.0, 0.0],
            220,
        );
        let keys: Vec<_> = lines.iter().map(|line| line.key).collect();
        assert_eq!(
            keys,
            [
                "find_header",
                "find_ender",
                "find_row",
                "find_row",
                "find_elsewhere"
            ]
        );
        assert_eq!(lines[0].args[1], Arg::Value("26".into()));
        assert_eq!(lines[2].args[2], Arg::Value("10 64 0".into()));
        assert_eq!(lines[2].args[3], Arg::Input("2min".into()));
        assert_eq!(lines[4].args[2], Arg::Input("the_nether".into()));
        let none = find_lines(&remembered(), "minecraft:dirt", "x", [0.0; 3], 0);
        assert_eq!(none[0].key, "find_none");
    }

    /// A wrong placeholder count only shows up in game, as a broken chat line.
    #[test]
    fn every_line_a_command_answers_has_its_text_in_both_languages() {
        let files = [
            include_str!("../assets/calc_is_short_for_calculator/lang/en_us.json"),
            include_str!("../assets/calc_is_short_for_calculator/lang/pl_pl.json"),
        ];
        let lines = [
            "itemtostack 100",
            "stacktoitem 3",
            "itemtosb 4000",
            "sbtoitem 2",
            "storage 20000",
            "storage 2 20000",
            "allaystorage 500",
            "rates 10 5",
            "random 4",
            "nether",
            "overworld 1 2",
            "dist 0 0 600 800",
            "dist 3d 0 0 0 9 9 9",
            "secondstohopperclock 10",
            "secondstorepeater 3",
            "signaltoitems chest 7",
            "barter togold 3 gravel",
            "barter toitem 64 string",
            "craft torch",
            "craft torch 400",
            "craft torch 2 4000",
            "craftinv torch",
            "craftinv torch 1",
            "count coal",
            "count stick",
            "fuel 500",
            "xp 40",
            "beacon 4 3",
            "area 1 2 3",
            "circle 12",
            "sphere 12",
            "chunk",
            // Errors.
            "itemtostack 1.5",
            "nether 1 2 3 4",
            "craft dirt",
            "craft nothing",
            "craft troch",
            "craft torch 0",
            "craft torch 2000000",
            "beacon 9",
            "fuel 1 coal coal",
            "signaltoitems pot 1",
            "signaltoitems chest 99",
            "barter togold 1 dirt",
            "barter togold 1 gravle",
            "barter list",
            "circle 5000",
            "random 9 1",
            "rates 1 0",
            "secondstohopperclock 9000",
            "itemtostack 1/0",
            "itemtostack nope",
        ];
        let mut answered = 0;
        for command in lines {
            let (keys, kind): (Vec<(String, usize)>, &str) = match ask(command) {
                Ok(reply) => (
                    reply
                        .iter()
                        .map(|line| (line.key.to_owned(), line.args.len()))
                        .collect(),
                    "msg",
                ),
                Err(error) => (vec![(error.key.to_owned(), error.args.len())], "error"),
            };
            for (key, args) in keys {
                for file in files {
                    let key = format!("calc_is_short_for_calculator.{kind}.{key}");
                    let text = translation(file, &key)
                        .unwrap_or_else(|| panic!("{command}: no text for {key}"));
                    assert_eq!(text.matches("%s").count(), args, "{command}: {key}");
                }
                answered += 1;
            }
        }
        assert!(answered > lines.len());

        // The answers that need recipes of other stations, remembered containers or projects.
        let one = |id: &str| vec![format!("minecraft:{id}")];
        let made = |output: &str, count: u64, slots: Vec<Vec<String>>| craft::PlanRecipe {
            output: format!("minecraft:{output}"),
            count,
            ingredients: slots,
        };
        let book = craft::Book::new(vec![made("pane", 16, vec![one("glass"), one("milk")])])
            .with(
                craft::Station::Cut,
                vec![made("glass", 1, vec![one("block")])],
            )
            .with(
                craft::Station::Smelt,
                vec![made("block", 1, vec![one("sand")])],
            )
            .with_remainders(HashMap::from([(
                "minecraft:milk".into(),
                "minecraft:bucket".into(),
            )]));
        let goals = [("minecraft:pane".to_owned(), 20, 16)];
        let plan = craft::plan_many(&book, &goals, &HashMap::new()).unwrap();
        let mut extra = craft::many_lines(&plan, 1, &|_| 64);
        for key in [
            "smelt_step",
            "cut_step",
            "craft_fuel",
            "craft_return",
            "craft_header_many",
        ] {
            assert!(extra.iter().any(|line| line.key == key), "no {key} line");
        }
        let seen = remembered();
        for dimension in ["minecraft:overworld", "minecraft:the_end"] {
            extra.extend(find_lines(
                &seen,
                "minecraft:coal",
                dimension,
                [0.0; 3],
                200,
            ));
        }
        extra.extend(find_lines(&seen, "minecraft:dirt", "x", [0.0; 3], 0));
        let mut crowded = seen.clone();
        for x in 0..20 {
            let spot = stash::spot("x", "minecraft:barrel", [x, 0, 0], None);
            let items = std::collections::BTreeMap::from([("minecraft:coal".to_owned(), 1)]);
            crowded.remember(spot, None, "minecraft:barrel", items, 0);
        }
        extra.extend(find_lines(&crowded, "minecraft:coal", "x", [0.0; 3], 0));
        let mut projects = track::Projects::default();
        let goal = track::Goal {
            item: "minecraft:pane".into(),
            amount: 1,
            depth: 1,
        };
        let mut errors = vec![
            projects.save("a").unwrap_err(),
            projects.load("a").unwrap_err(),
        ];
        for i in 0..=track::MAX_GOALS {
            let item = format!("minecraft:item_{i}");
            if let Err(error) = projects.add(track::Goal {
                item,
                ..goal.clone()
            }) {
                errors.push(error);
            }
        }
        errors.extend(
            (0..=track::MAX_PROJECTS).filter_map(|i| projects.save(&format!("p{i}")).err()),
        );
        let answers = extra
            .iter()
            .map(|line| {
                (
                    format!("calc_is_short_for_calculator.msg.{}", line.key),
                    line.args.len(),
                )
            })
            .chain(errors.iter().map(|error| {
                (
                    format!("calc_is_short_for_calculator.error.{}", error.key),
                    error.args.len(),
                )
            }));
        for (key, args) in answers {
            for file in files {
                let text = translation(file, &key).unwrap_or_else(|| panic!("no text for {key}"));
                assert_eq!(text.matches("%s").count(), args, "{key}");
            }
        }
    }

    #[test]
    fn keys_that_could_be_text_are_left_to_the_screen() {
        assert!(may_take_key("inventory", None, "key.keyboard.r", 0));
        assert!(!may_take_key(
            "inventory",
            Some("minecraft:anvil"),
            "key.keyboard.r",
            0
        ));
        assert!(!may_take_key("creative", None, "key.keyboard.r", 0));
        assert!(!may_take_key("creative", None, "key.keyboard.r", 1));
        assert!(may_take_key("creative", None, "key.keyboard.r", 2));
        assert!(may_take_key("creative", None, "key.keyboard.f6", 0));
        assert!(!may_take_key("chat", None, "key.keyboard.f6", 0));
    }

    #[test]
    fn the_track_key_asks_for_one_more_than_the_player_has() {
        assert_eq!(hovered_amount(None, 0), 1);
        assert_eq!(hovered_amount(None, 1), 2);
        assert_eq!(hovered_amount(Some(2), 1), 3);
        // Picked up more than was asked for in the meantime.
        assert_eq!(hovered_amount(Some(2), 10), 11);
    }
}
