# Calculator for Horizon

A calculator in the chat with Minecraft shortcuts, as a native Horizon mod. It brings the feature set of
[CalcMod](https://modrinth.com/plugin/calcmod) by js802025 (MIT) to [Horizon](https://github.com/horizon-rust/horizon),
written from scratch in Rust. Client side only: it works on any server, and nothing you calculate is sent to it.

## Commands

| Command | What |
|---|---|
| `/calc <expression>` or `=<expression>` in chat | `+ - * / : # ^ ^^ ! % √ ∛ ∜`, `2stack`, `5k`, `sqrt log min max gcd …` |
| `/calc itemtostack`, `stacktoitem`, `itemtosb`, `sbtoitem` `<n> [x16\|x1]` | stacks and shulker boxes |
| `/calc craft <item> [amount]`, `craft <item> <depth> <amount>` | crafting plan, counting what you carry; depth 1 (default) lists direct ingredients |
| `/calc craftinv <item> [depth]` | how many you can make from your inventory, through whole chains (depth 16 by default) |
| `/calc nether`, `overworld` `[x z \| x y z]` | portal coordinates |
| `/calc dist [3d] <point> [point]` | distance, heading, distance through the Nether; without `3d` the height is ignored |
| `/calc rates <items> <seconds>` | farm rates |
| `/calc storage [speed] <items/h>`, `allaystorage <items/h>` | item sorters |
| `/calc barter togold <n> <item>`, `toitem <gold> <item>` | piglin bartering, from the 26.3 loot table |
| `/calc signaltoitems <container> <0-15>` | items for a comparator signal |
| `/calc secondstohopperclock <s>`, `secondstorepeater <s>` | redstone timing |
| `/calc random <max>`, `random <min> <max>` (also CalcMod's `random minmax <min> <max>`) | random number |
| `/calc custom add <name> [a]*9`, `run`, `list`, `remove`; then `<name>(3)` | your own functions |
| `/calc set <name> <value>`, `unset <name>` | your own variables |
| `/calc track <item> [amount]`, `track <item> <depth> <amount>`, `untrack` | what is still missing for a goal, on the HUD |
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

- `=2*sb` in chat: no command to type, and the message never reaches the server. Text such as `=)` or `=3 days left` is sent as usual.
- Green values copy on click; Shift-click types them into the chat box.
- `ans`, a history (`/calc history`, click a line to edit it again) kept between sessions, your own variables.
- A real parser for expressions: variables are names, not text replaced inside the expression.
- `craft` plans whole chains: surplus from one craft is used by the next, what you already carry (shulker boxes and
  bundles included) is subtracted, and it never "makes" iron ingots out of iron blocks.
- Barter amounts and chances come from the vanilla 26.3 loot table.
- Distance adds the heading and the distance through the Nether.
- **A tracker on the HUD:** `/calc track piston 5` lists each material as `have/need` with its icon, updates as you
  pick things up (what is already crafted counts too), and tells you when the goal is reached. It is saved between
  sessions and hidden by F1.
- In a crafting plan, an underlined missing material opens its own plan on click.
- English and Polish.
- An optional key (Options > Controls, unbound by default) that opens the chat with `/calc ` typed.

Settings (Options > Mods > Calculator > Config): the `=` shortcut, whether the history is kept between sessions
(off: the next session starts empty and nothing more is written; use `/calc history clear` to erase what is saved),
and the HUD tracker.
Saved data: `horizon-mod-data/calculator/` in the game folder.

## With Chat Memory and History

The two mods need nothing from each other and pin the same Horizon build.
[Chat Memory and History](https://github.com/ZiQu-dev/horizon-more-chat-history) keeps 16384 chat lines between
sessions, so old results stay in the chat (as plain text: it does not keep click actions; `/calc history` keeps
its own clickable list).

## Limits

- `craft` uses crafting table recipes with a fixed result that the client knows: vanilla's and content mods', not a
  server's data pack recipes. Special recipes (dyeing, map copying) are left out. It does not return buckets and the
  like that a recipe gives back.
- Only the main inventory is counted, not the armour or off hand slots.

## Build

`cargo horizon-mod build`, then `horizon-launcher native-build . --instance <instance> --trust-native-code`.
Every file but `src/lib.rs` is plain Rust without the mod API: `cargo test` covers the expression parser, the
planner, every command (through a fake game, `src/commands.rs`) and that each answer has its text in both languages.
`SPEC.md` describes the original modules.

MIT. Idea and command names: CalcMod by js802025 (MIT); no code of it is used.
