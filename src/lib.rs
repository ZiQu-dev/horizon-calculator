//! Calculator for Horizon: `/calc` and `=expression` in the chat, a port of the idea of
//! CalcMod (js802025, MIT) with its own code. The maths lives in the pure modules beside
//! this file (see `SPEC.md`); this file is the only one that talks to the game.

mod barter;
mod commands;
mod coords;
mod craft;
mod custom;
mod expr;
mod farm;
mod hudlayout;
mod memory;
mod redstone;
mod stash;
mod tools;
mod track;
mod types;
mod units;

use commands::{SUBCOMMANDS, after, check_body, plain, usage, words};
use mod_api::serde_json;
use mod_api::text::{TextClick, TextContent};
use mod_api::{
    ClientChatEvent, ClientHost, ClientPlayerLoggingOutEvent, ClientTickPostEvent, Command,
    CommandEvent, ConfigFileError, ConfigPath, EquipmentSlot, Flow, GuiLayer, GuiLayerDrawEvent,
    GuiLayerPlacement, Hooks, Identifier, InteractionKey, InteractionKeyMappingTriggeredEvent,
    ItemKey, ItemStack, KeyRegistration, PackType, RecipeRule, RegisterClientCommandsEvent,
    RegisterGuiLayersEvent, Registrar, RegistrationContext, ScreenKeyPressedPreEvent, ServerHost,
    ServerStartedEvent, SettingSpec, Tag, Text, TextHover,
};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use types::{Arg, CalcError, Line, Reply, Vars, num};

const ID: &str = "calc_is_short_for_calculator";
const STORE_FILE: &str = "store.txt";
const HISTORY_FILE: &str = "history.txt";
const GOAL_FILE: &str = "track.txt";
const HUD_FILE: &str = "hud.txt";
const BARTER_FILE: &str = "barter.txt";
/// Most goals the HUD names one by one.
const HUD_GOALS: usize = 4;
const HUD_LAYER: &str = "calc_is_short_for_calculator:tracker";
/// How often the tracker looks at the inventory, in ticks.
const TRACK_EVERY: u32 = 10;
/// How many looks a recipe book is kept for, so a reload's recipes arrive.
const BOOK_LOOKS: u32 = 20;
const HISTORY_SHOWN: usize = 12;
const HELP_TOPICS: &[&str] = &[
    "math", "units", "farm", "world", "redstone", "craft", "build", "custom",
];

#[derive(Default)]
struct State {
    loaded: bool,
    store: custom::Store,
    /// `(input, result)`, oldest first.
    history: Vec<(String, f64)>,
    projects: track::Projects,
    layout: hudlayout::Layout,
    tracker: Tracker,
    memory: memory::Memory,
    /// The piglin barter table, as the last single-player world had it.
    barter: Vec<barter::Barter>,
    /// It was just read from a world and is not saved yet.
    barter_unsaved: bool,
    /// Keys pressed over an item, acted on at the next tick (the hook can only read).
    hovered: Vec<(Hover, String)>,
}

#[derive(Clone, Copy)]
enum Hover {
    Plan,
    Track,
}

/// What the HUD draws for the tracked goals, refreshed on client ticks.
#[derive(Default)]
struct Tracker {
    rows: Vec<HudRow>,
    book: Option<craft::Book>,
    ticks: u32,
    looks: u32,
}

#[derive(Default)]
struct Mod {
    state: Mutex<State>,
}

struct HudRow {
    icon: Option<ItemKey>,
    text: String,
    color: u32,
}

/// A saved file's text, empty when there is none yet. `None` when it exists but can't be
/// read: then nothing may be saved over it.
fn read_text(host: &dyn ClientHost, name: &str) -> Option<String> {
    let path = ConfigPath::new(name).ok()?;
    match host.data_files().read(&path) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(ConfigFileError::NotFound) => Some(String::new()),
        Err(_) => None,
    }
}

fn write_text(host: &dyn ClientHost, name: &str, text: &str) -> Result<(), CalcError> {
    ConfigPath::new(name)
        .ok()
        .and_then(|path| host.data_files().write(&path, text.as_bytes()).ok())
        .ok_or(CalcError::new("save_failed"))
}

fn keeps_history(host: &dyn ClientHost) -> bool {
    host.setting_bool("save_history").unwrap_or(true)
}

impl State {
    fn load(&mut self, host: &dyn ClientHost) {
        if !self.loaded
            && let Some(store) = read_text(host, STORE_FILE)
            && let Some(history) = read_text(host, HISTORY_FILE)
            && let Some(goals) = read_text(host, GOAL_FILE)
            && let Some(layout) = read_text(host, HUD_FILE)
        {
            self.store = custom::Store::parse(&store);
            // Off means the next session starts without the earlier ones' history.
            if keeps_history(host) {
                self.history = commands::parse_history(&history);
            }
            self.projects = track::Projects::parse(&goals);
            self.layout = hudlayout::Layout::parse(&layout);
            // A world that opened first has already given its own.
            if self.barter.is_empty() {
                let saved = read_text(host, BARTER_FILE).unwrap_or_default();
                self.barter = barter::parse(&saved);
            }
            self.loaded = true;
        }
    }

    fn vars(&self, host: &dyn ClientHost, stack_size: u32) -> Vars {
        Vars {
            stack_size,
            player: player_values(host),
            ans: self.history.last().map(|(_, value)| *value),
            user: self.store.vars.clone(),
        }
    }

    fn eval(&self, host: &dyn ClientHost, input: &str, stack_size: u32) -> Result<f64, CalcError> {
        expr::eval(input, &self.vars(host, stack_size), &self.store.functions)
    }

    fn remember(&mut self, host: &dyn ClientHost, input: &str, value: f64) {
        self.history.push((input.replace(['\t', '\n'], " "), value));
        let extra = self.history.len().saturating_sub(commands::HISTORY_KEPT);
        self.history.drain(..extra);
        if self.loaded && keeps_history(host) {
            let text: String = self
                .history
                .iter()
                .map(|(input, value)| format!("{input}\t{value}\n"))
                .collect();
            let _ = write_text(host, HISTORY_FILE, &text);
        }
    }

