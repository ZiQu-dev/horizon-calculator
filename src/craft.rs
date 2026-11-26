//! Crafting planner: what a craft needs, what the inventory covers, what is still missing,
//! and the crafts to make in an order that can be followed from top to bottom.
//! Pure: `std` and `crate::types` only.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};

use crate::types::*;

/// The largest amount a request may ask for.
const MAX_AMOUNT: u64 = 1_000_000;
/// Quantities above this are refused before they could overflow.
const MAX_QUANTITY: u64 = 1_000_000_000_000;
/// Crafts expanded by one plan: a guard against recipe graphs that branch too much.
const MAX_EXPANSIONS: u32 = 100_000;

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
}

/// A recipe with normalised ids and the facts the planner asks about.
#[derive(Debug)]
struct Recipe {
    output: String,
    count: u64,
    /// Per slot, the ids it accepts (no duplicates, preferred first).
    slots: Vec<Vec<String>>,
    /// A recipe that only converts an item back and forth (ingot <-> block, nugget <-> ingot).
    reversible: bool,
}

/// All known recipes, indexed by output.
pub struct Book {
    recipes: Vec<Recipe>,
    by_output: HashMap<String, Vec<usize>>,
    /// Items with at least one recipe that may be expanded as an ingredient.
    craftable: HashSet<String>,
}

impl Book {
    pub fn new(recipes: Vec<PlanRecipe>) -> Book {
        let mut list: Vec<Recipe> = recipes.into_iter().filter_map(build).collect();
        // (output, input) of every recipe that takes one kind of item only.
        let singles: HashSet<(String, String)> = list
            .iter()
            .filter_map(|r| single_input(&r.slots).map(|input| (r.output.clone(), input)))
            .collect();
        for r in &mut list {
            // X <- only Y is reversible when some recipe makes Y from only X.
            r.reversible = single_input(&r.slots)
                .is_some_and(|input| singles.contains(&(input, r.output.clone())));
        }
        let mut by_output: HashMap<String, Vec<usize>> = HashMap::new();
        let mut craftable = HashSet::new();
        for (i, r) in list.iter().enumerate() {
            by_output.entry(r.output.clone()).or_default().push(i);
            if !r.reversible {
                craftable.insert(r.output.clone());
            }
        }
        Book {
            recipes: list,
            by_output,
            craftable,
        }
    }

    pub fn has(&self, item: &str) -> bool {
        self.by_output.contains_key(&norm(item))
    }

    /// The recipe to make `item` with. `top` is the requested item, which may use a reversible
    /// recipe when it has nothing else; an ingredient never does.
    fn pick(&self, item: &str, top: bool, have: &HashMap<String, u64>) -> Option<usize> {
        self.by_output
            .get(item)?
            .iter()
            .copied()
            .filter(|&i| top || !self.recipes[i].reversible)
            .min_by_key(|&i| {
                let r = &self.recipes[i];
                // Non-reversible first, then the most slots the inventory covers, then book order.
                (r.reversible, Reverse(coverage(&r.slots, have)), i)
            })
    }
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
    if amount == 0 {
        return Err(CalcError::new("amount_zero"));
    }
    if amount > MAX_AMOUNT {
        return Err(CalcError::new("craft_too_big"));
    }
    let target = norm(item);
    let inv = normalize_have(have);
    let index = book
        .pick(&target, true, &inv)
        .ok_or_else(|| CalcError::with("no_recipe", item))?;
    let recipe = &book.recipes[index];
    let times = amount.div_ceil(recipe.count);
    let made = times.saturating_mul(recipe.count);
    let mut p = Planner {
        book,
        depth: depth.clamp(1, 16),
        target: target.clone(),
        chain: vec![target.clone()],
        inv,
        pool: Tally::default(),
        used: Tally::default(),
        need: Tally::default(),
        crafts: Tally::default(),
        deps: HashMap::new(),
        expansions: 0,
    };
    for (alts, mult) in groups(&recipe.slots) {
        p.demand(alts, times.saturating_mul(mult), 1, &target)?;
    }
    p.crafts.add(&target, times);
    let steps = order_steps(&p.crafts, &p.deps, &target);
    let mut left = p.pool.pairs();
    if made > amount {
        left.push((target.clone(), made - amount));
    }
    Ok(Plan {
        need: p.need.pairs(),
        used: p.used.pairs(),
        steps,
        left,
        made,
    })
}

