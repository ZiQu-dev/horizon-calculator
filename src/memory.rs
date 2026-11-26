//! The game side of the remembered containers: which block is being opened, what its menu
//! shows while it is open, and the file of the world the player is in. The data and its rules
//! are `stash.rs`.

use crate::stash::{self, Spot, Stash};
use crate::types::{CalcError, Line};
use crate::{add_contents, commands, player_position, read_text, write_text};
use mod_api::{ClientHost, CrosshairTarget, MenuRef, Tag};
use std::collections::BTreeMap;

/// How long after a use click the container's menu may take to open, in ticks.
const OPEN_WITHIN: u32 = 40;
/// A menu seen for fewer ticks may not have its contents from the server yet.
const SETTLED: u32 = 4;
/// The player inventory's 36 slots follow a container's own in its menu.
const INVENTORY_SLOTS: usize = 36;

#[derive(Default)]
pub struct Memory {
    /// The loaded world's file, `None` before a world is known.
    file: Option<String>,
    stash: Stash,
    opening: Option<Opening>,
    viewing: Option<Viewing>,
}

#[derive(Clone)]
struct Container {
    spot: Spot,
    other_half: Option<[i32; 3]>,
    block: String,
}

struct Opening {
    container: Container,
    ticks: u32,
}

struct Viewing {
    container: Container,
    menu: MenuRef,
    items: BTreeMap<String, u64>,
    ticks: u32,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn enabled(host: &dyn ClientHost) -> bool {
    host.setting_bool("remember_containers").unwrap_or(true)
}

/// The container block at `pos` of the level the player is in.
fn container_at(host: &dyn ClientHost, pos: [i32; 3]) -> Option<Container> {
    let dimension = host.dimension();
    let level = host.level(dimension)?;
    let block = level.block(host, pos)?.id(host);
    if !stash::is_storage(&block) {
        return None;
    }
    let property = |name: &str| level.block_property(host, pos, name);
    let other_half = match (property("facing"), property("type")) {
        (Some(facing), Some(chest_type)) => stash::partner(pos, &facing, &chest_type),
        _ => None,
    };
    let spot = stash::spot(dimension, &block, pos, other_half);
    Some(Container {
        other_half: stash::spare_half(&spot, pos, other_half),
        spot,
        block,
    })
}

/// How many slots the menu of this container has before the player's own, so another screen
/// that opens meanwhile (a server's menu, the inventory) is not taken for it.
fn slots_of(container: &Container) -> usize {
    match container.block.as_str() {
        "minecraft:hopper" => 5,
        "minecraft:dispenser" | "minecraft:dropper" => 9,
        "minecraft:chest" | "minecraft:trapped_chest" if container.other_half.is_some() => 54,
        block if block.ends_with("_chest") && container.other_half.is_some() => 54,
        _ => 27,
    }
}

/// What the container's slots hold, shulker boxes' and bundles' contents included. `None` once
/// the menu is closed or replaced.
fn contents(host: &dyn ClientHost, menu: MenuRef, slots: usize) -> Option<BTreeMap<String, u64>> {
    let mut have = std::collections::HashMap::new();
    for slot in 0..slots {
        let Some(stack) = menu.slot(host, slot)? else {
            continue;
        };
        let count = u64::from(stack.count());
        *have.entry(stack.item().id(host)).or_default() += count;
        if let Some(components) = stack.components() {
            let patch = Tag::Compound(components.as_nbt().clone());
            add_contents(&patch, count, 3, &mut have);
        }
    }
    Some(have.into_iter().collect())
}

impl Memory {
    /// Loads the current world's containers. False when this world can't be told from others
    /// or its file can't be read; then nothing is remembered or overwritten.
    pub fn open(&mut self, host: &dyn ClientHost) -> bool {
        // One file per world and account: an ender chest is private.
        let account = host.local_player().map(|player| player.uuid());
        let world = host.client_session().client_server().and_then(|server| {
            stash::world_file(
                server.integrated_local,
                server.save_folder.as_deref(),
                server.address.as_deref(),
            )
        });
        let file = world
            .zip(account)
            .map(|(world, account)| stash::account_file(&world, account));
        if file != self.file {
            *self = Memory::default();
            if let Some(name) = &file
                && let Some(text) = read_text(host, name)
            {
                self.stash = Stash::parse(&text);
                self.file = file;
            }
        }
        self.file.is_some()
    }