    /// Saves `store` and only then takes it, so a failed save changes nothing.
    fn replace_store(
        &mut self,
        host: &dyn ClientHost,
        store: custom::Store,
    ) -> Result<(), CalcError> {
        if !self.loaded {
            return Err(CalcError::new("save_failed"));
        }
        write_text(host, STORE_FILE, &store.serialize())?;
        self.store = store;
        Ok(())
    }
}

/// The player's feet position, `None` outside a world.
fn player_position(host: &dyn ClientHost) -> Option<[f64; 3]> {
    let player = host.local_player()?;
    player.entity().position(host)
}

fn player_values(host: &dyn ClientHost) -> Option<[f64; 4]> {
    let [x, y, z] = player_position(host)?;
    let health = host
        .local_player()
        .and_then(|player| host.living(player.entity()))
        .and_then(|living| living.health(host))
        .unwrap_or(0.0);
    Some([x.floor(), y.floor(), z.floor(), f64::from(health)])
}

// ---- drawing a reply -------------------------------------------------------------------

fn styled(mut text: Text, color: &str) -> Text {
    text.style.color = Some(color.to_owned());
    text
}

fn tr(key: &str, arguments: Vec<Text>) -> Text {
    Text::translate(format!("{ID}.{key}"), arguments)
}

fn hoverable(mut text: Text, click: TextClick, hint: &str) -> Text {
    text.style.click = Some(click);
    text.style.hover = Some(TextHover::Text(Box::new(tr(hint, Vec::new()))));
    text
}

/// A computed value: a click copies it, a shift-click types it into the chat box.
fn value_text(value: &str) -> Text {
    let mut text = hoverable(
        styled(Text::literal(value), "green"),
        TextClick::CopyToClipboard(value.to_owned()),
        "hover.copy",
    );
    text.style.insertion = Some(value.to_owned());
    text
}

fn item_name(host: &dyn ClientHost, id: &str) -> String {
    Identifier::parse(id)
        .ok()
        .and_then(|id| host.item_key(&id))
        .map(|key| host.hover_name(&ItemStack::of(key)))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| id.trim_start_matches("minecraft:").to_owned())
}

fn arg_text(host: &dyn ClientHost, arg: &Arg) -> Text {
    match arg {
        Arg::Input(input) => styled(Text::literal(input.as_str()), "aqua"),
        Arg::Value(value) => value_text(value),
        Arg::Item(id) => styled(Text::literal(item_name(host, id)), "yellow"),
    }
}

fn say(host: &mut dyn ClientHost, text: Text) {
    // A line over the boundary's limits is dropped by the game; nothing to do about it here.
    let _ = host.chat_line(styled_default(text));
}

/// Lines are white unless a part says otherwise.
fn styled_default(mut text: Text) -> Text {
    text.style.color.get_or_insert_with(|| "white".to_owned());
    text
}

/// A missing material's name opens its own crafting plan.
fn drill_down(host: &dyn ClientHost, line: &Line, args: &mut [Text]) {
    if !line.key.starts_with("craft_need") {
        return;
    }
    if let (Some(Arg::Item(id)), Some(Arg::Value(amount))) = (line.args.first(), line.args.get(1))
        && recipe_book(host).has(id)
    {
        let command = format!("/calc craft {id} {}", amount.replace(',', ""));
        args[0].style.underlined = Some(true);
        args[0] = hoverable(
            std::mem::take(&mut args[0]),
            TextClick::SuggestCommand(command),
            "hover.craft",
        );
    }
}

fn show(host: &mut dyn ClientHost, reply: Reply) {
    match reply {
        Ok(lines) => {
            for line in lines {
                let mut args: Vec<Text> =
                    line.args.iter().map(|arg| arg_text(&*host, arg)).collect();
                drill_down(&*host, &line, &mut args);
                say(host, tr(&format!("msg.{}", line.key), args));
            }
        }
        Err(error) => {
            let args = error.args.iter().map(Text::literal).collect();
            say(
                host,
                styled(tr(&format!("error.{}", error.key), args), "red"),
            );
        }
    }
}

/// An error about a command `line`; a name it offers instead puts the corrected line in the
/// chat box on click.
fn refuse(host: &mut dyn ClientHost, error: CalcError, line: &str) {
    let [typed, near] = error.args.as_slice() else {
        return show(host, Err(error));
    };
    let fixed = format!("/calc {}", line.replacen(typed.as_str(), near, 1));
    let link = hoverable(
        styled(Text::literal(near.as_str()), "aqua"),
        TextClick::SuggestCommand(fixed),
        "hover.use",
    );
    let args = vec![Text::literal(typed.as_str()), link];
    say(
        host,
        styled(tr(&format!("error.{}", error.key), args), "red"),
    );
}

// ---- crafting --------------------------------------------------------------------------

/// How the game lists an ingredient's items: its own order, else by name.
fn accepted(ingredient: &mod_api::Ingredient) -> Vec<String> {
    if ingredient.order.is_empty() {
        let mut items: Vec<String> = ingredient.items.iter().cloned().collect();
        items.sort();
        items
    } else {
        ingredient.order.clone()
    }
}

/// The recipes of one type with fixed results.
fn recipes(host: &dyn ClientHost, kind: &str) -> Vec<craft::PlanRecipe> {
    host.recipes_of_type(kind)
        .iter()
        .filter_map(|recipe| {
            // A stonecutter's recipe is a rule; other rules have no fixed result.
            let (result, slots) = match &recipe.rule {
                Some(RecipeRule::Stonecutting { input, result }) => (result, vec![accepted(input)]),
                Some(_) => return None,
                None => (
                    recipe.results.first()?,
                    recipe.ingredients.iter().map(accepted).collect(),
                ),
            };
            let ingredients: Vec<Vec<String>> = slots
                .into_iter()
                .filter(|items| !items.is_empty())
                .collect();
            (!ingredients.is_empty()).then(|| craft::PlanRecipe {
                output: result.item().id(host),
                count: u64::from(result.count()),
                ingredients,
            })
        })
        .collect()
}

