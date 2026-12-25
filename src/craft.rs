//! Crafting planner: what a craft needs, what the inventory covers, what is still missing,
//! and the crafts to make in an order that can be followed from top to bottom.
//! Pure: `std` and `crate::types` only.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};

use crate::types::*;

/// The largest amount a request may ask for.
const MAX_AMOUNT: u64 = 1_000_000;
/// Quantities above this are refused before they could overflow.
const MAX_QUANTITY: u64 = 1_000_000_000_000;
/// Crafts expanded by one plan: a guard against recipe graphs that branch too much.
const MAX_EXPANSIONS: u32 = 100_000;
/// Goals one `plan_many` call takes.
const MAX_GOALS: usize = 64;

/// Where an item is made: a crafting grid, a stonecutter or a furnace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Station {
    Craft,
    Cut,
    Smelt,
}

/// A recipe as the game gives it to the planner.
#[derive(Clone, Debug)]
pub struct PlanRecipe {
    pub output: String,
    pub count: u64,
    /// One entry per filled grid slot: the item ids it accepts, preferred first.
    pub ingredients: Vec<Vec<String>>,
}

/// The answer of `plan`. Every list is merged per item id.
#[derive(Debug, Default)]
pub struct Plan {
    /// Items still missing (raw materials), in first-need order.
    pub need: Vec<(String, u64)>,
    /// Items taken from the inventory, in first-use order.
    pub used: Vec<(String, u64)>,
    /// Crafts (item, times), ingredients before the things they go into.
    pub steps: Vec<(String, u64)>,
    /// Surplus after crafting.
    pub left: Vec<(String, u64)>,
    /// Output made for the request: times * recipe count (at least the amount).
    #[cfg_attr(not(test), allow(dead_code))] // part of the planner's answer, checked by tests
    pub made: u64,
    /// Where each item in `steps` is made.
    pub stations: HashMap<String, Station>,
    /// Furnace operations: the times of all smelting steps.
    pub smelted: u64,
    /// Items handed back by the crafts (remainders), merged per id.
    pub returned: Vec<(String, u64)>,
}

/// A recipe with normalised ids and the facts the planner asks about.
#[derive(Debug)]
struct Recipe {
    output: String,
    count: u64,
    /// Per slot, the ids it accepts (no duplicates, preferred first).
    slots: Vec<Vec<String>>,
    /// A recipe no ingredient is made with, only the requested item if it has nothing else:
    /// converting back and forth (ingot <-> block, stone <-> cobblestone) or recolouring.
    reversible: bool,
    /// The station that makes it.
    station: Station,
}

/// All known recipes, indexed by output.
pub struct Book {
    recipes: Vec<Recipe>,
    by_output: HashMap<String, Vec<usize>>,
    /// Item -> the item handed back when one of it is used up.
    remainders: HashMap<String, String>,
}

impl Book {
    pub fn new(recipes: Vec<PlanRecipe>) -> Book {
        Book {
            recipes: Vec::new(),
            by_output: HashMap::new(),
            remainders: HashMap::new(),
        }
        .with(Station::Craft, recipes)
    }

    /// Adds recipes made at `station`. Furnace recipes that make nuggets or take ore are left out.
    pub fn with(mut self, station: Station, recipes: Vec<PlanRecipe>) -> Book {
        for r in recipes {
            let kept = if station == Station::Smelt {
                smelt_only(r)
            } else {
                Some(r)
            };
            if let Some(recipe) = kept.and_then(|r| build(r, station)) {
                self.recipes.push(recipe);
            }
        }
        self.reindex();
        self
    }

    /// Every item a recipe makes or takes, some more than once.
    pub fn items(&self) -> impl Iterator<Item = &str> {
        self.recipes.iter().flat_map(|recipe| {
            let taken = recipe.slots.iter().flatten();
            std::iter::once(&recipe.output)
                .chain(taken)
                .map(String::as_str)
        })
    }

    /// Items handed back when one of the key is used up by a recipe.
    pub fn with_remainders(mut self, remainders: HashMap<String, String>) -> Book {
        for (item, back) in remainders {
            if !item.trim().is_empty() && !back.trim().is_empty() {
                self.remainders.insert(norm(&item), norm(&back));
            }
        }
        self
    }

    /// Recomputes what depends on the whole recipe list: reversibility and the indexes.
    fn reindex(&mut self) {
        // (output, input) of every recipe of a station that takes one kind of item only.
        let singles = |station: Station| -> HashSet<(String, String)> {
            self.recipes
                .iter()
                .filter(|r| r.station == station)
                .filter_map(|r| single_input(&r.slots).map(|input| (r.output.clone(), input)))
                .collect()
        };
        let (crafted, smelted) = (singles(Station::Craft), singles(Station::Smelt));
        for r in &mut self.recipes {
            let input = single_input(&r.slots);
            r.reversible = match r.station {
                Station::Craft => {
                    // X <- only Y when some recipe makes Y from only X. Packing nine into a
                    // storage block stays usable: an anvil's iron blocks are ingots.
                    let both_ways = input
                        .as_ref()
                        .is_some_and(|y| crafted.contains(&(y.clone(), r.output.clone())));
                    let packing = r.slots.len() == 9 && r.output.ends_with("_block");
                    // Taking nine out of a block (also a waxed one, which isn't a pair).
                    let unpacking = r.slots.len() == 1 && r.count == 9;
                    unpacking || (both_ways && !packing) || recolours(&r.output, &r.slots)
                }
                // Cutting back what the furnace makes the other way round (stone into the
                // cobblestone it was smelted from).
                Station::Cut => input
                    .as_ref()
                    .is_some_and(|y| smelted.contains(&(y.clone(), r.output.clone()))),
                Station::Smelt => false,
            };
        }
        self.by_output.clear();
        for (i, r) in self.recipes.iter().enumerate() {
            self.by_output.entry(r.output.clone()).or_default().push(i);
        }
    }

    pub fn has(&self, item: &str) -> bool {
        self.by_output.contains_key(&norm(item))
    }

    /// Whether `item` is made from something that can itself be made from `item`.
    fn rings(&self, item: &str) -> bool {
        let usable = |output: &str| {
            self.by_output
                .get(output)
                .into_iter()
                .flatten()
                .map(|&i| &self.recipes[i])
                .filter(|recipe| !recipe.reversible)
        };
        usable(item).any(|recipe| {
            recipe.slots.iter().flatten().any(|input| {
                usable(input).any(|back| back.slots.iter().flatten().any(|id| id == item))
            })
        })
    }

    /// The recipe to make `item` with. `top` is the requested item, which may use a reversible
    /// recipe when it has nothing else; an ingredient never does. `making` are the items being
    /// made right now: a recipe fed by nothing else would only go in a circle.
    fn pick(
        &self,
        item: &str,
        top: bool,
        have: &HashMap<String, u64>,
        making: &[String],
    ) -> Option<usize> {
        let mut best: Option<usize> = None;
        for &i in self.by_output.get(item)? {
            if !top && (self.recipes[i].reversible || circles(&self.recipes[i], making)) {
                continue;
            }
            best = match best {
                Some(b) if !self.beats(i, b, have) => Some(b),
                _ => Some(i),
            };
        }
        best
    }

