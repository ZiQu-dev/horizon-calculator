//! The tracked goals: items to craft, what is still missing for them as the inventory changes,
//! and the named projects that keep goal lists. The HUD draws its rows.

use crate::craft;
use crate::types::*;
use std::collections::{BTreeMap, HashMap};

/// The most material rows the HUD lists.
pub const MAX_ROWS: usize = 8;
/// Goals one list holds: the active one, and each saved project.
pub const MAX_GOALS: usize = 16;
/// Saved projects one file holds.
pub const MAX_PROJECTS: usize = 32;
/// The longest project name.
const MAX_NAME: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub struct Goal {
    pub item: String,
    pub amount: u64,
    pub depth: u32,
}

impl Goal {
    /// The saved form, one line: `item amount depth`.
    pub fn serialize(&self) -> String {
        format!("{} {} {}\n", self.item, self.amount, self.depth)
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        let item = words.next()?.to_owned();
        let amount = words
            .next()?
            .parse()
            .ok()
            .filter(|n| (1..=1_000_000).contains(n))?;
        let depth = words
            .next()?
            .parse()
            .ok()
            .filter(|d| (1..=16).contains(d))?;
        Some(Self {
            item,
            amount,
            depth,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub item: String,
    /// How many the inventory gives towards the goals.
    pub have: u64,
    /// How many the goals take.
    pub need: u64,
}

/// The goals being tracked, and saved copies of goal lists by project name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Projects {
    pub active: Vec<Goal>,
    pub saved: BTreeMap<String, Vec<Goal>>,
}

/// Adds a goal to a list, or replaces the goal of the same item in place. False when the list
/// is full and the item is new.
fn insert(goals: &mut Vec<Goal>, goal: Goal) -> bool {
    match goals.iter().position(|g| g.item == goal.item) {
        Some(i) => goals[i] = goal,
        None if goals.len() < MAX_GOALS => goals.push(goal),
        None => return false,
    }
    true
}

/// `[A-Za-z0-9_-]{1,32}`.
fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A goal from the three words of a line, read the way `Goal::parse` reads them.
fn goal_from(item: &str, amount: &str, depth: &str) -> Option<Goal> {
    Goal::parse(&format!("{item} {amount} {depth}"))
}

impl Projects {
    /// Tracks a goal. The same item replaces its goal in place; a new item beyond `MAX_GOALS`
    /// is refused. A goal its own line would not read back is refused too.
    pub fn add(&mut self, goal: Goal) -> Result<(), CalcError> {
        if Goal::parse(&goal.serialize()).as_ref() != Some(&goal) {
            return Err(CalcError::with("bad_goal", goal.item));
        }
        if insert(&mut self.active, goal) {
            Ok(())
        } else {
            Err(CalcError::new("too_many_goals"))
        }
    }

    /// Stops tracking the item. False when it was not tracked.
    pub fn remove(&mut self, item: &str) -> bool {
        match self.active.iter().position(|g| g.item == item) {
            Some(i) => {
                self.active.remove(i);
                true
            }
            None => false,
        }
    }

    /// Saves a copy of the active goals under `name`, replacing a project of that name.
    pub fn save(&mut self, name: &str) -> Result<(), CalcError> {
        if !valid_name(name) {
            return Err(CalcError::with("bad_name", name));
        }
        if self.active.is_empty() {
            return Err(CalcError::new("no_goals"));
        }
        if !self.saved.contains_key(name) && self.saved.len() >= MAX_PROJECTS {
            return Err(CalcError::new("too_many_projects"));
        }
        self.saved.insert(name.to_owned(), self.active.clone());
        Ok(())
    }

    /// Makes the saved project's goals the active ones.
    pub fn load(&mut self, name: &str) -> Result<(), CalcError> {
        let goals = self
            .saved
            .get(name)
            .ok_or_else(|| CalcError::with("unknown_project", name))?;
        self.active = goals.clone();
        Ok(())
    }

    /// Removes a saved project.
    pub fn delete(&mut self, name: &str) -> Result<(), CalcError> {
        self.saved
            .remove(name)
            .map(|_| ())
            .ok_or_else(|| CalcError::with("unknown_project", name))
    }

    /// The file: `active item amount depth` lines, then `saved name item amount depth` lines.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for goal in &self.active {
            out.push_str("active ");
            out.push_str(&goal.serialize());
        }
        for (name, goals) in &self.saved {
            if !valid_name(name) {
                continue;
            }
            for goal in goals {
                out.push_str(&format!("saved {name} {}", goal.serialize()));
            }
        }
        out
    }