/// What the client knows how to make, and what crafting hands back (empty buckets).
fn recipe_book(host: &dyn ClientHost) -> craft::Book {
    let crafting = recipes(host, "minecraft:crafting");
    let mut remainders = HashMap::new();
    let used = crafting.iter().flat_map(|r| r.ingredients.iter().flatten());
    for id in used.collect::<std::collections::BTreeSet<_>>() {
        let back =
            item_key(host, id).and_then(|key| host.item_crafting_remainder(&ItemStack::of(key)));
        if let Some(back) = back {
            remainders.insert(id.clone(), back.item().id(host));
        }
    }
    let mut book = craft::Book::new(crafting);
    if host.setting_bool("stations").unwrap_or(true) {
        book = book
            .with(craft::Station::Cut, recipes(host, "minecraft:stonecutting"))
            .with(craft::Station::Smelt, recipes(host, "minecraft:smelting"));
    }
    book.with_remainders(remainders)
}

fn text_of(tag: &Tag) -> Option<String> {
    match tag {
        Tag::String(text) => Some(text.to_string_lossy()),
        _ => None,
    }
}

/// What a shulker box or bundle holds counts too: `components` is an item's component patch
/// in vanilla's NBT form, `minecraft:container` as `[{slot, item}]` and
/// `minecraft:bundle_contents` as `[item]`.
fn add_contents(components: &Tag, boxes: u64, depth: u32, have: &mut HashMap<String, u64>) {
    if depth == 0 {
        return;
    }
    for key in ["minecraft:container", "minecraft:bundle_contents"] {
        let Some(Tag::List(entries)) = components.get(key) else {
            continue;
        };
        for entry in entries {
            let item = entry.get("item").unwrap_or(entry);
            let Some(id) = item.get("id").and_then(text_of) else {
                continue;
            };
            let count = item.get("count").and_then(tag_to_u32).map_or(1, u64::from);
            let count = count.saturating_mul(boxes);
            let total = have.entry(id).or_default();
            *total = total.saturating_add(count);
            if let Some(inner) = item.get("components") {
                add_contents(inner, count, depth - 1, have);
            }
        }
    }
}

/// Items by id; `packed` also counts what shulker boxes and bundles hold.
fn inventory(host: &dyn ClientHost, packed: bool) -> HashMap<String, u64> {
    let mut have = HashMap::new();
    let stacks = host
        .local_player()
        .and_then(|player| player.inventory(host))
        .unwrap_or_default();
    let offhand = host
        .local_player()
        .and_then(|player| host.living(player.entity()))
        .and_then(|living| living.equipment(host, EquipmentSlot::OffHand));
    for stack in stacks.iter().chain(offhand.iter()) {
        let count = u64::from(stack.count());
        *have.entry(stack.item().id(host)).or_default() += count;
        if packed && let Some(components) = stack.components() {
            let patch = Tag::Compound(components.as_nbt().clone());
            add_contents(&patch, count, 3, &mut have);
        }
    }
    have
}

fn stack_size(host: &dyn ClientHost, id: &str) -> u32 {
    Identifier::parse(id)
        .ok()
        .and_then(|id| host.item_key(&id))
        .and_then(|key| host.item_default_component(key, "minecraft:max_stack_size"))
        .and_then(|tag| tag_to_u32(&tag))
        .unwrap_or(64)
}

fn tag_to_u32(tag: &Tag) -> Option<u32> {
    match tag {
        Tag::Byte(value) => u32::try_from(*value).ok(),
        Tag::Short(value) => u32::try_from(*value).ok(),
        Tag::Int(value) => u32::try_from(*value).ok(),
        Tag::Long(value) => u32::try_from(*value).ok(),
        Tag::Double(value) => Some(*value as u32),
        _ => None,
    }
}

/// The entries of the piglin barter loot table in the opened world (its data packs included).
/// Only the server side has loot tables. Entries of other kinds than items are left out.
fn barter_drops(host: &dyn ServerHost) -> Vec<barter::Drop> {
    let Some(table) = Identifier::parse("minecraft:loot_table/gameplay/piglin_bartering.json")
        .ok()
        .and_then(|id| host.resource(PackType::ServerData, &id))
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    else {
        return Vec::new();
    };
    let list = |value: &serde_json::Value, key: &str| -> Vec<serde_json::Value> {
        value[key].as_array().cloned().unwrap_or_default()
    };
    list(&table, "pools")
        .iter()
        .flat_map(|pool| list(pool, "entries"))
        .filter(|entry| entry["type"] == "minecraft:item")
        .filter_map(|entry| barter_drop(&entry))
        .collect()
}

fn barter_drop(entry: &serde_json::Value) -> Option<barter::Drop> {
    let number = |value: &serde_json::Value| value.as_f64().map(|n| n.max(0.0) as u32);
    let mut drop = barter::Drop {
        item: entry["name"].as_str()?.to_owned(),
        weight: number(&entry["weight"]).unwrap_or(1),
        min: 1,
        max: 1,
        ..barter::Drop::default()
    };
    // One modifier, or a list of them under either name the format has had.
    let modifiers = ["modifier", "modifiers", "functions"]
        .iter()
        .flat_map(|key| match &entry[*key] {
            serde_json::Value::Array(all) => all.iter().collect(),
            serde_json::Value::Null => Vec::new(),
            one => vec![one],
        });
    for modifier in modifiers {
        let kind = modifier["type"].as_str().or(modifier["function"].as_str());
        match kind {
            Some("minecraft:set_count") => {
                let count = &modifier["count"];
                if let Some(fixed) = number(count) {
                    (drop.min, drop.max) = (fixed, fixed);
                } else {
                    drop.min = number(&count["min"])?;
                    drop.max = number(&count["max"])?;
                }
            }
            Some("minecraft:set_potion") => {
                drop.potion = modifier["id"].as_str().map(str::to_owned);
            }
            Some("minecraft:enchant_randomly") => {
                drop.enchantment = modifier["options"].as_str().map(str::to_owned);
            }
            _ => {}
        }
    }
    Some(drop)
}

