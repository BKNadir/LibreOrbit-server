# LibreOrbit-server — guide for working on the project

Avant tout développement, relire Obsidian/LibreOrbit/LibreOrbit - Architecture Rust.md et la respecter (crates, une tâche par carte, Session seule propriétaire du profil, GameEvent/Progression, SaveStore).

Rust rewrite of OpenOrbit (https://github.com/kaanumay/OpenOrbit, Python, MIT), a server for the original DarkOrbit Unity
client. The goal: the same behaviour as OpenOrbit (strict parity with the fork, same panel interface).

## Rules

* Validated commits are pushed to `origin main` regularly, with the Obsidian notes updated at the same time (owner's standing ok, 2026-12-25).
  Test locally first, never force. Never publish or release without the owner's explicit "ok".
* Ask before anything risky (renaming release files, deleting, rewriting history).
* The owner writes in French: replies, README and docs in French; code, comments and commit messages in English.
* License: PolyForm Noncommercial 1.0.0 for LibreOrbit's own work; material from OpenOrbit keeps its MIT notice
  (LICENSES/MIT-OpenOrbit.txt, NOTICE.md).

## How porting is done

* Auto Mode (`server/pilot/`) is out of scope: it will be done on the client side (LibreOrbit-client, owner's decision, 2026-12-25).
* The reference is the `server-only` branch of BKNadir/OpenOrbit-patch (all of `main` plus the dedicated server), not `main`.
  Server and client are separate: the player's side (download, BepInEx, Wine, launch) belongs to LibreOrbit-client.
  Players sign in with Discord (`remote_gateway.py`, `remote_accounts.py`).
* Port one OpenOrbit module at a time, following docs/portage-jeu.md. The Python code is the reference of behaviour.
* Every ported piece is compared with OpenOrbit, not only unit-tested:
  * protocol: `tools/protocol_diff/run.sh <OpenOrbit>` (bytes, values, errors, log formatting);
  * web server: `tools/web_diff/compare.py` (real ports, same save, 38 requests, logs and written files);
  * game server: `tools/game_diff/compare.py` with `lo-probe` steps (messages received and gs.log);
  * event calendar: `tools/calendar_diff/compare.py <OpenOrbit>` (the same queries to `event_calendar.py` and to the
    `calendar_query` example, several scenarios and time zones; `--quick` for a shorter run); the part that does not
    depend on the time zone is also in `crates/lo-game/tests/calendar.rs` (fixture from `gen_fixture.py`);
  * character editor: `tools/editor_diff/compare.py <OpenOrbit> <libreorbit> .` (both panels side by side, the same operations, the
    answer and the draft after each step; `--part=<name>` for one part, `--verbose`);
  * friend server and shared maps: `tools/friends_diff/compare.py <OpenOrbit> <libreorbit> <lo-probe> .` (joining, polling, extra
    players, kick, then two players on one map; about 40 s, both servers side by side in private networks);
  * shots between pilots: `tools/pvp_diff/compare.py <OpenOrbit> <libreorbit> <lo-probe> .` (enemy and own company destroyed, start map,
    safe zone, rockets, mines, fireworks, sprays; what each client receives, about 3 minutes, `--only=<name>[,<name>]` for some; run it
    without other load, or the logins are late and the steps are lost; damage is random, so the number of hits varies);
  * the pilot's shots: `tools/shot_diff/compare.py <OpenOrbit>` (same seeded salvos: hull and shield damage, critical hits, beam color,
    range, the ammo taken when one runs out); `particle_compare.py <OpenOrbit>` beside it does the same for the particle cannons and the
    Singularity Drive, `particle_flight_compare.py <OpenOrbit> <libreorbit> <lo-probe> .` fires them in the game (about 60 s);
  * galaxy gates: `tools/gate_diff/compare.py <OpenOrbit> <libreorbit> <lo-probe> .` (last wave, rewards, Hades, preparation, Dispatch;
    about 100 s; which Sibelon destroys the guest is random: 2 differences on its name, in the kill screen and in gs.log, are expected
    from time to time; OpenOrbit may also send a prepared gate's portal after the reply, when its world loop is in a step); every wave of every gate with one seed in `crates/lo-game/tests/gate_run.rs` (fixture from `gen_fixture.py`);
  * event gates: `tools/gate_diff/event_compare.py`, same arguments (Plutus' last wave, a death in the Trial of Terrors, the Fissure's CPU
    and portal; about 90 s); whole runs, rewards and entry portals with one seed in the same test (fixture from `gen_event_fixture.py`);
  * Plutus' Experiments: `tools/gate_diff/experiment_compare.py`, same arguments (tower, alien, box, progress reward, cooldown, escape;
    about 90 s, with shortened delays in a copy of the data);
  * Voyagers' Ascent and Trinity Trials: `tools/mode_diff/arena_compare.py`, same arguments (windows, entries, a visit won and one lost, the
    passes; about 90 s, with short waves in a copy of the data); every difficulty with one seed in `crates/lo-game/tests/arena_run.rs`
    (fixture from `tools/mode_diff/gen_arena_fixture.py`);
  * Eternal Black Light: `tools/mode_diff/ebl_compare.py`, same arguments (the CPU, a room to its checkpoint, a booster, the next room, the
    end of a run; about 90 s); runs over several laps with one seed in `crates/lo-game/tests/ebl_run.rs` (fixture from `gen_ebl_fixture.py`);
  * Deep Space Echoes: `tools/mode_diff/echoes_compare.py`, same arguments (the hall, the roster, a boss level won, a protection lost, an
    ambush; about 90 s); the fifty levels with one seed in `crates/lo-game/tests/echoes_run.rs` (fixture from `gen_echoes_fixture.py`);
  * Astral Ascension: `tools/mode_diff/astral_compare.py`, same arguments (the CPU, a rented ship, a rift left and taken up again, a weapon
    chosen, the end of a run; about 110 s, with short rifts in a copy of the data); whole runs with one seed in
    `crates/lo-game/tests/astral_run.rs` (fixture from `gen_astral_fixture.py`);
  * Fiesta Gate and the old Invasion: `tools/mode_diff/fiesta_compare.py`, same arguments (the entry window, the coupons, a gate and its
    points; an Invasion gate over a lap and the scores; about 130 s, with short gates in a copy of the data); `--over` for the reward by
    company rank when the Invasion is over (about 25 s);
  * Team Deathmatch: `tools/mode_diff/deathmatch_compare.py`, same arguments (the battlemaster, the lobby, a match refused, one played with a
    pack of bots: start zone, own side, a death and the free repair, the time run out; a match left by its exit; about 3 minutes; who fires
    at whom is random, so scores and names are left out; `MODE_DUMP=<file>` keeps what both sides received); lobbies and whole matches with
    one seed in `crates/lo-game/tests/deathmatch_run.rs` (fixture from `gen_deathmatch_fixture.py`);
  * Sector Control: `tools/mode_diff/sector_compare.py`, same arguments (the beacon, the lobby, a match refused, one played with a pack of bots:
    countdown, control points, a death and the free respawn, the time run out; a match left by its door; about 3 minutes; tickets and rosters
    are left out; `MODE_DUMP` also keeps both gs.log); lobbies, standbys and whole matches with one seed in `crates/lo-game/tests/sector_run.rs`
    (fixture from `gen_sector_fixture.py`);
  * Capture the Beacon and Spaceball with bots: `tools/mode_diff/beacon_compare.py`, same arguments (a beacon stolen, its carrier shot down, a raid
    of the bots from the theft to its escape; `--ball`: the bots push the ball to a goal; about 3 minutes each; who raids and scores is random);
  * Mimesis Mutiny: `tools/mode_diff/mimesis_compare.py`, same arguments (the window, the portal without a key, an escort to the beacon, a box,
    the radiation, both repairs; about 100 s, with a short route in a copy of the data; `--effect=<name>` for what the box does: Revenge,
    Shield, Heal, "Heal Field", "Frost Field", Flux, Assimilate); whole escorts with one seed in `crates/lo-game/tests/mimesis_run.rs`
    (fixture from `gen_mimesis_fixture.py`);
  * Vortex of Greed: `tools/mode_diff/vortex_compare.py`, same arguments (the window, the shop, the entry and its level, a box, an alien, the
    Battleray, the evacuation, a death and the free repair; about 130 s, with short delays in a copy of the data; the aliens' aggression is on,
    unlike the other scenarios); whole sessions with one seed in `crates/lo-game/tests/vortex_run.rs` (fixture from `gen_vortex_fixture.py`);
  * World Boss: `tools/mode_diff/boss_compare.py`, same arguments (the window, a Dreadfyre Box, the four Guardians, every attack, the last phase,
    the Fortress destroyed, a death and the battle taken up again, the escape; about 200 s, with short delays and weak aliens in a copy of the data);
    whole battles with one seed in `crates/lo-game/tests/boss_run.rs` (fixture from `gen_boss_fixture.py`);
  * Kristallon Apotheosis: `tools/mode_diff/apotheosis_compare.py`, same arguments (last week's ranking, the collection, the portal, the fight won,
    a death and the fight taken up again, the escape; about 9 minutes, on a larger map and with short delays in a copy of the data; run it in the
    background); whole fights with one seed in `crates/lo-game/tests/apotheosis_run.rs` (fixture from `gen_apotheosis_fixture.py`);
  * keyed loot boxes: `tools/booty_diff/compare.py`, same arguments (no key, a green key bought by itself, a second click, a box left while it
    opens, money, a package and an item; about 90 s, with one known reward a box in a copy of the data);
  * Clan Battle Stations: `tools/cbs_diff/compare.py`, same arguments (modules, building, deflector, a siege, repairs, the clan's log and ranking;
    `--prime` for the aliens' raid at 19 h); two days of one pilot's asteroids with one seed in `crates/lo-game/tests/cbs_run.rs`
    (fixture from `tools/cbs_diff/gen_fixture.py`);
  * bots: `crates/lo-bots/tests/personality.rs` (names, rosters, moods, memories and habits with the same seeds; fixture from
    `tools/bots_diff/gen_personality.py`), `catalog.rs` (worth of drawn equipments and of the maps, prices, routes; `gen_catalog.py`),
    `state.rs` (the record, the play style, sessions, rewards, events and deaths step by step; `gen_state.py`, with `TZ=Europe/Paris`),
    `economy.rs` (shopping, ammunition, extras, modules, laboratory, Skylab, boxes, Assembly; `gen_economy.py`; to look for a difference, write the
    fixture with `--full` elsewhere and name it in `BOTS_ECONOMY`), `activities.rs` (gates, modes, events, passes, Palladium, Black Light, quests;
    `gen_activities.py`, with `TZ=Europe/Paris`; same `--full`, `BOTS_ACTIVITIES`), `crowd.rs` (whole packs played by the manager: sessions, decisions,
    goals, encounters, team matches, raids, jumpstart; `gen_crowd.py`, with `TZ=Europe/Paris`; `--full --only=<pack> --ticks=<n>`, `BOTS_CROWD`; about
    2 minutes, 40 s with `--release`), `society.rs` (their groups, roles and a player's orders on the server's real groups, their clans on the real records, their battle stations beside a player who destroys some, their auction bids beside a player's, their chat and mail with a player; `gen_society.py`, with
    `TZ=Europe/Paris`; `--full --only=<pack> --from=<tick> --ticks=<n>`, `BOTS_SOCIETY`), `talk.rs` (their lines for every act of the eight languages, what they read in a message, their answers about the game; `gen_talk.py`; `--full`, `BOTS_TALK`), `ship.rs` (what a bot does on a map); `tools/bots_diff/ships_compare.py`, same arguments as the game
    comparisons (one pack on both servers, a player watches: looks compared, messages counted; draws are random, so counts vary; `--map`,
    `--seconds`, `--near`, `--company`, `--steps`, `--keep`); `tools/bots_diff/group_compare.py`, same arguments (a player invites bots and fights
    beside them; the members' window is compared, the rest counted; about 2 minutes); `tools/bots_diff/clan_compare.py`, same arguments
    (two clans led by bots, a player applies, is let in, leaves; ranks, names and lists compared, the rest counted; up to 9 minutes); `tools/bots_diff/station_compare.py`, same arguments
    (a crew comes to an asteroid beside the player and builds, another station is finished; about 4 minutes); `tools/bots_diff/chat_compare.py`, same arguments
    (a player writes in the rooms, whispers, sends a letter and is muted; kinds and moderation compared, lines counted; about 8 minutes);
  * contacts between players: `tools/contacts_diff/compare.py`, same arguments (three pilots: requests, refusals, blocking, a clan, one who leaves
    and comes back; `--verbose`; about 2 minutes);
  * changing ship: `tools/hangar_diff/compare.py`, same arguments (a ship left on the same map or on another one, a new appearance, the ship
    warp for a voucher, its refusals and its cancelation; about 90 s);
  * the panel's game menus: `tools/panel_diff/channel_compare.py`, same arguments (Shop, Hangar, Skylab, Auction and Season pages, every operation and
    refusal, what the client receives, LibreOrbit's panel in front of its game; about 2 minutes);
  * maps and portals: `tools/map_diff/compare.py <OpenOrbit>` (same queries to `map_links.py` / `map_layout.py` and
    to the `map_query` example; random draws compared with the same seed through `lo_core::pyrandom`);
  * settings: `tools/settings_diff/compare.py <OpenOrbit>` (cleaning, file text, multipliers, helpers, summary); the
    schema is exported from `settings.py` by `tools/settings_diff/export_schema.py` into `crates/lo-core/src/settings_schema.json`;
  * ship modules: `tools/ship_module_diff/compare.py <OpenOrbit>` (slots, unstable flags and types, ship ids, and every
    unstable module's roll with the same seed on both sides);
  * P.E.T.: `tools/pet_diff/compare.py <OpenOrbit>` (the login messages: repair button, HEAT gauge and cooling, across
    levels, HEAT amounts, ages and cooldowns);
  * inventory and the shop's foundations: `tools/inventory_diff/compare.py <OpenOrbit>` (counts by store, free and
    equipped items, spare ships, the client inventory filter, upgrade levels/factors/badges, busy targets, the login
    shield look);
  * login template and equipment systems: `tools/profile_diff/compare.py <OpenOrbit>` (random profiles, the whole login
    template patched on both sides, menu states, timers, the profile after);
  * solo scenario: `crates/lo-testkit/tests/network_scenario.rs` (real server: connect, fly, kill an alien, collect,
    jump, come back; checks the packets, the reward and the map changes);
  * saves: `crates/lo-save/tests` (profiles written by OpenOrbit are rewritten byte for byte; login markers equal
    `Profile.generate`, expected values written by `tools/save_diff/gen_markers.py`; `@gemi`, `@arayuz`, `@isaret` in
    `crates/lo-game/tests/login_markers.rs`, written by `tools/save_diff/gen_login_markers.py`; `_migrate` in
    `crates/lo-save/tests/migrate.rs`, written by `tools/save_diff/gen_migrate.py`).
* Files OpenOrbit writes (profiles, settings) and logs keep exactly the same format: `lo_core::pyjson` reproduces
  Python's `json.dumps`, `lo_protocol::display` its log formatting.
* Times: OpenOrbit computes in naive local time (`datetime.fromtimestamp`); `lo_core::pytime` reproduces it (same time
  zone, same answers). Keep that semantic for every calendar or schedule.
* Deliberate differences with OpenOrbit are listed in docs/architecture.md.
* `data/` and `cdn/` are unchanged copies of OpenOrbit's at the commit in NOTICE.md; refresh them as a whole.

## Layout

crates/lo-core (layout, data + worlds, Python-style JSON, logs, Python local time, settings), lo-protocol (client protocol), lo-save (profile),
lo-web (web login, done), lo-game (game rules), lo-net (game server network layer: listener, sessions, routing),
lo-probe (scripted test client), lo-testkit (the comparison examples), libreorbit (the executable).
lo-data holds GameData and lo-store the SaveStore (JsonFileStore); lo-world holds the map skeleton; lo-bots holds the bots (records, habits, economy, activities, decisions, manager and ships on the maps; `lo-net/src/bots.rs` starts the pack named by `OO_BOT`; team tactics in `ship/tactics.rs`, `ship/tactics/sector.rs` and `ship/tactics/beacon.rs`; groups, friends, clans, clan stations, auction and mail in `society/`; chat in `talk/`, without the language model); target crates still empty (see MIGRATION.md): lo-client, lo-server.
frontend/ (committed): OpenOrbit's panel interface in frontend/openorbit, adapted for LibreOrbit (index.html, libreorbit.js with the LibreOrbit-only guard), see docs/frontend.md. The game client is never committed. tools/openorbit_bridge: run LibreOrbit from OpenOrbit's panel.

Checks before a commit: `cargo fmt --all`, `cargo clippy --all-targets` (no warnings), `cargo test`, and the comparison
tools for what was touched.