/// The most of `item` (a multiple of the recipe count, at most 1,000,000) that the inventory
/// alone allows. 0 when there is no recipe.
pub fn max_craftable(book: &Book, item: &str, depth: u32, have: &HashMap<String, u64>) -> u64 {
    let target = norm(item);
    let inv = normalize_have(have);
    let Some(index) = book.pick(&target, true, &inv) else {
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
    if plan.steps.len() > 1 {
        for (id, n) in &plan.steps {
            lines.push(Line::new(
                "craft_step",
                vec![Arg::Item(id.clone()), Arg::Value(num(*n as f64))],
            ));
        }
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
    if count < u64::from(stack_size.max(2)) {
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

fn build(r: PlanRecipe) -> Option<Recipe> {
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
            let taken = self.pool.take(alt, rem);
            if taken > 0 {
                rem -= taken;
                self.link(parent, alt);
            }
            if rem == 0 {
                return Ok(());
            }
        }
        for alt in alts {
            // The requested item is never taken from the inventory, not even inside its own tree.
            if *alt == self.target {
                continue;
            }
            let taken = take_from(&mut self.inv, alt, rem);
            if taken > 0 {
                rem -= taken;
                self.used.add(alt, taken);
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
                rem -= part;
            }
            if rem == 0 {
                return Ok(());
            }
        }
        // With nothing to go on, the slot's preferred item decides: if it is a raw material
        // (a log), ask for it rather than craft a later alternative (wood made of logs).
        if self.expandable(first, level) {
            self.link(parent, first);
            self.expand(first, rem, level)
        } else {
            self.need.add(first, rem);
            Ok(())
        }
    }

    /// How many of `item` the inventory's items make in one craft step, without crafting
    /// anything else first.
    fn direct_yield(&self, item: &str) -> u64 {
        let Some(index) = self.book.pick(item, false, &self.inv) else {
            return 0;
        };
        let recipe = &self.book.recipes[index];
        groups(&recipe.slots)
            .iter()
            .map(|(alts, mult)| {
                let held = alts
                    .iter()
                    .filter(|alt| **alt != self.target)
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
            .pick(item, false, &self.inv)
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
        self.pool.add(item, made.saturating_sub(rem));
        Ok(())
    }

    /// Whether `item` may be crafted as an ingredient at this level.
    fn expandable(&self, item: &str, level: u32) -> bool {
        level < self.depth
            && self.book.craftable.contains(item)
            && !self.chain.iter().any(|c| c == item)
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

/// The crafted items in an order where every item comes after the items it takes in; the
/// requested item comes last. Ties keep the order the crafts finished in.
fn order_steps(
    crafts: &Tally,
    deps: &HashMap<String, BTreeSet<String>>,
    target: &str,
) -> Vec<(String, u64)> {
    let names: Vec<&str> = crafts
        .order
        .iter()
        .map(String::as_str)
        .filter(|n| *n != target)
        .collect();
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
    let mut steps: Vec<(String, u64)> = order
        .into_iter()
        .map(|i| (names[i].to_owned(), crafts.get(names[i])))
        .collect();
    steps.push((target.to_owned(), crafts.get(target)));
    steps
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
        assert_eq!(p.need, pairs(&[("alpha", 2)]));
        assert_eq!(p.used, pairs(&[("gamma", 1)]));
        assert_eq!(p.steps, pairs(&[("gamma", 2), ("beta", 3), ("alpha", 3)]));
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
}
