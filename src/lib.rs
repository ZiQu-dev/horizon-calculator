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
mod redstone;
mod tools;
mod track;
mod types;
mod units;

use commands::{SUBCOMMANDS, after, check_body, plain, usage, words};
use mod_api::text::{TextClick, TextContent};
use mod_api::{
    ClientChatEvent, ClientHost, ClientTickPostEvent, Command, CommandEvent, ConfigFileError,
    ConfigPath, Flow, GuiLayer, GuiLayerDrawEvent, GuiLayerPlacement, Hooks, Identifier, ItemKey,
    ItemStack, KeyRegistration, RegisterClientCommandsEvent, RegisterGuiLayersEvent, Registrar,
    RegistrationContext, SettingSpec, Tag, Text, TextHover,
};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use types::{Arg, CalcError, Line, Reply, Vars, num};

const ID: &str = "calculator";
const STORE_FILE: &str = "store.txt";
const HISTORY_FILE: &str = "history.txt";
const GOAL_FILE: &str = "track.txt";
const HUD_LAYER: &str = "calculator:tracker";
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
    tracker: Tracker,
}

/// The tracked goal and what the HUD draws for it, refreshed on client ticks.
#[derive(Default)]
struct Tracker {
    goal: Option<track::Goal>,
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
            && let Some(goal) = read_text(host, GOAL_FILE)
        {
            self.store = custom::Store::parse(&store);
            // Off means the next session starts without the earlier ones' history.
            if keeps_history(host) {
                self.history = commands::parse_history(&history);
            }
            self.tracker.goal = track::Goal::parse(&goal);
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

// ---- crafting --------------------------------------------------------------------------

/// The crafting table recipes the client knows, with fixed results.
fn recipe_book(host: &dyn ClientHost) -> craft::Book {
    let recipes = host.recipes_of_type("minecraft:crafting");
    let recipes = recipes
        .iter()
        .filter(|recipe| recipe.rule.is_none())
        .filter_map(|recipe| {
            let result = recipe.results.first()?;
            let ingredients: Vec<Vec<String>> = recipe
                .ingredients
                .iter()
                .map(|ingredient| {
                    if ingredient.order.is_empty() {
                        let mut items: Vec<String> = ingredient.items.iter().cloned().collect();
                        items.sort();
                        items
                    } else {
                        ingredient.order.clone()
                    }
                })
                .filter(|items| !items.is_empty())
                .collect();
            (!ingredients.is_empty()).then(|| craft::PlanRecipe {
                output: result.item().id(host),
                count: u64::from(result.count()),
                ingredients,
            })
        })
        .collect();
    craft::Book::new(recipes)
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
    for stack in &stacks {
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

fn hud_rows(host: &dyn ClientHost, goal: &track::Goal, progress: &track::Progress) -> Vec<HudRow> {
    let row = |id: &str, text: String, color: u32| HudRow {
        icon: item_key(host, id),
        text,
        color,
    };
    let title = format!(
        "{} {}/{}",
        item_name(host, &goal.item),
        progress.made,
        goal.amount
    );
    let mut rows = vec![row(&goal.item, title, GOLD)];
    for material in progress.materials.iter().take(track::MAX_ROWS) {
        let text = format!(
            "{} {}/{}",
            item_name(host, &material.item),
            material.have,
            material.need
        );
        let color = if material.have >= material.need {
            GREEN
        } else {
            RED
        };
        rows.push(row(&material.item, text, color));
    }
    let hidden = progress.materials.len().saturating_sub(track::MAX_ROWS);
    if hidden > 0 {
        let text = local(host, "hud.more", &[hidden.to_string()]);
        rows.push(HudRow {
            icon: None,
            text,
            color: WHITE,
        });
    }
    if progress.ready(goal) {
        let text = local(host, "hud.ready", &[]);
        rows.push(HudRow {
            icon: None,
            text,
            color: GREEN,
        });
    }
    rows
}

impl State {
    /// Looks at the inventory and rebuilds the HUD rows; a reached goal ends the tracking.
    fn follow(&mut self, host: &mut dyn ClientHost) {
        let Some(goal) = self.tracker.goal.clone() else {
            self.tracker.rows.clear();
            return;
        };
        if self.tracker.looks.is_multiple_of(BOOK_LOOKS) || self.tracker.book.is_none() {
            self.tracker.book = Some(recipe_book(&*host));
        }
        self.tracker.looks = self.tracker.looks.wrapping_add(1);
        let Some(book) = &self.tracker.book else {
            return;
        };
        match track::progress(book, &goal, &inventory(&*host, true)) {
            Ok(progress) if progress.done(&goal) => {
                let name = styled(Text::literal(item_name(&*host, &goal.item)), "yellow");
                let amount = Text::literal(goal.amount.to_string());
                say(
                    host,
                    styled(tr("ui.tracked_done", vec![amount, name]), "green"),
                );
                let _ = self.set_goal(&*host, None);
            }
            Ok(progress) => self.tracker.rows = hud_rows(&*host, &goal, &progress),
            // The recipe may be a content mod's that is not loaded here.
            Err(_) => self.tracker.rows.clear(),
        }
    }

    fn set_goal(
        &mut self,
        host: &dyn ClientHost,
        goal: Option<track::Goal>,
    ) -> Result<(), CalcError> {
        if !self.loaded {
            return Err(CalcError::new("save_failed"));
        }
        let text = goal
            .as_ref()
            .map(track::Goal::serialize)
            .unwrap_or_default();
        write_text(host, GOAL_FILE, &text)?;
        self.tracker = Tracker {
            goal,
            ..Tracker::default()
        };
        Ok(())
    }

    fn track(&mut self, host: &mut dyn ClientHost, args: &[&str]) -> Result<(), CalcError> {
        let world = Game {
            host: &*host,
            state: self,
        };
        let goal = commands::craft_arguments(&world, "track", args)?;
        // Plan it once now, so a typo or a missing recipe is said at once.
        let book = recipe_book(&*host);
        craft::plan(&book, &goal.item, goal.amount, goal.depth, &HashMap::new())?;
        let name = styled(Text::literal(item_name(&*host, &goal.item)), "yellow");
        let amount = Text::literal(goal.amount.to_string());
        self.set_goal(&*host, Some(goal))?;
        say(host, tr("ui.tracking", vec![amount, name]));
        self.follow(host);
        Ok(())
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
            "untrack" => state
                .set_goal(&*host, None)
                .map(|()| say(host, tr("ui.untracked", Vec::new()))),
            "set" | "unset" | "custom" => manage(host, &mut state, line, &parts)
                .map(|lines| lines.into_iter().for_each(|text| say(host, text))),
            _ if SUBCOMMANDS.contains(&first) => {
                let world = Game {
                    host: &*host,
                    state: &state,
                };
                let reply = commands::run(&world, first, rest, &parts[1..]);
                return show(host, reply);
            }
            _ => return calculate(host, &mut state, line),
        };
        if let Err(error) = outcome {
            show(host, Err(error));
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
    say(host, styled(tr("help.intro", Vec::new()), "gold"));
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
            ("equals_shortcut", true),
            ("save_history", true),
            ("show_tracker", true),
        ] {
            let label = format!("{ID}.setting.{key}");
            let _ = r.register_setting(
                SettingSpec::toggle(key, label.clone(), default)
                    .tooltip(format!("{label}.tooltip")),
            );
        }
        r.register_key_mapping(
            KeyRegistration::new("open", "key.keyboard.unknown")
                .label("calculator.key.open")
                .context(mod_api::KeyConflictContext::InGame),
        );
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
                "craft" | "craftinv" | "track" | "count" | "signaltoitems" | "barter" | "custom"
            ) {
                add(format!("calc {name} <arguments:text>"));
            }
        }
        add("calc count <item:item>".to_owned());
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
        if !host.setting_bool("equals_shortcut").unwrap_or(true) {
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
        state.tracker.ticks = state.tracker.ticks.wrapping_add(1);
        if state.tracker.goal.is_some() && state.tracker.ticks.is_multiple_of(TRACK_EVERY) {
            state.follow(host);
        }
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
        const LEFT: f32 = 4.0;
        const TOP: f32 = 4.0;
        const ROW: f32 = 12.0;
        let widest = rows
            .iter()
            .map(|row| event.draw.text_width(&row.text))
            .fold(0.0f32, f32::max);
        let size = [widest + 20.0, rows.len() as f32 * ROW + 4.0];
        event.draw.fill([LEFT, TOP, size[0], size[1]], 0x7800_0000);
        for (index, row) in rows.iter().enumerate() {
            let y = TOP + 2.0 + index as f32 * ROW;
            if let Some(icon) = row.icon {
                event.draw.item(icon, [LEFT + 3.0, y + 1.0], 10.0);
            }
            event
                .draw
                .text(&row.text, [LEFT + 16.0, y + 2.0], row.color, true);
        }
    }
}