    /// Whether recipe `a` is preferred to `b` (`b` is the earlier one in the book, so a full tie
    /// keeps `b`): non-reversible first; then the larger share of slots the inventory covers;
    /// then, between recipes of the same materials, fewer of them per output item (the
    /// stonecutter's stairs); then one that hands nothing back (sugar from cane, not honey);
    /// then Craft before Cut before Smelt.
    fn beats(&self, a: usize, b: usize, have: &HashMap<String, u64>) -> bool {
        let (ra, rb) = (&self.recipes[a], &self.recipes[b]);
        if ra.reversible != rb.reversible {
            return !ra.reversible;
        }
        let (sa, sb) = (ra.slots.len() as u128, rb.slots.len() as u128);
        let (ca, cb) = (
            coverage(&ra.slots, have) as u128,
            coverage(&rb.slots, have) as u128,
        );
        let share = (cb * sa).cmp(&(ca * sb));
        if share != Ordering::Equal {
            return share == Ordering::Less;
        }
        let materials =
            |r: &Recipe| -> BTreeSet<String> { r.slots.iter().flatten().cloned().collect() };
        if !ra.reversible && materials(ra) == materials(rb) {
            let per = (sa * u128::from(rb.count)).cmp(&(sb * u128::from(ra.count)));
            if per != Ordering::Equal {
                return per == Ordering::Less;
            }
        }
        let hands_back = |r: &Recipe| {
            r.slots.iter().any(|slot| {
                slot.first()
                    .is_some_and(|id| self.remainders.contains_key(id))
            })
        };
        if hands_back(ra) != hands_back(rb) {
            return !hands_back(ra);
        }
        station_rank(ra.station) < station_rank(rb.station)
    }
}

/// Whether every item the recipe could take is already being made.
fn circles(recipe: &Recipe, making: &[String]) -> bool {
    recipe.slots.iter().flatten().all(|id| making.contains(id))
}

/// Whether a recipe dyes one colour of the output into another: some slot takes several
/// items of the output's own family (`white_wool` from any wool).
fn recolours(output: &str, slots: &[Vec<String>]) -> bool {
    let Some((_, family)) = output.rsplit_once('_') else {
        return false;
    };
    let family = format!("_{family}");
    slots
        .iter()
        .any(|slot| slot.iter().filter(|id| id.ends_with(&family)).count() >= 2)
}

/// Plans `amount` of `item`. `depth` is how many levels of recipes are resolved (clamped to
/// 1..=16): 1 lists the direct ingredients, 2 also crafts those, and so on. The requested item is always crafted and
/// never taken from `have`.
pub fn plan(
    book: &Book,
    item: &str,
    amount: u64,
    depth: u32,
    have: &HashMap<String, u64>,
) -> Result<Plan, CalcError> {
    plan_many(book, &[(item.to_owned(), amount, depth)], have)
}

/// Plans each goal `(item, amount, depth)` in order, with one surplus pool and one inventory
/// shared by all of them: what an earlier goal makes beyond its amount feeds the later ones.
/// `plan` is `plan_many` with one goal.
pub fn plan_many(
    book: &Book,
    goals: &[(String, u64, u32)],
    have: &HashMap<String, u64>,
) -> Result<Plan, CalcError> {
    if goals.len() > MAX_GOALS {
        return Err(CalcError::new("craft_too_big"));
    }
    let mut p = Planner {
        book,
        depth: 1,
        target: String::new(),
        chain: Vec::new(),
        goal_items: goals.iter().map(|(item, _, _)| norm(item)).collect(),
        inv: normalize_have(have),
        pool: Tally::default(),
        used: Tally::default(),
        need: Tally::default(),
        crafts: Tally::default(),
        deps: HashMap::new(),
        expansions: 0,
        stations: HashMap::new(),
        returned: Tally::default(),
    };
    let mut made_total = 0u64;
    for (item, amount, depth) in goals {
        let (amount, depth) = (*amount, *depth);
        if amount == 0 {
            return Err(CalcError::new("amount_zero"));
        }
        if amount > MAX_AMOUNT {
            return Err(CalcError::new("craft_too_big"));
        }
        let target = norm(item);
        let index = book
            .pick(&target, true, &p.inv, &[])
            .ok_or_else(|| CalcError::with("no_recipe", item.as_str()))?;
        let recipe = &book.recipes[index];
        let times = amount.div_ceil(recipe.count);
        let made = times.saturating_mul(recipe.count);
        p.target = target.clone();
        p.depth = depth.clamp(1, 16);
        p.chain = vec![target.clone()];
        for (alts, mult) in groups(&recipe.slots) {
            p.demand(alts, times.saturating_mul(mult), 1, &target)?;
        }
        p.crafts.add(&target, times);
        p.stations.insert(target.clone(), recipe.station);
        // The overshoot is surplus like any other: later goals may use it.
        p.pool.add(&target, made.saturating_sub(amount));
        made_total = made_total.saturating_add(made);
    }
    let steps = order_steps(&p.crafts, &p.deps);
    let smelted = steps
        .iter()
        .filter(|(id, _)| p.stations.get(id.as_str()) == Some(&Station::Smelt))
        .fold(0u64, |sum, (_, n)| sum.saturating_add(*n));
    Ok(Plan {
        need: p.need.pairs(),
        used: p.used.pairs(),
        steps,
        left: p.pool.pairs(),
        made: made_total,
        stations: p.stations,
        smelted,
        returned: p.returned.pairs(),
    })
}