// ---- the game behind the commands ------------------------------------------------------

struct Game<'a> {
    host: &'a dyn ClientHost,
    state: &'a State,
}

impl commands::World for Game<'_> {
    fn eval(&self, input: &str, stack_size: u32) -> Result<f64, CalcError> {
        self.state.eval(self.host, input, stack_size)
    }
    fn position(&self) -> Option<[f64; 3]> {
        player_position(self.host)
    }
    fn experience(&self) -> Option<(u32, f32)> {
        let experience = self.host.local_player()?.experience(self.host)?;
        Some((u32::try_from(experience.level).ok()?, experience.progress))
    }
    fn inventory(&self, packed: bool) -> HashMap<String, u64> {
        inventory(self.host, packed)
    }
    fn recipe_book(&self) -> craft::Book {
        recipe_book(self.host)
    }
    fn stack_size(&self, item: &str) -> u32 {
        stack_size(self.host, item)
    }
    fn is_item(&self, item: &str) -> bool {
        item_key(self.host, item).is_some()
    }
    fn burn_time(&self, item: &str) -> Option<u32> {
        let id = Identifier::parse(item).ok()?;
        let ticks = self.host.item_burn_time(self.host.item_key(&id)?)?;
        u32::try_from(ticks).ok()
    }
    fn barter_table(&self) -> Vec<barter::Barter> {
        self.state.barter.clone()
    }
    fn seed(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos() as u64)
    }
}

// ---- the tracker -----------------------------------------------------------------------

const WHITE: u32 = 0xFFFF_FFFF;
const GREEN: u32 = 0xFF55_FF55;
const RED: u32 = 0xFFFF_7777;
const GOLD: u32 = 0xFFFF_AA00;

fn item_key(host: &dyn ClientHost, id: &str) -> Option<ItemKey> {
    host.item_key(&Identifier::parse(id).ok()?)
}

/// The HUD draws plain strings, so its translations are resolved here.
fn local(host: &dyn ClientHost, key: &str, args: &[String]) -> String {
    let args = args.iter().map(|arg| Text::literal(arg.as_str())).collect();
    host.text_string(&tr(key, args)).unwrap_or_default()
}

fn hud_rows(
    host: &dyn ClientHost,
    progress: &track::Progress,
    layout: hudlayout::Layout,
    stored: &dyn Fn(&str) -> u64,
) -> Vec<HudRow> {
    let row = |id: &str, text: String, color: u32| HudRow {
        icon: item_key(host, id),
        text,
        color,
    };
    let plain_row = |text: String, color: u32| HudRow {
        icon: None,
        text,
        color,
    };
    let mut rows = Vec::new();
    let reached = |state: &track::GoalState| state.made >= state.goal.amount;
    if progress.goals.len() > 1 {
        let done = progress.goals.iter().filter(|s| reached(s)).count();
        let args = [done.to_string(), progress.goals.len().to_string()];
        rows.push(plain_row(local(host, "hud.project", &args), GOLD));
    }
    let open: Vec<_> = progress.goals.iter().filter(|s| !reached(s)).collect();
    for state in open.iter().take(HUD_GOALS) {
        let name = item_name(host, &state.goal.item);
        let title = format!("{name} {}/{}", state.made, state.goal.amount);
        rows.push(row(&state.goal.item, title, GOLD));
    }
    if open.len() > HUD_GOALS {
        let more = (open.len() - HUD_GOALS).to_string();
        rows.push(plain_row(local(host, "hud.goals_more", &[more]), GOLD));
    }
    // Compact: only what is still missing.
    let shown: Vec<_> = progress
        .materials
        .iter()
        .filter(|m| !layout.compact || m.have < m.need)
        .collect();
    for material in shown.iter().take(track::MAX_ROWS) {
        let mut text = format!(
            "{} {}/{}",
            item_name(host, &material.item),
            material.have,
            material.need
        );
        let missing = material.have < material.need;
        let kept = stored(&material.item);
        if missing && kept > 0 {
            text.push(' ');
            text.push_str(&local(host, "hud.stored", &[kept.to_string()]));
        }
        let color = if missing { RED } else { GREEN };
        rows.push(row(&material.item, text, color));
    }
    if shown.len() > track::MAX_ROWS {
        let hidden = (shown.len() - track::MAX_ROWS).to_string();
        rows.push(plain_row(local(host, "hud.more", &[hidden]), WHITE));
    }
    if progress.ready() {
        rows.push(plain_row(local(host, "hud.ready", &[]), GREEN));
    }
    rows
}

impl State {
    /// Looks at the inventory and rebuilds the HUD rows; reaching every goal ends the
    /// tracking. A reached goal stays listed until then, so its items count only once.
    fn follow(&mut self, host: &mut dyn ClientHost) {
        if self.projects.active.is_empty() {
            self.tracker.rows.clear();
            return;
        }
        if self.tracker.looks.is_multiple_of(BOOK_LOOKS) || self.tracker.book.is_none() {
            self.tracker.book = Some(recipe_book(&*host));
        }
        self.tracker.looks = self.tracker.looks.wrapping_add(1);
        let Some(book) = &self.tracker.book else {
            return;
        };
        match track::progress(book, &self.projects.active, &inventory(&*host, true)) {
            Ok(progress) if progress.done() => {
                let line = match progress.goals.as_slice() {
                    [only] => {
                        let name = item_name(&*host, &only.goal.item);
                        let name = styled(Text::literal(name), "yellow");
                        let amount = Text::literal(only.goal.amount.to_string());
                        tr("ui.tracked_done", vec![amount, name])
                    }
                    _ => tr("ui.all_done", Vec::new()),
                };
                say(host, styled(line, "green"));
                let mut projects = self.projects.clone();
                projects.active.clear();
                if let Err(error) = self.replace_projects(&*host, projects) {
                    // Dropped for this session all the same, or this would repeat forever.
                    self.projects.active.clear();
                    self.tracker = Tracker::default();
                    show(host, Err(error));
                }
            }
            Ok(progress) => {
                self.memory.open(&*host);
                self.tracker.rows =
                    hud_rows(&*host, &progress, self.layout, &|id| self.memory.total(id));
            }
            // The recipe may be a content mod's that is not loaded here.
            Err(_) => self.tracker.rows.clear(),
        }
    }