    fn save(&self, host: &dyn ClientHost) -> Result<(), CalcError> {
        let Some(file) = &self.file else {
            return Err(CalcError::new("no_stash"));
        };
        write_text(host, file, &self.stash.serialize())
    }

    /// A use click: if it is on a container, its menu is expected next.
    pub fn using_block(&mut self, host: &dyn ClientHost) {
        if !enabled(host) || self.viewing.is_some() {
            return;
        }
        // Whatever this click is on, the menu that follows is not an earlier click's.
        self.opening = None;
        let Some(CrosshairTarget::Block { pos, .. }) = host.crosshair_target() else {
            return;
        };
        if !self.open(host) {
            return;
        }
        // The click fires once for each hand; a block that is no container forgets the last.
        self.opening = container_at(host, [pos.x, pos.y, pos.z]).map(|container| Opening {
            container,
            ticks: 0,
        });
    }

    /// Follows the container being opened or looked into.
    pub fn tick(&mut self, host: &dyn ClientHost) {
        let menu = || host.local_player()?.container_menu(host);
        if let Some(viewing) = &mut self.viewing {
            match contents(host, viewing.menu, slots_of(&viewing.container)) {
                Some(items) => {
                    viewing.items = items;
                    viewing.ticks = viewing.ticks.saturating_add(1);
                }
                None => self.close(host),
            }
        } else if let Some(opening) = &mut self.opening {
            opening.ticks += 1;
            let slots = slots_of(&opening.container);
            if let Some(menu) = menu()
                && menu.slot_count(host) == Some(slots + INVENTORY_SLOTS)
            {
                self.viewing = Some(Viewing {
                    container: opening.container.clone(),
                    menu,
                    items: BTreeMap::new(),
                    ticks: 0,
                });
                self.opening = None;
            } else if opening.ticks > OPEN_WITHIN {
                self.opening = None;
            }
        }
    }

    /// Keeps what the container held when it was last seen open.
    fn close(&mut self, host: &dyn ClientHost) {
        let Some(viewing) = self.viewing.take() else {
            return;
        };
        if viewing.ticks < SETTLED || !enabled(host) {
            return;
        }
        let Container {
            spot,
            other_half,
            block,
        } = viewing.container;
        // Saved even when only the time moved on.
        self.stash
            .remember(spot, other_half, &block, viewing.items, now());
        let _ = self.save(host);
    }

    /// Leaving the world: keeps an open container and drops the world.
    pub fn leave(&mut self, host: &dyn ClientHost) {
        self.close(host);
        *self = Memory::default();
    }

    pub fn total(&self, item: &str) -> u64 {
        if self.file.is_none() {
            return 0;
        }
        self.stash.total(item)
    }

    pub fn count(&self) -> usize {
        self.stash.containers.len()
    }

    pub fn clear(&mut self, host: &dyn ClientHost) -> Result<(), CalcError> {
        let before = std::mem::take(&mut self.stash);
        let saved = self.save(host);
        if saved.is_err() {
            self.stash = before;
        }
        saved
    }

    /// Where `item` was seen. Containers in loaded chunks whose block is gone are forgotten.
    pub fn find(&mut self, host: &dyn ClientHost, item: &str) -> Vec<Line> {
        let dimension = host.dimension();
        let from = player_position(host).unwrap_or_default();
        let level = host.level(dimension);
        let gone: Vec<Spot> = self
            .stash
            .find(item, dimension, from)
            .into_iter()
            .map(|hit| hit.spot)
            .filter(|spot| spot.dimension == dimension)
            .filter(|spot| {
                level.is_some_and(|level| {
                    level.is_loaded(host, spot.pos) && container_at(host, spot.pos).is_none()
                })
            })
            .collect();
        if !gone.is_empty() {
            for spot in &gone {
                self.stash.forget(spot);
            }
            let _ = self.save(host);
        }
        commands::find_lines(&self.stash, item, dimension, from, now())
    }
}
