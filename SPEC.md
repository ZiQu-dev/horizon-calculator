# Calculator modules: the contract

Pure modules in `src/`, one file per author. Each uses only `std` and `use crate::types::*;`
(read `src/types.rs` first; never edit it). No other crates, no `unsafe`, no panics on any
input (no unwrap on player data, no overflow: use checked/saturating math or f64).
Message keys and the meaning of each `%s`, in order, are in `assets/calculator/lang/en_us.json`:
`Line::new("rates", vec![..])` has exactly as many args as `calculator.msg.rates` has `%s`
(`%%` is a literal percent). `Arg::Input` = what the player gave, `Arg::Value` = computed
(use `num()`), `Arg::Item` = an item id with `minecraft:` prefix. `CalcError` keys are
`calculator.error.*`. Parameters named `input` are the player's own text, shown as `Arg::Input`.

## expr.rs
`pub fn eval(input: &str, vars: &Vars, functions: &BTreeMap<String, Function>) -> Result<f64, CalcError>`
Hand-written tokenizer + recursive descent parser. Lowest to highest precedence:
1. binary `+`, `-` (also the unicode minus `−` and en dash `–`)
2. binary `*` `×` `∙` `·`, `/` `÷` `:`, `#` (modulo, sign follows the dividend like Rust `%`), and implicit multiplication
3. prefix unary `-`, `+` (so `-2^2` = -4)
4. `^` and `^^` (tetration), right associative; the exponent may start with unary minus (`2^-1` = 0.5)
5. postfix `!` (factorial, whole 0..=170) and `%` (divide by 100: `50%` = 0.5)
6. numbers, names, calls, parentheses, prefix roots `√` `∛` `∜` (bind to the following level-5 operand: `√9+1` = 4)
Implicit multiplication: a number or `)` directly followed (spaces allowed) by a name, `(` or a root sign:
`2stack` = 128, `3(4+1)` = 15, `(1+1)(2+2)` = 8, `2 pi`. Two numbers in a row (`2 3`) are a syntax error.
Numbers: `12`, `1.5`, `.5`, `1_000`, scientific `2e3` / `2E-3` (only when digits follow the e, else `e` is the constant).
Thousands commas: `1,000,000` is one number when each comma is followed by exactly three digits AND the innermost
open bracket is not a function call's (inside `max(1,000)` the comma separates arguments).
Suffixes: `k` = 1e3 and `m` = 1e6 when directly attached to a number and not followed by a letter, digit or `_`
(`5k` = 5000, `2m` = 2000000; `2min` = 2*min = 120).
Names are `[A-Za-z_][A-Za-z0-9_]*`, case-sensitive. Resolution order: function parameter, user variable, built-in.
Built-in variables: `stack` `sb` `dub` (follow vars.stack_size s: s, 27*s, 54*s), `stack64 stack16 stack1`,
`sb64 sb16 sb1`, `dub64 dub16 dub1`, `min` = 60, `h` and `hour` = 3600, `pi`, `e`, `x y z health`
(from vars.player, else error `no_player` with the name), `ans` (vars.ans, else 0),
`beac1`=9 `beac2`=34 `beac3`=83 `beac4`=164 (blocks in a beacon pyramid of that level).
A name directly followed by `(` is a call: built-ins `sqrt cbrt abs floor ceil round ln log log2 sin cos tan asin acos atan min max mod gcd lcm`
(`log(x)` is base 10, `log(b,x)` base b; `min`/`max` take 1 or more; `mod`,`gcd`,`lcm` take 2; gcd/lcm need whole numbers),
otherwise a custom function from `functions` (built-ins win). If the name is a variable and not any function, `name(` is implicit multiplication.
A custom function's body sees its parameters, user vars and built-ins, not the caller's parameters.
Limits (return errors, never overflow the stack, even on a debug build thread with 512 KiB stack): input over 1000
chars -> `too_long`; nesting (parens, unary chains, ^ chains, calls) over 64 -> `too_deep`; custom call depth over 16
-> `too_deep`; total evaluation work over 100000 steps -> `too_deep` (stops exponential recursion).
Errors: x/0 and x#0 -> `division_by_zero`; any other non-finite final or intermediate value -> `not_finite`;
`unknown_name`(name), `arity`(name), `syntax`(up to 12 chars of the text near the problem), `factorial`, `tetration`.
Rounding: eval returns the raw f64.

