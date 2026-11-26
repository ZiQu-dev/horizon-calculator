//! The tracked goal: an item to craft, and what is still missing for it as the inventory
//! changes. The HUD draws its rows.

use crate::craft;
use crate::types::*;
use std::collections::HashMap;

/// The most material rows the HUD lists.
pub const MAX_ROWS: usize = 8;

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
    /// How many the inventory gives towards the goal.
    pub have: u64,
    /// How many the goal takes.
    pub need: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// How many of the goal item are carried already, at most the goal's amount.
    pub made: u64,
    /// What the rest takes, the missing ones first. Empty once the goal is reached.
    pub materials: Vec<Material>,
}

impl Progress {
    pub fn done(&self, goal: &Goal) -> bool {
        self.made >= goal.amount
    }

    /// Everything for the rest is carried: only the crafting is left.
    pub fn ready(&self, goal: &Goal) -> bool {
        !self.done(goal) && self.materials.iter().all(|m| m.have >= m.need)
    }
}

pub fn progress(
    book: &craft::Book,
    goal: &Goal,
    have: &HashMap<String, u64>,
) -> Result<Progress, CalcError> {
    let made = have.get(&goal.item).copied().unwrap_or(0).min(goal.amount);
    if made == goal.amount {
        return Ok(Progress {
            made,
            materials: Vec::new(),
        });
    }
    let plan = craft::plan(book, &goal.item, goal.amount - made, goal.depth, have)?;
    let mut materials: Vec<Material> = Vec::new();
    let used = plan.used.iter().map(|(item, n)| (item, *n, *n));
    let missing = plan.need.iter().map(|(item, n)| (item, 0, *n));
    for (item, have, need) in used.chain(missing) {
        match materials.iter_mut().find(|m| m.item == *item) {
            Some(m) => {
                m.have += have;
                m.need += need;
            }
            None => materials.push(Material {
                item: item.clone(),
                have,
                need,
            }),
        }
    }
    // Stable: within the missing and the complete, the plan's order stays.
    materials.sort_by_key(|m| m.have >= m.need);
    Ok(Progress { made, materials })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> craft::Book {
        let one = |id: &str| vec![format!("minecraft:{id}")];
        craft::Book::new(vec![craft::PlanRecipe {
            output: "minecraft:torch".to_owned(),
            count: 4,
            ingredients: vec![one("coal"), one("stick")],
        }])
    }

    fn goal(amount: u64) -> Goal {
        Goal {
            item: "minecraft:torch".to_owned(),
            amount,
            depth: 1,
        }
    }

    fn have(items: &[(&str, u64)]) -> HashMap<String, u64> {
        items
            .iter()
            .map(|(id, n)| (format!("minecraft:{id}"), *n))
            .collect()
    }

    #[test]
    fn carried_torches_and_materials_both_count() {
        // 16 wanted, 8 carried: two more crafts, so 2 coal and 2 sticks.
        let got = progress(
            &book(),
            &goal(16),
            &have(&[("torch", 8), ("coal", 5), ("stick", 1)]),
        )
        .unwrap();
        assert_eq!(got.made, 8);
        let rows: Vec<_> = got
            .materials
            .iter()
            .map(|m| (m.item.as_str(), m.have, m.need))
            .collect();
        assert_eq!(rows, [("minecraft:stick", 1, 2), ("minecraft:coal", 2, 2)]);
        assert!(!got.ready(&goal(16)) && !got.done(&goal(16)));
    }

    #[test]
    fn ready_then_done() {
        let ready = progress(&book(), &goal(8), &have(&[("coal", 2), ("stick", 2)])).unwrap();
        assert!(ready.ready(&goal(8)));
        let done = progress(&book(), &goal(8), &have(&[("torch", 64)])).unwrap();
        assert!(done.done(&goal(8)) && done.materials.is_empty() && done.made == 8);
    }

    #[test]
    fn a_goal_round_trips_and_rejects_bad_lines() {
        assert_eq!(Goal::parse(&goal(12).serialize()), Some(goal(12)));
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
}