    /// Saves `projects` and only then takes them.
    fn replace_projects(
        &mut self,
        host: &dyn ClientHost,
        projects: track::Projects,
    ) -> Result<(), CalcError> {
        if !self.loaded {
            return Err(CalcError::new("save_failed"));
        }
        write_text(host, GOAL_FILE, &projects.serialize())?;
        self.projects = projects;
        self.tracker = Tracker::default();
        Ok(())
    }

    fn add_goal(&mut self, host: &mut dyn ClientHost, goal: track::Goal) -> Result<(), CalcError> {
        // Plan it once now, so a typo or a missing recipe is said at once.
        let book = recipe_book(&*host);
        craft::plan(&book, &goal.item, goal.amount, goal.depth, &HashMap::new())?;
        let name = styled(Text::literal(item_name(&*host, &goal.item)), "yellow");
        let amount = Text::literal(goal.amount.to_string());
        let mut projects = self.projects.clone();
        projects.add(goal)?;
        self.replace_projects(&*host, projects)?;
        say(host, tr("ui.tracking", vec![amount, name]));
        self.follow(host);
        Ok(())
    }

    /// The tracked goals in the chat, each with a cross that stops it.
    fn list_goals(&self, host: &mut dyn ClientHost) -> Result<(), CalcError> {
        if self.projects.active.is_empty() {
            return Err(CalcError::new("no_goals"));
        }
        say(host, tr("ui.goals_header", Vec::new()));
        for goal in &self.projects.active {
            let cross = hoverable(
                styled(Text::literal("[x]"), "red"),
                TextClick::RunCommand(format!("/calc untrack {}", goal.item)),
                "hover.untrack",
            );
            let name = styled(Text::literal(item_name(&*host, &goal.item)), "yellow");
            let line = styled(Text::literal("  "), "white")
                .append(cross)
                .append(styled(
                    Text::literal(format!(" {} x ", goal.amount)),
                    "white",
                ))
                .append(name);
            say(host, line);
        }
        Ok(())
    }

    fn track(&mut self, host: &mut dyn ClientHost, args: &[&str]) -> Result<(), CalcError> {
        if args.is_empty() {
            return self.list_goals(host);
        }
        let world = Game {
            host: &*host,
            state: self,
        };
        let goal = commands::craft_arguments(&world, "track", args)?;
        self.add_goal(host, goal)
    }

    fn untrack(&mut self, host: &mut dyn ClientHost, args: &[&str]) -> Result<(), CalcError> {
        let mut projects = self.projects.clone();
        let line = match args {
            [] => {
                projects.active.clear();
                tr("ui.untracked", Vec::new())
            }
            [item] => {
                let item = commands::item_id(item);
                if !projects.remove(&item) {
                    return Err(CalcError::with("not_tracked", item));
                }
                let name = styled(Text::literal(item_name(&*host, &item)), "yellow");
                tr("ui.untracked_one", vec![name])
            }
            _ => return Err(usage("untrack")),
        };
        self.replace_projects(&*host, projects)?;
        say(host, line);
        self.follow(host);
        Ok(())
    }

    fn project(&mut self, host: &mut dyn ClientHost, args: &[&str]) -> Result<(), CalcError> {
        let mut projects = self.projects.clone();
        let (name, key) = match args {
            [] | ["list"] => {
                self.list_projects(host);
                return Ok(());
            }
            ["plan"] => return self.plan_goals(host),
            ["save", name] => {
                projects.save(name)?;
                (*name, "ui.project_saved")
            }
            ["load", name] => {
                projects.load(name)?;
                (*name, "ui.project_loaded")
            }
            ["delete", name] => {
                projects.delete(name)?;
                (*name, "ui.project_deleted")
            }
            _ => return Err(usage("project")),
        };
        self.replace_projects(&*host, projects)?;
        say(host, tr(key, vec![styled(Text::literal(name), "aqua")]));
        self.follow(host);
        Ok(())
    }

    fn list_projects(&self, host: &mut dyn ClientHost) {
        if self.projects.saved.is_empty() {
            return say(host, tr("ui.projects_empty", Vec::new()));
        }
        say(host, tr("ui.projects_header", Vec::new()));
        for (name, goals) in &self.projects.saved {
            let link = hoverable(
                styled(Text::literal(format!("  {name}")), "aqua"),
                TextClick::SuggestCommand(format!("/calc project load {name}")),
                "hover.use",
            );
            let names: Vec<String> = goals
                .iter()
                .map(|goal| format!("{} x {}", goal.amount, item_name(&*host, &goal.item)))
                .collect();
            let about = styled(Text::literal(format!(": {}", names.join(", "))), "white");
            say(
                host,
                styled(Text::literal(""), "white")
                    .append(link)
                    .append(about),
            );
        }
    }

    /// The whole plan of the tracked goals in the chat.
    fn plan_goals(&self, host: &mut dyn ClientHost) -> Result<(), CalcError> {
        if self.projects.active.is_empty() {
            return Err(CalcError::new("no_goals"));
        }
        let have = inventory(&*host, true);
        let (_, open, left) = track::remaining(&self.projects.active, &have);
        if open.is_empty() {
            say(host, tr("ui.all_done", Vec::new()));
            return Ok(());
        }
        let plan = craft::plan_many(&recipe_book(&*host), &open, &left)?;
        let reply = craft::many_lines(&plan, open.len(), &|id| stack_size(&*host, id));
        show(host, Ok(reply));
        Ok(())
    }