## units.rs  (size must be 1, 16 or 64 else error stack_size; counts via `count()`)
`pub fn item_to_stack(items: f64, input: &str, size: u32) -> Reply`   key `stacks`
`pub fn stack_to_item(stacks: f64, input: &str, size: u32) -> Reply`  key `stack_items` (last arg: describe())
`pub fn item_to_sb(items: f64, input: &str, size: u32) -> Reply`      key `sbs` (3rd: boxes with decimals via num(items/(27*size)), 4th: describe())
`pub fn sb_to_item(boxes: f64, input: &str, size: u32) -> Reply`      key `sb_items`
`stacks`/`boxes` may be fractional if the resulting item number is whole (1.5 stacks of 64 = 96); else not_a_count.

## coords.rs  (positions are [x, y, z] f64; block coordinates = floor of each)
`pub fn nether(pos: [f64; 3]) -> Reply`     overworld -> nether: x,z = floor(block/8), y unchanged. key `nether`
`pub fn overworld(pos: [f64; 3]) -> Reply`  nether -> overworld: x,z = block*8, y unchanged. key `overworld`
`pub fn distance(a: [f64; 3], b: [f64; 3], three_d: bool) -> Reply`
Positions print as "x y z" with plain integers (no thousands separators), so a copied value pastes into /tp.
Source position is Arg::Input, results Arg::Value. distance lines: `distance` or `distance_3d` (value: num() of the
euclidean distance of block coords, 2D uses x,z), then `bearing` when the horizontal distance is above 0:
first arg one of N NE E SE S SW W NW (north is -z, east is +x), second Minecraft yaw towards b in degrees with one
decimal, range (-180,180] (yaw 0 = +z south, 90 = -x west); then `via_nether` with horizontal distance/8 only when
the horizontal distance is at least 128. Non-finite or |coordinate| > 3e7 -> `not_finite`.

## redstone.rs
`pub fn hopper_clock(seconds: f64, input: &str) -> Reply`  items = ceil(seconds*1.25 - 1e-9), period = items*0.8 s;
seconds <= 0 -> bad_time; more than 320 items -> clock_too_long.
`pub fn repeater(seconds: f64, input: &str) -> Reply`  redstone ticks (0.1 s) t = ceil(seconds*10 - 1e-9),
repeaters = ceil(t/4), last repeater setting = t - 4*(repeaters-1) (1..=4), real delay = t/10. seconds <= 0 -> bad_time;
more than 1e9 ticks -> not_finite.
`pub const CONTAINERS: &[(&str, u32)]` name -> slots: chest barrel trapped_chest shulker_box 27, double_chest 54,
crafter dropper dispenser 9, hopper hopper_minecart brewing_stand 5, furnace blast_furnace smoker 3.
`pub fn signal_to_items(container: &str, signal: f64) -> Reply`  (container may carry `minecraft:`; signal whole 0..=15)
Vanilla comparator over a container with n items of stack size m in `slots` slots:
signal(n) = 0 if n == 0, else 1 + floor(14*n / (m*slots)), with n <= m*slots.
Lines: `signal_header` (signal, container name as Arg::Input) then three `signal_row` for m = 64, 16, 1:
the smallest n with signal(n) == signal exactly, as Value (num(n), and when n >= m and m > 1 append " (" + describe(n, m) + ")"),
or Value "-" when no n gives it. Use integer math only.
Do NOT special-case crafter (its real signal counts filled/disabled slots): leave crafter OUT of CONTAINERS.

