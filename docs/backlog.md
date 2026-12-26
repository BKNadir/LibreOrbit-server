# Backlog de parité — état au 30/11/2026

Point de départ : `main` à `0b9be16`. Référence : `BKNadir/OpenOrbit-patch` à `b376ca5`, jamais modifiée.
`PARITY.md` reste la source des cases ; ce fichier ordonne le travail restant. Chaque ligne indique le module
Python, sa taille, la vérification attendue (l'outil `*_diff` ou la fixture qui doit finir à 0) et ce dont le
module dépend.

## État vérifié le 30/11/2026

- Requêtes du protocole : **306 / 308** cases cochées, 2 BLOQUÉES (`i`, `XCP`), 0 case vide.
- Modules Python : **40 complets**, 38 partiels, **37 à porter** (hors `bot/`, `pilot/` et `panel/`).
- Panneau : **148 / 148** points d'accès classés (79 `[x]`, 69 `[!]` justifiés, 0 `[ ]`).
- Front : 170 fichiers suivis = 169 fichiers d'OpenOrbit + `libreorbit.js` (couche de compatibilité).
- `PARITY.md` §8 : 156 cases restantes (37 modules `.py`, 72 fichiers `bot/`, 26 `pilot/`, 21 `panel/`) ;
  la condition « toutes les cases cochées ou BLOQUÉ » est donc **ouverte**.

Vérifications de référence (à rejouer après chaque tranche) :

| Outil | Commande | Résultat attendu |
| --- | --- | --- |
| jeu | `python3 -I tools/game_diff/compare.py ../OpenOrbit-patch target/release/libreorbit target/release/lo-probe . "version,login,ready"` | 380/380, 0 différence |
| panneau | `python3 -I tools/panel_diff/compare.py ../OpenOrbit-patch target/release/libreorbit .` | 170 étapes, 0 différence |
| réglages | `python3 -I tools/settings_diff/compare.py ../OpenOrbit-patch` | 0 différence |
| cartes | `python3 -I tools/map_diff/compare.py ../OpenOrbit-patch` | 411 660 valeurs, 0 différence |
| modules de vaisseau | `python3 -I tools/ship_module_diff/compare.py ../OpenOrbit-patch` | 0 différence |
| P.E.T. | `python3 -I tools/pet_diff/compare.py ../OpenOrbit-patch` | 0 différence |
| inventaire | `python3 -I tools/inventory_diff/compare.py ../OpenOrbit-patch` | 0 différence |
| profil | `python3 -I tools/profile_diff/compare.py ../OpenOrbit-patch` | 0 différence |
| calendrier | `python3 -I tools/calendar_diff/compare.py ../OpenOrbit-patch --quick` | 0 différence |
| protocole | `tools/protocol_diff/run.sh ../OpenOrbit-patch` | 0 différence |
| sauvegardes | `cargo test -p lo-save` | vert |
| réseau | `cargo test -p lo-testkit --test network_scenario -- --ignored` | vert |
| web | `python3 -I tools/web_diff/compare.py ../OpenOrbit-patch target/release/libreorbit .` | 0 différence (port 80 requis) |

Tout nouveau module ajoute ses étapes dans `crates/lo-probe` et une étape nommée dans `tools/game_diff` ;
les fonctions pures reçoivent une fixture `tools/<module>_diff/gen_fixture.py` et un test `crates/lo-game/tests/`.

---

## 0. Vérité (fait le 30/11)

- [x] Rejouer `fmt`, `clippy`, `test --workspace`, `release`, les `*_diff` et le scénario réseau.
- [x] Corriger `PARITY.md` §8 : la condition de complétude est calculée par `tools/parity/gen.py` (elle était
  cochée à tort avec 156 cases vides) ; le compte du front et des étapes de `panel_diff` sont calculés.
- [x] Corriger le journal dupliqué de la note de suivi.
- [x] Publier ce backlog.
- [x] Taguer la base (`base-0b9be16`).

---

## 1. Monde solo

| Module / tranche | Lignes | État | Vérification | Dépendances |
| --- | ---: | --- | --- | --- |
| `Progression` — quêtes réelles | `quest.py` 589 | **noyau fait** (accept/event/complete/cancel, restrictions, minuteur 5 s, récompenses, bus) ; restent `asset` et `quest_state_events` | `cargo test -p lo-game --test quest_engine` + `game_diff quest_*` | `GameEvent`, `Counters`/`Achievements` |
| `Progression` — démarrage de l'Apotheosis au journal | `apotheosis.py` 632 | **fait** (collecte, combat, récompenses) | `game_diff login` (journal) | `event_calendar`, monde |
| `Progression` — succès et titres | `achievement.py` 434 | partiel | test `achievement` + étape `game_diff achievements` | événements du monde |
| `Progression` — passes | `battle_pass.py` 309, `season.py` 721, `mode_passes.py` | **appelés par la session** (Season Pass, Battle Pass, quêtes Unity avant les quêtes, succès après) ; restent leurs appels internes (`p.ach('quest')` des passes) | étapes `game_diff battle_pass_*`, `season_*`, `voyagers_*` | `GameEvent`, boutique |
| `Progression` — quotidiennes et astuces | `daily_rewards.py` 266, `tips.py` | partiel | étapes `daily_*`, test `tips` | `quest_tracker`, niveau |
| `status_effects` appliqués | `lo-core::status_effects` | **appliqué** (gel/lenteur, bonus de dégâts, invulnérabilité, poison, expiration, `MapCmd::Effect`) ; sources d'`alien.py` et perte de précision à faire | tests `lo-world` (gel, lenteur, poison) | combat, `player_combat` |
| PvP, mort, respawn, `i`/`XCP` | `player_combat.py` 228 | `i` porté (comparaison à faire) ; **écran de mort** : tueur, cause (`DestructionTypeModule`), journal et nettoyage des options (`KillScreenUpdateCommand`) faits ; les **options de réparation** et leur `RepairShipRequest` sont faites, ainsi que le **PvP de base** (laser entre joueurs, règles de compagnie, mort, événement Kill PLAYER) ; les **roquettes PvP** ordinaires et la **sélection d'un joueur** et les **récompenses/pénalités PvP** sont faites ; restent roquettes spéciales, montée de niveau sur l'EP, facteur Spaceball, points de drones, clans/groupes/zones de paix, `XCP` | étape `game_diff pvp` + scénario réseau | `clan.py`, `world.py`, `legacy_protocol` |
| Reste d'`alien.py` | 956 | **bouclier des aliens** (absorption, régénération) ; **regeneration**, **repair_while_summons_alive**, **death_beam**, **periodic_emp**, **improvement**, **player_speed** et **singularity**, **sticky_bomb**, **speed_skill** et la recharge de bouclier, `emp_on_shield_down`, `critical_emp`, `flee_repair`, **rocket** (simple), **follow** (simplifié), **explode_on_contact**, **drop_mine** (simplifié), **capsules de l'Emperor Sibelon** (dépôt, collecte, faiblesse, anneau, `capsule_tick`, réannonce) et **disappear** (téléport, copies, soin caché, explosion des copies) faits | tests `lo-world` (soins, rayon, EMP, capsules, disparition) | `world.py` |
| Salves de lanceur, roquettes spéciales, `cloak_breaker`, `anger`, effets de joueur | `alien.py` | **salves de lanceur**, **roquettes spéciales**, **contrôles inversés** (`reverse_controls`/`reverse_shot`, visuel 27), **tirs ralentissants** (`slowing_shots`, `speed_limit`/`slow`) et **dispersion des invocations** (`summons_scatter_on_death`) et **invulnérabilité pendant les invocations** (`invulnerable_while_summons_live`) faits ; restent `cloak_breaker` (attend le camouflage), `anger` (attend un 2ᵉ attaquant : P.E.T./bot) et les messages de statistiques du joueur | tests `lo-world` (salve, R-IC3, inversion, ralentissement, dispersion) | P.E.T., bots, `status_effects` du joueur |
| Reste de `world.py` : portails galaxy/astral/EBL/apothéose/labyrinthe, `event_maps` | `world.py` 4806, `event_maps.py` 449 | partiel ; **radiation faite** (hors carte, dégâts à la coque, `inRadiationZone`, avertissement, mort par radiation) | `game_diff ready`/`jump`/`--map` | `galaxy_gates.py`, `event_gate.py` |
| Événements de monde : `low`, `invasion`, `mimesis`, `plutus`, `apotheosis`, `world_boss` | `low.py` 326, `invasion.py` 126, `mimesis.py` 575, `plutus_experiments.py` 233, `apotheosis.py` 632, `world_boss.py` 871 | à porter / partiel | étapes `game_diff` par événement, `--event` du calendrier | `event_gate.py`, `galaxy_gates.py`, `pve_common.py` |
| P.E.T. en jeu | `pet.py` 1879 | **lancement/arrêt et suivi en espace** faits (`PetRequest` LAUNCH/DEACTIVATE/TOGGLE, `PetHeroActivationCommand`/`PetStatusCommand`, entité qui suit le vaisseau, arrêt à la mort) ; **carburant en vol** (consommation `fuel_per_min`, jauge `PetFuelUpdateCommand` toutes les 10 s, avertissement à 10 %, arrêt à sec) et **HEAT au lancement** faits ; **gears** (liste, `PetGearAddCommand`, sélection, raccourci qui lance le P.E.T.) faits ; **XP/niveaux** (part d'EP de 5 %, montée de niveau, design et statut) faits ; **réparation d'un P.E.T. détruit** faite ; le **tir de garde** (lasers du P.E.T. sur la cible du vaisseau) est fait ; les **collecteurs** de boîtes (`AUTO_LOOT`) et de minerais (`AUTO_RESOURCE`) sont faits ; le **G-REP** et la recharge du bouclier sont faits ; le **Combo Repair** (et son nombre de soin), le **bouton du G-REP** et le **visuel de HP Link**, son **transfert de dégâts**, son **cooldown**, la **sélection de l'unité** et **Heat Release** sont faits ; les **raccourcis de gear** sont faits ; le **Kamikaze** (charge comprise) est fait ; la **Mega Mine** et le **rafraîchissement après hangar** sont faits ; restent effets des gears (balises, Trade Pod), `stats_msgs` au changement de HEAT, dégâts au P.E.T., hangar | `pet_diff` (0 différence) + test `lo-world` | combat, monde |

## 2. Social

| Module | Lignes | État | Vérification | Dépendances |
| --- | ---: | --- | --- | --- |
| `clan.py` | 1598 | à porter | étape `game_diff clan_*` (fondation, demande, membres) | `settings`, `player_combat`, `cbs` |
| `group.py` | 520 | à porter | étape `game_diff group_*` | `community.py`, `cbs` |
| `community.py` | 111 | à porter | étape `game_diff community_*` | `multiplayer.py` |
| `multiplayer.py` | 677 | à porter | test socket + `panel_diff` (Play with Friends) | `player_profile`, `paths` |
| `cbs.py` (stations) | 2101 | fait, sauf les clans de bots | `cbs_diff`, test `cbs_run` | `clan.py`, monde |
| `shared_maps.py` | 232 | à porter | scénario réseau à deux sessions | `lo-world`, multi-session |
| `name_log.py` | 225 | à porter | test `name_log` | `paths` |
| Salons clan/groupe du tchat | `chat.py`, `clan.py` | à porter | tests `lo-chat` | `clan`, `group` |
| Serveur ami | `multiplayer.py`, `panel/friends.py` | à porter | `panel_diff` + deux clients | `multiplayer`, `lo-server` |
| Stations de clan | `cbs.py`, `bot/clan_stations.py` | `cbs.py` fait ; bots à porter | `cbs_diff` | `clan.py`, `cbs.py` |

## 3. Modes

| Module | Lignes | État | Vérification | Dépendances |
| --- | ---: | --- | --- | --- |
| `galaxy_gates.py` | 1352 | à porter (fenêtres faites) | étapes `game_diff gate_*` + run réel | monde, aliens, `pve_common` |
| `arena.py` | 442 | partiel (portails) | étape `game_diff arena_*` | `galaxy_gates`, bots |
| `echoes.py` | 482 | partiel (portails) | étapes `exp_*` réelles | `galaxy_gates`, roster |
| `astral.py` | 511 | à porter | étape `game_diff astral_*` | `galaxy_gates`, `pve_common` |
| `ebl.py` | 302 | à porter | étape `game_diff ebl_*` | `galaxy_gates`, `pve_common` |
| `labyrinth.py` | 321 | à porter | étape `game_diff labyrinth_*` | `event_gate`, `galaxy_gates` |
| `pve_common.py` | 156 | à porter | fixture + test | `galaxy_gates` |
| `pve_modes.py` | 250 | à porter | étapes de mode | `arena`, `astral`, `echoes`, `event_gate` |
| `team_deathmatch.py` | 920 | fait | `deathmatch_run.rs`, `mode_diff/deathmatch_compare.py` | `bot/`, `map_links` |
| `sector_control.py` | 854 | à porter | étape `game_diff sector_*` + bots | `team_deathmatch`, bots |
| `title_hunt.py` | 376 | à porter | étape `rankings_events:3` réelle | `rankings`, monde |
| `galactic_strife.py` | 510 | à porter | étape `game_diff strife_*` | `event_calendar`, `rankings` |
| `galaxy_trek.py` | 284 | à porter | étape `game_diff space_search` réelle | `event_calendar` |
| `urgent_quests.py` | 282 | à porter | étape `game_diff urgent_*` réelle | `quest_tracker`, `event_calendar` |
| `hitac_lottery.py` | 207 | à porter | étape `game_diff lottery` réelle | `loot`, `event_calendar` |
| `return_pass.py` | 412 | à porter | étape `game_diff return_*` | `season`, `quest_tracker` |
| `particle.py` | 704 | fait | fixture `particle`, `tools/shot_diff/particle_compare.py` et `particle_flight_compare.py` | — |
| Reste saison/passes | `season.py`, `battle_pass.py` | partiel | étapes de passe existantes | boutique, `GameEvent` |

## 4. Panneau et client

| Module | Lignes | État | Vérification | Dépendances |
| --- | ---: | --- | --- | --- |
| `panel_channel.py` | 610 | fait (sauf bots) | `panel_diff/channel_compare.py` | `lo-server`, jeu |
| `save_migration.py` | 457 | à porter | test d'export/import zip + `panel_diff` | `lo-save`, panneau |
| `stores.py` | 505 | à porter | étape `game_diff store_*` | `inventory`, `payment`, calendrier |
| `upgrades.py` | 438 | à porter | étape `game_diff upgrade_*` | `inventory`, `event_calendar` |
| `payment.py` | 190 | à porter | étape `game_diff payment_*` | `platform_compat` |
| `gm_console.py` | 396 | à porter | étape `game_diff gm_*` | monde |
| `control.py` | 310 | à porter | `panel_diff` | panneau |
| `live_status.py` | 105 | à porter | `panel_diff /api/live` avec jeu | monde |
| `launcher.py` | 115 | à porter | test CLI | `paths` |
| `panel/client*.py`, `panel/processes.py`, `panel/multi_client.py`, `panel/wine_engine.py`, `panel/updater.py` | ~5 000 | à porter | `panel_diff` + essai réel du client | `lo-client`, gestionnaire de processus |
| Export/import zip et navigateur | `save_migration.py`, `panel/saves.py` | à porter | `panel_diff` | `lo-save` |
| `lo-client` (téléchargement, correctif BepInEx, Wine/Proton, moteur, mises à jour) | crate vide | à écrire | essai réel + `panel_diff` | gestionnaire de processus |
| Bannières CDN | `panel/panel.py` | à porter | `panel_diff` (réseau) | accès CDN |

## 5. Bots et pilote

| Module | Lignes | État | Vérification | Dépendances |
| --- | ---: | --- | --- | --- |
| `bot/` (72 fichiers) | 22 346 | en cours : fiches, économie, activités, décisions, vie hors carte et vaisseaux sur les cartes, capacités et objets actifs faits ; tactiques d'équipe faites ; escortes faites ; vie sociale et tchat à porter | tests de `lo-bots` ; ensuite scénario réseau avec bots, `game_diff` TDM/SC | jeu interne sans socket, monde, modes |
| `pilot/` (26 fichiers) | 4 472 | **hors périmètre** (décision du 25/12/2026) : le mode auto sera fait dans LibreOrbit-client | — | — |

Les bots sont des clients internes (mêmes messages que le réseau, sans socket) ; le LLM reste optionnel et
désactivé. Team Deathmatch et Sector Control se jouent contre eux ; restent les raids.

## 6. Fin

- `web_diff` sur une machine avec le port 80 : 0 différence.
- Tous les `*_diff` à 0 ; `fmt`, `clippy -D warnings`, `test --workspace`, `build --release` verts.
- Vrai client lancé contre `libreorbit serve` ; 0 case `[ ]` ; `[!]` résiduels = écarts volontaires acceptés.
- 148/148 points du panneau classés ; `lo-server` assemble jeu, tchat, panneau et web ; docs et vault à jour ;
  arbre propre.
