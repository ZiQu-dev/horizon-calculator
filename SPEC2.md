# 0.3.0 modules: the contract

Same ground rules as SPEC.md: pure modules, one file per author, only `std`, `use crate::types::*;`
(never edit types.rs) and, where said, `crate::craft` / `crate::track`. No panics on any input, no `unsafe`,
no external crates. Chat text is a translation key plus `%s` args (assets/calculator/lang/en_us.json).
Do not edit other files, do not run cargo. Existing public items of your file keep their names and signatures,
and their existing tests keep passing unchanged unless this document says otherwise.

Testing: own directory `<scratch>/<module>/` with `t.rs`:
```
#![allow(dead_code)]
#[path = "/home/mateusz/horizon-calculator/src/types.rs"] mod types;
#[path = "/home/mateusz/horizon-calculator/src/<dependency>.rs"] mod <dependency>;
#[path = "/home/mateusz/horizon-calculator/src/<module>.rs"] mod <module>;
```
`rustc --edition 2024 --test t.rs -o t && ./t`. Expected values are worked out by hand.

## A. craft.rs: furnace, stonecutter, several goals, returned items

### New API
```
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Station { Craft, Cut, Smelt }
impl Book {
    // Book::new(recipes) stays: its recipes are Station::Craft.
    pub fn with(self, station: Station, recipes: Vec<PlanRecipe>) -> Book;   // appends
    pub fn with_remainders(self, remainders: HashMap<String, String>) -> Book; // item used up -> item handed back
}
pub struct Plan { ...existing fields...,
    pub stations: HashMap<String, Station>,  // for every item in `steps`: where it is made
    pub smelted: u64,                        // total furnace operations (sum of times of Smelt steps)
    pub returned: Vec<(String, u64)>,        // items handed back by the crafts, merged, first-craft order
}
pub fn plan_many(book: &Book, goals: &[(String, u64, u32)], have: &HashMap<String, u64>) -> Result<Plan, CalcError>
pub fn many_lines(plan: &Plan, goals: usize, stack_size: &dyn Fn(&str) -> u32) -> Vec<Line>
```

### Which furnace recipes exist at all (apply in `Book::with(Station::Smelt, ..)`)
A smelting recipe's slot lists the accepted inputs. Vanilla also "recycles" and smelts ores; a planner must not:
- drop the recipe if its output ends in `_nugget` (smelting tools and armour into nuggets);
- from its inputs remove every id ending `_ore` (ore blocks need silk touch); drop the recipe if none remain.
  (`minecraft:ancient_debris` does not end in `_ore` and stays.)
So iron_ingot keeps `raw_iron`, quartz/diamond/coal from ores disappear, glass from sand stays.
Several smelting recipes can make one item; book order decides among equals.

### Choosing a recipe
Among usable recipes of an item, in this order: non-reversible first; then the larger share of slots the
inventory covers (covered/slots as a fraction, compare by cross-multiplying); then the fewer input items per
output item (slots.len()/count, cross-multiplied): a stonecutter's 1 stone -> 1 stairs beats the table's
6 -> 4; then Craft before Cut before Smelt; then book order.
Reversibility is decided among Craft recipes only, as before; Cut and Smelt recipes are never reversible and
never make a Craft recipe reversible.
A slot's choice among alternative INGREDIENTS stays as it is now (inventory-fed first, else the first alternative).
Cycles (e.g. a Cut or Smelt recipe leading back) are stopped by the existing "not on the current chain" rule.