## farm.rs
`pub fn rates(items: f64, seconds: f64, in_items: &str, in_seconds: &str) -> Reply`  lines `rates` then `rates_sbs`
(items per hour / 1728). seconds <= 0 -> bad_time; items < 0 -> negative.
`pub fn sorters(per_hour: f64, input: &str, speed: f64) -> Reply`  one hopper sorts 9000/h; speed is a whole count >= 1;
sorters = ceil(per_hour/(9000*speed) - 1e-9). lines `sorters` (speed, input, result) and `sorter_sbs` (per_hour/1728).
`pub fn allays(per_hour: f64, input: &str) -> Reply`  3 s cooldown per allay = 1200/h each; key `allays`.
`pub fn random(min: f64, max: f64, seed: u64) -> Reply`  inclusive whole numbers (min/max are rounded must already be
whole within 1e-6, |v| <= 1e15, else not_a_count; negatives allowed); min > max -> bad_range. Deterministic from
seed: splitmix64 with rejection sampling (unbiased). key `random`.

## barter.rs
Vanilla 26.3 table, data below. `pub struct Barter { pub name: &'static str, pub id: &'static str, pub weight: u32, pub min: u32, pub max: u32 }`
`pub const TABLE: &[Barter]`  `pub fn find(name: &str) -> Option<&'static Barter>` (accepts the name, with or without `minecraft:`)
`pub fn to_items(gold: f64, input: &str, name: &str) -> Reply` lines `barter_items` (input, expected count, Item id) and
`barter_chance` (percent 1-(1-p)^gold, num rounded to 2 decimals). `pub fn to_gold(amount: f64, input: &str, name: &str) -> Reply`
line `barter_gold`: (input, Item id, ceil gold, describe(gold,64)). gold/amount are counts via count().
p = weight/total weight; expected per barter = p * (min+max)/2. Unknown name -> unknown_barter(name).
name / id / weight / min / max  (count 1 when not listed):
soul_speed_book book 5 1 1; soul_speed_boots iron_boots 8 1 1; fire_resistance_potion potion 8 1 1;
fire_resistance_splash_potion splash_potion 8 1 1; water_bottle potion 10 1 1; iron_nugget 10 10 36;
ender_pearl 10 2 4; dried_ghast 10 1 1; string 20 3 9; quartz 20 5 12; obsidian 40 1 1; crying_obsidian 40 1 3;
fire_charge 40 1 1; leather 40 2 4; soul_sand 40 2 8; nether_brick 40 2 8; spectral_arrow 40 6 12;
gravel 40 8 16; blackstone 40 8 16     (ids all get the `minecraft:` prefix)