    /// Reads a file. A line with the 0.2.0 form `item amount depth` is an active goal. Bad lines
    /// are skipped; the limits and the duplicate rule of `add` apply as the lines are read.
    pub fn parse(text: &str) -> Projects {
        let mut projects = Projects::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let words: Vec<&str> = line.split_whitespace().collect();
            match words[..] {
                ["active", item, amount, depth] => {
                    if let Some(goal) = goal_from(item, amount, depth) {
                        insert(&mut projects.active, goal);
                    }
                }
                ["saved", name, item, amount, depth] => {
                    let Some(goal) = goal_from(item, amount, depth) else {
                        continue;
                    };
                    let full = projects.saved.len() >= MAX_PROJECTS;
                    if !valid_name(name) || (full && !projects.saved.contains_key(name)) {
                        continue;
                    }
                    insert(projects.saved.entry(name.to_owned()).or_default(), goal);
                }
                [item, amount, depth] => {
                    if let Some(goal) = goal_from(item, amount, depth) {
                        insert(&mut projects.active, goal);
                    }
                }
                _ => {}
            }
        }
        projects
    }
}

/// One goal and how much of it the inventory already gives.
#[derive(Clone, Debug, PartialEq)]
pub struct GoalState {
    pub goal: Goal,
    /// Carried already, at most the goal's amount.
    pub made: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// Every goal in order, the reserved amount of each.
    pub goals: Vec<GoalState>,
    /// What the unfinished goals take from the inventory and what is missing: the missing ones
    /// first. Empty once every goal is reached.
    pub materials: Vec<Material>,
}

impl Progress {
    /// Every goal is reached. False when there are no goals.
    pub fn done(&self) -> bool {
        !self.goals.is_empty() && self.goals.iter().all(|s| s.made == s.goal.amount)
    }

    /// Something is left to craft and everything for it is carried.
    pub fn ready(&self) -> bool {
        !self.done() && !self.goals.is_empty() && self.materials.iter().all(|m| m.have >= m.need)
    }
}

/// The goal states, the unfinished goals as `(item, amount still to make, depth)`, and what the
/// inventory has left.
pub type Reserved = (
    Vec<GoalState>,
    Vec<(String, u64, u32)>,
    HashMap<String, u64>,
);

/// Reserves what the inventory gives each goal, in goal order, from a copy of the inventory so
/// that one carried item never counts for two goals. Returns the goal states, the unfinished
/// goals as `(item, amount still to make, depth)`, and what the inventory has left.
pub fn remaining(goals: &[Goal], have: &HashMap<String, u64>) -> Reserved {
    let mut left = have.clone();
    let mut states = Vec::with_capacity(goals.len());
    let mut open = Vec::new();
    for goal in goals {
        let made = match left.get_mut(&goal.item) {
            Some(n) => {
                let made = (*n).min(goal.amount);
                *n -= made;
                made
            }
            None => 0,
        };
        if made < goal.amount {
            open.push((goal.item.clone(), goal.amount - made, goal.depth));
        }
        states.push(GoalState {
            goal: goal.clone(),
            made,
        });
    }
    (states, open, left)
}