    fn hud(&mut self, host: &mut dyn ClientHost, args: &[&str]) -> Result<(), CalcError> {
        let mut layout = self.layout;
        if args.is_empty() || !args.iter().all(|word| layout.apply(word)) {
            return Err(usage("hud"));
        }
        if !self.loaded {
            return Err(CalcError::new("save_failed"));
        }
        write_text(&*host, HUD_FILE, &layout.serialize())?;
        self.layout = layout;
        let now = Text::literal(layout.serialize().trim().to_owned());
        say(host, tr("ui.hud_set", vec![now]));
        self.follow(host);
        Ok(())
    }

    fn find(&mut self, host: &mut dyn ClientHost, args: &[&str]) -> Result<(), CalcError> {
        let [item] = args else {
            return Err(usage("find"));
        };
        if !self.memory.open(&*host) {
            return Err(CalcError::new("no_stash"));
        }
        let world = Game {
            host: &*host,
            state: self,
        };
        let item = commands::known_item(&world, item)?;
        let lines = self.memory.find(&*host, &item);
        show(host, Ok(lines));
        Ok(())
    }

    fn stash(&mut self, host: &mut dyn ClientHost, args: &[&str]) -> Result<(), CalcError> {
        if !self.memory.open(&*host) {
            return Err(CalcError::new("no_stash"));
        }
        match args {
            [] => {
                let count = Text::literal(self.memory.count().to_string());
                say(host, tr("msg.stash_summary", vec![count]));
            }
            ["clear"] => {
                self.memory.clear(&*host)?;
                say(host, tr("ui.stash_cleared", Vec::new()));
            }
            _ => return Err(usage("stash")),
        }
        Ok(())
    }

    /// What the keys pressed over items asked for.
    fn act_on_hovered(&mut self, host: &mut dyn ClientHost) {
        for (action, item) in std::mem::take(&mut self.hovered) {
            let outcome = match action {
                Hover::Plan => {
                    let world = Game {
                        host: &*host,
                        state: self,
                    };
                    let args = [item.as_str()];
                    let reply = commands::run(&world, "craft", &item, &args);
                    show(host, reply);
                    Ok(())
                }
                // One more than the player has; pressing again asks for another.
                Hover::Track => {
                    let tracked = self.projects.active.iter().find(|g| g.item == item);
                    let carried = inventory(&*host, true).get(&item).copied();
                    let goal = track::Goal {
                        amount: commands::hovered_amount(
                            tracked.map(|goal| goal.amount),
                            carried.unwrap_or(0),
                        ),
                        depth: tracked.map_or(1, |goal| goal.depth),
                        item: item.clone(),
                    };
                    self.add_goal(host, goal)
                }
            };
            if let Err(error) = outcome {
                show(host, Err(error));
            }
        }
    }

    /// Sends the last calculation to the chat, only when asked to.
    fn share(&self, host: &mut dyn ClientHost) -> Result<(), CalcError> {
        let (input, value) = self
            .history
            .last()
            .ok_or(CalcError::new("nothing_to_share"))?;
        let message = format!("{input} = {}", num(*value));
        // A message must not start like a command.
        if message.starts_with('/') || message.chars().count() > 256 {
            return Err(CalcError::new("share_failed"));
        }
        host.send_chat(&message)
            .map_err(|_| CalcError::new("share_failed"))
    }
}

impl Mod {
    /// Runs the text after `/calc` and shows its answer.
    fn run(&self, host: &mut dyn ClientHost, line: &str) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.load(&*host);
        let line = line.trim();
        let parts = words(line);
        let Some(&first) = parts.first() else {
            return help(host, "");
        };
        let rest = after(line, &parts, 1);
        let outcome = match first {
            "help" => return help(host, rest),
            "variables" => return variables(host, &state),
            "history" => return history(host, &mut state, rest),
            "share" => state.share(host),
            "track" => state.track(host, &parts[1..]),
            "untrack" => state.untrack(host, &parts[1..]),
            "project" => state.project(host, &parts[1..]),
            "hud" => state.hud(host, &parts[1..]),
            "find" => state.find(host, &parts[1..]),
            "stash" => state.stash(host, &parts[1..]),
            "set" | "unset" | "custom" => manage(host, &mut state, line, &parts)
                .map(|lines| lines.into_iter().for_each(|text| say(host, text))),
            _ if SUBCOMMANDS.contains(&first) => {
                let world = Game {
                    host: &*host,
                    state: &state,
                };
                let reply = commands::run(&world, first, rest, &parts[1..]);
                return match reply {
                    Err(error) => refuse(host, error, line),
                    reply => show(host, reply),
                };
            }
            _ => return calculate(host, &mut state, line),
        };
        if let Err(error) = outcome {
            refuse(host, error, line);
        }
    }
}

type Output = Result<Vec<Text>, CalcError>;

fn calculate(host: &mut dyn ClientHost, state: &mut State, input: &str) {
    match state.eval(&*host, input, 64) {
        Ok(value) => {
            state.remember(&*host, input, value);
            let mut args = vec![
                styled(Text::literal(input), "aqua"),
                value_text(&plain(value)),
            ];
            // The grouped form is easier to read; the copied one has no separators.
            args[1].content = TextContent::Literal(num(value));
            let mut line = tr("msg.result", args);
            if value.fract() == 0.0 && (65.0..=1e12).contains(&value) {
                let stacks = types::describe(value as u64, 64);
                line = line.append(styled(Text::literal(format!("  ({stacks})")), "gray"));
            }
            say(host, line);
        }
        Err(error) => show(host, Err(error)),
    }
}