### Changed after running all vanilla recipes (these override the list above)
- Never used for an INGREDIENT: unpacking (one slot, nine out); a crafting pair that goes both ways, except
  packing nine into a `*_block`; recolouring (a slot takes two or more items of the output's family); a cutter
  recipe whose reverse the furnace makes (stone <-> cobblestone); a recipe fed only by items being made now.
- "Fewer inputs per output" applies only between recipes of the same materials; then a recipe that hands nothing
  back wins (sugar from cane).
- With nothing in the inventory, an alternative that is made from something made from it (chiseled quartz and
  quartz slabs) is passed over.

### Returned items
For every recipe execution, for every slot filled: if the item that filled it has a remainder, `returned` gains
one of the remainder per item used. Because a slot may be fed by several alternatives, count per item actually
taken (from pool, inventory, craft or need). Example: cake (3 milk_bucket) with milk_bucket->bucket, 2 cakes:
returned = [(bucket, 6)]. Returned items are NOT put back into the pool or inventory.

### plan_many
Each goal is (item, amount, depth), planned in order with ONE shared surplus pool and one shared inventory:
surplus of an earlier goal's crafts (its overshoot included) feeds later goals. A goal's own item is never taken
from the inventory or the pool for itself (as in `plan`), but may serve as an ingredient of another goal only
from the surplus pool. Same limits as `plan` per goal (amount_zero, craft_too_big, no_recipe(item)); 0 goals
gives an empty Plan; more than 64 goals -> craft_too_big. `plan` must equal `plan_many` with one goal.
`steps` stay followable top to bottom across all goals, merged per item (goal items included).
`made` is the sum over goals.

### Lines
plan_lines gains, in this order: header, have, need (or ready), steps, `craft_fuel`, returned, left.
- steps are listed when there is more than one step OR any step is not Station::Craft. Key by station:
  Craft `craft_step`, Cut `cut_step`, Smelt `smelt_step` (all: Item, num(times)). A single plain Craft step is
  still not listed.
- `craft_fuel` (num(ceil(smelted / 8))) only when smelted > 0: coal needed.
- `craft_return` (Item, num) per `returned`.
many_lines: the same but the header is `craft_header_many` (num(goals)).

### Hand-worked examples your tests must include
1. stairs: table 6 stone -> 4 stairs, cutter 1 stone -> 1 stairs. plan stairs 10, depth 1, empty inventory:
   cutter wins: need stone 10, stations[stairs]=Cut, left empty.
2. glass pane: 6 glass -> 16 pane; smelt sand -> glass. pane 16 depth 2: need sand 6, smelted 6,
   fuel line "1", steps [glass 6 (Smelt), glass_pane 1 (Craft)].
3. iron_ingot smelt inputs [iron_ore, deepslate_iron_ore, raw_iron] -> only raw_iron; a smelt recipe
   iron_nugget <- [iron_pickaxe] is dropped; quartz <- [nether_quartz_ore] is dropped.
4. with iron_ingot also reversible with iron_block in Craft recipes: an ingredient iron_ingot at depth >= 2
   expands through the SMELT recipe (it is not reversible) into raw_iron.
5. two goals torch 4 and torch-using lantern share surplus sticks (one stick craft, not two).
Performance: about 900 craft + 350 cut + 70 smelt recipes; cost must not grow with amounts.

## B. stash.rs (new file): remembered containers of one world
```
pub const MAX_CONTAINERS: usize = 2000;
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)] pub struct Spot { pub dimension: String, pub pos: [i32; 3] }
#[derive(Clone, Debug, PartialEq)] pub struct Container { pub block: String, pub items: BTreeMap<String, u64>, pub seen: u64 }  // seen: unix seconds
#[derive(Clone, Debug, PartialEq)] pub struct Hit { pub spot: Spot, pub block: String, pub count: u64, pub seen: u64 }
#[derive(Clone, Debug, Default, PartialEq)] pub struct Stash { pub containers: BTreeMap<Spot, Container> }

pub fn is_storage(block: &str) -> bool
pub fn partner(pos: [i32; 3], facing: &str, chest_type: &str) -> Option<[i32; 3]>
pub fn spot(dimension: &str, block: &str, pos: [i32; 3], other_half: Option<[i32; 3]>) -> Spot
impl Stash {
  pub fn remember(&mut self, spot: Spot, other_half: Option<[i32;3]>, block: &str, items: BTreeMap<String,u64>, now: u64) -> bool  // true when the stash changed
  pub fn forget(&mut self, spot: &Spot) -> bool
  pub fn total(&self, item: &str) -> u64
  pub fn find(&self, item: &str, dimension: &str, from: [f64; 3]) -> Vec<Hit>
  pub fn serialize(&self) -> String
  pub fn parse(text: &str) -> Stash
}
pub fn world_file(integrated_local: bool, save_folder: Option<&str>, address: Option<&str>) -> Option<String>
pub fn age(seen: u64, now: u64) -> String
```
Ids carry `minecraft:`. is_storage: minecraft ids `chest`, `trapped_chest`, `ender_chest`, `barrel`, `hopper`,
`dispenser`, `dropper`, `shulker_box`, any `*_shulker_box`, and any `*_chest` (copper chests, waxed ones).
Not furnaces, not `*_chest_boat`/minecarts. Non-minecraft namespaces: false.
partner (vanilla ChestBlock.getConnectedDirection): chest_type "left" -> the neighbour clockwise of facing,
"right" -> counter-clockwise, anything else None. Clockwise: north->east->south->west->north.
north = -z, south = +z, east = +x, west = -x. Unknown facing -> None. Use checked/wrapping-safe math.
spot: `minecraft:ender_chest` -> Spot{dimension: "", pos: [0,0,0]} (one inventory everywhere). With
other_half Some(o) -> pos = min(pos, o) (array order). Else pos.
remember: entry under `spot` replaced with {block, items without zero counts, seen: now}; when no items remain
the entry is removed instead. When other_half is given, also remove an entry under the other half's position
(same dimension) if it is not `spot` itself (a single chest that became half of a double one). Returns false only
when nothing observable changed apart from `seen` (still update seen). More than MAX_CONTAINERS entries -> evict
the oldest `seen` (ties: smallest Spot), never the one just written.
find: containers with count > 0; ender chest first, then same-dimension by squared distance from `from` to the
block centre (pos + 0.5), then other dimensions by dimension name then position.
serialize: one line per container: `<dim or -> <x> <y> <z> <block> <seen> <item>=<count>,<item>=<count>`.
parse: skips malformed lines and `#` comments, stops adding at MAX_CONTAINERS, round-trips exactly.
Ids/dimensions with whitespace, `,` or `=` must never corrupt the file (skip such items when remembering).
world_file: None when there is nothing to tell worlds apart. integrated_local with save_folder ->
`stash/local-<h>.txt`; else an address -> `stash/server-<h>.txt`; else None. h = FNV-1a 64 of the UTF-8 bytes
as 16 lowercase hex digits. The address is trimmed, lowercased, a trailing `.` of the host and the default port
`:25565` removed (`Play.Example.com.:25565` = `play.example.com`); other ports stay. Empty strings count as None.
age: now - seen (saturating) in the largest whole unit: "<n>s" below 60, "<n>min" below 3600, "<n>h" below
86400, else "<n>d".

## C. hudlayout.rs (new file)
```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)] pub enum Corner { #[default] TopLeft, TopRight, BottomLeft, BottomRight }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)] pub struct Layout { pub corner: Corner, pub compact: bool }
impl Layout {
  pub fn parse(text: &str) -> Layout          // anything unreadable -> the default for that part
  pub fn serialize(&self) -> String           // "top-left full\n"
  pub fn apply(&mut self, word: &str) -> bool // false and unchanged for an unknown word
  pub fn origin(&self, screen: [f32; 2], panel: [f32; 2]) -> [f32; 2]
}
```
Words (case-insensitive): top-left/tl, top-right/tr, bottom-left/bl, bottom-right/br, compact, full.
origin: top-left of the panel in GUI pixels. Horizontal margin 4. Top corners y = 4; bottom corners keep clear
of the hotbar and hearts: y = screen_h - 48 - panel_h. Never below 0 on either axis; non-finite input -> [4,4].
(Minecraft's toasts sit top right; that is the player's choice.)

## D. track.rs: several goals and named projects (wave 2, needs craft::plan_many)
Keep `Goal`, `Material`, `MAX_ROWS` as they are. Replace the single-goal progress with:
```
pub const MAX_GOALS: usize = 16;  pub const MAX_PROJECTS: usize = 32;
#[derive(Clone, Debug, Default, PartialEq)] pub struct Projects { pub active: Vec<Goal>, pub saved: BTreeMap<String, Vec<Goal>> }
impl Projects {
  pub fn add(&mut self, goal: Goal) -> Result<(), CalcError>   // same item replaces in place; new beyond MAX_GOALS -> too_many_goals
  pub fn remove(&mut self, item: &str) -> bool
  pub fn save(&mut self, name: &str) -> Result<(), CalcError>  // copy active; bad_name(name) unless [A-Za-z0-9_-]{1,32}; empty active -> no_goals; new name beyond MAX_PROJECTS -> too_many_projects
  pub fn load(&mut self, name: &str) -> Result<(), CalcError>  // active = copy of saved; unknown_project(name)
  pub fn delete(&mut self, name: &str) -> Result<(), CalcError> // unknown_project(name)
  pub fn serialize(&self) -> String
  pub fn parse(text: &str) -> Projects
}
#[derive(Clone, Debug, PartialEq)] pub struct GoalState { pub goal: Goal, pub made: u64 }
#[derive(Clone, Debug, PartialEq)] pub struct Progress { pub goals: Vec<GoalState>, pub materials: Vec<Material> }
impl Progress { pub fn done(&self) -> bool; pub fn ready(&self) -> bool }
pub fn progress(book: &craft::Book, goals: &[Goal], have: &HashMap<String, u64>) -> Result<Progress, CalcError>
pub fn remaining(goals: &[Goal], have: &HashMap<String,u64>) -> (Vec<GoalState>, Vec<(String,u64,u32)>, HashMap<String,u64>)
```
File format: lines `active <item> <amount> <depth>` and `saved <name> <item> <amount> <depth>` (goals of a project
in order). A bare `<item> <amount> <depth>` line is an active goal: that is the 0.2.0 file and must still load.
Bad lines are skipped, limits and duplicate rules apply while parsing, serialize round-trips.
remaining: in goal order, each goal reserves made = min(have[item], amount) from a copy of the inventory (so two
things never count the same item); returns the states, the (item, amount - made, depth) of unfinished goals, and
the inventory left over. progress = remaining() then craft::plan_many on the unfinished ones with the leftover
inventory; materials = used + need merged per item (have = used amount, need = used + missing), missing rows
first, stable. done: every goal made == amount (false for no goals). ready: not done, goals non-empty, every
material have >= need. Note a goal item reserved above must not also appear as a material.