## craft.rs  (a pure crafting planner)
```
#[derive(Clone, Debug)] pub struct PlanRecipe { pub output: String, pub count: u64, pub ingredients: Vec<Vec<String>> }
// one `ingredients` entry per filled grid slot: the item ids it accepts, preferred first
pub struct Book;  impl Book { pub fn new(recipes: Vec<PlanRecipe>) -> Book;  pub fn has(&self, item: &str) -> bool }
#[derive(Debug, Default)] pub struct Plan {
  pub need: Vec<(String, u64)>,   // items still missing (raw materials), in first-need order, merged per id
  pub used: Vec<(String, u64)>,   // taken from the inventory, merged per id
  pub steps: Vec<(String, u64)>,  // crafts (item, times), deepest first so it can be followed top to bottom, merged per id
  pub left: Vec<(String, u64)>,   // surplus after crafting, merged per id
  pub made: u64,                  // output made for the request: times * recipe count (>= amount)
}
pub fn plan(book: &Book, item: &str, amount: u64, depth: u32, have: &HashMap<String, u64>) -> Result<Plan, CalcError>
pub fn max_craftable(book: &Book, item: &str, depth: u32, have: &HashMap<String, u64>) -> u64
pub fn plan_lines(plan: &Plan, item: &str, amount: u64, stack_size: &dyn Fn(&str) -> u32) -> Vec<Line>
pub fn max_lines(item: &str, count: u64, stack_size: u32) -> Vec<Line>   // key craft_max (Item, num, describe)
```
Rules: the requested item is always crafted (never taken from `have`), its ingredients are first taken from the
surplus pool, then `have`, then crafted while depth allows (depth 1 = only direct ingredients, clamp 1..=16), else
added to `need`. Crafting makes ceil(missing/count) times; the extra goes to the surplus pool and later demands use
it before anything else (so shared intermediates are batched and `left` is what remains in the pool, excluding the
requested item's own overshoot, which is reported via `made`; if made > amount also list it in `left`).
A slot with alternatives takes from whatever alternative the pool/inventory has (mixing is fine, e.g. any planks);
for what is still missing it picks the first alternative that has a usable recipe if depth allows, else the first.
Reversible recipe = a recipe X <- only Y (all slots Y) where some recipe makes Y from only X (ingot<->block, nugget<->ingot).
Never expand an INGREDIENT through a reversible recipe (so iron_ingot stays a raw material); the requested item
itself may use one if it has nothing else. Prefer non-reversible recipes; then one whose direct ingredients `have`
covers best; then the earliest in the Book. Never expand an item already on the current expansion chain (cycles).
amount 0 -> amount_zero; amount > 1_000_000 -> craft_too_big; no recipe for the requested item -> no_recipe(item).
Amounts must not be planned one by one: cost must not grow with `amount`.
max_craftable: largest multiple of the recipe count such that plan(..) has empty `need` (binary search up to 1_000_000);
0 when none or no recipe. It must never exceed what the inventory really allows.
plan_lines: `craft_header` (num(amount), Item), then `craft_have` per used (Item, num), `craft_need` per need
(Item, num, describe(n, stack_size(id))), `craft_ready` instead of need lines when need is empty,
`craft_step` per step (Item, num times) only when there is more than one step, `craft_left` per left (Item, num).

## custom.rs
`#[derive(Clone, Debug, Default, PartialEq)] pub struct Store { pub functions: BTreeMap<String, Function>, pub vars: BTreeMap<String, f64> }`
`impl Store { pub fn parse(text: &str) -> Store; pub fn serialize(&self) -> String;
 pub fn add_function(&mut self, name: &str, body: &str) -> Result<(), CalcError>;
 pub fn set_var(&mut self, name: &str, value: f64) -> Result<(), CalcError>;
 pub fn remove(&mut self, name: &str) -> bool }`   (remove takes a function and/or variable; accepts `name(...)`)
File format, one entry per line: `fn name(a,b)=body` and `var name=1.5`. parse skips bad lines and `#` comments,
validates names the same way as the add methods and never panics; serialize round-trips exactly (f64 via `{}`).
Names: `[A-Za-z_][A-Za-z0-9_]{0,31}`, not a reserved built-in: stack sb dub stack64 stack16 stack1 sb64 sb16 sb1
dub64 dub16 dub1 min h hour pi e x y z health ans beac1 beac2 beac3 beac4 sqrt cbrt abs floor ceil round ln log log2
sin cos tan asin acos atan max mod gcd lcm  -> else bad_name(name). A name is a function or a variable, not both
(adding one replaces the other). At most 200 entries in total (replacing is always allowed) -> too_many.
add_function: body syntax is CalcMod's: parameters are written `[numBlocks]*9`; params = distinct bracketed names in
order of first appearance, stored body has the brackets removed (`numBlocks*9`). When the replaced text would glue
onto a neighbour (`2[a]`, `[a][b]`) insert `*` or parentheses so meaning is kept: replace `[a]` with `(a)`.
So the stored body of `[numBlocks]*9` is `(numBlocks)*9`. Parameter names follow the name rule, except that reserved
words are also refused (bad_name). Empty body, over 500 chars, newline, unmatched or empty bracket -> bad_body.
set_var: non-finite -> not_finite.

## Testing your module (do not use cargo; other authors work in parallel)
Create YOUR OWN directory `<scratch>/<module>/` and a file `t.rs` there:
```
#![allow(dead_code)]
#[path = "/home/mateusz/horizon-calculator/src/types.rs"] mod types;
#[path = "/home/mateusz/horizon-calculator/src/<module>.rs"] mod <module>;
```
then `rustc --edition 2024 --test t.rs -o t && ./t`. Put `#[cfg(test)] mod tests` at the bottom of your module file.
Test expected values you worked out by hand, not values copied from your code. All tests must pass with no warnings.