/// `set`, `unset` and `custom`: what changes or runs the saved names.
fn manage(host: &mut dyn ClientHost, state: &mut State, line: &str, parts: &[&str]) -> Output {
    let saved = |key: &str, name: &str| vec![tr(key, vec![styled(Text::literal(name), "aqua")])];
    match parts {
        ["set", name, _, ..] => {
            let value = state.eval(&*host, after(line, parts, 2), 64)?;
            let mut store = state.store.clone();
            store.set_var(name, value)?;
            state.replace_store(&*host, store)?;
            Ok(vec![tr(
                "ui.var_set",
                vec![
                    styled(Text::literal(*name), "aqua"),
                    value_text(&plain(value)),
                ],
            )])
        }
        ["unset", name] | ["custom", "remove", name] => {
            let mut store = state.store.clone();
            if !store.remove(name) {
                return Err(CalcError::with("unknown_name", *name));
            }
            state.replace_store(&*host, store)?;
            Ok(saved("ui.removed", name))
        }
        ["custom", "add", name, _, ..] => {
            let mut store = state.store.clone();
            store.add_function(name, after(line, parts, 3))?;
            check_body(&store, name)?;
            state.replace_store(&*host, store)?;
            Ok(saved("ui.function_added", name))
        }
        ["custom", "run", name, values @ ..] => {
            let call = format!("{name}({})", values.join(", "));
            calculate(host, state, &call);
            Ok(Vec::new())
        }
        ["custom", "list"] => Ok(list_functions(state)),
        [first, ..] => Err(usage(first)),
        [] => Err(usage("")),
    }
}

fn signature(name: &str, params: &[String]) -> String {
    format!("{name}({})", params.join(", "))
}

fn list_functions(state: &State) -> Vec<Text> {
    if state.store.functions.is_empty() {
        return vec![tr("ui.no_functions", Vec::new())];
    }
    state
        .store
        .functions
        .iter()
        .map(|(name, function)| {
            let call = signature(name, &function.params);
            let link = hoverable(
                styled(Text::literal(call.as_str()), "aqua"),
                TextClick::SuggestCommand(format!("/calc {name}(")),
                "hover.use",
            );
            link.append(Text::literal(format!(" = {}", function.body)))
        })
        .collect()
}

fn variables(host: &mut dyn ClientHost, state: &State) {
    for key in [
        "ui.variables_header",
        "ui.variables_units",
        "ui.variables_other",
    ] {
        say(host, tr(key, Vec::new()));
    }
    for (name, value) in &state.store.vars {
        let text = Text::literal(format!("  {name} = ")).append(value_text(&plain(*value)));
        say(host, text);
    }
}

fn history(host: &mut dyn ClientHost, state: &mut State, rest: &str) {
    if rest == "clear" {
        state.history.clear();
        let reply = write_text(&*host, HISTORY_FILE, "");
        return match reply {
            Ok(()) => say(host, tr("ui.history_cleared", Vec::new())),
            Err(error) => show(host, Err(error)),
        };
    }
    if state.history.is_empty() {
        return say(host, tr("ui.history_empty", Vec::new()));
    }
    let from = state.history.len().saturating_sub(HISTORY_SHOWN);
    for (input, value) in &state.history[from..] {
        let link = hoverable(
            styled(Text::literal(input.as_str()), "aqua"),
            TextClick::SuggestCommand(format!("/calc {input}")),
            "hover.use",
        );
        let mut result = value_text(&plain(*value));
        result.content = TextContent::Literal(num(*value));
        say(
            host,
            link.append(styled(Text::literal(" = "), "white"))
                .append(result),
        );
    }
}