/// The most of `item` (a multiple of the recipe count, at most 1,000,000) that the inventory
/// alone allows. 0 when there is no recipe.
pub fn max_craftable(book: &Book, item: &str, depth: u32, have: &HashMap<String, u64>) -> u64 {
    let target = norm(item);
    let inv = normalize_have(have);
    let Some(index) = book.pick(&target, true, &inv, &[]) else {
        return 0;
    };
    let count = book.recipes[index].count;
    let top_times = MAX_AMOUNT / count;
    let feasible = |times: u64| -> bool {
        times == 0 || plan(book, item, times * count, depth, have).is_ok_and(|p| p.need.is_empty())
    };
    if top_times == 0 {
        return 0;
    }
    if feasible(top_times) {
        return top_times * count;
    }
    // Invariant: `lo` is feasible, `hi` is not.
    let (mut lo, mut hi) = (0u64, top_times);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if feasible(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo * count
}

/// The chat lines of a plan.
pub fn plan_lines(
    plan: &Plan,
    item: &str,
    amount: u64,
    stack_size: &dyn Fn(&str) -> u32,
) -> Vec<Line> {
    let mut lines = vec![Line::new(
        "craft_header",
        vec![Arg::Value(num(amount as f64)), Arg::Item(norm(item))],
    )];
    lines.extend(detail_lines(plan, stack_size));
    lines
}

/// The chat lines of a plan made from several goals.
pub fn many_lines(plan: &Plan, goals: usize, stack_size: &dyn Fn(&str) -> u32) -> Vec<Line> {
    let mut lines = vec![Line::new(
        "craft_header_many",
        vec![Arg::Value(num(goals as f64))],
    )];
    lines.extend(detail_lines(plan, stack_size));
    lines
}

/// The lines after the header: have, need or ready, steps, fuel, returned, left.
fn detail_lines(plan: &Plan, stack_size: &dyn Fn(&str) -> u32) -> Vec<Line> {
    let mut lines = Vec::new();
    for (id, n) in &plan.used {
        lines.push(Line::new(
            "craft_have",
            vec![Arg::Item(id.clone()), Arg::Value(num(*n as f64))],
        ));
    }
    if plan.need.is_empty() {
        lines.push(Line::new("craft_ready", Vec::new()));
    }
    for (id, n) in &plan.need {
        let stack = stack_size(id.as_str());
        lines.push(counted("craft_need", "craft_need_few", id, *n, stack));
    }
    let station = |id: &str| plan.stations.get(id).copied().unwrap_or(Station::Craft);
    let stepped = plan.steps.len() > 1
        || plan
            .steps
            .iter()
            .any(|(id, _)| station(id.as_str()) != Station::Craft);
    if stepped {
        for (id, n) in &plan.steps {
            let key = match station(id.as_str()) {
                Station::Craft => "craft_step",
                Station::Cut => "cut_step",
                Station::Smelt => "smelt_step",
            };
            lines.push(Line::new(
                key,
                vec![Arg::Item(id.clone()), Arg::Value(num(*n as f64))],
            ));
        }
    }
    if plan.smelted > 0 {
        let fuel = plan.smelted.div_ceil(8);
        lines.push(Line::new("craft_fuel", vec![Arg::Value(num(fuel as f64))]));
    }
    for (id, n) in &plan.returned {
        lines.push(Line::new(
            "craft_return",
            vec![Arg::Item(id.clone()), Arg::Value(num(*n as f64))],
        ));
    }
    for (id, n) in &plan.left {
        lines.push(Line::new(
            "craft_left",
            vec![Arg::Item(id.clone()), Arg::Value(num(*n as f64))],
        ));
    }
    lines
}

/// The line for `max_craftable`.
pub fn max_lines(item: &str, count: u64, stack_size: u32) -> Vec<Line> {
    vec![counted(
        "craft_max",
        "craft_max_few",
        &norm(item),
        count,
        stack_size,
    )]
}

/// `short` (item, count) when `count` is less than a stack, else `long` with the breakdown.
fn counted(
    long: &'static str,
    short: &'static str,
    item: &str,
    count: u64,
    stack_size: u32,
) -> Line {
    let mut args = vec![Arg::Item(item.to_owned()), Arg::Value(num(count as f64))];
    // Unstackable items have no stacks to speak of.
    if stack_size <= 1 || count < u64::from(stack_size) {
        return Line::new(short, args);
    }
    args.push(Arg::Value(describe(count, stack_size)));
    Line::new(long, args)
}

/// Ids as the planner keeps them: `minecraft:` in front of a bare id.
fn norm(id: &str) -> String {
    let id = id.trim();
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

/// A furnace recipe as the planner keeps it: no recipe makes nuggets, and ore is not an input
/// (ore blocks need silk touch). `None` when nothing is left of the recipe.
fn smelt_only(mut r: PlanRecipe) -> Option<PlanRecipe> {
    if norm(&r.output).ends_with("_nugget") {
        return None;
    }
    for slot in &mut r.ingredients {
        slot.retain(|alt| !norm(alt).ends_with("_ore"));
    }
    Some(r)
}

fn station_rank(station: Station) -> u8 {
    match station {
        Station::Craft => 0,
        Station::Cut => 1,
        Station::Smelt => 2,
    }
}

fn build(r: PlanRecipe, station: Station) -> Option<Recipe> {
    if r.count == 0 || r.ingredients.is_empty() {
        return None;
    }
    let mut slots = Vec::with_capacity(r.ingredients.len());
    for slot in &r.ingredients {
        let mut alts: Vec<String> = Vec::new();
        for alt in slot {
            if alt.trim().is_empty() {
                continue;
            }
            let id = norm(alt);
            if !alts.contains(&id) {
                alts.push(id);
            }
        }
        if alts.is_empty() {
            return None;
        }
        slots.push(alts);
    }
    Some(Recipe {
        output: norm(&r.output),
        count: r.count,
        slots,
        reversible: false,
        station,
    })
}

/// The one item every slot takes, when all slots take the same single item.
fn single_input(slots: &[Vec<String>]) -> Option<String> {
    let first = slots.first()?.first()?;
    let same = slots
        .iter()
        .all(|slot| slot.len() == 1 && slot[0] == *first);
    same.then(|| first.clone())
}

/// How many slots have an alternative in the inventory.
fn coverage(slots: &[Vec<String>], have: &HashMap<String, u64>) -> usize {
    slots
        .iter()
        .filter(|slot| slot.iter().any(|alt| have.get(alt).is_some_and(|n| *n > 0)))
        .count()
}

/// Identical slots as one group with a multiplicity, so their demand is covered in one go.
fn groups(slots: &[Vec<String>]) -> Vec<(&[String], u64)> {
    let mut out: Vec<(&[String], u64)> = Vec::new();
    for slot in slots {
        let alts = slot.as_slice();
        if let Some(pos) = out.iter().position(|(known, _)| *known == alts) {
            out[pos].1 += 1;
        } else {
            out.push((alts, 1));
        }
    }
    out
}

fn normalize_have(have: &HashMap<String, u64>) -> HashMap<String, u64> {
    let mut out: HashMap<String, u64> = HashMap::new();
    for (id, n) in have {
        if *n > 0 {
            let slot = out.entry(norm(id)).or_insert(0);
            *slot = slot.saturating_add(*n);
        }
    }
    out
}

/// Takes up to `max` of `id` out of `map`; returns what was taken.
fn take_from(map: &mut HashMap<String, u64>, id: &str, max: u64) -> u64 {
    match map.get_mut(id) {
        Some(n) => {
            let taken = (*n).min(max);
            *n -= taken;
            taken
        }
        None => 0,
    }
}

/// Counts per item id, remembering the order the ids first appeared in.
#[derive(Default)]
struct Tally {
    order: Vec<String>,
    amounts: HashMap<String, u64>,
}

impl Tally {
    fn add(&mut self, id: &str, n: u64) {
        if n == 0 {
            return;
        }
        if let Some(v) = self.amounts.get_mut(id) {
            *v = v.saturating_add(n);
        } else {
            self.order.push(id.to_owned());
            self.amounts.insert(id.to_owned(), n);
        }
    }

    fn take(&mut self, id: &str, max: u64) -> u64 {
        take_from(&mut self.amounts, id, max)
    }

    fn get(&self, id: &str) -> u64 {
        self.amounts.get(id).copied().unwrap_or(0)
    }

    fn pairs(&self) -> Vec<(String, u64)> {
        self.order
            .iter()
            .filter_map(|id| {
                let n = self.get(id);
                (n > 0).then(|| (id.clone(), n))
            })
            .collect()
    }
}

/// The working state of one plan.
struct Planner<'a> {
    book: &'a Book,
    depth: u32,
    target: String,
    /// The items being expanded right now, outermost first.
    chain: Vec<String>,
    /// What the inventory still holds.
    inv: HashMap<String, u64>,
    /// Surplus of crafts, usable by later demands before anything else.
    pool: Tally,
    used: Tally,
    need: Tally,
    /// Times each item is crafted, in the order the crafts finished.
    crafts: Tally,
    /// Per crafted item, the crafted items its crafts take in.
    deps: HashMap<String, BTreeSet<String>>,
    expansions: u32,
    /// The items the goals ask for: another goal never takes them from the inventory.
    goal_items: HashSet<String>,
    /// Where each crafted item is made.
    stations: HashMap<String, Station>,
    /// Items handed back by the crafts.
    returned: Tally,
}

impl<'a> Planner<'a> {
    /// Covers `qty` of one ingredient slot. `alts` are the ids the slot accepts, `level` is the
    /// slot's item's distance from the requested item, `parent` the item the slot belongs to.
    fn demand(
        &mut self,
        alts: &[String],
        qty: u64,
        level: u32,
        parent: &str,
    ) -> Result<(), CalcError> {
        if qty > MAX_QUANTITY {
            return Err(CalcError::new("craft_too_big"));
        }
        let mut rem = qty;
        for alt in alts {
            // An item is never taken from the surplus pool for its own goal.
            if *alt == self.target {
                continue;
            }
            let taken = self.pool.take(alt, rem);
            if taken > 0 {
                rem -= taken;
                self.link(parent, alt);
                self.consume(alt, taken);
            }
            if rem == 0 {
                return Ok(());
            }
        }
        for alt in alts {
            // No goal item is taken from the inventory: a goal's own item not for itself, another
            // goal's only from the pool.
            if self.goal_items.contains(alt) {
                continue;
            }
            let taken = take_from(&mut self.inv, alt, rem);
            if taken > 0 {
                rem -= taken;
                self.used.add(alt, taken);
                self.consume(alt, taken);
            }
            if rem == 0 {
                return Ok(());
            }
        }
        let Some(first) = alts.first() else {
            return Ok(());
        };
        // First whatever the inventory can feed: spruce logs make the planks even when the
        // slot lists oak first.
        for alt in alts {
            if !self.expandable(alt, level) {
                continue;
            }
            let part = rem.min(self.direct_yield(alt));
            if part > 0 {
                self.link(parent, alt);
                self.expand(alt, part, level)?;
                self.consume(alt, part);
                rem -= part;
            }
            if rem == 0 {
                return Ok(());
            }
        }
        // With nothing to go on, the slot's preferred item decides: if it is a raw material
        // (a log), ask for it rather than craft a later alternative (wood made of logs).
        // Except one that leads round in a ring (a chiseled block made of slabs that are cut
        // from chiseled blocks): then the next that doesn't.
        let wanted = alts
            .iter()
            .find(|alt| !self.book.rings(alt))
            .unwrap_or(first);
        if self.expandable(wanted, level) {
            self.link(parent, wanted);
            self.expand(wanted, rem, level)?;
        } else {
            self.need.add(wanted, rem);
        }
        self.consume(wanted, rem);
        Ok(())
    }

    /// How many of `item` the inventory's items make in one craft step, without crafting
    /// anything else first.
    fn direct_yield(&self, item: &str) -> u64 {
        let Some(index) = self.book.pick(item, false, &self.inv, &self.chain) else {
            return 0;
        };
        let recipe = &self.book.recipes[index];
        groups(&recipe.slots)
            .iter()
            .map(|(alts, mult)| {
                let held = alts
                    .iter()
                    .filter(|alt| !self.goal_items.contains(alt.as_str()))
                    .filter_map(|alt| self.inv.get(alt))
                    .fold(0u64, |sum, n| sum.saturating_add(*n));
                held / mult
            })
            .min()
            .map_or(0, |times| times.saturating_mul(recipe.count))
    }

    /// Crafts `item` enough times to give `rem` more of it; the rest goes to the pool.
    fn expand(&mut self, item: &str, rem: u64, level: u32) -> Result<(), CalcError> {
        self.expansions += 1;
        if self.expansions > MAX_EXPANSIONS {
            return Err(CalcError::new("craft_too_big"));
        }
        let book = self.book;
        let index = book
            .pick(item, false, &self.inv, &self.chain)
            .ok_or_else(|| CalcError::with("no_recipe", item))?;
        let recipe = &book.recipes[index];
        let times = rem.div_ceil(recipe.count);
        let made = times.saturating_mul(recipe.count);
        self.chain.push(item.to_owned());
        for (alts, mult) in groups(&recipe.slots) {
            self.demand(alts, times.saturating_mul(mult), level + 1, item)?;
        }
        self.chain.pop();
        self.crafts.add(item, times);
        self.stations.insert(item.to_owned(), recipe.station);
        self.pool.add(item, made.saturating_sub(rem));
        Ok(())
    }

    /// One `item` used up by a recipe: its remainder, if any, is handed back.
    fn consume(&mut self, item: &str, n: u64) {
        let book = self.book;
        if let Some(back) = book.remainders.get(item) {
            self.returned.add(back, n);
        }
    }

    /// Whether `item` may be crafted as an ingredient at this level.
    fn expandable(&self, item: &str, level: u32) -> bool {
        level < self.depth && !self.chain.iter().any(|c| c == item) && {
            // The item itself counts as being made while its recipe is chosen.
            let mut making = self.chain.clone();
            making.push(item.to_owned());
            self.book.pick(item, false, &self.inv, &making).is_some()
        }
    }

    fn link(&mut self, parent: &str, child: &str) {
        if parent != child {
            self.deps
                .entry(parent.to_owned())
                .or_default()
                .insert(child.to_owned());
        }
    }
}

/// The crafted items in an order where every item comes after the items it takes in. Ties keep
/// the order the crafts finished in; a requested item comes after everything it takes in.
fn order_steps(crafts: &Tally, deps: &HashMap<String, BTreeSet<String>>) -> Vec<(String, u64)> {
    let names: Vec<&str> = crafts.order.iter().map(String::as_str).collect();
    let index: HashMap<&str, usize> = names.iter().enumerate().map(|(i, n)| (*n, i)).collect();
    let n = names.len();
    let mut waiting = vec![0usize; n];
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, name) in names.iter().enumerate() {
        for dep in deps.get(*name).into_iter().flatten() {
            if let Some(&j) = index.get(dep.as_str())
                && j != i
            {
                waiting[i] += 1;
                before[j].push(i);
            }
        }
    }
    // Kahn's algorithm, always taking the earliest finished item that is ready.
    let mut ready: BinaryHeap<Reverse<usize>> =
        (0..n).filter(|&i| waiting[i] == 0).map(Reverse).collect();
    let mut placed = vec![false; n];
    let mut order = Vec::with_capacity(n);
    while let Some(Reverse(i)) = ready.pop() {
        placed[i] = true;
        order.push(i);
        for &k in &before[i] {
            waiting[k] -= 1;
            if waiting[k] == 0 {
                ready.push(Reverse(k));
            }
        }
    }
    // Only a cycle between items can get here; keep the finish order for those.
    order.extend((0..n).filter(|&i| !placed[i]));
    order
        .into_iter()
        .map(|i| (names[i].to_owned(), crafts.get(names[i])))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe(output: &str, count: u64, slots: &[&[&str]]) -> PlanRecipe {
        PlanRecipe {
            output: output.to_owned(),
            count,
            ingredients: slots
                .iter()
                .map(|slot| slot.iter().map(|id| (*id).to_owned()).collect())
                .collect(),
        }
    }

    /// `slots` copies of one single-item slot.
    fn same(output: &str, count: u64, input: &str, slots: usize) -> PlanRecipe {
        PlanRecipe {
            output: output.to_owned(),
            count,
            ingredients: vec![vec![input.to_owned()]; slots],
        }
    }

    fn have(items: &[(&str, u64)]) -> HashMap<String, u64> {
        items.iter().map(|(id, n)| ((*id).to_owned(), *n)).collect()
    }

    fn mc(id: &str) -> String {
        format!("minecraft:{id}")
    }

    fn pairs(list: &[(&str, u64)]) -> Vec<(String, u64)> {
        list.iter().map(|(id, n)| (mc(id), *n)).collect()
    }

    const PLANKS: &[&str] = &["oak_planks", "spruce_planks", "birch_planks"];
    const COBBLE: &[&str] = &["cobblestone"];

    fn wood_recipes() -> Vec<PlanRecipe> {
        vec![
            recipe("oak_planks", 4, &[&["oak_log"]]),
            recipe("spruce_planks", 4, &[&["spruce_log"]]),
            recipe("birch_planks", 4, &[&["birch_log"]]),
            recipe("sticks", 4, &[PLANKS, PLANKS]),
            recipe(
                "piston",
                1,
                &[
                    PLANKS,
                    PLANKS,
                    PLANKS,
                    COBBLE,
                    COBBLE,
                    COBBLE,
                    COBBLE,
                    &["iron_ingot"],
                    &["redstone"],
                ],
            ),
            recipe("combo", 1, &[&["oak_planks"], &["sticks"]]),
        ]
    }

    fn iron_recipes() -> Vec<PlanRecipe> {
        vec![
            same("iron_ingot", 1, "iron_nugget", 9),
            same("iron_nugget", 9, "iron_ingot", 1),
            same("iron_block", 1, "iron_ingot", 9),
            same("iron_ingot", 9, "iron_block", 1),
        ]
    }

    /// Simulates the steps top to bottom with `have` plus `need` in stock, and checks that every
    /// craft finds its ingredients and that the requested amount exists at the end.
    fn assert_followable(
        recipes: &[PlanRecipe],
        item: &str,
        amount: u64,
        have: &HashMap<String, u64>,
        p: &Plan,
    ) {
        let mut stock: HashMap<String, u64> = have
            .iter()
            .map(|(id, n)| (if id.contains(':') { id.clone() } else { mc(id) }, *n))
            .collect();
        for (id, n) in &p.need {
            *stock.entry(id.clone()).or_default() += n;
        }
        for (id, times) in &p.steps {
            let r = recipes
                .iter()
                .find(|r| mc(&r.output) == *id)
                .unwrap_or_else(|| panic!("no recipe for step {id}"));
            for slot in &r.ingredients {
                let mut rem = *times;
                for alt in slot {
                    let in_stock = stock.entry(mc(alt)).or_default();
                    let taken = (*in_stock).min(rem);
                    *in_stock -= taken;
                    rem -= taken;
                }
                assert_eq!(rem, 0, "step {id} runs short of an ingredient");
            }
            *stock.entry(id.clone()).or_default() += times * r.count;
        }
        let got = stock.get(&mc(item)).copied().unwrap_or(0);
        assert!(got >= amount, "{item}: {got} made, {amount} asked");
    }

    #[test]
    fn planks_round_up_to_whole_crafts() {
        let p = plan(&Book::new(wood_recipes()), "oak_planks", 5, 1, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("oak_log", 2)]));
        assert_eq!(p.steps, pairs(&[("oak_planks", 2)]));
        assert_eq!(p.left, pairs(&[("oak_planks", 3)]));
        assert_eq!(p.made, 8);
    }

    #[test]
    fn sticks_take_any_plank_type_from_inventory() {
        let book = Book::new(wood_recipes());
        let inv = have(&[("oak_planks", 1), ("birch_planks", 1)]);
        let p = plan(&book, "sticks", 4, 1, &inv).unwrap();
        assert!(p.need.is_empty());
        assert_eq!(p.used, pairs(&[("oak_planks", 1), ("birch_planks", 1)]));
        assert_eq!(p.steps, pairs(&[("sticks", 1)]));
        assert!(p.left.is_empty());
        assert_eq!(p.made, 4);
        assert_followable(&wood_recipes(), "sticks", 4, &inv, &p);
    }

    #[test]
    fn sticks_from_logs_need_one_log_and_leave_planks() {
        let p = plan(&Book::new(wood_recipes()), "sticks", 4, 2, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("oak_log", 1)]));
        assert_eq!(p.steps, pairs(&[("oak_planks", 1), ("sticks", 1)]));
        assert_eq!(p.left, pairs(&[("oak_planks", 2)]));
        assert_eq!(p.made, 4);
    }

    #[test]
    fn shared_planks_are_crafted_once_for_both_slots() {
        // Six sticks take 2 crafts, so 4 planks: one planks craft (4), not one per slot.
        let book = Book::new(wood_recipes());
        let p = plan(&book, "sticks", 6, 2, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("oak_log", 1)]));
        assert_eq!(p.steps, pairs(&[("oak_planks", 1), ("sticks", 2)]));
        assert_eq!(p.left, pairs(&[("sticks", 2)]));
        assert_eq!(p.made, 8);
        assert_followable(&wood_recipes(), "sticks", 6, &have(&[]), &p);
    }

    #[test]
    fn surplus_planks_serve_a_second_branch_without_a_second_craft() {
        // combo needs one planks and one sticks; sticks needs two planks. The planks craft makes
        // 4: one goes to combo, two to sticks, one stays in the pool.
        let book = Book::new(wood_recipes());
        let p = plan(&book, "combo", 1, 2, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("oak_log", 1)]));
        assert_eq!(
            p.steps,
            pairs(&[("oak_planks", 1), ("sticks", 1), ("combo", 1)])
        );
        assert_eq!(p.left, pairs(&[("oak_planks", 1), ("sticks", 3)]));
        assert_followable(&wood_recipes(), "combo", 1, &have(&[]), &p);
    }

    #[test]
    fn piston_from_full_inventory_needs_nothing() {
        let book = Book::new(wood_recipes());
        let inv = have(&[
            ("oak_planks", 2),
            ("birch_planks", 1),
            ("minecraft:cobblestone", 4),
            ("iron_ingot", 1),
            ("redstone", 1),
        ]);
        let p = plan(&book, "piston", 1, 1, &inv).unwrap();
        assert!(p.need.is_empty());
        assert_eq!(
            p.used,
            pairs(&[
                ("oak_planks", 2),
                ("birch_planks", 1),
                ("cobblestone", 4),
                ("iron_ingot", 1),
                ("redstone", 1),
            ])
        );
        assert_eq!(p.steps, pairs(&[("piston", 1)]));
        assert!(p.left.is_empty());
        assert_followable(&wood_recipes(), "piston", 1, &inv, &p);
    }

    #[test]
    fn piston_planks_come_from_logs_and_the_rest_is_missing() {
        let book = Book::new(wood_recipes());
        let inv = have(&[("oak_log", 2), ("cobblestone", 4), ("redstone", 1)]);
        let p = plan(&book, "piston", 2, 2, &inv).unwrap();
        assert_eq!(
            p.used,
            pairs(&[("oak_log", 2), ("cobblestone", 4), ("redstone", 1)])
        );
        assert_eq!(
            p.need,
            pairs(&[("cobblestone", 4), ("iron_ingot", 2), ("redstone", 1)])
        );
        assert_eq!(p.steps, pairs(&[("oak_planks", 2), ("piston", 2)]));
        assert_eq!(p.left, pairs(&[("oak_planks", 2)]));
        assert_followable(&wood_recipes(), "piston", 2, &inv, &p);
    }

    #[test]
    fn ingot_from_nuggets_uses_the_reversible_recipe_but_nuggets_stay_raw() {
        let book = Book::new(iron_recipes());
        let p = plan(&book, "iron_ingot", 1, 3, &have(&[("iron_nugget", 4)])).unwrap();
        assert_eq!(p.used, pairs(&[("iron_nugget", 4)]));
        assert_eq!(p.need, pairs(&[("iron_nugget", 5)]));
        assert_eq!(p.steps, pairs(&[("iron_ingot", 1)]));
        assert_eq!(p.made, 1);
        assert!(p.left.is_empty());
    }

    #[test]
    fn block_keeps_its_ingots_raw() {
        let book = Book::new(iron_recipes());
        let p = plan(&book, "iron_block", 1, 3, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("iron_ingot", 9)]));
        assert_eq!(p.steps, pairs(&[("iron_block", 1)]));
    }

    #[test]
    fn ingot_from_a_block_in_the_inventory() {
        let book = Book::new(iron_recipes());
        let p = plan(&book, "iron_ingot", 9, 3, &have(&[("iron_block", 1)])).unwrap();
        assert!(p.need.is_empty());
        assert_eq!(p.used, pairs(&[("iron_block", 1)]));
        assert_eq!(p.steps, pairs(&[("iron_ingot", 1)]));
        assert_eq!(p.made, 9);
    }

    #[test]
    fn a_tie_between_recipes_goes_to_the_earlier_one() {
        // Nothing in the inventory: the 9-nuggets recipe comes first in the book. Nine ingots
        // are nine crafts of nine nuggets each.
        let book = Book::new(iron_recipes());
        let p = plan(&book, "iron_ingot", 9, 3, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("iron_nugget", 81)]));
        assert_eq!(p.steps, pairs(&[("iron_ingot", 9)]));
    }

    #[test]
    fn three_cycle_does_not_expand_the_requested_item_again() {
        // alpha <- beta <- gamma <- alpha. Making alpha needs alpha somewhere in the loop.
        let book = Book::new(vec![
            same("alpha", 1, "beta", 1),
            same("beta", 1, "gamma", 1),
            same("gamma", 1, "alpha", 1),
        ]);
        let recipes = vec![
            same("alpha", 1, "beta", 1),
            same("beta", 1, "gamma", 1),
            same("gamma", 1, "alpha", 1),
        ];
        let inv = have(&[("gamma", 1)]);
        let p = plan(&book, "alpha", 3, 4, &inv).unwrap();
        // Gamma is only ever made of alpha, which is being made: it is asked for, not alpha.
        assert_eq!(p.need, pairs(&[("gamma", 2)]));
        assert_eq!(p.used, pairs(&[("gamma", 1)]));
        assert_eq!(p.steps, pairs(&[("beta", 3), ("alpha", 3)]));
        assert!(p.left.is_empty());
        assert_followable(&recipes, "alpha", 3, &inv, &p);

        // Depth 2 stops before gamma: gamma is raw.
        let shallow = plan(&book, "alpha", 3, 2, &inv).unwrap();
        assert_eq!(shallow.need, pairs(&[("gamma", 2)]));
        assert_eq!(shallow.steps, pairs(&[("beta", 3), ("alpha", 3)]));
    }

    #[test]
    fn the_requested_item_is_never_taken_from_the_inventory() {
        let book = Book::new(wood_recipes());
        let p = plan(&book, "sticks", 4, 2, &have(&[("sticks", 10)])).unwrap();
        assert!(p.used.is_empty());
        assert_eq!(p.need, pairs(&[("oak_log", 1)]));
        assert_eq!(p.steps, pairs(&[("oak_planks", 1), ("sticks", 1)]));
    }

    #[test]
    fn bad_requests_are_refused() {
        let book = Book::new(wood_recipes());
        assert_eq!(
            plan(&book, "sticks", 0, 1, &have(&[])).unwrap_err(),
            CalcError::new("amount_zero")
        );
        assert_eq!(
            plan(&book, "sticks", 1_000_001, 1, &have(&[])).unwrap_err(),
            CalcError::new("craft_too_big")
        );
        assert_eq!(
            plan(&book, "dirt", 1, 1, &have(&[])).unwrap_err(),
            CalcError::with("no_recipe", "dirt")
        );
        assert!(book.has("sticks") && book.has("minecraft:sticks"));
        assert!(!book.has("dirt"));
    }

    #[test]
    fn max_with_mixed_plank_types() {
        // 3 oak + 5 birch planks: 8 planks make 4 crafts of sticks, 16 sticks.
        let book = Book::new(wood_recipes());
        let inv = have(&[("oak_planks", 3), ("birch_planks", 5)]);
        assert_eq!(max_craftable(&book, "sticks", 1, &inv), 16);
    }

    #[test]
    fn max_from_logs_through_planks() {
        // 3 logs make 12 planks, 6 crafts of sticks, 24 sticks.
        let book = Book::new(wood_recipes());
        let inv = have(&[("oak_log", 3)]);
        assert_eq!(max_craftable(&book, "sticks", 2, &inv), 24);
        assert_eq!(max_craftable(&book, "oak_planks", 1, &inv), 12);
    }

    #[test]
    fn max_is_zero_without_a_recipe() {
        let book = Book::new(wood_recipes());
        assert_eq!(max_craftable(&book, "dirt", 3, &have(&[("oak_log", 3)])), 0);
    }

    #[test]
    fn plan_lines_show_header_needs_steps_and_left_over() {
        let book = Book::new(wood_recipes());
        let p = plan(&book, "sticks", 6, 2, &have(&[])).unwrap();
        let lines = plan_lines(&p, "sticks", 6, &|_| 64);
        assert_eq!(
            lines,
            vec![
                Line::new(
                    "craft_header",
                    vec![Arg::Value("6".into()), Arg::Item("minecraft:sticks".into())]
                ),
                Line::new(
                    "craft_need_few",
                    vec![
                        Arg::Item("minecraft:oak_log".into()),
                        Arg::Value("1".into())
                    ]
                ),
                Line::new(
                    "craft_step",
                    vec![
                        Arg::Item("minecraft:oak_planks".into()),
                        Arg::Value("1".into())
                    ]
                ),
                Line::new(
                    "craft_step",
                    vec![Arg::Item("minecraft:sticks".into()), Arg::Value("2".into())]
                ),
                Line::new(
                    "craft_left",
                    vec![Arg::Item("minecraft:sticks".into()), Arg::Value("2".into())]
                ),
            ]
        );
    }

    #[test]
    fn plan_lines_say_ready_and_describe_big_needs() {
        let book = Book::new(wood_recipes());
        let ready = plan(&book, "sticks", 4, 1, &have(&[("oak_planks", 2)])).unwrap();
        assert_eq!(
            plan_lines(&ready, "sticks", 4, &|_| 64),
            vec![
                Line::new(
                    "craft_header",
                    vec![Arg::Value("4".into()), Arg::Item("minecraft:sticks".into())]
                ),
                Line::new(
                    "craft_have",
                    vec![
                        Arg::Item("minecraft:oak_planks".into()),
                        Arg::Value("2".into())
                    ]
                ),
                Line::new("craft_ready", Vec::new()),
            ]
        );
        // 100 logs of stacks of 64: 1 stack + 36.
        let big = plan(&book, "oak_planks", 400, 1, &have(&[])).unwrap();
        assert_eq!(
            plan_lines(&big, "oak_planks", 400, &|_| 64)[1],
            Line::new(
                "craft_need",
                vec![
                    Arg::Item("minecraft:oak_log".into()),
                    Arg::Value("100".into()),
                    Arg::Value("1 st + 36".into()),
                ]
            )
        );
    }

    #[test]
    fn max_line_has_item_count_and_boxes() {
        assert_eq!(
            max_lines("sticks", 16, 64),
            vec![Line::new(
                "craft_max_few",
                vec![
                    Arg::Item("minecraft:sticks".into()),
                    Arg::Value("16".into())
                ]
            )]
        );
        assert_eq!(max_lines("milk_bucket", 6, 1)[0].key, "craft_max_few");
        // A stack or more also says how many stacks that is.
        assert_eq!(
            max_lines("sticks", 70, 64)[0].args[2],
            Arg::Value("1 st + 6".into())
        );
    }

    #[test]
    fn nine_hundred_recipes_do_not_walk_the_amount() {
        // item_i <- item_i+1 (one each) for 899 items, plus filler: 900 recipes, a chain far deeper
        // with depth 16. item_16 is raw.
        let mut recipes: Vec<PlanRecipe> = (0..899)
            .map(|i| same(&format!("item_{i}"), 1, &format!("item_{}", i + 1), 1))
            .collect();
        recipes.push(same("filler", 1, "dirt", 1));
        assert_eq!(recipes.len(), 900);
        let book = Book::new(recipes);

        let inv = have(&[("item_16", 1_000_000)]);
        let p = plan(&book, "item_0", 1_000_000, 16, &inv).unwrap();
        assert!(p.need.is_empty());
        assert_eq!(p.used, pairs(&[("item_16", 1_000_000)]));
        assert_eq!(p.steps.len(), 16);
        assert_eq!(p.steps[0], (mc("item_15"), 1_000_000));
        assert_eq!(p.steps[15], (mc("item_0"), 1_000_000));

        let stock = have(&[("item_16", 12_345)]);
        assert_eq!(max_craftable(&book, "item_0", 16, &stock), 12_345);
    }

    #[test]
    fn depth_one_stops_at_the_direct_ingredients() {
        let book = Book::new(vec![
            recipe("planks", 4, &[&["log"]]),
            recipe(
                "table",
                1,
                &[&["planks"], &["planks"], &["planks"], &["planks"]],
            ),
        ]);
        let one = plan(&book, "table", 1, 1, &HashMap::new()).unwrap();
        assert_eq!(one.need, [("minecraft:planks".to_owned(), 4)]);
        let two = plan(&book, "table", 1, 2, &HashMap::new()).unwrap();
        assert_eq!(two.need, [("minecraft:log".to_owned(), 1)]);
    }

    #[test]
    fn a_later_alternative_the_inventory_can_feed_is_crafted() {
        let book = Book::new(vec![
            recipe("oak_planks", 4, &[&["oak_log"]]),
            recipe("spruce_planks", 4, &[&["spruce_log"]]),
            recipe(
                "stick",
                4,
                &[
                    &["oak_planks", "spruce_planks"],
                    &["oak_planks", "spruce_planks"],
                ],
            ),
        ]);
        let have = HashMap::from([("minecraft:spruce_log".to_owned(), 1)]);
        let made = plan(&book, "stick", 4, 2, &have).unwrap();
        assert!(made.need.is_empty(), "{:?}", made.need);
        assert_eq!(max_craftable(&book, "stick", 2, &have), 8);
        let mixed = HashMap::from([
            ("minecraft:spruce_log".to_owned(), 1),
            ("minecraft:oak_log".to_owned(), 1),
        ]);
        assert_eq!(max_craftable(&book, "stick", 2, &mixed), 16);
    }

    #[test]
    fn a_raw_preferred_alternative_is_asked_for_not_replaced_by_a_crafted_one() {
        let book = Book::new(vec![
            recipe("planks", 4, &[&["log", "wood"]]),
            recipe("wood", 3, &[&["log"], &["log"], &["log"], &["log"]]),
        ]);
        let made = plan(&book, "planks", 4, 5, &HashMap::new()).unwrap();
        assert_eq!(made.need, [("minecraft:log".to_owned(), 1)]);
        assert_eq!(made.steps, [("minecraft:planks".to_owned(), 1)]);
    }

    fn stations_of(list: &[(&str, Station)]) -> HashMap<String, Station> {
        list.iter().map(|(id, s)| (mc(id), *s)).collect()
    }

    /// Glass panes from glass; glass from sand in a furnace.
    fn furnace() -> Book {
        Book::new(vec![same("glass_pane", 16, "glass", 6)])
            .with(Station::Smelt, vec![same("glass", 1, "sand", 1)])
    }

    fn assert_same_plan(a: &Plan, b: &Plan) {
        assert_eq!(a.need, b.need);
        assert_eq!(a.used, b.used);
        assert_eq!(a.steps, b.steps);
        assert_eq!(a.left, b.left);
        assert_eq!(a.made, b.made);
        assert_eq!(a.stations, b.stations);
        assert_eq!(a.smelted, b.smelted);
        assert_eq!(a.returned, b.returned);
    }

    #[test]
    fn stairs_come_from_the_stonecutter_not_the_table() {
        // Table: 6 stone -> 4 stairs. Cutter: 1 stone -> 1 stairs. The cutter needs fewer stone
        // per stair (1 against 1.5), so it wins even though it is later in the book.
        let book = Book::new(vec![same("stairs", 4, "stone", 6)])
            .with(Station::Cut, vec![same("stairs", 1, "stone", 1)]);
        let p = plan(&book, "stairs", 10, 1, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("stone", 10)]));
        assert_eq!(p.steps, pairs(&[("stairs", 10)]));
        assert_eq!(p.stations, stations_of(&[("stairs", Station::Cut)]));
        assert!(p.left.is_empty());
        assert_eq!(p.made, 10);
    }

    #[test]
    fn glass_pane_at_depth_two_smelts_its_glass() {
        // 16 panes = 1 craft = 6 glass = 6 smelts = 6 sand. Fuel: ceil(6 / 8) = 1 coal.
        let p = plan(&furnace(), "glass_pane", 16, 2, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("sand", 6)]));
        assert_eq!(p.steps, vec![(mc("glass"), 6), (mc("glass_pane"), 1)]);
        assert_eq!(
            p.stations,
            stations_of(&[("glass", Station::Smelt), ("glass_pane", Station::Craft)])
        );
        assert_eq!(p.smelted, 6);
        assert!(p.left.is_empty());
        assert_eq!(p.made, 16);
    }

    #[test]
    fn glass_pane_at_depth_one_asks_for_the_glass() {
        // Depth 1 stops at the direct ingredients: no smelting step at all.
        let p = plan(&furnace(), "glass_pane", 16, 1, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("glass", 6)]));
        assert_eq!(p.steps, pairs(&[("glass_pane", 1)]));
        assert_eq!(p.smelted, 0);
    }

    #[test]
    fn furnace_plan_lines_name_the_smelting_and_the_fuel() {
        let p = plan(&furnace(), "glass_pane", 16, 2, &have(&[])).unwrap();
        assert_eq!(
            plan_lines(&p, "glass_pane", 16, &|_| 64),
            vec![
                Line::new(
                    "craft_header",
                    vec![Arg::Value("16".into()), Arg::Item(mc("glass_pane"))]
                ),
                Line::new(
                    "craft_need_few",
                    vec![Arg::Item(mc("sand")), Arg::Value("6".into())]
                ),
                Line::new(
                    "smelt_step",
                    vec![Arg::Item(mc("glass")), Arg::Value("6".into())]
                ),
                Line::new(
                    "craft_step",
                    vec![Arg::Item(mc("glass_pane")), Arg::Value("1".into())]
                ),
                Line::new("craft_fuel", vec![Arg::Value("1".into())]),
            ]
        );
        assert_eq!(
            many_lines(&p, 1, &|_| 64)[0],
            Line::new("craft_header_many", vec![Arg::Value("1".into())])
        );
    }

    #[test]
    fn furnace_keeps_only_raw_inputs_and_no_nugget_recipes() {
        let book = Book::new(Vec::new()).with(
            Station::Smelt,
            vec![
                recipe(
                    "iron_ingot",
                    1,
                    &[&["iron_ore", "deepslate_iron_ore", "raw_iron"]],
                ),
                recipe("iron_nugget", 1, &[&["iron_pickaxe"]]),
                recipe("quartz", 1, &[&["nether_quartz_ore"]]),
            ],
        );
        // Iron ore in the inventory is no input of the furnace: raw iron is what is missing.
        let p = plan(&book, "iron_ingot", 1, 1, &have(&[("iron_ore", 5)])).unwrap();
        assert_eq!(p.need, pairs(&[("raw_iron", 1)]));
        assert!(p.used.is_empty());
        assert_eq!(
            plan(&book, "iron_nugget", 1, 1, &have(&[])).unwrap_err(),
            CalcError::with("no_recipe", "iron_nugget")
        );
        assert_eq!(
            plan(&book, "quartz", 1, 1, &have(&[])).unwrap_err(),
            CalcError::with("no_recipe", "quartz")
        );
        assert!(!book.has("quartz"));
    }

    #[test]
    fn ingredient_ingot_is_smelted_not_unpacked_from_its_block() {
        // The ingot is also reversible with its block, but a reversible recipe is never used for an
        // ingredient: depth 2 smelts the two ingots from raw iron.
        let book = Book::new(vec![
            same("iron_block", 1, "iron_ingot", 9),
            same("iron_ingot", 9, "iron_block", 1),
            same("anvil_ish", 1, "iron_ingot", 2),
        ])
        .with(Station::Smelt, vec![same("iron_ingot", 1, "raw_iron", 1)]);
        let p = plan(&book, "anvil_ish", 1, 2, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("raw_iron", 2)]));
        assert_eq!(p.steps, vec![(mc("iron_ingot"), 2), (mc("anvil_ish"), 1)]);
        assert_eq!(
            p.stations,
            stations_of(&[
                ("iron_ingot", Station::Smelt),
                ("anvil_ish", Station::Craft)
            ])
        );
        assert_eq!(p.smelted, 2);
    }

    #[test]
    fn two_goals_share_the_surplus_sticks() {
        // Torches (4) need a stick each; the sticks craft makes 4, so 3 are surplus. The lantern's
        // torch then takes one of them: one stick craft, not two.
        let book = Book::new(vec![
            same("stick", 4, "oak_planks", 2),
            recipe("torch", 4, &[&["coal"], &["stick"]]),
            recipe("lantern", 1, &[&["iron_nugget"], &["torch"]]),
        ]);
        let inv = have(&[("oak_planks", 2), ("coal", 2), ("iron_nugget", 1)]);
        let goals: [(String, u64, u32); 2] =
            [("torch".to_owned(), 4, 2), ("lantern".to_owned(), 1, 2)];
        let p = plan_many(&book, &goals, &inv).unwrap();
        assert!(p.need.is_empty());
        assert_eq!(
            p.used,
            pairs(&[("coal", 2), ("oak_planks", 2), ("iron_nugget", 1)])
        );
        assert_eq!(
            p.steps,
            pairs(&[("stick", 1), ("torch", 2), ("lantern", 1)])
        );
        assert_eq!(p.left, pairs(&[("stick", 2), ("torch", 3)]));
        assert_eq!(p.made, 5);
    }

    #[test]
    fn used_up_items_come_back_once_per_item_taken() {
        // Cake: 3 milk buckets, each handed back as a bucket. Two cakes use 6 milk buckets.
        let book = Book::new(vec![same("cake", 1, "milk_bucket", 3)]).with_remainders(
            HashMap::from([("milk_bucket".to_owned(), "bucket".to_owned())]),
        );
        let p = plan(&book, "cake", 2, 1, &have(&[])).unwrap();
        assert_eq!(p.need, pairs(&[("milk_bucket", 6)]));
        assert_eq!(p.returned, pairs(&[("bucket", 6)]));
    }

    #[test]
    fn returned_items_follow_the_alternative_each_slot_took() {
        // Each of the cake's 3 slots takes a milk bucket or a cream bottle. Two cakes need 6 units:
        // 1 milk bucket and 2 cream bottles from the inventory, the other 3 milk buckets are missing.
        let slot: &[&str] = &["milk_bucket", "cream_bottle"];
        let book = Book::new(vec![recipe("cake", 1, &[slot, slot, slot])]).with_remainders(
            HashMap::from([
                ("milk_bucket".to_owned(), "bucket".to_owned()),
                ("cream_bottle".to_owned(), "glass_bottle".to_owned()),
            ]),
        );
        let inv = have(&[("milk_bucket", 1), ("cream_bottle", 2)]);
        let p = plan(&book, "cake", 2, 1, &inv).unwrap();
        assert_eq!(p.used, pairs(&[("milk_bucket", 1), ("cream_bottle", 2)]));
        assert_eq!(p.need, pairs(&[("milk_bucket", 3)]));
        assert_eq!(p.returned, pairs(&[("bucket", 4), ("glass_bottle", 2)]));
    }

    #[test]
    fn plan_is_plan_many_of_one_goal() {
        // Same 6 sticks as `shared_planks_are_crafted_once_for_both_slots`.
        let book = Book::new(wood_recipes());
        let single = plan(&book, "sticks", 6, 2, &have(&[])).unwrap();
        let many = plan_many(&book, &[("sticks".to_owned(), 6, 2)], &have(&[])).unwrap();
        assert_same_plan(&single, &many);
        assert_eq!(many.need, pairs(&[("oak_log", 1)]));
        assert_eq!(many.steps, pairs(&[("oak_planks", 1), ("sticks", 2)]));
        assert_eq!(many.left, pairs(&[("sticks", 2)]));
        assert_eq!(many.made, 8);
    }

    #[test]
    fn max_uses_the_stonecutter_recipe() {
        // 5 stone: the cutter makes 5 stairs. The table alone would need 6 stone for its 4 stairs.
        let book = Book::new(vec![same("stairs", 4, "stone", 6)])
            .with(Station::Cut, vec![same("stairs", 1, "stone", 1)]);
        assert_eq!(max_craftable(&book, "stairs", 1, &have(&[("stone", 5)])), 5);
    }

    #[test]
    fn the_stonecutter_never_cuts_back_what_the_furnace_made() {
        // Vanilla has both: smelting cobblestone gives stone, cutting stone gives cobblestone.
        let book = Book::new(Vec::new())
            .with(Station::Cut, vec![recipe("cobblestone", 1, &[&["stone"]])])
            .with(
                Station::Smelt,
                vec![recipe("stone", 1, &[&["cobblestone"]])],
            );
        let smooth = plan(&book, "stone", 10, 16, &HashMap::new()).unwrap();
        assert_eq!(smooth.need, [("minecraft:cobblestone".to_owned(), 10)]);
        assert_eq!(smooth.steps, [("minecraft:stone".to_owned(), 10)]);
        // Asked for itself, the cutter still serves.
        let cobble = plan(&book, "cobblestone", 3, 16, &HashMap::new()).unwrap();
        assert_eq!(cobble.need.len(), 1);
    }

    #[test]
    fn storage_blocks_open_into_their_items_but_items_are_not_unpacked() {
        let nine = |output: &str, input: &str| same(output, 1, input, 9);
        let book = Book::new(vec![
            nine("iron_block", "iron_ingot"),
            recipe("iron_ingot", 9, &[&["iron_block"]]),
            recipe("copper_ingot", 9, &[&["waxed_copper_block"]]),
            recipe("anvil", 1, &[&["iron_block"], &["iron_ingot"]]),
            recipe("rod", 1, &[&["copper_ingot"]]),
        ]);
        let anvil = plan(&book, "anvil", 1, 16, &HashMap::new()).unwrap();
        assert_eq!(anvil.need, [("minecraft:iron_ingot".to_owned(), 10)]);
        let rod = plan(&book, "rod", 1, 16, &HashMap::new()).unwrap();
        assert_eq!(rod.need, [("minecraft:copper_ingot".to_owned(), 1)]);
    }

    #[test]
    fn a_colour_is_not_made_by_dyeing_another() {
        let book = Book::new(vec![
            recipe(
                "white_wool",
                1,
                &[&["white_dye"], &["red_wool", "blue_wool"]],
            ),
            recipe("bed", 1, &[&["white_wool"]]),
        ]);
        let bed = plan(&book, "bed", 1, 16, &HashMap::new()).unwrap();
        assert_eq!(bed.need, [("minecraft:white_wool".to_owned(), 1)]);
    }

    #[test]
    fn sugar_comes_from_cane_before_a_honey_bottle() {
        let book = Book::new(vec![
            recipe("sugar", 3, &[&["honey_bottle"]]),
            recipe("sugar", 1, &[&["sugar_cane"]]),
        ])
        .with_remainders(HashMap::from([(
            "honey_bottle".to_owned(),
            "glass_bottle".to_owned(),
        )]));
        let sugar = plan(&book, "sugar", 3, 1, &HashMap::new()).unwrap();
        assert_eq!(sugar.need, [("minecraft:sugar_cane".to_owned(), 3)]);
    }

    #[test]
    fn a_block_is_not_packed_from_the_very_item_being_made() {
        let book = Book::new(vec![
            same("redstone_block", 1, "redstone", 9),
            recipe("redstone", 9, &[&["redstone_block"]]),
        ]);
        let dust = plan(&book, "redstone", 9, 16, &HashMap::new()).unwrap();
        assert_eq!(dust.need, [("minecraft:redstone_block".to_owned(), 1)]);
        assert_eq!(dust.steps, [("minecraft:redstone".to_owned(), 1)]);
    }

    #[test]
    fn an_alternative_that_leads_round_in_a_ring_is_passed_over() {
        // Vanilla's quartz: slabs take chiseled or plain blocks, and chiseled is made of slabs.
        let book = Book::new(vec![
            recipe("slab", 6, &[&["chiseled", "block"]]),
            recipe("chiseled", 1, &[&["slab"], &["slab"]]),
            recipe("block", 1, &[&["quartz"]]),
            recipe("stairs", 4, &[&["chiseled", "block"]]),
        ]);
        let stairs = plan(&book, "stairs", 4, 16, &HashMap::new()).unwrap();
        assert_eq!(stairs.need, [("minecraft:quartz".to_owned(), 1)]);
    }
}
