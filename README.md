# Calc Is Short For Calculator (Horizon)

<img src="icon.png" alt="" width="96">

A calculator in the chat with Minecraft shortcuts, as a native Horizon mod. It brings the feature set of
[CalcMod](https://modrinth.com/plugin/calcmod) by js802025 (MIT) to [Horizon](https://github.com/horizon-rust/horizon),
written from scratch in Rust. Client side only: it works on any server, and nothing you calculate is sent to it.

## Commands

| Command | What |
|---|---|
| `/calc <expression>`, or `=<expression>` in chat once you turn that on | `+ - * / : # ^ ^^ ! % √ ∛ ∜`, `2stack`, `5k`, `sqrt log min max gcd …` |
| `/calc itemtostack`, `stacktoitem`, `itemtosb`, `sbtoitem` `<n> [x16\|x1]` | stacks and shulker boxes |
| `/calc craft <item> [amount]`, `craft <item> <depth> <amount>` | crafting plan, counting what you carry; depth 1 (default) lists direct ingredients |
| `/calc craftinv <item> [depth]` | how many you can make from your inventory, through whole chains (depth 16 by default) |
| `/calc nether`, `overworld` `[x z \| x y z]` | portal coordinates |
| `/calc dist [3d] <point> [point]` | distance, heading, distance through the Nether; without `3d` the height is ignored |
| `/calc rates <items> <seconds>` | farm rates |
| `/calc storage [speed] <items/h>`, `allaystorage <items/h>` | item sorters |
| `/calc barter togold <n> <item>`, `toitem <gold> <item>`, `list` | piglin bartering, from the loot table of your own game |
| `/calc signaltoitems <container> <0-15>` | items for a comparator signal |
| `/calc secondstohopperclock <s>`, `secondstorepeater <s>` | redstone timing |
| `/calc random <max>`, `random <min> <max>` (also CalcMod's `random minmax <min> <max>`) | random number |
| `/calc custom add <name> [a]*9`, `run`, `list`, `remove`; then `<name>(3)` | your own functions |
| `/calc set <name> <value>`, `unset <name>` | your own variables |
| `/calc track <item> [amount]`, `track <item> <depth> <amount>`, `untrack [item]` | goals (up to 16) and what is still missing for them, on the HUD; `track` alone lists them, each with a cross to stop it |
| `/calc project save\|load\|delete <name>`, `project list`, `project plan` | keeps goal lists by name; `plan` prints the whole plan |
| `/calc find <item>`, `stash`, `stash clear` | where you last saw an item in a container |
| `/calc hud tl\|tr\|bl\|br\|compact\|full` | the corner of the HUD list; `compact` shows only what is missing |
| `/calc count <item>` | how many you carry, and how many of those are in shulker boxes and bundles |
| `/calc fuel <items> [fuel]` | fuel to smelt that many, with the game's burn times |
| `/calc xp <level>`, `xp <from> <to>` | experience points (and bottles o' enchanting) to a level, from yours by default |
| `/calc beacon <layers> [beacons]` | pyramid blocks and ingots |
| `/calc area x y z [x y z]`, `circle <r>`, `sphere <r>` | blocks to build or fill |
| `/calc chunk [x z]` | chunk, position in it, region file |
| `/calc share` | sends your last calculation to the chat (the only command that sends anything) |
| `/calc history`, `history clear`, `variables`, `help [topic]` | |

Variables: `stack sb dub` (and `stack16 stack1 sb16 sb1 dub16 dub1`), `min h`, `beac1`…`beac4`, `ans`, `x y z health`,
`pi e`. In commands that take several values, put an expression with spaces in parentheses: `/calc rates (3*sb) 60`.

## Beyond CalcMod

- `=2*sb` in chat (off by default, turn it on in the settings): no command to type, and the message never reaches the server. Text such as `=)` or `=3 days left` is sent as usual.
- Green values copy on click; Shift-click types them into the chat box.
- `ans`, a history (`/calc history`, click a line to edit it again) kept between sessions, your own variables.
- A real parser for expressions: variables are names, not text replaced inside the expression.
- `craft` plans whole chains: surplus from one craft is used by the next, what you already carry (shulker boxes and
  bundles included) is subtracted, and it never "makes" iron ingots out of iron blocks.
- Barter amounts and chances come from the loot table in your own game, read when a single-player world opens and kept in
  a file of the mod, so `/calc barter` also works on servers after that.
- Distance adds the heading and the distance through the Nether.
- **A tracker on the HUD:** `/calc track piston 5` lists each material as `have/need` with its icon, updates as you
  pick things up (what is already crafted counts too), and tells you when every goal is reached. Several goals share
  their materials and surplus. It is saved between sessions, hidden by F1, and in a left corner also while the chat is open, whose text it would cover.
- **Furnace and stonecutter:** plans smelt and cut as well as craft, say how much coal the smelting takes and what
  comes back (empty buckets). Ingredients are never made by going in circles: no unpacking blocks, no cutting stone
  back into cobblestone, no re-dyeing, and no smelting ore blocks or tools.
- **Remembered containers:** what you see in chests, barrels, shulker boxes, hoppers, dispensers and your ender
  chest is kept per world and server, on your computer only. `/calc find` says where it was and how long ago; the
  tracker adds `(64 stored)` to a missing material.
- **Keys over items:** in an inventory, a key of your choice plans the hovered item, another tracks one more of it than you
  carry (press again for another). Both start unbound (Options > Controls).
- A mistyped item gets a suggestion: `/calc craft pistn` answers "Did you mean piston?", and a click fixes the command.
- In a crafting plan, an underlined missing material opens its own plan on click.
- English and Polish.
- An optional key (Options > Controls, unbound by default) that opens the chat with `/calc ` typed.

Settings (Options > Mods > Calc Is Short For Calculator > Config): the `=` shortcut, whether the history is kept between sessions
(off: the next session starts empty and nothing more is written; use `/calc history clear` to erase what is saved),
the HUD tracker, remembering containers, and planning with the furnace and stonecutter.
Saved data: `horizon-mod-data/calc_is_short_for_calculator/` in the game folder.

## With Chat Memory and History

The two mods need nothing from each other.
[Chat Memory and History](https://github.com/ZiQu-dev/horizon-more-chat-history) keeps 16384 chat lines between
sessions, so old results stay in the chat (as plain text: it does not keep click actions; `/calc history` keeps
its own clickable list).

## Limits

- Plans use the recipes the client knows: vanilla's and content mods', not a server's data pack recipes. Special
  recipes (dyeing leather, map copying) and smithing are left out; blasting, smoking and campfires add nothing the
  furnace doesn't.
- A plan picks one way to make each thing. It is not a search for the cheapest one.
- The main inventory and off hand are counted, with what their shulker boxes and bundles hold; armour is not.
- Memory is per world, account and server address: a LAN world on a new port, or another address of the same
  server, starts empty.
- With the hovered-item keys, a plain letter does nothing on the creative screen (it types into the search), and
  neither key works in an anvil.
- Remembered contents are what you last saw. Others may have emptied the chest since. A container is noted when you
  open it with the use key; minecarts, chest boats and mounts are not. A broken container is forgotten when `/calc find`
  next looks while its chunk is loaded.

## Multiplayer

Client side only. The tracker HUD, the memory of containers you opened yourself and the `=` shortcut send nothing to the
server. Some servers may disallow helper mods: check a server's rules first.

## Build

The mod is pinned to `ee172b7`, the [Horizon](https://github.com/horizon-rust/horizon) Nightly of 2026-12-24, which has a published signed SDK.

```sh
cargo horizon-mod build      # fetches the signed SDK of the pin into .horizon/sdk and packages the mod
horizon-launcher native-build MOD_FOLDER --trust-native-code   # compiles it for an instance on that Horizon build
```

`cargo test` uses the SDK that `cargo horizon-mod build` put in `.horizon/sdk`. Every file but `src/lib.rs` is plain Rust without the mod API: the tests cover the
expression parser, the planner, every command (through a fake game, `src/commands.rs`) and that each answer has its
text in both languages. `SPEC.md` and `SPEC2.md` describe the modules.

MIT. Idea and command names: CalcMod by js802025 (MIT); no code of it is used. No game data is part of the mod: recipes
and the barter loot table are read from your own game while you play.
The icon (`icon.svg`) was drawn for this mod.

## Status

Version 0.4.0, for Minecraft 26.4.1 on the signed Horizon Nightly of 2026-12-24 (`ee172b7`).

Tried in the running game, built from the packaged `.hmod`: the calculator, crafting plans, suggestions for misspelled
items and their click, goals and the HUD list, the `[x]` that drops a goal, container memory (chest, double chest, ender
chest, hopper), bartering, the two hovered-item keys, the settings page, English and Polish. Also as a guest on a host
that does not have the mod, with the `=` shortcut off and on. The other commands are covered by unit tests only.