fn help(host: &mut dyn ClientHost, topic: &str) {
    if HELP_TOPICS.contains(&topic) {
        say(host, tr(&format!("help.{topic}"), Vec::new()));
        return;
    }
    // Only offer `=2*sb` while it is kept from the server: with the setting off it is chat.
    let equals = host.setting_bool("equals_shortcut").unwrap_or(false);
    let intro = if equals {
        "help.intro_equals"
    } else {
        "help.intro"
    };
    say(host, styled(tr(intro, Vec::new()), "gold"));
    for topic in HELP_TOPICS {
        let link = hoverable(
            styled(Text::literal(format!("  /calc help {topic}")), "aqua"),
            TextClick::RunCommand(format!("/calc help {topic}")),
            "hover.open",
        );
        // Parts appended to the link would take its colour: both hang off a plain line.
        let about = styled(tr(&format!("help.{topic}.short"), Vec::new()), "white");
        let line = styled(Text::literal(""), "white")
            .append(link)
            .append(styled(Text::literal(" - "), "white"))
            .append(about);
        say(host, line);
    }
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        for (key, default) in [
            ("equals_shortcut", false),
            ("save_history", true),
            ("show_tracker", true),
            ("remember_containers", true),
            ("stations", true),
        ] {
            let label = format!("{ID}.setting.{key}");
            let _ = r.register_setting(
                SettingSpec::toggle(key, label.clone(), default)
                    .tooltip(format!("{label}.tooltip")),
            );
        }
        let mappings = [
            ("open", mod_api::KeyConflictContext::InGame),
            ("hover_plan", mod_api::KeyConflictContext::Gui),
            ("hover_track", mod_api::KeyConflictContext::Gui),
        ];
        // All unbound until the player chooses keys.
        for (id, context) in mappings {
            r.register_key_mapping(
                KeyRegistration::new(id, "key.keyboard.unknown")
                    .label(&format!("{ID}.key.{id}"))
                    .context(context),
            );
        }
    }

    fn register_client_commands(
        &self,
        _: &mut dyn ClientHost,
        event: &mut RegisterClientCommandsEvent<'_>,
    ) {
        let mut add = |usage: String| event.commands.push(Command::new(&usage));
        add("calc".to_owned());
        add("calc <expression:text>".to_owned());
        for name in SUBCOMMANDS {
            add(format!("calc {name}"));
            if !matches!(
                *name,
                "craft"
                    | "craftinv"
                    | "track"
                    | "untrack"
                    | "count"
                    | "find"
                    | "project"
                    | "signaltoitems"
                    | "barter"
                    | "custom"
            ) {
                add(format!("calc {name} <arguments:text>"));
            }
        }
        add("calc count <item:item>".to_owned());
        add("calc find <item:item>".to_owned());
        add("calc untrack <item:item>".to_owned());
        for sub in ["save", "load", "delete"] {
            add(format!("calc project {sub} <name:word>"));
        }
        for sub in ["list", "plan"] {
            add(format!("calc project {sub}"));
        }
        for name in ["craft", "craftinv", "track"] {
            add(format!("calc {name} <item:item>"));
            add(format!("calc {name} <item:item> <arguments:text>"));
        }
        for (container, _) in redstone::CONTAINERS {
            add(format!("calc signaltoitems {container} <signal:text>"));
        }
        for mode in ["togold", "toitem"] {
            add(format!("calc barter {mode} <arguments:text>"));
        }
        add("calc barter list".to_owned());
        for sub in ["add", "run", "remove"] {
            add(format!("calc custom {sub} <arguments:text>"));
        }
        add("calc custom list".to_owned());
        for topic in HELP_TOPICS {
            add(format!("calc help {topic}"));
        }
        add("calc history clear".to_owned());
    }

    fn command(&self, host: &mut dyn ClientHost, event: &mut CommandEvent<'_>) -> Flow {
        let line = match event.command.split_once(char::is_whitespace) {
            Some(("calc", rest)) => rest,
            None if event.command == "calc" => "",
            _ => return Flow::Continue,
        };
        self.run(host, line);
        Flow::Cancel
    }

    /// `=2+2` answers only to you: the message never leaves the client.
    fn client_chat(&self, host: &mut dyn ClientHost, event: &mut ClientChatEvent<'_>) -> Flow {
        if !host.setting_bool("equals_shortcut").unwrap_or(false) {
            return Flow::Continue;
        }
        if !event.message.starts_with('=') {
            return Flow::Continue;
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.load(&*host);
        let ok = |input: &str| state.eval(&*host, input, 64).is_ok();
        let Some(input) = commands::chat_calculation(event.message, &ok).map(str::to_owned) else {
            return Flow::Continue;
        };
        calculate(host, &mut state, &input);
        Flow::Cancel
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        if host.consume_click(ID, "open") {
            let _ = host.open_chat("/calc ");
        }
        if host.local_player().is_none() {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.load(&*host);
        if std::mem::take(&mut state.barter_unsaved) {
            // Only needed on servers later; without the file this session still has it.
            let _ = write_text(&*host, BARTER_FILE, &barter::serialize(&state.barter));
        }
        state.act_on_hovered(host);
        state.memory.tick(&*host);
        state.tracker.ticks = state.tracker.ticks.wrapping_add(1);
        if !state.projects.active.is_empty() && state.tracker.ticks.is_multiple_of(TRACK_EVERY) {
            state.follow(host);
        }
    }

    /// The player's own world opened: its loot tables are readable here, and only here.
    fn server_started(&self, host: &mut dyn ServerHost, _: &mut ServerStartedEvent) {
        let table = barter::table(barter_drops(&*host));
        if table.is_empty() {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.barter_unsaved = state.barter != table;
        state.barter = table;
    }

    /// Notes which container the player is opening: the menu that follows has no position.
    fn interaction_key_mapping_triggered(
        &self,
        host: &mut dyn ClientHost,
        event: &mut InteractionKeyMappingTriggeredEvent,
    ) -> Flow {
        if matches!(event.key, InteractionKey::Use) {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.memory.using_block(&*host);
        }
        Flow::Continue
    }

    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        let taken = commands::may_take_key(
            event.screen.id,
            event.screen.menu,
            event.key,
            event.modifiers,
        );
        if event.repeat || !taken {
            return Flow::Continue;
        }
        for (name, action) in [("hover_plan", Hover::Plan), ("hover_track", Hover::Track)] {
            let bound = host.mod_key(ID, name).is_some_and(|(key, modifiers)| {
                key == event.key && modifiers.bits == event.modifiers & 0xF
            });
            if bound && let Some(item) = host.screen_hovered_item() {
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.hovered.push((action, item.id(host)));
                return Flow::Cancel;
            }
        }
        Flow::Continue
    }

    fn client_player_logging_out(
        &self,
        host: &mut dyn ClientHost,
        _: &mut ClientPlayerLoggingOutEvent,
    ) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.memory.leave(&*host);
        state.tracker = Tracker::default();
        state.hovered.clear();
    }

    fn register_gui_layers(&self, _: &RegistrationContext, event: &mut RegisterGuiLayersEvent<'_>) {
        event.layers.push(GuiLayer {
            id: HUD_LAYER.to_owned(),
            placement: GuiLayerPlacement::AboveAll,
        });
    }

    fn gui_layer_draw(&self, host: &dyn ClientHost, event: &mut GuiLayerDrawEvent<'_>) {
        if event.layer != HUD_LAYER || !host.setting_bool("show_tracker").unwrap_or(true) {
            return;
        }
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let rows = &state.tracker.rows;
        if rows.is_empty() {
            return;
        }
        let chatting = || host.current_screen().is_some_and(|s| s.id == "chat");
        if state.layout.under_chat() && chatting() {
            return;
        }
        const ROW: f32 = 12.0;
        let widest = rows
            .iter()
            .map(|row| event.draw.text_width(&row.text))
            .fold(0.0f32, f32::max);
        let size = [widest + 20.0, rows.len() as f32 * ROW + 4.0];
        let [left, top] = state.layout.origin(event.draw.size(), size);
        event.draw.fill([left, top, size[0], size[1]], 0x7800_0000);
        for (index, row) in rows.iter().enumerate() {
            let y = top + 2.0 + index as f32 * ROW;
            if let Some(icon) = row.icon {
                event.draw.item(icon, [left + 3.0, y + 1.0], 10.0);
            }
            event
                .draw
                .text(&row.text, [left + 16.0, y + 2.0], row.color, true);
        }
    }
}