/// Where the goals stand: what is reserved for each, and what the unfinished ones take, planned
/// with the crafting planner on the inventory left over.
pub fn progress(
    book: &craft::Book,
    goals: &[Goal],
    have: &HashMap<String, u64>,
) -> Result<Progress, CalcError> {
    let (states, mut open, left) = remaining(goals, have);
    // A goal that lost its recipe (a content mod turned off) is itself what is missing: it
    // must not take the other goals' materials down with it.
    let mut unmakeable = Vec::new();
    open.retain(|(item, amount, _)| {
        let known = book.has(item);
        if !known {
            unmakeable.push(Material {
                item: item.clone(),
                have: 0,
                need: *amount,
            });
        }
        known
    });
    let mut materials: Vec<Material> = Vec::new();
    if !open.is_empty() {
        let plan = craft::plan_many(book, &open, &left)?;
        let used = plan.used.iter().map(|(item, n)| (item, *n, *n));
        let missing = plan.need.iter().map(|(item, n)| (item, 0, *n));
        for (item, carried, needed) in used.chain(missing) {
            match materials.iter_mut().find(|m| m.item == *item) {
                Some(m) => {
                    m.have += carried;
                    m.need += needed;
                }
                None => materials.push(Material {
                    item: item.clone(),
                    have: carried,
                    need: needed,
                }),
            }
        }
        // Stable: within the missing and the complete, the plan's order stays.
        materials.sort_by_key(|m| m.have >= m.need);
    }
    materials.splice(0..0, unmakeable);
    Ok(Progress {
        goals: states,
        materials,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str) -> String {
        format!("minecraft:{id}")
    }

    fn goal(id: &str, amount: u64, depth: u32) -> Goal {
        Goal {
            item: m(id),
            amount,
            depth,
        }
    }

    fn have(items: &[(&str, u64)]) -> HashMap<String, u64> {
        items.iter().map(|(id, n)| (m(id), *n)).collect()
    }

    fn recipe(output: &str, count: u64, slots: &[&[&str]]) -> craft::PlanRecipe {
        craft::PlanRecipe {
            output: m(output),
            count,
            ingredients: slots
                .iter()
                .map(|slot| slot.iter().map(|id| m(id)).collect())
                .collect(),
        }
    }

    /// Torch: 4 from coal and stick. Stick: 4 from two planks. Ladder: 3 from three sticks.
    /// Lantern: one from an iron nugget and a torch.
    fn book() -> craft::Book {
        craft::Book::new(vec![
            recipe("torch", 4, &[&["coal"], &["stick"]]),
            recipe("stick", 4, &[&["oak_planks"], &["oak_planks"]]),
            recipe("ladder", 3, &[&["stick"], &["stick"], &["stick"]]),
            recipe("lantern", 1, &[&["iron_nugget"], &["torch"]]),
        ])
    }

    /// Material rows as (item, have, need), in order.
    fn rows(got: &Progress) -> Vec<(&str, u64, u64)> {
        got.materials
            .iter()
            .map(|x| (x.item.as_str(), x.have, x.need))
            .collect()
    }

    fn made(got: &Progress) -> Vec<u64> {
        got.goals.iter().map(|s| s.made).collect()
    }

    #[test]
    fn carried_torches_and_materials_both_count() {
        // 16 wanted, 8 carried: two more crafts, so 2 coal and 2 sticks; one stick is carried.
        let goals = [goal("torch", 16, 1)];
        let got = progress(
            &book(),
            &goals,
            &have(&[("torch", 8), ("coal", 5), ("stick", 1)]),
        )
        .unwrap();
        assert_eq!(made(&got), [8]);
        assert_eq!(
            rows(&got),
            [("minecraft:stick", 1, 2), ("minecraft:coal", 2, 2)]
        );
        assert!(!got.ready() && !got.done());
    }

    #[test]
    fn ready_then_done() {
        let goals = [goal("torch", 8, 1)];
        let ready = progress(&book(), &goals, &have(&[("coal", 2), ("stick", 2)])).unwrap();
        assert!(ready.ready() && !ready.done());
        assert_eq!(
            rows(&ready),
            [("minecraft:coal", 2, 2), ("minecraft:stick", 2, 2)]
        );
        let done = progress(&book(), &goals, &have(&[("torch", 64)])).unwrap();
        assert!(done.done() && !done.ready());
        assert!(done.materials.is_empty());
        assert_eq!(made(&done), [8]);
    }

    #[test]
    fn no_goals_is_neither_done_nor_ready() {
        let got = progress(&book(), &[], &have(&[("coal", 2)])).unwrap();
        assert!(got.goals.is_empty() && got.materials.is_empty());
        assert!(!got.done() && !got.ready());
    }

    #[test]
    fn a_goal_with_the_missing_part_carried_is_not_ready() {
        // 7 of 8 carried: one torch to make, its coal and stick are short.
        let got = progress(&book(), &[goal("torch", 8, 1)], &have(&[("torch", 7)])).unwrap();
        assert_eq!(made(&got), [7]);
        assert_eq!(
            rows(&got),
            [("minecraft:coal", 0, 1), ("minecraft:stick", 0, 1)]
        );
        assert!(!got.ready() && !got.done());
    }

    #[test]
    fn two_goals_share_materials_and_surplus() {
        // Torch 4 at depth 2 crafts one stick, which leaves 3 sticks spare; ladder 3 takes
        // those 3 sticks, so the planks are taken once: 2 for the one stick.
        let goals = [goal("torch", 4, 2), goal("ladder", 3, 2)];
        let got = progress(&book(), &goals, &have(&[("coal", 1), ("oak_planks", 2)])).unwrap();
        assert_eq!(made(&got), [0, 0]);
        assert_eq!(
            rows(&got),
            [("minecraft:coal", 1, 1), ("minecraft:oak_planks", 2, 2)]
        );
        assert!(got.ready() && !got.done());

        let empty = progress(&book(), &goals, &have(&[])).unwrap();
        assert_eq!(
            rows(&empty),
            [("minecraft:coal", 0, 1), ("minecraft:oak_planks", 0, 2)]
        );
        assert!(!empty.ready());
    }

    #[test]
    fn a_goal_item_carried_for_one_goal_is_not_used_by_another() {
        // Three torches are carried and reserved for the torch goal. The lantern needs one
        // torch too, but no torch is left over: it is missing, not counted twice.
        let goals = [goal("torch", 3, 1), goal("lantern", 1, 1)];
        let got = progress(&book(), &goals, &have(&[("torch", 3)])).unwrap();
        assert_eq!(made(&got), [3, 0]);
        assert_eq!(
            rows(&got),
            [("minecraft:iron_nugget", 0, 1), ("minecraft:torch", 0, 1)]
        );
        assert!(!got.done() && !got.ready());
    }

    #[test]
    fn a_goal_item_carried_beyond_its_goal_feeds_another() {
        // Five torches: three reserved for the torch goal, two left for the lantern's torch.
        let goals = [goal("torch", 3, 1), goal("lantern", 1, 1)];
        let got = progress(&book(), &goals, &have(&[("torch", 5), ("iron_nugget", 1)])).unwrap();
        assert_eq!(made(&got), [3, 0]);
        assert_eq!(
            rows(&got),
            [("minecraft:iron_nugget", 1, 1), ("minecraft:torch", 1, 1)]
        );
        assert!(got.ready() && !got.done());
    }

    #[test]
    fn the_0_2_0_file_loads_as_one_active_goal() {
        let got = Projects::parse("minecraft:torch 16 1\n");
        assert_eq!(
            got,
            Projects {
                active: vec![goal("torch", 16, 1)],
                saved: BTreeMap::new(),
            }
        );
    }

    #[test]
    fn projects_round_trip_with_active_goals_and_saved_projects() {
        let mut saved = BTreeMap::new();
        saved.insert(
            "base".to_owned(),
            vec![goal("torch", 4, 1), goal("stick", 8, 2)],
        );
        saved.insert("nether-1".to_owned(), vec![goal("lantern", 1, 1)]);
        let projects = Projects {
            active: vec![goal("torch", 16, 1), goal("lantern", 2, 3)],
            saved,
        };
        let text = projects.serialize();
        assert_eq!(
            text,
            "active minecraft:torch 16 1\n\
             active minecraft:lantern 2 3\n\
             saved base minecraft:torch 4 1\n\
             saved base minecraft:stick 8 2\n\
             saved nether-1 minecraft:lantern 1 1\n"
        );
        assert_eq!(Projects::parse(&text), projects);
    }

    #[test]
    fn goal_lines_round_trip_and_bad_ones_are_refused() {
        assert_eq!(
            Goal::parse(&goal("torch", 12, 1).serialize()),
            Some(goal("torch", 12, 1))
        );
        for bad in [
            "",
            "minecraft:torch",
            "minecraft:torch 0 1",
            "minecraft:torch 1 99",
            "a b c",
        ] {
            assert_eq!(Goal::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn add_replaces_in_place_and_limits_the_list() {
        let mut p = Projects::default();
        for i in 0..MAX_GOALS {
            p.add(goal(&format!("item{i}"), 1, 1)).unwrap();
        }
        assert_eq!(
            p.add(goal("extra", 1, 1)),
            Err(CalcError::new("too_many_goals"))
        );
        p.add(goal("item3", 9, 2)).unwrap();
        assert_eq!(p.active.len(), MAX_GOALS);
        assert_eq!(p.active[3], goal("item3", 9, 2));
        assert_eq!(
            p.add(goal("zero", 0, 1)),
            Err(CalcError::with("bad_goal", "minecraft:zero"))
        );
        assert!(p.remove("minecraft:item3"));
        assert!(!p.remove("minecraft:item3"));
    }

    #[test]
    fn save_load_and_delete_follow_the_limits() {
        let mut p = Projects::default();
        assert_eq!(p.save("base"), Err(CalcError::new("no_goals")));
        p.add(goal("torch", 16, 1)).unwrap();
        let long = "n".repeat(33);
        for name in ["", "a b", "a/b", "ä", "x.y", long.as_str()] {
            assert_eq!(
                p.save(name),
                Err(CalcError::with("bad_name", name)),
                "{name}"
            );
        }
        p.save(&"n".repeat(32)).unwrap();
        p.save("base").unwrap();
        p.add(goal("lantern", 1, 1)).unwrap();
        assert_eq!(p.saved["base"], vec![goal("torch", 16, 1)]);
        p.load("base").unwrap();
        assert_eq!(p.active, vec![goal("torch", 16, 1)]);
        assert_eq!(
            p.load("nope"),
            Err(CalcError::with("unknown_project", "nope"))
        );
        assert_eq!(
            p.delete("nope"),
            Err(CalcError::with("unknown_project", "nope"))
        );
        p.delete("base").unwrap();
        assert!(!p.saved.contains_key("base"));

        let mut full = Projects::default();
        full.add(goal("torch", 1, 1)).unwrap();
        for i in 0..MAX_PROJECTS {
            full.save(&format!("p{i}")).unwrap();
        }
        assert_eq!(full.save("p32"), Err(CalcError::new("too_many_projects")));
        full.add(goal("lantern", 2, 2)).unwrap();
        full.save("p3").unwrap();
        assert_eq!(full.saved["p3"].len(), 2);
    }

    #[test]
    fn hostile_file_text_loses_only_the_bad_lines() {
        let text = [
            "active minecraft:torch 0 1",
            "active minecraft:torch 1000001 1",
            "active minecraft:torch 5 0",
            "active minecraft:torch 5 17",
            "active minecraft:torch five 1",
            "active minecraft:torch 5 1 extra",
            "saved bad!name minecraft:torch 1 1",
            "saved base",
            "saved base minecraft:torch 1",
            "saved base minecraft:torch -1 1",
            "minecraft:torch 99999999999999999999999 1",
            "minecraft:torch 5 99999999999999999999",
            "minecraft:torch 5 1 extra",
            "junk text here",
            "# minecraft:torch 2 2",
            "\u{0}\u{7}junk",
            "minecraft:stick 3 1",
        ]
        .join("\n");
        assert_eq!(
            Projects::parse(&text),
            Projects {
                active: vec![goal("stick", 3, 1)],
                saved: BTreeMap::new(),
            }
        );
    }

    #[test]
    fn parsing_applies_the_limits_and_the_duplicate_rule() {
        let active: String = (0..17)
            .map(|i| format!("active minecraft:item{i} 1 1\n"))
            .collect();
        let got = Projects::parse(&active);
        assert_eq!(got.active.len(), MAX_GOALS);
        assert_eq!(got.active[15], goal("item15", 1, 1));

        let dup = "active minecraft:a 1 1\nactive minecraft:b 2 2\nactive minecraft:a 9 3\n";
        assert_eq!(
            Projects::parse(dup).active,
            vec![goal("a", 9, 3), goal("b", 2, 2)]
        );

        let names: String = (0..33)
            .map(|i| format!("saved p{i} minecraft:torch 1 1\n"))
            .collect();
        let got = Projects::parse(&names);
        assert_eq!(got.saved.len(), MAX_PROJECTS);
        assert!(got.saved.contains_key("p31") && !got.saved.contains_key("p32"));

        let big: String = (0..17)
            .map(|i| format!("saved big minecraft:item{i} 1 1\n"))
            .collect();
        assert_eq!(Projects::parse(&big).saved["big"].len(), MAX_GOALS);

        let again = "saved base minecraft:torch 4 1\nsaved base minecraft:torch 6 2\n";
        assert_eq!(
            Projects::parse(again).saved["base"],
            vec![goal("torch", 6, 2)]
        );
    }

    #[test]
    fn a_goal_without_a_recipe_does_not_blank_the_others() {
        let goal = |item: &str| Goal {
            item: format!("minecraft:{item}"),
            amount: 4,
            depth: 1,
        };
        let carried = HashMap::from([
            ("minecraft:coal".to_owned(), 1),
            ("minecraft:stick".to_owned(), 1),
        ]);
        let got = progress(&book(), &[goal("torch"), goal("diamond")], &carried).unwrap();
        assert_eq!(
            rows(&got),
            [
                ("minecraft:diamond", 0, 4),
                ("minecraft:coal", 1, 1),
                ("minecraft:stick", 1, 1)
            ]
        );
        assert!(!got.ready() && !got.done());
    }
}
