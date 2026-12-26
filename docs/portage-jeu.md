# Portage du serveur de jeu (`game.py` → `lo-game`)

## Où on en est

| Partie | État |
| --- | --- |
| Écoute du port 8081, tramage, journal `gs.log` (même format, clé de session masquée) | ✅ identique à `game.py` |
| `VersionRequest` → `VersionCommand`, `KeepAlive` → `StayinAlive` | ✅ identique |
| Sauvegarde (`lo-save`) : lecture, nouveau profil, écriture identique à OpenOrbit | ✅ (profils réécrits octet pour octet) |
| Marqueurs de connexion qui ne dépendent que de la sauvegarde : `@ayarlar`, `@tuslar`, `@madenler`, `@formasyon`, `@giris_yaniti` | ✅ (identiques à `Profile.generate`, ordre des champs compris) |
| Marqueurs `@gemi`, `@arayuz`, `@isaret` (`lo_game::login_markers` : anneaux des portails, console GM, mode admin, fenêtres d'événement selon le calendrier, barres déplacées, robot de réparation, compétence Ingénierie, zone de paix) | ✅ identiques (`crates/lo-game/tests/login_markers.rs`) |
| Sauvegarde : compléments des anciens profils (`Profile::migrate`, `Profile::load` = le `Profile(...)` d'OpenOrbit) | ✅ identiques (`crates/lo-save/tests/migrate.rs`, 16 cas de `gen_migrate.py`, document et ordre des clés compris) |
| Cartes et portails (`map_links.py`, `map_layout.py` → `lo_game::map_links`, `map_layout`) et le `random` de Python (`lo_core::pyrandom`) | ✅ identiques (`tools/map_diff`) |
| Réglages du jeu (`settings.py` → `lo_core::settings` : schéma complet exporté, multiplicateurs et sous-réglages, écriture du fichier, résumé du panneau) | ✅ identiques (`tools/settings_diff`, 403 documents, 1,28 million de valeurs) |
| `patch_template` (`lo_game::templates`) avec ce qu'il lit : `extras.py`, `booster.py`, la partie profil de `technology.py`, `ship_ability.py` et `combat_items.py` (barre de raccourcis, temps de recharge, CPU, lanceur) | ✅ identiques (`tools/profile_diff`, voir ci-dessous) |
| Rang du jour (`ranks.py` → `lo_game::ranks` : points, rang, record du jour, récompense du mois, `dailyRank`) | ✅ identique (`tools/profile_diff`, avec `daily_rank` et le détail des points) |
| Courrier et social à la connexion (`mail.py`, `social.login_replace` → `lo_game::mail`, `lo_game::social` : boîtes et message de bienvenue, messages non lus, adresse du tchat local) ; le tchat lui-même (`lo-chat`) et les requêtes de la messagerie sont portés | ✅ `tools/game_diff` (`ChatParamCommand`, `UserMessageNewCommand`, `mail_*` identiques) |
| Quêtes (`quest.py` → `lo_game::quest` : liste, définitions avec l'état des conditions, offre du jour et de la semaine, marques de la minicarte) ; accepter, progresser, récompenses, restrictions et minuteur de 5 s sont portés (`lo_game::progression`) | ✅ identique (`tools/profile_diff`, `game_diff quest_*`) |
| Calendrier de connexion (`login_calendar.py` → `lo_game::login_calendar` : état du mois, `DailyLoginRewardDayCommand`, listes renouvelées chaque année) ; la réclamation est portée avec la boutique et les récompenses quotidiennes | ✅ identique (`tools/profile_diff`, `game_diff daily_*`) |
| Calendrier des événements (`event_calendar.py`, avec `event_appearances.py` et la partie événements de `settings.py`) | ✅ identique (`tools/calendar_diff`, voir ci-dessous) |
| Modules de vaisseau (`ship_module.py` → `lo_game::ship_module` : données, modules instables tirés au hasard comme OpenOrbit, liste et choix de connexion, effets lus par l'équipement) | ✅ identique (`tools/ship_module_diff`) ; les requêtes du module (reroll, Restabilize, recyclage) et les canons à particules (`particle.py`) sont portés ; le vol (`Shot`) reste avec le monde |
| P.E.T. (`pet.py` → `lo_game::pet`, `lo-world::pet` : bouton de réparation, jauge HEAT et refroidissement, lancer/arrêt et suivi, gears, carburant, XP, garde, collecteurs, réparation, HP Link, Heat Release, Kamikaze, Mega Mine…) | ✅ identique (`tools/pet_diff`, tests `lo-world`) ; restent les effets des gears (balises, Trade Pod), les messages de statistiques au changement de HEAT et le hangar |
| Connexion (`LoginRequest`) et chargement de la carte (`ReadyRequest`) : paquets de connexion (`lo_game::bundles`) avec les systèmes déjà portés | ✅ branché ; il reste les systèmes non portés (ci-dessous) |
| Simulation de la carte (`lo-world`) : aliens (poursuite, agressivité, riposte, vagues, respawn et capacités d'`alien.py`), combat, butin, portails, PvP, mort et réparation, P.E.T. ; la session ne possède plus son monde (`lo-net::world_actor`) | ✅ en cours : carte, combat et noyau solo portés ; restent les portes galactiques, plusieurs événements et le social (voir `PARITY.md`) |

Vérification : `tools/game_diff/compare.py` lance `game.py` puis LibreOrbit avec une copie de la même sauvegarde,
fait jouer le même client scripté (`lo-probe`) et compare les messages reçus et `gs.log`. Aujourd'hui :
`version,keepalive,version`, `version,login` et `version,login,ready` → aucune différence (sur le `ready` :
382/382 messages, 21 lignes de log, 7 valeurs d'horloge tolérées).

## Marqueurs `@gemi`, `@arayuz`, `@isaret`

`lo_game::login_markers` produit les trois marqueurs qui dépendent d'autres systèmes. Ce que la session liera plus tard est
passé en argument : énergie du N.O.V.A. (`captain_energy`), visibilités propres à la session (`window_hooks`), joueur
invité ou hôte, station proche. Comme dans OpenOrbit, lire le niveau d'une compétence ajoute un enregistrement
`skills` vide à un profil qui n'en a pas.

Vérification : `tools/save_diff/gen_login_markers.py` fait produire les marqueurs par `Profile.generate` pour les profils
de référence et des variantes (portails terminés, compétence au maximum ou non, P.E.T., barres déplacées avec des ordres
valides et invalides, robot sur un drone, portail, positions décimales), sous 5 réglages du panneau (console GM, mode admin
et vaisseau admin), en invité ou non, avec 5 stations (dont une pile au bord de la zone de paix) et des balises en jeu.
`@arayuz` est demandé à 12 instants, avec et sans visibilités de session, en ne gardant que les instants qui donnent la même
interface dans 6 fuseaux (de -11 h à +14 h) : le test ne dépend donc pas du fuseau de la machine. Résultat : 135 cas,
aucune différence. Deux erreurs volontaires (visibilités de session ignorées, bord de la zone de paix) sont détectées.

## Cartes et portails

`lo_game::map_links` lit les fichiers du client (`spacemap-config.xml`, `maps-config.xml`) comme OpenOrbit : noms,
niveaux requis, échelles, portails (positions sur la grille, portails ajoutés : 5-4, LoW), mondes des cartes absentes du
modèle (station déplacée et tournée, avant-postes, structures, donneurs de quêtes), bulles des portails et des stations.
`lo_game::map_layout` reprend `map_layout.json` (obstacles, zones, zones sûres, champs de mines, déplacement des aliens
autour des obstacles par A*). Le tirage au hasard passe par `lo_core::pyrandom`, le Mersenne Twister de Python : avec la
même graine, LibreOrbit tire les mêmes nombres qu'OpenOrbit, ce qui permet de comparer exactement les fonctions aléatoires.

Vérification : `tools/map_diff/compare.py` (questions identiques à `map_links.py` / `map_layout.py` et à l'exemple
`map_query`) : tables lues, propriétés de chaque carte pour chaque compagnie, `map_world` de toutes les cartes, point
d'arrivée pour chaque couple de cartes, bulles, 300 points et 120 segments par carte (dont les chemins A*), tirages au
hasard avec la même graine, dans 3 scénarios (standard, sans limite de niveau, monde du World Editor qui modifie
`map_layout.json`). Résultat : 411 660 valeurs, aucune différence. Deux erreurs volontaires (rotation des avant-postes,
départage des égalités de l'A*) sont détectées.

## `patch_template` et les systèmes d'équipement

`lo_game::templates::patch_template` adapte chaque message du modèle de connexion au profil, comme OpenOrbit : vitesse,
laboratoire, jour de connexion, boosters, fenêtre du P.E.T., panneau de saut, camouflage, blocage des invitations, numéro
de configuration, coupons de saut, éléments de fenêtre et tout le menu de raccourcis (`MenuInitializationCommand` : état de
chaque objet, temps de recharge, barres premium, raccourcis du joueur, barres déplacées). Ce que la session retient du menu
(états du modèle, états envoyés, dernier `CPUInitializationCommand`) est dans `MenuState`. Les systèmes lus sont portés pour
leur partie « profil » : `extras` (CPU, utilisations), `booster`, `technology`, `ship_ability`, `combat_items` ; leurs
effets sur la carte viendront avec la simulation.

Vérification : `tools/profile_diff/compare.py` construit des profils au hasard à partir d'un profil réel (CPU montés, en
inventaire ou sur les drones, lanceurs et chargement, drones et formations, munitions, mines, xénomit, coupons, boosters
anciens et nouveaux, technologies, capacités de vaisseau, temps de recharge, cartes spéciales, raccourcis, barres déplacées,
P.E.T., laboratoire…), à des instants et avec des réglages variés ; les deux côtés appliquent tout le modèle de connexion dans
l'ordre puis comparent les états du menu, le panneau de saut, les boosters, les utilisations, les minuteurs et le profil
après. Résultat : 60 cas, 2,87 millions de valeurs, aucune différence (sur deux graines). Les erreurs volontaires testées
(compteur des CPU, plafond des boosters) sont détectées.

## Où en est la connexion

LibreOrbit répond maintenant à `LoginRequest` et `ReadyRequest` avec les paquets du modèle : marqueurs produits depuis la
sauvegarde, messages adaptés au profil (`patch_template`), monde de la carte (enregistré ou produit), calendrier des
événements (`EventUpdateCommand`, décors). Les systèmes pas encore portés laissent leurs messages enregistrés tels quels
(ou ne les ajoutent pas). `tools/game_diff/compare.py … version,login,ready` aligne les deux flux (difflib) et résume les
écarts par message :

* 19/11/2026 : 370 messages (Python) / 318 (Rust), 84 différences (rang du jour, calendrier de connexion et quêtes
  portés ; `compare.py` tolère maintenant quelques secondes d'écart sur les compteurs qui suivent l'horloge). Restent :
  Battle Pass (dont la durée des événements qu'il prolonge dans `EventUpdateCommand`) et Season Pass, quêtes
  d'événement, récompenses quotidiennes et Mini Client, boutique (inventaire, modules), P.E.T., nouveaux systèmes
  (N.O.V.A., QFC, Synthesis…), modes (EBL, Rogue-Lite, Escort), événements supplémentaires,
  puis le monde de la carte (aliens, boîtes, minerais) au chargement.

## Valeurs du vaisseau (`stats`, `apply_stats`, `mods`)

`lo_game::stats` reprend `shop.py` `stats` / `apply_stats` et `player_profile.py` `mods` / `ship_mods` / `lab_bonus` :
`ship_row` (les données du vaisseau corrigées par le design porté), la formation en cours, les designs de drones
(dont le bonus de série et ceux d'un design d'apparence pendant son événement), les boosters, les bonus permanents du
vaisseau (bonus, par module, HP des lasers, régénération des boucliers Fusion, bonus des lanceurs, modules de
vaisseau), les compétences, puis les plafonds du client (esquive, temps de recharge). `apply_stats` en déduit la
vitesse, la coque, le bouclier et son absorption, la soute (dont les 500 unités Premium — tout joueur est Premium en
solo —, les CPU de soute, le protocole du P.E.T. et le multiplicateur du panneau), les icônes des modules et le stade
d'extension. Au démarrage du monde, la session applique `apply_stats` comme le premier pas de `world.py`.

**Pas encore porté dans `mods`** (et donc neutre pour l'instant, car ces systèmes ne le sont pas) : QFC, les
sous-attributs de `particle.py`, les capacités de vaisseau actives, les modes de jeu, les événements, CBS,
le HEAT du P.E.T. et les effets de statut. Chacun devra ajouter ses bonus ici quand il
sera porté.

Vérification : `tools/inventory_diff/compare.py ..\OpenOrbit` pose les mêmes questions (`stats`, `mods`) à `shop.py` /
`player_profile.py` et à l'exemple `inventory_query` sur les profils construits par l'outil (drones, designs, objets
améliorés, compétences, équipement). Résultat : **827 requêtes, 29 294 valeurs, aucune différence**.

## Requêtes de la boutique dans la session

`Session::on_packet` répond maintenant à `ShopItemListRequest` (`shop.rs::shop_list`, journal
`shop/hangar: ShopItemListRequest` comme `game.py`) et à `HangarShipFavouriteRequest` (`shop.rs::favourite`, avec le
journal `hangar: <lootId> favorite evet|no`). Les portes de vente d'OpenOrbit (`stores.shop_gate`, branchées au
moment où la session construit la boutique) sont portées dans `shop.rs` (`gate_ok_at`, `shop_gate`, `bought_set`) et
prennent le calendrier des événements et le profil en argument ; `gate_ok` sans calendrier reste exposé pour
`inventory_query`. Vérification : `tools/game_diff/compare.py … version,login,ready,shoplists` (11 catégories
identiques) et `… favourite:@ship:1,favourite:@ship:0` (0 différence sur les deux réponses). L'outil accepte
`--only=<Message>` pour n'afficher que les écarts d'un message et `--keep` pour garder les dossiers temporaires.

## Achats de la boutique (`ShopItemBuyRequest`, en cours)

`lo_save::mutate` porte les mutations du profil dont un achat a besoin (`player_profile.py`) : `add_item` /
`new_item` (un identifiant d'objet au-dessus de 99 000 000, le niveau pour un équipement de P.E.T.), `add_ship`,
`add_drone`, `add_ammo`, `item_id` (le `crc32` de Python quand l'objet n'est pas dans la sauvegarde). Tests :
`crates/lo-save/tests/mutate.rs`.

`shop.rs::buy` reprend `Shop.buy` pour les produits dont la livraison est simple :

* munitions (`ammunition_*`) : compteur, `MenuItemStatusCommand` (via `templates::menu_status`), ligne de journal
  `0|LM|ST|BAT|…` (`loot_line`), `InventoryItemUpdatedCommand`, `InventoryItemPack` ;
* ressources du magasin (`resource_*` hors P.E.T., disque de journal, lettres et Chromin) : `add_resource`,
  `resource_msgs` (compteur plus ligne `0|LM|ST|LOT|…`, sauf `NO_TRAITS`).

Sont aussi portés les refus (`pet_gear_shop_limit`, `shop_item_not_found`, `not_enough_<devise>`, `drone_have_max`,
`items_drone_formation_already_in_use`, `items_shop_error_ship_contains_ship`, `dse_ship_not_exist`,
`items_design_already_in_use`), la déduction du prix, l'historique du compte (`ranks::money`, `buy_desc`), `buy_cmd`
(avec `canEquipItemId`/`emptySlotCount` quand l'équipement peut être proposé), les vaisseaux (avec leurs designs en
attente et les compteurs d'Assembly), les drones, les formations, les équipements (emplacements libres, `fits` :
modules de vaisseau, CPU d'emplacement, robot de réparation), les boosters (avec `apply_stats`) et l'achat rapide de
la barre de raccourcis (`MenuActionRequest`, `buy_*` avec `actionType` 1, quantité lue dans le compteur). Après un
achat, la liste de la catégorie est renvoyée — avant la commande d'achat quand une question d'équipement la précède,
comme dans `shop.py` ; les astuces de `tips.py` (premier équipement, deuxième vaisseau) sont envoyées.

`lo_game::world::in_station` (station de la compagnie et zones sûres de `map_layout.py`) donne `docked` : hors d'une
station, l'équipement n'est pas proposé. Les délais de combat et la mort ne sont pas simulés.

Un produit dont la livraison n'est pas encore portée (`None`) ne répond pas et n'est pas débité — le journal dit
« this purchase is not ported yet ». Restent : packages (`package_fit`, `skipped_msg`, `unique_packages`), P.E.T.
(`grant_pet`, `upgrade_hull`, carburant), technologies, abonnements, et les items dont la livraison passe par un
système non porté.

Vérification : `tools/game_diff/compare.py … version,login,ready,buy:<loot>:<n>:<catégorie>:<catégorie>` avec
`--money=<somme>`. Identiques au fork (messages et journal) : `ammunition_laser_lcb-10` ×10, 3
`resource_collectable_luminaflux-alloy`, `drone_flax`, `drone_formation_f-3d-dm`, `ship_defcom` (avec l'astuce du
deuxième vaisseau), `booster_dmg-b02`, `equipment_weapon_laser_lf-1` (avec l'astuce du premier équipement et l'ordre
liste/commande), l'achat rapide `menu:buy_ammunition_laser_lcb-10:1`, et le refus faute d'argent.

## Hangar : équiper et déplacer (`HangarShipMoveItemsRequest`)

`shop.rs::move_items` reprend `Shop.move` pour les emplacements du vaisseau (laser, générateurs, extras, roquettes,
modules), les drones (leurs armes, boucliers et extras, leurs designs) et l'inventaire : règles « un module de chaque
type », « un CPU d'emplacement par configuration », « un robot de réparation », emplacements du client, objets
équipés sur un autre vaisseau, plafond des slots. Les messages suivent `shop.py` : `HangarShipMoveItemsCommand`,
`InventoryItemUpdatedCommand` par objet déplacé, `HangarShipEquipmentCommand`, le paquet des objets de la
configuration, `apply_stats` (vaisseau actif) et les drones de l'espace quand un design change. Le journal
(`hangar <vaisseau> config <n>: … <source> -> <destination>`) est identique.

Pas encore porté (la requête ne répond pas, rien ne bouge) : les emplacements du P.E.T., les résonateurs Xeno, les
QFC et les objets de `particle.py`. La config n'est pas encore changée par les requêtes de configuration
(enregistrer/charger/effacer/importer), ni la vente.

Vérification : `tools/game_diff/compare.py … equipment,hangar_move:<ids>:<source>:<destination>:<config>:<hangar>:<drone>`
— retirer un laser, le remettre, et le déplacer sur un drone donnent les mêmes messages que le fork.

## Hangar : vendre (`HangarShipSellItemRequest`)

`shop.rs::sell` reprend `Shop.sell` : un objet de l'inventaire (jamais équipé, jamais loué, pas en cours d'amélioration,
pas un QFC) ou des munitions ; tout ou rien, `InventoryItemRemovedCommand` ou compteur d'armes, historique du compte
(`ranks::sell_desc`), `HangarShipSellItemCommand` puis les messages d'argent. `sale_value` / `ref_value` suivent
`shop.py` : valeur « selling » du client, valeur fixe des vaisseaux, prix de la boutique ou valeur de référence
au plus fort objet uridium de la table, multipliés par `sale_ratio`. Les textes de refus sans clé client (`REASONS`)
sont portés en anglais et en turc (`reason`, `raw_msg`).

`shop.rs::sell_drone` vend un drone (`HangarShipSellDroneRequest`) : valeur du client ou prix du dernier drone de sa
série, objets et design rendus à l'inventaire dans tous les vaisseaux, puis message de vente, drones, équipement,
mises à jour d'objets et `apply_stats`, comme `shop.py`.

Vérification : `tools/game_diff/compare.py … buy:equipment_weapon_laser_lf-1:1:laser:laser,sell:@last:1`,
`… buy:ammunition_laser_lcb-10:100:…,sell:@last:50` et `… buy:drone_flax:1:drone:drone,sell_drone:1` — ventes
identiques (messages et journal). L'étape `@last` du sonde rejoue l'identifiant du dernier objet annoncé.

## Hangar : liste (`HangarListRequest`)

`shop.rs` et la session reprennent `Shop.handle` pour `HangarListRequest` : les objets montés au-delà de leurs
emplacements (configuration invisible pour le client) repassent à l'inventaire avant la liste (journal
`hangar: N items without a slot moved to the inventory`), puis la liste de la boutique des vaisseaux part au
premier appel de la session (`sent_lists`, par session) avant `HangarShipsCommand`. Vérification :
`tools/game_diff … "version,login,ready,hangar,hangar"` — 2 messages/7 590 octets puis 1/1 277, identiques au fork.

## Hangar : configurations (`Clear` / `Save` / `Load` / `Import`)

* `HangarShipClearConfigRequest` : la configuration vidée par `move` (vaisseau, drones et P.E.T. de cette config), puis
  `HangarShipClearConfigCommand`.
* `HangarShipSaveConfigRequest` : `saved_config`, `saved_drone_config`, `saved_drone_design` et (si un P.E.T. existe)
  `saved_pet_config` sont recopiés de la configuration courante.
* `HangarShipLoadConfigRequest` : les emplacements du vaisseau sont d'abord vidés, puis le relevé est remis en place —
  les objets vendus, sur un autre vaisseau ou déjà utilisés dans cette configuration sont comptés comme manquants
  (`incomplete_load`), drones, designs et P.E.T. compris ; messages `HangarShipLoadConfigCommand`,
  `HangarShipEquipmentCommand`, mises à jour des objets touchés, `apply_stats` et drones de l'espace pour le vaisseau
  actif.
* `HangarShipImportConfigRequest` : tout ce qui est équipé sur le vaisseau d'origine passe sur le vaisseau cible (les
  anciens objets de la cible et ceux qui ne peuvent pas s'y monter restent dans l'inventaire), configurations,
  drones et designs compris ; message `MessageCommand` (`transfer_inventory`) s'il y a des objets écartés. L'import
  est refusé si un QFC, un objet de `particle.py` ou un P.E.T. est en jeu (ces systèmes ne sont pas portés).

Les trois premières sont refusées hors d'une station (`docked`). Vérification : `tools/game_diff/compare.py …
equipment,config_save:0,config_clear:0:0,config_load:0,equipment` — messages et journal identiques au fork.

## Réponses enregistrées (`TEMPLATE.response`)

`Templates::response` reprend `TEMPLATE.response` : parmi les réponses enregistrées de `data/defaults/responses.json`
(seulement les huit requêtes de `USED_RESPONSES`), la plus proche de la requête est choisie ; si les champs qui
diffèrent ne sont pas uniquement de pagination (`startIndex`, `page`, `start`, `newsInfo`), il n'y a pas de réponse.
`CommandCenterGetDontShowRequest` l'utilise : `CommandCenterDontShowInfoCommand` avec `inspected` forcé à vrai
(`no_popups`). Vérification : `tools/game_diff … "version,login,ready,dontshow_get"` — réponse identique (6 octets,
`{"inspected": true}`) et même ligne `recorded reply: …`.

## Requêtes silencieuses (`SILENT`)

`TrackVariableRequest`, `PerformanceTrackingSendInfoRequest`, `ProActionBarOpenStateChangeRequest`,
`QuestGiverWindowClosedRequest` et `CommandCenterUpdateDontShowRequest` ne reçoivent ni réponse ni ligne
`unanswered`, comme le fork (`SILENT`). Vérification : `tools/game_diff … "version,login,ready,track,probar,
quest_closed,dontshow"` — mêmes lignes de journal, aucune réponse.

## Centre de commandement (`CommandCenterNewsClickedRequest`, `CommandCenterNewsInfoRequest`)

Un clic sur une nouvelle incrémente `news_read` (sans réponse ni journal) ; `CommandCenterNewsInfoRequest` renvoie
`CommandCenterInfoCommand` avec les compteurs des nouvelles demandées (`CommandCenterNewsModule`), et le journal
`Command Center: N news` compte les nouvelles de la requête. Vérification : `tools/game_diff … "version,login,
ready,news_click:1,news_click:1,news_click:abc,news_info:1,news_info:abc,news_info:1:abc"` — trois réponses
identiques octet pour octet et même `news_read` (`{"1": 2, "abc": 1}`).

## Carnet de bord et historique (`LogbookDataListRequest`, `BalanceInfoListRequest`)

`ranks::logbook` renvoie les entrées du carnet (`LogbookDataCommand`, 12 par page depuis `startIndex`) et
`ranks::balance` l'historique du compte (`BalanceInfoCommand`, 50 par page, `pageCount`, descriptions corrigées par
`DESC_FIX`), comme `ranks.py`. Vérification : `tools/game_diff … "version,login,ready,buy:<munitions>,balance:1,
logbook:0"` — `LogbookDataListCommand` identique octet pour octet, `BalanceInfoListCommand` identique à
l'horodatage près.

## Réinitialisation des touches (`ResetSettingsRequest`)

Settings > Keyboard > Reset : les touches du seed de la connexion (`UserKeyBindingsUpdate.changedKeyBindings`) sont
recopiées dans `key_bindings`, le journal écrit `profile written: ResetSettingsRequest`, sans réponse.
Vérification : `tools/game_diff … "version,login,ready,reset_settings"` — même journal et mêmes 25 touches des deux
côtés.

## Fenêtres et sortie (`UIButtonTriggerRequest`, `LogoutCancelRequest`)

`UIButtonTriggerRequest { itemId }` : une fenêtre ordinaire ne reçoit pas de réponse (le fork ne répond qu'à la
fenêtre de saut `ship_warp` et à Plutus ; la notification doublée au démarrage est filtrée par
`social.last_window`). `itemId = "logout"` lance le décompte de sortie (Premium : 5 s) : `exit: in 5.0 s`, puis
`0|l` et la fermeture de la connexion. `LogoutCancelRequest` annule le décompte s'il tourne (journal
`exit cancelled`) et envoie toujours `0|t` (`-> exit cancelled`). Vérification : `tools/game_diff … "version,login,
ready,button:settings,logout_cancel,logout,wait:7"` — mêmes lignes de journal, `0|t` et `0|l` reçus, et déconnexion
5 s après `logout` des deux côtés.

## Fiche du pilote, renommage (`InternalPilotBioUpdateUserNameRequest`)

`rename` reprend `game.rename` : nom de 4 à 20 caractères, caractères interdits (`<>@+'"&%;/\?|` et espace), `--`,
contrôles, noms interdits (liste de `clan.is_banned`, chiffres repliés en lettres), nom d'un autre joueur ou membre de
clan (personne d'autre en solo), puis le délai de 48 h si `clan_cooldown` est actif. Succès : nom écrit, date
enregistrée, tchat mis à jour, `change_pilotname_success` ; refus : texte brut anglais de `REASONS` pour
`name_banned`/`name_cooldown` (avec la date du dernier changement) ou `BaseStackCommand` pour les autres. Le texte
turc suivra avec la langue du tchat. Vérification : `tools/game_diff … "version,login,ready,rename:ab,
rename:admin,rename:NewName,rename:SecondName"` — quatre réponses identiques octet pour octet et mêmes lignes de
journal.

## Enchères, liste (`AuctionListRequest`)

`auction.rs` reprend la liste : 87 lots de `social.json` dans l'ordre, `AuctionDataCommand` par lot (prix
d'achat immédiat, prix unitaire des drones selon ceux possédés, groupe, quantité, type), les trois compteurs de
période (heure/jour/semaine, UTC), l'historique et les offres du joueur (vides sans offre), la liste des lots déjà
possédés exclue, puis `GetNamFlagCommand`. Les rivaux virtuels sont hors jeu par défaut (réglage 0). Non portés :
placer une offre, l'achat immédiat, le règlement des périodes et les rivaux. Vérification : `tools/game_diff …
"version,login,ready,auction_list"` — `AuctionListCommand` identique octet pour octet hors compteurs de période
(tolérance de 120 s ajoutée à l'outil), `GetNamFlagCommand` identique.

## Enchères, achat immédiat (`AuctionQuickBuyRequest`)

`auction.rs::quick` reprend `Auction.quick` : lot invalide ou sans achat immédiat (`auction_buy_instant_invalid`), lot
déjà possédé, uridium insuffisant (`not_enough_uridium`), sinon débit de l'uridium, offre en cours retirée et
remboursée (`auction_bookMoneyBack`), journal `auction instant buy: …`, réponse `AuctionQuickBuyCommand`, liste des
lots, monnaies et récompense du lot (`shop.reward`). Vérification : `tools/game_diff … "version,login,ready,
auction_quick:hour:ammunition_laser_mcb-25,auction_bid:hour:ammunition_laser_mcb-50:20000,
auction_quick:hour:ammunition_laser_mcb-50,auction_quick:week:nope,auction_list" --money=500000` — les 27 messages
qui suivent la première requête sont identiques octet pour octet (hors compteurs de période).

## Enchères, offres (`AuctionBidRequest`)

`auction.rs::bid` reprend `Auction.bid` avec les rivaux virtuels hors jeu : lot inconnu (`auction_error_generic`),
lot déjà possédé (`drone_have_max`/`items_shop_error_ship_contains_ship`), offre sous le minimum ou sous la
dernière offre (`auction_bid_minBid_not_reached` avec le pas formaté), crédits insuffisants ; une offre acceptée
débite la différence (`inventory.spend`), enregistre `auction.bids` (offre, fin de période, heure), journalise
`auction bid: …` et renvoie `AuctionBidCommand`, la liste (avec `myBidList`) et les monnaies. Non portés : offre
rivale, achat immédiat, règlement des périodes. Vérification : `tools/game_diff … "version,login,ready,
auction_bid:hour:ammunition_laser_mcb-25:20000,auction_bid:hour:ammunition_laser_mcb-25:25000,auction_list"
--money=500000` — cinq réponses identiques octet pour octet hors compteurs de période.

## Enchères, confirmation par courrier (`GetNamFIagRequest`, `UpdateNamFIagRequest`, `AuctionTestRequest`)

Le réglage « messages de confirmation » est lu et écrit dans `profile.auction.confirm_mail`
(`GetNamFlagCommand {open}`, `UpdateNamFIagCommand {open, success}`) et la requête de test répond
`AuctionTestCommand {args: []}` ; le reste de `auction.py` (lots, enchères, achat immédiat, paiement) n'est pas porté.
Vérification : `tools/game_diff … "version,login,ready,namflag_get,namflag_set:1,namflag_get,namflag_set:0,
namflag_get,auction_test"` — six réponses identiques octet pour octet et mêmes lignes de journal.

## Quêtes, accepter et annuler (`QuestAcceptRequest`, `QuestCancelRequest`)

Loin du donneur, `QuestAcceptRequest` journalise `quest not taken: far from the quest giver (id)` et renvoie le texte
`msg_maybe_quest_at_nyx` avec la liste des quêtes (label `quest: far away`), comme le fork. Près du donneur,
`lo_game::quest::Quests::accept` suit `quest.py` : état et place libre, visibilité, une seule quête de minerai du
même type, valeurs `_bas`/`_donem`/`_accept`, puis `QuestInitializationCommand`, liste, marques et événements
`level`/`map`. `QuestCancelRequest` retire la quête active avec ses marques (`quest cancelled: id`,
`QuestCancelledCommand`, liste) ; sans quête en cours, rien n'est envoyé (journal `quest: cancel (0 messages, 0
bytes)`).

`lo_game::quest::Quests::event` porte la progression et la fin de quête : `advance_with` avec le `matches` de
`quest.py` (conditions ON_MAP/MISCELLANEOUS/COORDINATES, endurance, dégâts, quêteur, barre d'objets, assets,
Skylab, PvP), `complete` (période, meilleur temps/score, `done`, titre, carnet de bord, multiplicateur QR-01/NQR-B01
sauf uridium et jours Premium, récompenses par `shop.reward`), puis `QuestCompleted` revient au bus (`ranks.event`
`quest` et succès). `broken` applique les restrictions (mort, joueur/compagnie/alien interdits, munitions, plafond
de dégâts avec envoi intermédiaire limité à une seconde) et `fail` retire la quête, ses marques et la liste
(`QuestFailedCommand`). `tick`, appelé toutes les 5 s par la session, ferme les quêtes d'un événement fini, celles
d'un hebdomadaire de plus de 14 jours ou d'une durée écoulée, met à jour l'affichage du temps (`HASTE`) et
rafraîchit la liste quand les offres changent. Vérification : `cargo test -p lo-game --test quest_engine`
(acceptation, événement du donneur, récompense, annulation, quête inconnue, restriction de mort) et
`tools/game_diff … "version,login,ready,quest_accept:2,quest_cancel:2,quest_accept:999999"` — messages identiques
octet pour octet et mêmes lignes de journal. Restent : événement `asset` à l'arrivée sur un objet de station et
`quest_state_events` après acceptation (objet dans la barre, niveaux Skylab). Tant que la fenêtre de l'Apotheosis
est ouverte, le journal du fork contient en plus `Kristallon Apotheosis: collection started` (`apotheosis.ensure`,
module non porté) : les messages des deux côtés restent identiques. Avec `--event none`, l'état des événements de
la queue enregistrée (score d'Infiltration, score de Capture the Beacon, assets d'arène Team Deathmatch/Sector
Control) et le bloc d'état de la connexion sont filtrés par le calendrier : `tools/game_diff … --event=none`
compare **363 / 363** messages identiques (le journal ne diffère que par le décalage d'une ligne du fork).

## Assets, P.E.T. et donneur de quêtes (`MapAssetActivationRequest`, `PetRequest`, `PetGearActivationRequest`, `QuestGiverApproachedRequest`)

Sans Clan Battle Station, l'activation d'un asset ne répond pas (comme le fork hors CBS) ; sans P.E.T., les deux
requêtes P.E.T. reviennent sans un mot ; loin du donneur de quêtes (`questGiverId` différent), la liste des quêtes
est renvoyée (`QuestListCommand`, journal `quest giver`). Vérification : `tools/game_diff … "version,login,ready,
map_asset:123,pet_request:1,pet_request:6,pet_gear:3,quest_giver:1"` — aucun message pour les trois premières,
`QuestListCommand` identique octet pour octet et même journal.

## Achat automatique de munitions (`HangarShipAutoBuyCpuAmmoRequest`)

`shop.auto_buy_ammo` est repris : le CPU doit être un `auto_pickup` de type laser ou roquette
(ALB-X/RB-X/FB-X), la munition du bon préfixe et vendue (`shop.price`) ; le choix est écrit dans
`profile.auto_buy_ammo[loot]`, journalisé `auto-buy: … -> …`, et la réponse `HangarShipAutoBuyCpuAmmoCommand`
donne `result` 1/0, l'identifiant du CPU, la munition et `eqt_error_generic` en cas de refus. Vérification :
`tools/game_diff … "version,login,ready,auto_buy_ammo:0:ammunition_laser_lcb-10,auto_buy_ammo:98780930:
ammunition_laser_lcb-10"` (refus) et `… "buy:equipment_extra_cpu_alb-x:1:extra:extra,
auto_buy_ammo:@last:ammunition_laser_lcb-10" --money=1000000` (succès) — réponses et journaux identiques.

## Monde, refus silencieux (`CollectBoxRequest`, `HarvestRequest`, `AttackLaserRequest`, `AttackRocketRequest`)

Pour un hash de boîte inconnu, un hash de minerai inconnu (ou une boîte passée à `harvest`), une cible inconnue
ou amicale, le fork revient **sans un mot** : c'est ce que fait la session ; un vrai objet ou une cible hostile
écrit une ligne « not ported yet » et ne répond pas (collecte, récolte et combat non portés). Vérification :
`tools/game_diff … "version,login,ready,collect_box:nope,harvest:nope,attack_laser:999,attack_rocket_req:999"` —
mêmes lignes de requête, aucune réponse ni ligne de plus.

## Écran de mort, réparation (`KillScreenRepairRequest`)

Le vaisseau n'étant jamais détruit (pas de combat), la requête retombe sur le retour silencieux du fork
(`if not self.hero_dead: return`) : aucune réponse, aucune ligne de journal. L'écran de mort, les offres de
réparation et leurs prix suivront avec le combat. Vérification : `tools/game_diff … "version,login,ready,
kill_repair:1,kill_repair:2"` — mêmes lignes de requête, aucune réponse.

## Portails et attaque, arrêt (`JumpRequest`, `AttackAbortLaserRequest`)

Sans portail à proximité, `JumpRequest` renvoie le texte du fork `jumpgate_failed_no_gate` et journalise
`no jump: not near a portal` (le saut lui-même dépend des portails et changements de carte, non portés).
`AttackAbortLaserRequest` envoie `AttackAbortLaserCommand {uid}` comme le fork (aucune attaque en cours ici).
Vérification : `tools/game_diff … "version,login,ready,jump,attack_abort,attack_abort"` — message et journal
identiques.

## Radiation hors carte (`world.radiation_tick`)

Sortir des limites de la carte (`0 ≤ x ≤ map_w`, `0 ≤ y ≤ map_h`) entre en zone de radiation : le beacon passe
`inRadiationZone`, le client reçoit `msg_radiation_warning`, puis chaque seconde 1 % des PV maximaux à la coque
(le bouclier n'absorbe pas), montant jusqu'à 5 % (`radiation_percent`/`radiation_increase_sec`) et multiplié par
le réglage `radiation` du panneau. Le client reçoit l'`AttackHitCommand` de type 3 (radiation, attaquant 0) ;
à zéro PV la mort a la radiation pour cause (`counters.death_by_radiation`). Revenir dans la carte journalise
`left the radiation zone` et renvoie le beacon. Vérification : `cargo test -p lo-game radiation` (montée et
plafond), `cargo test -p lo-world radiation` (coque, mort et cause) ; le scénario réseau ne sort pas des limites.

## Réparation immédiate (`InstantRepairRequest`)

Les assets de carte (stations de réparation) ne sont pas portés : la requête tombe donc sur le refus du fork
`no instant repair: repair station not nearby`, sans réponse. La réparation réelle (coupons, PV, texte
`repair_voucher_used`, asset cliqué) suivra avec les assets. Vérification : `tools/game_diff … "version,login,
ready,instant_repair:1"` — mêmes lignes de journal, aucune réponse.

## Vente de minerai (`TradeSellOreRequest`)

Le refus suit `sell_ore` : pas de station, minerai inconnu, quantité nulle ou supérieure à la soute →
`no sale: type T xN (held H, at the station True/False)`, sans réponse. La vente elle-même (retrait du minerai,
crédits, `AttributeOreCountUpdateCommand`, paquet des minerais, quête `sell`) n'est pas portée et reste sans
réponse. Vérification : `tools/game_diff … "version,login,ready,sell_ore:1:10,sell_ore:1:0,sell_ore:99:5"` —
mêmes lignes de journal, aucune réponse.

## Arbre de compétences (`SkillTreeListRequest`, `ConvertResearchPointsRequest`, `UpLevelSkillTreeRequest`, `ResetSkillTreeRequest`)

`skill_tree.rs` reprend la liste (`SkillTreeListCommand` : niveaux, prix de réinitialisation, points, disques, coût du
prochain point), la conversion des disques (un point, `converted`), le passage au niveau supérieur (refus : compétence
inconnue, niveau maximum, prérequis, points, crédits, Seprom — textes `research_points`, `prerequisite`,
`not_enough_credits`, `tf_message_not_enough_seprom`) et la réinitialisation (prix en uridium, points rendus,
`money_msgs`, `apply_stats`, bouclier). Non portés : le succès du passage de niveau (dépense des points/crédits/Seprom
du Skylab) laisse la requête sans réponse, et les disques de portail (`galaxy_gates.py`) qui alimentent la conversion.
Vérification : `tools/game_diff … "version,login,ready,skill_list,skill_convert,skill_up:0,skill_up:999,skill_reset"`
et `… "skill_up:1,skill_up:8,skill_up:5b"` — réponses et journaux identiques octet pour octet.

## Raffinerie, prix (`TradeRequest`)

`World::trade_info` reprend `trade_info` : prix des minerais (`items.json ores.prices`, base + honneur/diviseur,
plafond, multiplicateur `ore_price`), `OreTradeInfoCommand` avec les huit prix, `palladiumExchangeRate -1`,
`type` 1 à la station sinon 0. Non portés : le marchand isolé de 5-2 (pirate), le P.E.T. cargo et le drone HM-7.
Vérification : `tools/game_diff … "version,login,ready,trade"` — `OreTradeInfoCommand` identique octet pour octet ;
le type 1 (à la station) et les traders P.E.T./drone restent à comparer.

## Ciblage (`ShipSelectRequest`)

Sélectionner un alien vivant pose la cible et renvoie `ShipSelectionCommand` (`shipType` du modèle ou `npc_id`,
bouclier et points de vie actuels, `shieldMax` = définition + 1 quand il y a un bouclier), puis l'indice d'attaque
(`tips.py` type 19, une seule fois) s'il n'est pas amical ; une cible inconnue ne répond pas. Les entités de carte,
le P.E.T. et les autres joueurs ne sont pas portés. Vérification : `tools/game_diff … "version,login,ready,
ship_select:150300001,ship_select:150300001,ship_select:999"` — quatre messages identiques octet pour octet et même
ligne `hint: 19` ; la cible inconnue ne répond pas.

## Fiche du pilote, carte (`InternalPilotBioRequest`)

La carte enregistrée (`Templates.response`) est fusionnée avec les champs enregistrés de `pilot_bio` et le rang du
pilote (nom, id, rang, points de classement, date d'inscription `created.0`, temps de jeu en heures, clan vide) ;
le temps passé est reporté dans `play_sec` (`play_time`, une fois par session). Vérification :
`tools/game_diff … "version,login,ready,bio_card,bio_status:Hello,bio_card"` — deux cartes identiques octet pour
octet (621 et 626 octets, le statut dans la seconde).

## Fiche du pilote, champs (`InternalPilotBioUpdateRequest`, `InternalPilotBioUpdateStatusRequest`)

Les champs enregistrés de la fiche (pays, ville, intérêt, contact, sexe, âge, date, réglages de confidentialité) sont
recopiés dans `pilot_bio` sans `userId`, le texte de statut existant est conservé, et la réponse est
`InternalPilotBioUpdateResultsCommand {success: true, baseStackCommand: null}` ; le statut s'écrit à part
(`InternalPilotBioUpdateStatusRequest`, 200 caractères). Vérification : `tools/game_diff … "version,login,ready,
bio_status:Hello there,bio_update,bio_status:Second"` — trois réponses identiques et même `pilot_bio`.

## Tchat, authentification (`ChatAuthenticateUserRequest`)

La requête transmet l'endpoint et la langue au serveur de tchat (`lo-chat`) ; elle ne reçoit pas de réponse et le
journal du tchat écrit `chat: unknown endpoint <id>` pour un endpoint que le client n'a pas ouvert, comme le fork.
Vérification : `tools/game_diff … "version,login,ready,chat_auth:ep_1:en,chat_auth:ep_1:tr"` — aucune réponse et
mêmes lignes ; les codecs, la poignée de main et les salons sont couverts par `cargo test -p lo-chat`.

## Contacts (`contacts.py`)

`contacts.rs` reprend la liste des contacts (lignes par nom avec `fake_id` du client, types de contact), les filtres
(`ContactListSettingsModule`), « bloquer toutes les invitations » (module + fenêtre de confirmation), la liste de
l'onglet contacts (`ContactListRequest`) et les demandes (`ContactRequest` : en solo il n'y a personne d'autre, la
demande échoue, le blocage et le déblocage modifient les listes et `refresh` envoie les ajouts/retraits). La liste de
connexion (`ContactListInitializationCommand`) est reconstruite depuis le profil. Vérification : `tools/game_diff …
"version,login,ready,contact_filters,contact_block:1,contact_block:0,contact_list:0,contact_request:0:Other,
contact_request:5:Other,contact_request:6:Other,contact_list:0"` — liste de connexion, filtres, liste, blocage et
déblocage identiques, profils identiques.

Entre joueurs (`lo-net/src/contacts.rs`) : la liste montre les pilotes du serveur (en ligne, carte, niveau, clan et relation
entre les clans) et les autres membres du clan ; une demande, une réponse, un retrait ou un blocage change aussi la liste de
l'autre pilote, par sa session s'il joue, dans sa sauvegarde sinon. Une boucle de 2 s suit qui se connecte et où. Les bots ont
leurs propres listes : ils répondent aux demandes et en font (`lo-bots/src/society/friends.rs`). Vérification :
`tools/contacts_diff/compare.py` (trois joueurs, toutes les demandes, les refus, un clan, un départ et un retour) et
`crates/lo-bots/tests/society.rs` pour les bots.

## Banque d'uridium (`UridiumBankClaimRequest`)

`bank.rs` reprend `bank.py` : `UridiumBankInfoCommand` (maximum, valeur, prix en crédits au-delà du minimum,
`secondsLeft -1`) remplace le message enregistré à la connexion, et la requête achète l'accumulation —
crédits débités, uridium ajouté (historique `title_uridium_bank`), banque remise à zéro, `money_msgs` puis l'état —
ou refuse avec `Uridium Bank: could not claim (accumulated N, credits N / N)`. Vérification :
`tools/game_diff … "version,login,ready,bank"` (refus, 23 octets) et `… "bank,bank" --bank=1500 --money=1000000`
(achat 4 messages/170 octets puis refus) — journaux identiques, profil identique (850 000 crédits, 1 001 500 U,
banque 0). L'accumulation (`BANK.accrue`) vit dans `Profile.gain`, appelé par les quêtes, le monde et les portails, non portés ;
les récompenses de boutique (`PAY_CURRENCY`) ne l'alimentent pas, comme le fork.

## Messagerie, lecture (`UserMessageInitRequest`, `UserMessageGetTargetRequest`, `UserMessageInboxListRequest`, `UserMessageOutboxListRequest`, `BlackListGetRequest`)

`mail.rs` reprend `Mail.info` (champs communs, pièces jointes `LootModule`, `isReceived` 0/1/2, les quatre types
d'expéditeur), `init_cmd` (compteurs, limite de notes Premium), `box` (15 par page depuis `startIndex`), les
conditions d'envoi (`UserMessageTargetInfoCommand`) et la liste noire (`BlackListGetCommand`). Suppression (page de
la boîte renvoyée), statut lu/non lu, notes (liste, ajout avec la limite Premium et son texte à argument, mise à
jour, suppression), liste noire (ajout/suppression), envoi (à soi-même en solo : sujet 3-50, texte 5-5000,
destinataire, puis message sortant + notification) et récupération des pièces jointes (via `shop.reward`) sont
portés. `mail.py` est complet. Vérification : `tools/game_diff … "version,login,ready,mail_init,mail_targets,mail_inbox:0,mail_inbox:15,
mail_outbox:0,blacklist,note_list,note_add,note_update:1,note_delete:1,note_list,blacklist_add:42,blacklist,
blacklist_add:1,blacklist_del:42,blacklist,mail_read:1,mail_inbox:0,mail_delete:1,mail_inbox:0,mail_send:Tester:
A subject:Hello there,mail_send:Other:A subject:Hello there,mail_send:Tester:ab:Hello there,mail_send:Tester:
A subject:hey,mail_loot:1"` — toutes les réponses identiques, horodatages mis à part ; la récupération réelle
d'une pièce jointe reste à comparer (aucun message avec pièces jointes dans le profil de test).

## Blocage des invitations (`GroupInvitationBlockToggleRequest`)

Le profil bascule `invite_block` à chaque requête et la réponse est `InvitationBlockModule {active}`, journal
`group invitation block`. Vérification : `tools/game_diff … "version,login,ready,invite_block,invite_block,
invite_block"` — quatre modules identiques (`false`, `true`, `false`, `true`, celui de la connexion compris) et même
`invite_block` final.

## Récompenses de classement (`RankRewardRequest`) et bons (`EvoucherHistoryListRequest`)

`rankings.rs` reprend `rankings.reward` (table `data/ranking_rewards.json`, `RankRewardCommand` avec la plage et ses
`RewardModule`/`RewardTitleModule`, titre de l'ensemble du mois par `set_title`). Comme les imports de `game.py`, les
tables des événements sont enregistrées : type 3 (`galactic_strife.py` : jalons fixes puis tous les `milestone_step`),
type 5 (`mimesis.py` : édition du mois, design et titres échangés) et type 12 (`title_hunt.py`, table du client) ;
le type 4 n'a pas de table dans le fork, la requête reste donc `unanswered`.
`EvoucherHistoryListRequest` renvoie la liste vide (`EvoucherHistoryListCommand`), comme le fork (aucun décodage de
code en local). Vérification : `tools/game_diff … "version,login,ready,rank_reward:2:1,rank_reward:3:750,rank_reward:3:2000,
rank_reward:5:1,rank_reward:7:1,rank_reward:9:1,rank_reward:12:1,rank_reward:2:999999,rank_reward:4:1,evoucher"` —
toutes les `RankRewardCommand` identiques octet pour octet (types 2, 3, 5, 7, 9, 12, y compris les lignes générées
après le dernier jalon), même envoi vide pour une plage absente, même `unanswered` pour le type 4, et même bon vide.

## Barres de raccourcis (`SlotBarConfigSetRequest`)

`Profile::slot_bar_set` reprend `slot_bar_set` : un objet lâché sur une barre (échange si l'emplacement est pris, retrait
sans cible), les barres Premium créées au besoin, `shortcuts` initialisé depuis les barres du modèle ; la réponse est
`MenuInitializationCommand` reconstruit par `patch_template` (journal `shortcut bar`). Au démarrage du monde, les
munitions par défaut du canon à particules et du Singularity Drive (`selected.slug`, `selected.gsp`, comme
`particle.Shot.__init__`) sont posées, sinon le menu renvoyé différait. Les événements de quête `slot_bar` ne sont pas
portés. Vérification : `tools/game_diff … "version,login,ready,slotbar:<objet>:standardSlotBar:1:standardSlotBar:2,
slotbar:<objet>:standardSlotBar:1::,slotbar:x:standardSlotBar:1:nope:3"` — trois `MenuInitializationCommand`
identiques octet pour octet (604 006 octets), même `shortcuts` et même `selected` ; la barre invalide ne répond pas.

## Fenêtre déplacée (`UIWindowUpdateRequest`, `game.py`)

La branche de `game.py` passe par `profile.apply` (journal `profile written: UIWindowUpdateRequest`), puis
`windows.opened` (bouton de paiement) et `extra.window_update` (fenêtres d'événement), non portés et sans effet sur
une fenêtre ordinaire. Vérification : `tools/game_diff … "version,login,ready,window_update:settings:0,
window_update:settings:1"` — même journal et même élément `ui`.

## Fenêtre déplacée (`UIWindowUpdateRequest`)

`settings_requests::apply` écrit les champs de `WINDOW_KEYS` (position, taille, maximisé) dans l'élément de
`profile.ui.featureBars` dont l'`itemId` correspond, journalise `profile written: UIWindowUpdateRequest` et ne
répond pas. Restent `windows.opened` (bouton de paiement) et `extra.window_update` (fenêtres d'événement).
Vérification : `tools/game_diff … "version,login,ready,window_update:settings:0,window_update:settings:1"` —
même élément `ui` des deux côtés (`posX 10`, `posY 20`, `800x600`, maximisé) et même journal.

## Privilège d'une quête (`QuestPrivilegeRequest`)

`QuestPrivilegeCommand {questId}` est renvoyé sans journal, comme `send(..., quiet=True)`. Vérification :
`tools/game_diff … "version,login,ready,quest_privilege:2,quest_privilege:999999"` — deux réponses identiques.

## Calendrier de connexion (`DailyLoginRewardDayRequest`, `DailyLoginClaimTodayRequest`)

`DailyLoginRewardDayRequest` renvoie l'état du calendrier (`DailyLoginRewardDayCommand`, `login_calendar::fields`) ;
`DailyLoginClaimTodayRequest` donne la récompense du jour (`data/daily_login.json`, mois de `login_set`) par
`shop.reward` (plus la récompense Premium le dernier jour), avance `daily_login`, journalise
`daily login: day N reward …` et renvoie `DailyLoginClaimTodayCommand {err, claimed, day}` suivi des messages de la
récompense et du nouvel état ; un second appel le même jour répond `already_claimed`. Vérification :
`tools/game_diff … "version,login,ready,daily_info,daily_claim,daily_claim,daily_info"` — mêmes
`DailyLoginClaimTodayCommand`, mêmes mises à jour d'inventaire et même ligne `0|LM|ST|LOT|resource_collectable_
darksilver-coin|3`, même `daily_login` ; `nextMonthSeconds` suit l'heure de l'exécution.

## Détail d'une quête (`QuestInfoRequest`)

`Quests::info` reprend `quest.info` : la définition de la quête (`QuestDefinitionModule` avec l'état des conditions)
et le meilleur temps du défi (`QuestChallengeRatingModule` : une seule ligne, première place, nom du pilote), ou une
liste vide pour un identifiant inconnu ; envoi silencieux. Vérification : `tools/game_diff … "version,login,ready,
quest_info:2,quest_info:20000,quest_info:999999"` — deux `QuestInfoCommand` identiques octet pour octet, aucune
réponse pour l'identifiant inconnu.

## Liste des quêtes (`QuestSettingsRequest`, `QuestListRequest`)

`QuestSettingsRequest` écrit le module `questSettingsModule` du profil (comme les autres réglages) puis envoie
`QuestListCommand` ; `QuestListRequest` renvoie la même liste. L'envoi est silencieux (aucune ligne `->`), comme
`send(..., quiet=True)` du fork. Vérification : `tools/game_diff … "version,login,ready,quest_settings,quest_list"` —
les trois `QuestListCommand` (connexion + deux réponses) sont identiques octet pour octet, le module du profil est
identique, et aucune ligne de journal n'est ajoutée. L'inventaire `PARITY.md` rattrape aussi les noms des tuples
`name in (...)` (`tools/parity/gen.py`), d'où 4 requêtes de plus.

## Réglages d'affichage (`DisplaySettingsRequest`)

Le module `displaySettingsModule` est écrit par `settings_requests::apply`, puis le paquet des barres de raccourcis
est reconstruit (`MenuInitializationCommand` adapté au profil, journal `UI: shortcut bars`), comme `game.py` ;
l'appel d'achèvement `display` n'envoie aucun message dans le fork. Vérification : `tools/game_diff …
"version,login,ready,display_settings:0,display_settings:1"` — les trois `MenuInitializationCommand` (connexion et
deux réponses) sont identiques octet pour octet.

## Réglages du client (`GameplaySettingsRequest`, `AudioSettingsRequest`, `QualitySettingsRequest`, `WindowSettingsRequest`)

`settings_requests::apply` reprend la branche `SETTINGS_REQUESTS` de `Profile.apply` : le module de la requête est
recopié dans `profile.settings` (les clés `_` exclues), `notSet` repasse à faux, et pour la fenêtre `minimapScale`
devient `minmapScale` (l'orthographe du module) sans effacer l'ancienne clé, comme le fork. Le journal écrit
`profile written: <requête>` et il n'y a pas de réponse. Restent `DisplaySettingsRequest` (succès `display` et
`MenuInitializationCommand` des barres), `QuestSettingsRequest` (liste des quêtes), `ResetSettingsRequest` (touches du
`schema`/seed) et `UIWindowUpdateRequest` (fenêtres).

Vérification : `tools/game_diff … "version,login,ready,settings:Gameplay,settings:Audio,settings:Quality,settings:Window"`
— mêmes lignes de journal et mêmes modules dans les deux profils (comparés après `--keep`).

## Fenêtres d'aide (`HintWindowClosedRequest`)

Une aide fermée par le joueur ne revient pas à la connexion : `HintWindowClosedRequest { closedWindow, wasOpenedFromArchive }`
ajoute la valeur de `content` à `hints_closed` du profil (sauf si elle vient de l'archive) et ne répond pas, comme le
fork. Vérification : `tools/game_diff … "version,login,ready,hint:4,hint:4,hint:7:archive"` — mêmes lignes de journal,
aucune réponse, et `hints_closed` vaut `[4]` des deux côtés (le 7 de l'archive n'est pas enregistré).

## Protocole texte (`LegacyModule`)

`legacy_protocol.parse` découpe le champ `message` (`S|CFG|2|1|c` → clé `S|CFG`, morceaux) ; la session traite :

* `S|CFG|n` : `shop.rs::switch_config` (voir ci-dessous), réponse « config switch » ;
* `AEQ|1|0` : `auto_equip` du profil, sans réponse (réglage « Auto-equip new items » du client) ;
* `LF|c` : aucune réponse, comme le fork (envoyé à chaque connexion) ;
* `JCPU|GET` avec un AJP-01 équipé : `combat_items::jcpu_list` (liste `0|A|JCPU|I|prix|cartes;…;`, prix par source
  et destination ou forfait, verrou de niveau ou de X-1 ennemie, uridium insuffisant) et `vouchers_msg`
  (`0|A|JV|n`), note « advanced jump list » ; sans AJP, aucune réponse ni journal, comme le fork ;
* `i|<id>` : `world.info_request`, porté par `MapCmd::ShowAlien` ; si l'alien est en vue et jamais montré, la
  carte renvoie son `ShipCreateCommand` et son `MoveCommand` et le marque visible pour ce joueur ; s'il était
  déjà visible, le seul `ShipCreateCommand`. Comparaison `game_diff` encore à faire (il faut capturer l'id d'un
  alien dans la sonde) ;
* toute autre clé : la ligne `unanswered: LegacyModule <clé>` du fork.

Reste `XCP|<n>` (`world.trade_palladium`), qui demande l'asset du trader pirate de 5-2 et l'énergie de portail.

## Changement de configuration (`S|CFG|n`)

`shop.rs::switch_config` reprend `Shop.switch_config` : configuration inconnue ignorée, délai de 5 s entre deux
basculements (`config_change_failed_time`), générateurs de bouclier propres à chaque configuration (celui de la
configuration quittée est enregistré, celui de la nouvelle restauré, plafonné), `active_config`, `sync_equipment`,
`apply_stats` (dont les quatre commandes de HP/bouclier/vitesse/extension sont refaites dans l'ordre du relevé),
puis `RefreshSelectedUICategoryCommand`, `ShipExtensionsCommand`, `HitpointInfoCommand`,
`AttributeShieldUpdateCommand`, le bouclier de compétence, `0|n|e`, `0|n|INV`, `0|S|CFG|n`, la vitesse si elle est
connue, les drones de l'espace et le P.E.T. Vérification : `tools/game_diff … "version,login,ready,cfg:2,cfg:1,
wait:6,cfg:1"` — les trois réponses (10 messages/171 octets, 1/40, 10/171), les lignes `config n: …` et
`config switch waiting` sont identiques au fork.

## Portes galactiques, vies (`GalaxyGateBuilderBuyLifeRequest`)

`Gates::buy_life` calcule le prix de la vie suivante (`life_prices`, -1 tant que la porte n'est pas préparée) et
répond `GalaxyGateBuilderBuyLifeCommand` (énergie, multiplicateur, porte, code d'erreur 2/1/0, prix, uridium, mode,
vies restantes). Tant que la préparation de porte n'est pas portée, seule la branche de refus est atteinte ; elle
est identique au fork (porte connue non préparée, porte inconnue, porte Bêta). Vérification : `tools/game_diff …
"version,login,ready,gate_life:1,gate_life:99,gate_life:2"` — trois réponses identiques octet pour octet.

## Hall of Fame (`HallOfFameTopRequest`, `HallOfFamePagesRequest`, `HallOfFameDataListRequest`)

`ranks.rs` reprend les classements : points « Top user » (`user_score`), gains des 7/30 derniers jours (`_since` sur
l'historique du profil), page principale (type 18), classements EP/honneur/points (types 1-11, 16), pages paginées
(50 par page, `HallOfFamePages`) et classements d'événements (`HallOfFameDataListCommand` : Labyrinthe, Eternal Black
Light avec son heure, Mimesis Mutiny sur les 10 meilleurs runs, Payload Escort, World Boss). La page des PNJ
(type 17) est portée aussi : les lignes viennent de `R['npc_points']` triées par identifiant, leur `value` des
compteurs du profil (`counters`, alimentés par les quêtes terminées et les événements), les pages de 250 lignes sont
suivies de la page `playerPointsDetails` bâtie sur `R['ship_points']` ; `myRankingPoints` reprend `breakdown`, le rang
(`rank_of`), les seuils (`abovePoints`, `belowPoints`) et le nom de la catégorie du vaisseau (`title` de Python quand
`ship_points` n'a pas de nom). Non portés : les classements de clans (`clan.py`). Vérification : `tools/game_diff …
"version,login,hof_top:18,hof_top:1,hof_top:2,hof_top:17,hof_pages:1:1,hof_pages:2:1,hof_events:0,
hof_events:2,hof_events:4"` (sans `ready`, dont les messages de monde encore absents décalent la comparaison) —
neuf réponses identiques octet pour octet (la page 17 pèse 20 184 octets des deux côtés).

## Portes galactiques, fenêtre (`GalaxyGateBuilderInfoRequest`)

`gates.rs::info_cmd` reprend `galaxy_gates.info_cmd` : le `GalaxyGateBuilderInfoCommand` enregistré sert de modèle
(ordre et modules de probabilité), chaque porte est repatchée avec les valeurs du profil (`currPart`, `currWave`
par `sub_waves`, `state` construit/non préparé, `livesLeft`, `lifePrice` avec le multiplicateur `gate_price`,
`multiplier`, `mode`, `id`, modules Kronos) ; les portes absentes du modèle sont créées comme le fork. Les
pourcentages sont recalculés par la méthode du plus fort reste quand le multiplicateur `gate_part` change, et les
bonus de la période sont tirés par `bonus_selection` (graine de chaîne `kapi-bonus-<heures>-<période>`, même tirage
que Python, récompenses à montant variable comprises), avec leur `countdown`. Le prix de l'énergie applique Premium,
remise de boutique et week-end, et `galaxyGateDay` suit `gg_double_reward`. `info_request` ne renvoie rien quand le
client détient déjà la même fenêtre et qu'une porte construite y figure (`seen`, sans les countdowns).

Vérification : `tools/game_diff … "version,login,gate_info"` — `GalaxyGateBuilderInfoCommand` identique octet pour
octet (871 octets), bonus de la période compris, à la tolérance d'horloge près sur `countdown`. Les spirales, la
préparation de porte et les cartes de porte restent à porter.

## Portes galactiques, spirales (`GalaxyGateBuilderMultiEnergyRequest`)

`gates.rs::spin` reprend `Kapilar.spin` : l'énergie libre d'abord puis l'uridium au prix de la fenêtre, le tirage
`draw` par spirale (probabilités avec le multiplicateur `gate_part`, catégorie spéciale retirée quand la nano-coque
est pleine, partie tirée sur Alpha/Beta/Gamma partagés, doublon transformé en multiplicateur plafonné à 5, partie
manquante donnée avec le multiplicateur, excédent en munitions), les récompenses (`give` : munitions, xénomit,
vouchers, disques, nano-coque, énergie) et les lignes du client (`merge` : parties une à une, récompenses identiques
sommées). La réponse porte les parties triées (`parts_for`, donc la porte suivante quand une porte est préparée),
l'énergie, l'argent, le multiplicateur et les récompenses ; les autres onglets Alpha/Beta/Gamma reçoivent un
`GalaxyGateBuilderBuyLifeCommand` de synchronisation, comme le fork.

Vérifié sans aléa : porte inconnue, montant nul et uridium insuffisant (log et `GalaxyGateBuilderMultiEnergyCommand`
identiques). Avec `--energy` et `--money`, le succès produit les mêmes types de messages (mises à jour d'argent,
récompenses, partie, synchronisation ABG) mais les tirages, l'énergie et les récompenses diffèrent : le fork tire
avec le `random` global non semé. La préparation de porte et les cartes restent à porter.

## Portes galactiques, préparation et vies (`GalaxyGateBuilderSetupGateRequest`, `GalaxyGateBuilderBuyLifeRequest`)

`gates.rs::setup` prépare une porte construite : `ready`, vague 0, vies du panneau (`gate_lives`, 5 par défaut) et
`lives_bought` remis à zéro, journal `<nom> gate ready: N lives`, réponse `GalaxyGateBuilderSetupGateCommand`
(`livesLeft`, `lifePrice` avec `gate_price`, `id`, `errorCode` 0). Une porte inconnue ou non construite journalise
`gate could not be prepared` et renvoie la fenêtre (son `seen` est retenu). `buy_life` applique maintenant l'achat
réel : prix de la vie suivante (`life_prices` avec `gate_price`), uridium débité, `hp` et `lives_bought` avancés,
historique du compte, `money_msgs`, journal `<nom> gate lives bought (N U), lives N` ; au-delà de cinq vies il renvoie
le texte « You cannot buy more lives for this gate. » et la commande, comme le fork.

Non porté : le portail de la porte dans X-1 (`home_portal`/`add_gate`) et les cartes de porte, le monde n'ayant pas
encore de portails. Vérification : `tools/game_diff … "version,login,gate_setup:99"` (fenêtre identique) et
`… gate_setup:1,gate_life:1` cinq fois puis une sixième, avec `--gate-built=alpha --money=50000` — préparation,
cinq achats (prix successifs 5 000 à 80 000, uridium, vies) et refus à la limite identiques (le moteur de quêtes
ajoute seulement, côté fork, ses messages de dépense d'uridium).

## Portes galactiques, parties et montant (`GalaxyGateBuilderGetGatePartsRequest`, `GalaxyGateBuilderSaveSpinAmountRequest`)

`gates.rs` crée les enregistrements de portes du profil (`gates.d`, `fresh`) et répond aux parties collectées
(liste triée, vide ici ; `errorCode` 0 pour une porte connue, 2 sinon) sans journal, et retient le montant de
spirale choisi dans la fenêtre (sans réponse). Non portés : la fenêtre du constructeur, les spirales, les vies et
les cartes de porte. Vérification : `tools/game_diff … "version,login,ready,gate_parts:1,gate_parts:99,
gate_spin:5,gate_spin:3,gate_parts:2"` — trois `GalaxyGateBuilderGetGatePartsCommand` identiques octet pour octet,
aucune réponse pour les montants.

## Pilote automatique (`AutopilotInfoRequest`, `AutopilotInfoSaveRequest`)

`autopilot.rs` reprend `autopilot.py` : les réglages sont le JSON du client (`profile.autopilot.setting`), les
sélections d'aliens et de boîtes sont tenues indépendamment de la carte (`choice`, `npc_map`) et fusionnées à
chaque sauvegarde (`merge`), et `info_json` écrit une liste par carte (carte courante, cartes avec sélection, puis
les autres) jusqu'à 8 000 caractères, en JSON compact (`pyjson::dumps_compact`, ajouté pour l'occasion). La réponse
donne `remainingSeconds` (Premium : 30 jours), `laserRange` (portée du monde × `range_ratio`), `result` et
`autopilotInfos`. Le JSON invalide est refusé (`result: false`, journal `autopilot settings invalid (N characters)`).
Non portés : `AutopilotStatus` (notification) et les listes de sélection en jeu. Vérification :
`tools/game_diff … "version,login,ready,autopilot_info,autopilot_save:abc,autopilot_info,autopilot_save:{}"` —
quatre réponses identiques octet pour octet et mêmes journaux.

## Hangar : changer de vaisseau (`HangarShipActivateShipRequest`)

`shop`/session activent un vaisseau comme `Shop.activate` : vaisseau inconnu (`eqt_error_generic`), vaisseau déjà
actif (`info_text_switch_active_hangar_success`), vaisseau de modérateur refusé, hors station refusé
(`info_text_switch_hangar_station_only`), sinon coque et position du vaisseau quitté enregistrées, touches
propres à chaque vaisseau, `active_ship`, position d'arrivée si la carte est « garée », `typeId`/HP/coque nano/cargo,
`sync_cargo`, `sync_equipment`, `apply_stats` ; la réponse nomme le vaisseau actif et le journal écrit
`ship changed: … -> … (shipId …)`. Non porté : le rechargement du vaisseau (`world.reload_ship`,
`ShipInitializationCommand` et le paquet du monde). Vérification : `tools/game_diff … "version,login,ready,
buy:ship_defcom:1:ship:ship,activate:3710087,activate:3710086" --money=1000000` — réponses
`HangarShipActivateShipCommand` (inconnu, actif, deux bascules) et `apply_stats` identiques ; seuls les messages du
rechargement manquent.

## Hangar : apparence (`HangarShipChangeShipModelRequest`)

`shop.rs::change_model` reprend `Shop.change_model` : le menu de designs du hangar (vaisseau inconnu →
`dse_ship_not_exist`, design absent → `eqt_error_generic` et la ligne `no design: …`), puis l'apparence du vaisseau
(`design`, ou rien pour sa propre apparence) ; les lasers, générateurs et lanceurs au-delà des emplacements du design
reviennent à l'inventaire (`HangarShipEquipmentCommand` et mises à jour des objets), et pour le vaisseau actif
`typeId` et `apply_stats` suivent. Vérification : `tools/game_diff … "login,ready,model:0:ship_liberator,
model:3710086:ship_liberator,model:3710086:ship_unknown"` — les trois réponses (`HangarShipChangeShipModelCommand`,
20 et 11 octets) et les lignes `appearance:` / `no design:` sont identiques au fork. Le rechargement du vaisseau quand
l'apparence change (`world.reload_ship`) relève de `world.py`, pas encore porté.

## Laboratoire (`LabRefinementRequest`, `LabUpdateItemRequest`, `LabUpdateRequest`)

`shop.rs::refine` et `shop.rs::upgrade` reprennent `Shop.refine` / `Shop.upgrade` : recettes du client (matières
déduites, produit ajouté), minerai chargé dans une pièce (`LAB['unit']`, plafond `LAB['maximum']`, même minerai qui
s'ajoute, autre qui remplace, horloge du laboratoire), messages `AttributeOreCountUpdateCommand`,
`InventoryItemPack`, `LabUpdateItemCommand`, `apply_stats` et le texte `lab_upgrade_*`. `LabUpdateRequest` renvoie
l'état (`LabUpdateItemCommand`).

Vérifié : `LabUpdateRequest`, et les chemins d'échec de `refine` (recette sans matières) et `upgrade` (minerai absent
ou pièce pleine) sont identiques au fork (messages et journal). **Chemins de succès non vérifiés** : le profil de test
n'a pas de minerai et l'outil ne peut pas en ajouter sans que la migration d'OpenOrbit ne les raffine au chargement
(`refine_ores`) ; à comparer quand un profil réel sera utilisé.

## Assembly (première partie)

`lo_game::assembly` reprend `assembly.py` pour la liste des recettes visibles et leur état (`visible`, `status`,
`limit_left`, `cost`, `used_today`, `owns_results`), le lancement d'une production (`AssemblyBuildRequest` : matières
débitées, minuteur, `AssemblyRecipeStatusUpdateCommand`, mises à jour d'inventaire), l'accélération
(`AssemblySkipRequest`, 1 U la minute), le choix d'une recette (`AssemblyRecipeSelectRequest`, `isNew` effacé) et le
filtre de la fenêtre (`AssemblySetFilterRequest`). La collecte (`AssemblyCollectRequest`, `AssemblyCollectAllRequest`) passe par `shop.reward`, porté pour les
munitions, l'équipement (équipé s'il y a un emplacement), les vaisseaux, designs, drones, formations, boosters,
minerais, objets sans emplacement, ressources, monnaie et le carnet de bord (`ranks.note`) ; les branches non portées
(P.E.T., réserves de saison, passes, technologies, portails) laissent la requête sans réponse.

La **liste de connexion** est maintenant produite (`assembly.login_msgs`) : les recettes visibles (`content`, avec
leur type temporaire/événement et leur état), les 27 entrées de l'onglet Upgrade (`upgrades::recipes`, chaque classe
une fois puis les améliorations en cours avec leur cible), deux listes vides, puis les trois filtres de la fenêtre.
Pour les six recettes datées de la saison, `recorded_end` prend le début de saison du profil (`season.start`) ou, à
défaut, le premier login, et la durée du panneau (`season_duration`, 90 jours) : les deux serveurs démarrent à
quelques secondes d'écart, l'écart de `remainingTimeMillis` est absorbé par la tolérance d'horloge de `game_diff`
(120 s). Le `AssemblyRecipeContentModule` enregistré et les trois `AssemblyWindowSettingsModule` du modèle sont
remplacés par ces messages, comme `game.py` le fait pour le premier et supprime les deux autres.

Vérification : `tools/game_diff/compare.py … asm_build:<recette>:1`, `asm_skip:<recette>`,
`asm_select:<recette>`, `asm_collect:<recette>`, `asm_collectall:<recette>` (aucune production en cours : l'état de
la recette revient), `asm_filter:0` (aucune réponse, comme le fork) — mêmes messages et même journal que le fork
(chemin d'échec faute de matières, aucune production en cours).

## Démontage (`DisassemblyRequest`, `upgrades.py`)

`upgrades.rs::disassemble` reprend la partie de `Upgrades.disassemble` qui ne dépend pas encore de l'onglet Upgrade :
classe inconnue (journal `no Disassembly: <classe> item <id>` sans réponse), objet inconnu ou hors de la classe
(journal + `AssemblyRecipeStatusUpdateCommand`), objet en cours d'amélioration (`busy`), objet équipé (texte
`msg_cannot_disassemble_equipped_item` + mise à jour), niveau sans ligne de démontage, frais manquants. Le succès est porté et vérifié (objet retiré, frais débités,
matières rendues, carnet de bord) ; seule la branche Xeno Resonator (recyclage de `resonator.py`) attend son module.

L'**onglet Upgrade** est routé comme `Assembly.handle` : `AssemblyBuildRequest`, `AssemblyCollectRequest` et
`AssemblySkipRequest` avec une clé `upgrade_…` passent à `upgrades.rs` (`build`, `collect`, `skip` : cible,
prix des lignes avec remise Upgrade Hour/Premium, débit des matières, minuteur, `upgrade_paid`, niveau posé,
`item_msgs` avec équipement et `apply_stats`). L'ancien système (`legacy_upgrade`) et ses prix uridium sont repris.
Non portés : les messages d'achèvement (`ach`) à la collecte, les verrous de particules (`particle.py`) et les
modules de station de clan. Vérification : `tools/game_diff … "version,login,ready,
up_build:upgrade_upgrade-class0:0:1,up_build:upgrade_upgrade-class0:98780928:1,
up_skip:upgrade_upgrade-class0:98780928,up_collect:upgrade_upgrade-class0:98780928"` — quatre réponses et quatre
lignes identiques (cible absente, matières manquantes). Chemin de succès, avec `--money` et un `--loot` (nouvelle
option de `tools/game_diff` : ressources stockées dans `other_items`) : le débit, les trois mises à jour
d'inventaire, le paquet et la ligne de recette sont identiques, ainsi que le renvoi de la liste des recettes
(`AssemblyRecipeContentModule`, `assembly.content()`) que le fork ajoute quand l'état d'une amélioration change.

Avec la même option, le **succès du démontage** est vérifié : après une amélioration au niveau 1, l'objet est retiré,
les frais débités, les matières rendues (ligne `0|LM|ST|LOT|…`), le carnet de bord écrit et la ligne de recette
renvoyée — mêmes messages que le fork, à la liste des recettes près. Les messages d'achèvement (`ach`) et les
verrous de particules restent non portés.

Vérification : `tools/game_diff … "version,login,ready,disassemble:disassemble_disassemble-class0:98780928,
disassemble:disassemble_disassemble-class0:98780929,disassemble:bogus:98780929,disassemble:disassemble_disassemble-
class0:0"` — les quatre réponses (2 messages/105 octets, 1/54, aucune, 1/54) et les quatre lignes de journal sont
identiques au fork.

## Tchat (`chat.py`, première partie)

`lo-chat` ouvre le port 7771 dès le démarrage du serveur de jeu, comme `game.py` (`chat listening 7771` avant
`gs listening`) : trame APlay, JSON binaire du client (`'S'`), trame JSON du serveur, introduction (`0x10`) que le
client attend avant `InitConnector`, poignée de main, `InitConnector` -> `endpointObject`, enregistrement et retrait de
handlers (`RegisterHandler`/`RemoveHandlers`), réponses `RequestResponse` (le client les exige), `GetListeningList`
(liste vide), ping toutes les 15 s. Les codecs sont comparés octet pour octet à ceux de Python (trois tests) et une
connexion réelle fait le tour complet (test socket : introduction, poignée de main, `InitConnector`).

Puis, comme `social.py` : l'authentification venue du serveur de jeu (`ChatAuthenticateUserRequest` : endpoint,
langue, infos du pilote, salons global et faction), les messages des salons (`/room/...`) relayés aux auditeurs avec
les infos de l'expéditeur, les chuchotements (`/whisper/...`, erreur « no listener » comme OpenOrbit), et
l'annonce système de bienvenue (une par session, texte `dochat.chat.system`).

Puis les **salons privés** (`/roomSvc/usr/createRoom`, `inviteUser`, `acceptInvite`, `close`, `removeUser`) :
noms `private_` validés, trois salons par joueur, invitation par `whisperId` (chemin `/userRoomInvite/.../`), un seul
créateur, fermeture notifiée par `ListenTerminate` (43, `PathDeleted`/`UserRemoved`), et les **signalements**
(`chat_reports.jsonl`, une ligne JSON par signalement). Les appels de service inconnus répondent « unknown request ».

Pas encore porté : les salons de clan et de groupe (aucun clan ni groupe n'existe encore), la modération (mots
bloqués) et les robots.

Tests : trois tests de codecs contre les octets de Python, un test de poignée de main sur socket, et un test à deux
clients (authentification, enregistrement du salon, relais d'un message aux deux, annonce système). Démarrage réel :
`chat listening 7771` puis `gs listening` dans `gs.log`.

## Démarrage d'ensemble (`libreorbit serve`)

`libreorbit serve <dossier de journaux>` lance dans un seul processus le panneau (interface copiée + `/api/ping`,
port 8077), la connexion web (lo-web), le jeu (lo-game) et son tchat (port 7771) — le tout sans Python. Vérifié : les
ports 8077, 8090, 8081 et 7771 écoutent ensemble, `/api/ping` répond, `gs.log` montre `chat listening 7771` puis
`gs listening`. Les autres options de chaque service se passent en `--…` (`--http-ports=`, `--tcp-ports=`,
`--profile=`, `--settings=`…). Le panneau n'ouvre pas encore la fenêtre du navigateur et ne pilote pas les services
(ses points d'accès restent à porter).

## Formations depuis la barre (`MenuActionRequest drone_formation_*`)

`shop.rs::change_formation` : formation possédée (ou standard), nombre minimal de drones (`formation_rules`), attente
entre deux changements lue dans `cooldown_groups` du profil, puis `DroneFormationChangeCommand`, l'état des deux
formations sur la barre, les drones de l'espace et `apply_stats`. `MenuActionRequest` route les identifiants de
formation vers lui.

Le minuteur de 2 s entre deux changements est armé comme `combat_items.Items.cooldown` : le groupe d'attente du profil
et `MenuItemCooldownGroupTimerCommand` (état 2) partent avec le changement. Le refus (drones insuffisants) et le
**succès** (formation achetée puis choisie) sont identiques au fork, minuteur compris.

## Restabilize (`ship_module.py`, requêtes)

`ship_module.rs` porte `UnstableModuleRerollRequest` (un Éclat instable dépensé, les attributs retirés et les
vaisseaux conservés), `UnstableModuleRestabiliseRequest` (garder les nouveaux attributs ou payer le coût de Salvage
pour revenir aux précédents) et `UnstableModuleRecycleRequest` (le module démonté, retiré de sa configuration, l'Éclat
rendu), avec la liste renvoyée à chaque fois et, si le module est équipé, l'équipement et `apply_stats`. La branche des
canons de `particle.py` a été portée ensuite (voir « Canons à particules du joueur »).

Vérifié : les chemins de refus (objet inconnu ou non instable) donnent le même message et le même journal que le fork.
Les succès ont été comparés grâce à deux options de `tools/game_diff/compare.py` : `--item=<loot>` ajoute un objet au
profil de test avec le prochain identifiant (`@item0` dans les étapes) et `--unstable` lui donne un enregistrement
instable fixe (attributs et tirage précédent). Le **recyclage** (`restab_recycle`) donne 7 messages identiques octet
pour octet (objet retiré, Éclat rendu — `shop.reward` ajoute désormais la liste de Restabilize quand l'Éclat ou la
puce OptiGrad arrive, comme le fork —, résultat, liste) et le même journal ; la **conservation** du nouveau tirage
(`restab_salvage::0`) et le **Salvage** (`restab_salvage::1`, 8 messages, coûts payés dans l'ordre du fork) sont
identiques aussi. Le **reroll** réussit avec 2 messages comme le fork, mais ses attributs sont tirés au hasard non
semé des deux côtés : seuls la forme et le journal sont comparables, pas les valeurs.

## P.E.T. : renommer et débloquer un emplacement

`pet.rs::rename` reprend `Pet.rename` : 1 à 24 lettres ou chiffres, prix en uridium multiplié par les frais de service
du panneau, historique du compte, `HangarShipRenamePetCommand` (`resultId`, `newName`). `pet.rs::unlock` reprend `Pet.unlock` en entier : emplacements ouverts (niveau du P.E.T. et achats, générateurs portés
compris), prix du prochain emplacement avec les frais de service du panneau, plafond par type, achat (uridium,
enregistrement de l'emplacement, historique) et réponse `HangarShipUnlockSlotCommand`.

Vérifié : sans P.E.T., le renommage (`resultId 0`, nom vide) et le déblocage (prix à 0, refus, journal) sont identiques
au fork. Les chemins avec P.E.T. restent à comparer.

## Front (copie versionnée)

`frontend/openorbit/` contient la copie de `server/panel/ui/` ; `tools/parity/gen.py` compare chaque fichier octet par
octet et coche dans `PARITY.md` ceux qui sont identiques. Résultat : **169 / 169**. La copie est versionnée dans
`frontend/openorbit/` (voir `docs/frontend.md`) ; `libreorbit panel` la sert.

## Monde de la carte (premier morceau)

`lo_game::world` reprend le début de `world.py` : à la première `ReadyRequest`, les aliens de la carte (`npc.json`,
emplacements fixes, zones, points au hasard hors des zones sûres et des obstacles), les boîtes bonus et les minerais en
amas (`items.json`) sont placés, puis une boucle toutes les 0,1 s montre et retire ce qui entre ou sort du champ de vue
(`ShipCreateCommand` / `ShipRemoveCommand`, `AddOreCommand` / `AddBoxCommand` / `RemoveCollectableCommand`) et fait
errer les aliens (`MoveCommand`). `MoveRequest` est journalisé comme dans OpenOrbit, met à jour la position du profil et
le vaisseau du serveur (le client ne reçoit rien pour son propre déplacement). Le profil est enregistré toutes les 10 s,
à la déconnexion et à la demande d'arrêt du panneau (`--stop-file`).

Pas encore porté : poursuite et tirs des aliens, combat, récompenses, ramassage, portails, objets de la station, P.E.T.,
capacités, zones d'exclusion des stations de clan. OpenOrbit tire ses emplacements au hasard sans graine : ils changent
d'une partie à l'autre des deux côtés, la comparaison porte sur les nombres (journal `world: map 1, 45 NPCs, 20 bonus
boxes, 80 ores` identique) et sur la forme des messages.

## Modules de vaisseau

`lo_game::ship_module` reprend `ship_module.py` : les données de `ship_modules.json` (modules normaux et instables), les
emplacements de modules d'un vaisseau et les identifiants de vaisseau lus dans les données du client, et les modules
instables. Chaque instance instable tire ses attributs et ses vaisseaux à la première lecture, avec les mêmes tirages que
Python (`lo_core::pyrandom` : `choice`, `choices`, `sample`, `shuffle`, `randint`), puis les garde dans le profil
(`unstable`, réparé au besoin comme OpenOrbit quand le nombre de droits d'une ancienne sauvegarde dépasse celui de la
série). Les messages de connexion sont branchés : `UnstableModulesListCommand` et le choix « ne plus afficher » de la
fenêtre Recycle (`RerollWindowSettingsModule`) après le paquet « ready ». Les effets (`mods`, `equip_allowed`,
`type_taken`) et les textes du hangar (`ship_ids`, `modifiers_str`) sont prêts pour la boutique.

Pas encore porté : les canons et briseurs instables (`particle.py`, étape 9b) ; la branche correspondante des trois
requêtes de Restabilize ne répond donc pas encore.

Vérification : `tools/ship_module_diff/compare.py` pose les mêmes questions à `ship_module.py` et à l'exemple
`ship_module_query` : emplacements de chaque vaisseau, nature et type de chaque module, listes d'identifiants, et le
tirage de chacun des 80 modules instables avec 6 graines identiques des deux côtés. Résultat : 869 requêtes,
2 929 valeurs, **aucune différence**.

## P.E.T.

`lo_game::pet` reprend la partie connexion de `pet.py` : la présence du P.E.T. dans la sauvegarde, le bouton de
réparation quand il a été détruit, et la jauge HEAT (`PetHeatUpdateCommand`) avec le refroidissement calculé par `cool()`
(délai de cooldown par palier, temps hors du jeu compris). Comme OpenOrbit, tous les joueurs sont Premium (règle du
solo) : la réparation ne coûte rien. Les messages sont ajoutés au paquet « ready » juste avant la liste des modules
instables, dans l'ordre de `game.py`.

Pas encore porté : achat, lancer et arrêt, gears, escorte et combat dans l'espace, carburant, niveaux, hangar
(`PetRequest`, `PetGearActivationRequest`, `HangarShipsCommand.petView`), qui viendront avec la boutique et le monde.

Vérification : `tools/pet_diff/compare.py` fait répondre `pet.py` et l'exemple `pet_query` à 675 cas (avec ou sans
P.E.T., niveaux 1/2/5/20, HEAT de 0 à 451, âge de la dernière mise à jour, cooldown absent, passé ou futur, détruit ou
non) à horloge fixe. Résultat : 4 375 valeurs, **aucune différence**.

## Calendrier des événements

`lo_game::event_calendar` reprend `event_calendar.py` en entier : périodes annuelles, datées et uniques, fêtes (Pâques,
Thanksgiving, Nouvel An chinois, y compris le calcul par la nouvelle lune après 2040), rotation des saisons réelles après
`known_calendar`, événements hebdomadaires (`days`, `hours`, `nth_of_month`, `week_cycle`, `block_cycle`,
`week_pattern`), `together`, `counts_as`, sections de carte, conflits, `--event`, choix du panneau, `world_status`,
passes de combat (`PASS_RUNS`), `event_cmd`, `mood_cmds`, récompenses des portails, `intervals` et `upcoming` du
panneau. `lo_game::event_appearances` reprend `event_appearances.py`, `lo_core::settings` la lecture de `settings.json`
(choix des événements et interrupteurs utilisés) et `lo_core::pytime` l'heure locale « naïve » de Python
(`fromtimestamp`, `timestamp()`, `time.timezone`), dont dépend tout le calendrier.

Vérification : `tools/calendar_diff/compare.py` pose les mêmes questions à `event_calendar.py` et à LibreOrbit (exemple
`calendar_query`), dans le même fuseau horaire, pour 7 scénarios (standard, choix du panneau, `--event all`,
`--event none` + noms, conflits forcés + passes, passes, monde du World Editor qui modifie `events.json`) et 4 fuseaux
(Europe/Brussels, America/New_York, Australia/Lord_Howe avec son heure d'été d'une demi-heure, UTC). Instants : au
hasard de 2022 à 2035, une grille sur 2025-2027, les bords de chaque période (trouvés par OpenOrbit lui-même, testés une
seconde avant, pile et une demi-seconde après) et les changements d'heure. Pour chaque instant et chaque événement :
`period`, `_on`, `is_active`, `forced`, `time_left`, `news`, les fenêtres des sections ; puis `active`, `event_cmd`,
`mood_cmds`, `has_type`, succès, récompenses des portails ; plus `intervals`, `section_intervals`, `upcoming`, les fêtes
de 1990 à 2100, les saisons et les données chargées. Résultat : 185 millions de valeurs comparées
(28 combinaisons, environ 6 900 instants chacune), **aucune différence**. Une erreur volontaire (seuil de maturité des
saisons) est bien détectée. La partie indépendante du fuseau (intervalles, fêtes, saisons) est aussi un test Rust
(`crates/lo-game/tests/calendar.rs`).

Écarts volontaires, tous sur des données invalides (refusées au chargement ou ignorées là où Python s'arrête sur une
erreur) : fin de période illisible, 29 février d'une année non bissextile, boucle `counts_as` / `together`.
Sous Windows, l'heure locale passe par `chrono` (Python utilise la bibliothèque C de Windows) : mêmes réglages du
système, mais les cas limites des années passées aux règles différentes n'ont pas été comparés.

Le calendrier n'est pas encore branché sur les sessions : il le sera avec `LoginRequest` (`@arayuz`, `EventUpdateCommand`).

## Ce que coûte la connexion

Relevé avec `lo-probe` sur `game.py` (sauvegarde neuve, carte 1-1) : **285 messages** à la connexion,
**61** au chargement de la carte, puis le monde (45 aliens, 20 boîtes, 80 minerais) et quelques messages de
succès, de récompense quotidienne et d'événement.

Les paquets viennent de `data/defaults/login.json` (enregistrement du vrai serveur, 266 + 35 messages). Ils sont :

* **recopiés** pour la plupart, après `Profile.patch_template` (vitesse, munitions, laboratoire…) ;
* **produits depuis la sauvegarde** pour 11 marqueurs : `@gemi` (vaisseau), `@giris_yaniti` (réponse de connexion),
  `@ayarlar` (réglages), `@tuslar` (touches), `@arayuz` (interface), `@madenler` (minerais), `@formasyon` (drones),
  `@isaret` (repères), `@harita_giris` / `@harita_hazir` (le monde de la carte : `data/maps.json` ou produit depuis
  `spacemap-config.xml`) ;
* **complétés par les systèmes** : 29 types de messages n'existent pas dans l'enregistrement (stations, portails, points
  d'intérêt, quêtes, inventaire, modules instables, Synthesis…).

Au chargement de la carte s'ajoutent les messages de connexion de la boutique, du P.E.T., des titres, des nouveaux
systèmes, des modules instables et des événements spéciaux, puis le démarrage du monde.

## Modules nécessaires, dans l'ordre

| Ordre | Module Python | Lignes | Rôle pour la connexion |
| --- | --- | --- | --- |
| 1 | `player_profile.py` | 1 282 | sauvegarde : chargement, migrations, marqueurs `@…`, `patch_template`, enregistrement |
| 2 | `map_links.py` | 451 | cartes et portails, monde des cartes non enregistrées |
| 3 | `settings.py` | 546 | réglages du jeu (fenêtres qui s'ouvrent seules, multiplicateurs) |
| 4 | `event_calendar.py` | 594 | événements en cours (décor des cartes, fenêtres) |
| 5 | `ranks.py`, `skill_tree.py`, `login_calendar.py` | 889 | rang du jour, compétences, calendrier de connexion |
| 6 | `quest.py` | 579 | quêtes jointes à la connexion |
| 7 | `shop.py`, `pet.py`, `ship_module.py` | 4 747 | messages de connexion de la boutique, du P.E.T., des modules |
| 8 | `achievement.py`, `season.py`, `battle_pass.py`, `daily_rewards.py` | 1 691 | titres, passes, récompenses |
| 9 | `new_systems.py`, `extra_events.py` | 265 | messages de connexion des systèmes récents |
| 10 | `world.py` | 4 642 | la carte vivante : aliens, boîtes, minerais, combat |
| 11 | `chat.py` | 613 | tchat (7771), démarré par le serveur de jeu |

Soit environ 17 000 lignes pour arriver sur une carte vivante avec le comportement exact d'OpenOrbit, avant les autres
systèmes du jeu.

## Méthode

1. Porter un module à la fois, en commençant par ce dont la connexion a besoin (tableau ci-dessus).
2. Après chaque module, rejouer la connexion avec `tools/game_diff/compare.py` : le nombre de différences doit baisser
   jusqu'à zéro pour l'étape `version,login,ready`.
3. Les valeurs qui dépendent du moment (heure, positions aléatoires des aliens et des minerais) sont masquées ou
   comparées par leur forme, pas par leur valeur.

## Armory Unlock (`ArmoryUnlockInfoRequest`, `ArmoryUnlockSelectGroupRequest`, `ArmoryUnlockDrawRequest`, `ArmoryUnlockClaimRequest`)

`armory.rs` reprend `armory.py` : les pools et probabilités de `new_systems.json` (`armory.normal` et `.mega`), les
récompenses cumulatives, les quinze vaisseaux et le remplacement Nidhogg (`fill`), les périodes de trois jours
(époque 2026-01-01 UTC) et leurs trois vaisseaux tournants (`rotation`, bille Helios ou Nidhogg un période sur deux),
le verrou du Mega Draw (`armory.lock` : vaisseau, bille, tirages, récompenses réclamées), les compteurs `lucky` et
`mega`, et les quatre requêtes : information (listes montrées, probabilités, récompenses et progression), choix du
vaisseau (refus si des récompenses cumulatives restent à réclamer), tirage (1 ou 10, jetons dépensés, tirages pondérés
par `pyrandom::choices`) et réclamation d'une récompense (refus si le nombre de tirages est insuffisant). Le journal
suit le fork (`Armory: not enough tokens (...)`, `Armory cumulative reward ...`) et les réponses partent avec la note
`yeni sistem: <requête>`.

Vérifié sans aléa : `armory_info` (13 690 octets identiques), `armory_select` (groupe hors plage, pose du verrou,
refus de changer de vaisseau avec `armoryunlock_draw_prompt`), les refus de tirage (sans jeton, Mega Draw sans verrou)
et la réclamation de la récompense en jetons (`--armory=120`) avec son second appel refusé. Le tirage réussi et les
récompenses de canons ne sont pas comparables octet pour octet : le fork tire avec le `random` global non semé, et
les canons passent par `particle.py`, qui n'est pas porté.

## Dispatch (`DispatchGetRetrieverListRequest`, `DispatchGetGateListRequest`, `DispatchGetRewardPackageRequest`, `DispatchSendRetrieverRequest`, `DispatchInstantCompleteRequest`, `DispatchBuySlotRequest`)

`dispatch.rs` reprend la première partie de `dispatch.py` : l'état du profil (`dispatch.slot`, `sent`, `gates`, deux
emplacements au départ), la ligne `DispatchSlotInfoCommand`, l'événement actif (`dispatch_day` le lundi et le
vendredi, `gg_double_reward` le dimanche), les collecteurs envoyables (durée du panneau) et en cours, la liste des dix
portes envoyables avec leurs états et durées, le paquet de récompenses d'un collecteur (objets fixes de la série et du
tier, objets aléatoires avec leur chance selon `sparse`, objets de l'événement en cours), l'envoi d'un collecteur
(emplacement libre, frais débités, enregistrement de la fin, mises à jour d'inventaire, `DispatchMessageCommand`,
`DispatchSlotInfoCommand`), la fin immédiate (coupon) et l'achat d'emplacement (prix 50 000 / 100 000 U, refus au-delà
de cinq). Les notes de journal sont celles de `game.py`.

La collecte (`collect`) tire les objets comme le fork (fixes du tier, objets aléatoires pondérés par `sparse`,
multiplicateur du Dispatch Day, objets d'événement) et les donne par `shop.prize` (nouvelle méthode : les
multiplicateurs du panneau par type de récompense, `mode_reward` pour les munitions/ressources/technologies, puis
`reward`), avec la ligne `DispatchLootMessageCommand` et la liste en cours. Non portés : l'envoi et la collecte d'une
porte (`send_gate`, `collect_gate`, qui demandent `galaxy_gates.finish`) et le remplacement de
`DispatchSlotInfoCommand` dans le paquet de connexion (les deux emplacements du modèle coïncident pour une sauvegarde
neuve). Vérification : `tools/game_diff … "version,login,dispatch_retrievers:0,dispatch_retrievers:1,
dispatch_gates,dispatch_package:1,dispatch_package:2"` — quatre commandes identiques octet pour octet ; et
`"…,dispatch_send:1,dispatch_instant:1,dispatch_buyslot"` trois fois avec `--money=200000` — envoi, coupon manquant,
trois achats de slot puis refus maximum identiques (le moteur de quêtes du fork ajoute ses messages de dépense) ;
`dispatch_collect:1` (slot inconnu) et après un envoi (pas encore prêt) donnent les mêmes refus ; la collecte réussie
tire au sort et n'est donc pas comparable octet pour octet. `dispatch_sendgate:99` puis `:1` avec
`--gate-built=alpha --gate-done --loot=resource_collectable_ggeu:1` → refus, envoi (GGEU, porte remise à neuf, liste)
et collecte pas encore prête identiques.

## Page « Événements » des classements (`RankingsEventsInfoRequest`)

`event_rankings.rs` reprend les deux réponses de la page : Title Frenzy (`rankType` 3, `title_hunt.py`) et World Boss
(0 aujourd'hui, 1 hier, 2 l'événement, `world_boss.py`), réunies par `extra_events` dans l'ordre des systèmes
(Title Frenzy d'abord). Title Frenzy classe le joueur (points du profil + minutes de titre tenues), les autres
joueurs (aucun en solo) et les rivaux virtuels, arrondit les scores au dixième (demi-pair), borne la liste à `entries`
(10) et marque l'activité quand `title_hunt` et `hitac` sont ouverts. World Boss lit les dégâts du jour, de la veille
ou de l'événement, le rang (virtuel par défaut), le temps passé et l'activité de l'événement. Les autres `rankType`
ne répondent rien, comme le fork.

Vérification : `tools/game_diff … "version,login,rankings_events:0,rankings_events:1,rankings_events:2,
rankings_events:3,rankings_events:4"` — `WorldBossRankingInfoCommand` (types 0-2) et
`TitleFrenzyRankingInfoCommand` (type 3) identiques octet pour octet, aucune réponse pour le type 4.

## Xeno Resonators (`XenoResonatorConfigRequest`, `XenoResonatorInventoryRequest`, `XenoResonatorUpgradeRequest`, `XenoResonatorEffectRequest`)

`resonator.rs` porte d'abord la table de configuration (`XenoResonatorConfigResult` : types, niveaux avec leurs
pourcentages de dégâts/effet/réussite et le loot de chaque niveau, effets avec poids, niveau maximal, valeurs et
matière) et l'inventaire par lots de 100 (`XenoResonatorInventoryResult`, un lot vide sur une sauvegarde neuve, les
objets en forme d'objet de hangar). L'Intensify (`upgrade`) et les opérations d'effet (`effect`) ne portent que leurs
refus, identiques au fork : objet principal absent ou non libre, matières invalides (`XenoResonatorUpgradeResult`
`status` 3 et journal), objet inconnu, niveau non maximal ou objet équipé pour Activate/Select/Calibrate. Les succès
(tirage de réussite, effet aléatoire, jetons, attributs) viendront avec `particle.py`/la Synthesis.

Vérification : `tools/game_diff … "version,login,xeno_config,xeno_inventory,xeno_upgrade:999,xeno_effect:999:1"` —
quatre réponses identiques octet pour octet.

## Synthesis (`SynthesisInventoryRequest`, `SynthesisItemRequest`)

`synthesis.rs` porte la fenêtre : la liste des recettes (`SynthesisListCommand`) avec les onglets canons, drives et
Star Up (`particle.json` `synthesis` : tables, boutons, vaisseaux concernés, coûts certains et matériaux), l'onglet
des Assemblages (`items_o6.json` `extra_recipes`) et l'onglet Resonator (`resonator.synthesis_group`, niveaux 2 à 7),
puis l'inventaire de la fenêtre (`SynthesisInventoryCommand`, vide sur une sauvegarde neuve). La requête d'objet ne
porte que le refus d'une recette inconnue : journal `Synthesis failed: no recipe (...)`, texte `Synthesis_error` et
inventaire vide, comme le fork. La synthèse réussie (objets dépensés, remboursement du matériel d'amélioration,
nouveau canon tiré par `particle.create`, listes renvoyées) viendra avec `particle.py`.

Vérification : `tools/game_diff … "version,login,synthesis_inventory,synthesis_item:nope"` — `SynthesisListCommand`
(les quatre onglets et toutes leurs lignes), `SynthesisInventoryCommand` et le refus sont identiques octet pour octet.

## Battle Pass, sans passe en cours (`BattlePassCollectRequest`, `BattlePassKeyExchangeRequest`, `BattlePassSetFilterRequest`)

`battle_pass.rs` couvre le cas sans passe : quand le profil n'a pas de `battle_pass`, `collect` et `exchange` ne
répondent rien (le fork crée un `battle_pass` vide, faux, et renvoie une liste vide), et `set_filter` n'enregistre
rien puisque `p.d.get('battle_pass')` est faux ; aucune ligne de journal. Vérification : `tools/game_diff …
"version,login,battle_pass_collect,battle_pass_exchange:nope,battle_pass_filter"` — aucun message des trois requêtes
des deux côtés. Le passe lui-même (ouverture par l'événement, état, progression, récompenses, clés, échange et
filtres) reste à porter.

Le paquet de connexion suit aussi `game.py` `PASS_LOGIN` pour ce groupe : quand l'enregistrement contient
`BattlePassInfoCommand`, `BattlePassKeyExchangeInfoCommand` et `BattlePassWindowSettingsModule`, ils sont remplacés
par `login_msgs` (aucun quand aucun événement avec un passe n'est ouvert), et le profil reçoit un `battle_pass` vide
comme `BattlePass.st`. Si un passe tourne (profil ou événement ouvert), les fenêtres ne sont pas encore portées et
les messages enregistrés restent en place. Vérification : `tools/game_diff … version,login` — plus aucun message
Battle Pass en trop ; le journal `Season Pass season started` et les groupes Season Pass / récompenses restent à
porter.

## Retour du héros, hors événement (`RecallBattlePass*`)

`return_pass.rs` couvre le Return Battle Pass quand son événement (`tickets.json` `return_pass.calendar`) n'est pas
ouvert : `RecallBattlePassActionRequest` renvoie `RecallBattlePassActionResultCommand` avec `requestId`,
`specialId` et `result` 0, les cinq autres requêtes (récompense, tout réclamer, achat de niveau, mission, nouveau
tirage) ne répondent rien, comme le fork (`handle` renvoie une liste vide). Vérification : `tools/game_diff …
"version,login,recall_action,recall_claim,recall_claimall,recall_level,recall_mission,recall_refresh"` — seule la
réponse d'action part, identique octet pour octet. Le passe ouvert (fenêtre, niveaux, missions, récompenses) reste à
porter.

## Console GM, désactivée (`CCInitRequest`)

`gm_console.rs` couvre le cas où le panneau n'a pas activé `gm_console` : `CCInitRequest` (et `CCommandRequest`)
journalise `GM console off (panel: Developer > GM console): <requête>` puis renvoie une liste vide ; `game.py` envoie
tout de même cette liste vide et journalise `GM console: CCInitRequest (0 messages, 0 bytes)`, ce que le portage
reproduit (envoi de zéro octet compris). Vérification : `tools/game_diff … "version,login,cc_init"` — les deux lignes
de journal et l'absence de commande sont identiques. La console activée (liste des commandes, téléportation,
apparition, objets, quêtes, portes) reste à porter.

## Événements hors période (`RewardContentRequest`, `LotteryRequest`)

`event_requests.rs` couvre deux requêtes d'événement quand leur période est fermée : `RewardContentRequest`
(Galactic Strife) ne répond rien, comme `galactic_strife.handle` ; `LotteryRequest` (Hitac) renvoie le
`LotteryRequestCommand` d'information avec l'historique du profil (`hitac_lottery.history`, vide sur une sauvegarde
neuve), zéro changement, et le nombre de capsules en `lotteryItems` et `quantity`. Avec une quantité demandée, le
fork journalise « no event » et affiche l'écran « pas de capsules » : ce chemin n'est pas porté (pas de réponse).
Vérification : `tools/game_diff … "version,login,reward_content,lottery:0"` — silence et information identiques.

## R-Zone (`RzoneSignUpRequest`)

L'inscription à la R-Zone (`refraction_zone.py`, branché par `extra_events`) renvoie `RzoneStatusCommand` avec
`RzoneQueueingStatusModule`, comme dans l'enregistrement du fork. `event_requests.rs` la sert ; l'annulation, la
confirmation et la sortie de carte (retour à `RzoneRegistrationStatusModule`) restent à porter. Vérification :
`tools/game_diff … "version,login,rzone_signup"` — `RzoneStatusCommand` identique octet pour octet, journal compris.

## Groupes en solo (`InvitationCreationRequest` … `FollowRequest`, `group.py`)

`group.rs` reprend les réponses de `group.handle` quand il n'y a personne : invitation par nom ou par identifiant ->
`InvitationErrorCommand` CANDIDATE_NONEXISTENT (l'identifiant de l'invité reste celui du joueur s'il s'invite
lui-même, 0 sinon), acceptation, refus et annulation sans invitation -> NO_INVITATION, sortie, ping de position,
ping de membre et suivi sans groupe -> `GroupErrorCommand` NO_GROUP ; expulsion, changement de chef et mode
d'invitation sans groupe ne répondent rien. Les notes de journal (`group: <requête>`) sont celles de `game.py`.
Vérification : `tools/game_diff … "version,login,group_invite_name:Tester,group_invite_id:0,group_accept:0,
group_reject:0,group_cancel:0,group_leave,group_kick,group_changeleader,group_mode,group_pingpos,group_pingmember,
group_follow"` — toutes les réponses identiques octet pour octet, les trois silences compris. Les groupes réels
(serveur d'amis), invitations, membres et états viendront avec `community.py`.

## Vortex of Greed, fenêtre et boutique (`StrikeAndExitInfoRequest`, `ExchangeShopRequest`)

`vortex.rs` reprend la fenêtre de Strike and Exit (`StrikeAndExitInfoCommand` : pièces de la semaine, VIP, session
ouverte et double, limite hebdomadaire ou VIP) et la liste de la boutique (`ExchangeShopCommand` : lignes avec prix,
limite par type de période et compteur, pièce de la semaine en réserve, boutique VIP et reste de l'événement).
Les sessions suivent `sessions`/`session_sec` (ou `session_always_open`), le double les jours et l'heure de
`double_days`/`double_hour`, les limites se réinitialisent par jour, semaine, mois ou période d'événement, et l'état
du profil (`vortex.earnings`, `claimed`, `week`) est tenu comme le fork. Un nom de boutique inconnu ne répond rien.
Non portés : l'achat (`action` 1, échange de pièces), les runs sur la carte et le portail. Vérification :
`tools/game_diff … "version,login,vortex_info,vortex_shop:StrikeAndExit,vortex_shop:Unknown"` — les deux commandes
sont identiques octet pour octet, la boutique inconnue silencieuse.

## Clans sans clan (`clan.py`)

`clan.rs` reprend les réponses du mode sans clan : `ClanFilterSearchRequest`, `ClanSearchNameTagRequest` et
`ClanListRequest` renvoient leurs listes vides, `ShowClanInfoRequest` échoue avec `err_clan_noClanID`,
`ClanApplyInfoListRequest` et `ClanBattleStationInfoCommand` sont vides, `BattleStationHistoryListCommand` aussi,
`CompanyHierarchyRequest` donne les trois classements vides et un rang personnel à zéro, une candidature à un clan
inconnu répond `err_select_clan`, le retrait d'une candidature inexistante `err_clan_apply` avec les mises à jour
d'argent, et les demandes de membre (sortie, suppression, acceptation/refus, descriptions, rangs, messages, diplomatie,
salaire...) répondent le texte `err_clan_user_not_in_clan` ou rien, avec la ligne de journal `clan request while
clanless: <requête>` du fork. Les réponses partent avec la note `sosyal: <requête>` (social.py).

`FoundClanRequest` porte les refus de la création d'un clan : clan déjà présent (`err_user_in_clan`), délai de 48 h
après une sortie (`clan_user_2dayblock`, réglage `clan_cooldown`), nom ou tag vide (`clan_errmsg_required` avec le
placeholder `_NAME_` = `:res:clan_name`/`:res:clan_tag`), nom de plus de 50 caractères, description de plus de 2 000,
tag invalide (`1` à `4` lettres/chiffres ou `-_.!?*+`, sans le tag réservé `[CM]` et ses sosies), nom interdit, et
crédits insuffisants pour les 300 000 de fondation (`clan_errmsg_user_not_enough_money`). La création réelle (clan,
membres, candidatures) reste à porter : au-delà des refus, la requête n'est pas traitée. Vérification :
`tools/game_diff … clan_found_empty,clan_found_tag:TAG,clan_found_name:Tester,clan_found:T:Tester,
clan_found:toolongtag:Tester,clan_found:T:admin` — `FoundClanCommand` et textes identiques octet pour octet.

`LoginInitClanRequest` répond la fenêtre sans clan (`LoginInitMyApplyCommand` : candidatures et refus vides, coût de
fondation, compagnie du pilote avec ses chiffres — membres, vaisseaux, EP, aliens, honneur, points).
`ChangeClanFirmaRequest` porte ses refus (`firmChange_notavailable` pour une compagnie invalide ou identique,
`err_changing_company_tips` hors X-1, `err_clan_firmchange_closeQuest` avec une quête active,
`not_enough_uridium` sans les 5 000 U), avec la compagnie renvoyée. Non portés : `FoundClanRequest` et le changement
de compagnie réussi (il crée le clan ou change la faction et la carte), ainsi que le clan lui-même, ses membres,
messages, diplomatie et station de combat (serveur d'amis). Vérification : `tools/game_diff …` avec
`clan_req:<requête>` pour les recherches, listes, `ShowClanInfo`, candidatures, sortie et demandes de membre —
réponses identiques octet pour octet, journal compris.

## Fiesta Gate hors événement (`Birthday2025PointRewardRequest`, `Birthday2025ClaimRequest`, `Birthday2025GateEnterRequest`)

`fiesta.rs` reprend la fenêtre des points (`Birthday2025PointRewardCommand` : niveau atteint, points du palier suivant,
liste des 50 paliers, paliers réclamés), la réclamation (sans AP, aucun palier n'est atteint : fenêtre et mises à jour
d'argent, comme le fork) et la fenêtre d'entrée hors événement (`Birthday2025GateWindowCommand` : cinq difficultés,
coût en coupons, probabilités et lots). Les données viennent de `extra_events.json` (`fiesta`), l'état du profil
(`fiesta.ap`, `claimed`, `on`) est créé à la demande. Vérification : `tools/game_diff … "version,login,
fiesta_points:0,fiesta_points:1,fiesta_claim:0,fiesta_claim:1,fiesta_gate:1"` — fenêtre des points, silences,
réclamation et fenêtre d'entrée identiques octet pour octet. Les paliers avec AP, l'entrée réelle et la carte de la
Fiesta restent à porter avec le moteur de portes d'événement.

Les portails eux-mêmes sont maintenant portés : `fiesta.rs` (`enter`, `finish`) vérifie la difficulté ouverte et les coupons, donne
les points d'activité, ouvre la difficulté suivante et suit l'édition en cours (table de gains de décembre) ; `EventPortals`
charge les portails de Fiesta et de l'Invasion avec ceux de `event_gates.json`, et `gate_run.rs` les déroule.

## Ancienne Invasion (`invasion.py`)

`invasion.rs` tient la course des compagnies : un point par alien, des points virtuels chaque minute, le compteur de vagues
(portail sans fin, par compagnie et par niveau), la fenêtre et le booster de dégâts selon le rang à la fin. Vérification des deux :
`tools/mode_diff/fiesta_compare.py` (22 étapes, 0 écart) et `--over` (8 étapes, 0 écart). Différence voulue : LibreOrbit compte
un alien dès sa chute, OpenOrbit 0,3 s après ; le score envoyé avec la fin d'une vague peut donc avoir un point de plus.

## Mimesis Mutiny (`mimesis.py`, `mimesis_chest.py`)

`mimesis.rs` tient les départs (un par heure, ou à chaque entrée avec le réglage des sessions toujours ouvertes), les clés d'escorte, la
mission quotidienne dans la radiation, le trajet du cargo, les scores, les récompenses par palier et le prix du classement. L'escorte
est un `Mode` avec sa propre boucle (`own_loop`) : elle n'utilise pas les vagues de `mode_run::Run`, seulement ses actions.
`lo-net::escort` branche le portail, la fenêtre, la zone protégée (radiation en dehors), les réparations gratuites sur place ou à la
station et les effets des boîtes Mimesis. Les cartes d'escorte portent des numéros de zones du Labyrinthe gelé : celui-ci est
fermé pendant une escorte.

Vérifications : `tests/mimesis_run.rs` (24 escortes entières et 400 demandes avec la même graine, identiques) et
`tools/mode_diff/mimesis_compare.py` (23 étapes, 0 écart, avec chacun des sept effets de boîte). Différence voulue,
comme pour l'Invasion : un alien compte dès sa chute, OpenOrbit 0,3 s après. Corrigé au passage : les aliens des vagues n'écrivent plus
« attacking » dans le journal, comme chez OpenOrbit.

## Vortex of Greed, la séance (`vortex.py`)

`vortex.rs` tient la semaine, le plafond de pièces, le Vanguard, l'achat dans les deux boutiques et l'entrée par le portail (niveau 13,
séance ouverte). `vortex_run.rs` (`Raid`) est un `Mode` avec sa propre boucle : vagues de boîtes et d'aliens, Deadly Battleray, porteur
du trésor, zones d'évacuation, indication de la zone la plus proche, compteurs. `lo-net::raid` branche les boîtes à pièces, les zones
et la réparation gratuite sur place après dix secondes (option 13).

Vérifications : `tests/vortex_run.rs` (16 séances entières et 400 demandes avec la même graine, identiques) et
`tools/mode_diff/vortex_compare.py` (28 étapes, 0 écart ; les aliens y sont agressifs, avec des délais courts et des récompenses égales).
Différences voulues : un alien compte dès sa chute, OpenOrbit 0,3 s après ; une ligne de journal en plus par boîte ramassée.

## World Boss (`world_boss.py`)

`world_boss.rs` tient les créneaux, l'état de la sauvegarde, les paliers de l'événement et leurs récompenses, les trois listes de la
fenêtre (`PublicWorldBossRequest` : l'information tout de suite, les raids et les rangs 0,5 s après) et la fin de l'événement (les fragments
restants deviennent de l'honneur). `world_boss_run.rs` (`Battle`) est un `Mode` avec sa propre boucle : préparation, Forteresse et quatre
Gardiens, quatre phases, toutes les attaques, balise de soin, boîtes Dreadfyre, rang et titres, reprise du combat après une mort ou une
déconnexion. `lo-net::boss` traduit ses actes pour la carte. La carte compte les dégâts, le combat les lit à chaque pas (`Foe::taken`) ;
`Tune` a gagné `Reduce` (part de dégâts retirée par les Gardiens), `Hull` et `Hold`.

Vérifications : `tests/boss_run.rs` (15 combats entiers et 300 demandes avec la même graine, identiques) et
`tools/mode_diff/boss_compare.py` (32 étapes, 0 écart : Forteresse détruite d'un côté, enfuie de l'autre). Différences voulues : OpenOrbit fait
apparaître une Forteresse pour mesurer la force du pilote et la laisse affichée au centre chez le client, LibreOrbit mesure sans l'afficher ;
un alien compte dès sa chute, OpenOrbit 0,3 s après.

## Kristallon Apotheosis (`apotheosis.py`)

`apotheosis.rs` tient la semaine et son classement, les fenêtres de collecte, les aliens à détruire sur les cartes X-2 à X-8, le portail, la
fenêtre (`ApotheosisProgressRequest`) et les récompenses avec leurs limites hebdomadaires. `apotheosis_run.rs` (`Fight`) est un `Mode` avec
sa propre boucle, comme celui du World Boss dont il reprend les outils : attente, trois phases, faille, glace, radiation, reprise après une
mort ou une déconnexion, vingt boîtes à clé. `lo-net::emperor` fait vivre la collecte sur la carte du pilote et ouvre le combat.

Deux corrections générales trouvées par la comparaison : une clé reçue en récompense met à jour son compteur à l'écran, quel que soit le
type de clé ; seuls les aliens de la population de la carte s'enfuient quand leur coque est basse, plus ceux des modes et des événements
(`AlienEntity::visitor`).

Vérifications : `tests/apotheosis_run.rs` (15 combats entiers et 500 demandes avec la même graine, identiques) et
`tools/mode_diff/apotheosis_compare.py` (26 étapes, 0 écart). Le scénario se joue sur une carte plus grande que la 510 : OpenOrbit y fait
arriver le pilote sous le bord de la carte (10500, 9050 alors qu'elle s'arrête à 6550), dans la radiation. LibreOrbit fait pareil.

## Boîtes à clé : l'ouverture en 3 s (`world.open_booty`, `booty_tick`, `finish_booty`)

Une boîte à clé ne s'ouvre plus d'un coup : le rayon de collecte et son compte à rebours durent 3 s (`loot::OPEN_SEC`). Un second clic répond
que la collecte est en cours ; partir, sauter ou mourir l'annule, sans perdre la clé. À la fin, la clé est dépensée (avec sa ligne au journal
de bord), le contenu est donné par la fonction de récompense commune, réglages du panneau compris, et la boîte reviendra ailleurs. La session
tient l'ouverture (`Session::opening`, `lo-net::pickup`) ; `MapCmd::BoxCheck` et `TakeBox`, devenus inutiles, sont retirés.

Vérification : `tools/booty_diff/compare.py` (21 étapes, 0 écart : sans clé, achat automatique, double clic, départ, argent, paquet, objet).

## Changer de vaisseau (`world.reload_ship`, `ship_warp.py`)

`lo-net::hangar` recharge le vaisseau après un changement dans le hangar ou une nouvelle apparence : `ShipInitializationCommand` et les objets
de la carte, puis le client redemande le reste (`ReadyRequest`). Chaque vaisseau attend là où il a été laissé : si c'est sur une autre carte,
le pilote y est emmené. Le téléport de vaisseau (fenêtre, coupon ou 200 uridium moins la remise Premium, décompte de 10 s, annulé par un
déplacement ou une attaque) suit le même chemin. Différence voulue : un saut de carte pendant le décompte l'annule ; dans OpenOrbit, plus aucun
téléport n'était alors possible jusqu'à la reconnexion.

Corrigé au passage :

* « à la station » (`docked`) suit la règle d'OpenOrbit : position réelle du vaisseau, en vie, hors combat, sans saut en cours ;
* l'inventaire complet n'est renvoyé au client que s'il a changé (`SentItems`, `new_counts`), et non plus à chaque changement de carte ;
* une carte rechargée (réparation, vaisseau) ne compte plus comme une nouvelle connexion pour les quêtes du passe ;
* une réparation ne remet plus le pilote en combat pendant 5 s.

Vérification : `tools/hangar_diff/compare.py` (25 étapes, 0 écart).

## Stations de combat de clan (`cbs.py`)

Règles dans `lo-game::cbs` (`cbs.rs`, `cbs/window.rs` pour les fenêtres, `cbs/raid.rs` pour les combats), session dans `lo-net::stations` :

* modules : pose, retrait, amélioration, réparation, remplacement ; construction, déflecteur, réparation d'urgence, journal et classement ;
* seul, l'état des astéroïdes est dans la sauvegarde ; sur un serveur partagé, il est dans un fichier commun à tous, et chaque session
  apprend par la carte ce que les autres ont fait ;
* combat : lasers, roquettes et lance-roquettes sur les modules, tirs de la station sur les pilotes ennemis et leur P.E.T., raids d'aliens
  de 19 h ;
* avantages : bonus d'EP, d'honneur et de dégâts, prix du minerai, protection à quai ; quitter ou dissoudre un clan rend les modules ;
* un module absent des astéroïdes connus répond toujours `BattleStationErrorCommand` UNSPECIFIED.

Ordre des verrous : sauvegarde, puis stations communes, puis clans ; jamais la sauvegarde d'un autre joueur en tenant la sienne.

Corrigé au passage : la mort du pilote met fin à son attaque sans message (LibreOrbit envoyait un arrêt de tir à la sélection suivante).

Les clans de bots ont leurs stations aussi (`cbs/bots.rs`, voir « Stations de clan des bots »).

Reste : P.E.T. en garde ou en kamikaze sur un module, commande `battleStation` de la console GM.

Vérification : `tools/cbs_diff/compare.py` (80 étapes, 0 écart ; `--prime`, raid de 19 h : 17 étapes, 0 écart, le nombre d'aliens et les
dégâts étant tirés au hasard) et `crates/lo-game/tests/cbs_run.rs` (deux jours simulés, même graine : clans rivaux, déflecteur, réparations).

## Boutiques d'événement hors période (`stores.py`)

`stores.rs` reprend les réponses des boutiques d'événement quand leur période est fermée : les boutons « acheter »
de Mileage Market, du VIP Merchant et des bundles Returnee renvoient `ExpeditionBuyTicketCommand` (result false,
pile vide) puis l'écran « … Shop > Extras (uridium). » ; les échanges Mileage et VIP sans jeton ou sans achat
renvoient leurs commandes « insufficient resources » ; la réclamation Returnee hors campagne et les actions Return of
Hero / A New Hope ne répondent rien. La requête `ReturneeLoginHideUIItemRequest` suit `returnee_hide` : sans
campagne, le profil reçoit `stores` vide, l'élément de menu `returnee_login` est cherché dans `@arayuz` et renvoyé en
`WindowItemCommand` avec ses champs, `visible` faux et `maximized` faux (rien si le menu n'a pas l'élément). Une
campagne finie pose `off` vrai. Vérification : `tools/game_diff … store_req:<requête>` pour les neuf et
`returnee_hide` — réponses et journaux identiques octet pour octet.

## Récompenses quotidiennes (`daily_rewards.py`) et renouvellement des listes (`reward_renewal.py`)

`reward_renewal.rs` reproduit le renouvellement déterministe des listes : valeurs unitaires tirées des douze
calendriers de connexion (`daily_login.json`), Monthly Deluxe gardé tel quel au mois enregistré (`2026-11`) puis
réécrit chaque mois (mêmes genres, mêmes valeurs, dernier jour parmi les équipements réels), Bonus Calendar d'un
événement réécrit depuis la liste enregistrée avec la monnaie de l'événement, tirages par
`random.Random(zlib.crc32(repr(clé)))` (`lo_core::pyrandom`, `pycrc::crc32`). Vérification :
`crates/lo-game/tests/reward_renewal.rs` contre `tests/fixtures/reward_renewal.json` écrit par
`tools/reward_diff/gen_fixture.py` — six mois du Monthly Deluxe et huit Bonus Calendars identiques.

`daily_rewards.rs` porte les trois fenêtres et leurs réclamations : Mini Client (`mini_event` par type
`MiniClientReward`, état `mini_client` remis à zéro au changement de période, liste de l'événement ou renouvelée,
`MiniClientRewardInfoCommand`, réclamation avec journal `   Mini Client reward: day N …`), Monthly Deluxe
(`monthly_deluxe`, jour calculé depuis `start`, liste du mois de départ, `MonthlyDeluxeInfoCommand` avec
`timeToPassEnd` négatif sans abonnement, `deluxe_roll` du mois en réserve, réclamation avec journal
`   Monthly Deluxe day N: …`), Unity (`unity_reward`, sept jours de quêtes, états des conditions par
`quest::with_state` — le moteur de conditions de `quest.py` —, `EventUnityClientRewardQuestCommand` du jour, avant
et après, réclamation avec journal `   Unity client reward claimed: N`). Le groupe `PASS_LOGIN` « reward » de la
connexion (Monthly Deluxe, Unity, Mini Client) vient de `login_msgs`, filtré par les messages présents dans
l'enregistrement. Vérification : `tools/game_diff … version,login,mini_claim,unity_claim:501000,daily_deluxe` —
fenêtres de connexion, jour Mini Client et journal, quêtes Unity, reçu du Monthly Deluxe et journaux identiques
octet pour octet (`timeToPassEnd` à la tolérance d'horloge). La progression des quêtes Unity par les événements du
jeu (`unity_event`, `quest_tracker.advance`) et l'achat de l'abonnement dans la boutique restent à porter.

## Passes de mode (`VoyagersUIRequest`, `TrinityTrialsUIRequest`)

`mode_passes.rs` reprend les fenêtres des passes de Voyagers' Ascent et Trinity Trials (`VoyagersPassCommand`,
`TrinityTrialsPassCommand`) : seuils de niveaux, pistes gratuite et VIP (`PassItemModule` avec les statuts 0 verrouillé,
1 réclamé, 2 réclamable, 3 niveau non atteint), VIP acheté ou badge dans l'inventaire, `remainSeconds` jusqu'au
prochain mois, expérience du niveau courant et du suivant. L'état `passes.<mode>` du profil est remis à zéro au
changement de mois. La fenêtre Trinity (`optionalType` 1) est seule portée : INIT et DROP_LEVEL portent aussi la
fenêtre OS (niveaux, amélioration, Xyralith) et restent à faire, La fenêtre OS de Trinity (`optionalType` 0 ou 2, `TrinityTrialsDropLevelCommand`) et l'amélioration
(`TrinityTrialsDropLevelOptionalRequest`, Quantum Prism ou Xyralith) sont portées : état `pve.trinity_os`, niveaux,
probabilités de rareté, coûts, minuteur, statut et refus identiques. Les réclamations (`VoyagersClaimPassRewardRequest`,
`TrinityTrialsClaimPassRewardRequest`) sont portées : niveau demandé ou 0 pour tout ce qui est réclamable, récompense
donnée par `shop.reward`, niveaux marqués réclamés, fenêtre renvoyée, journal `<nom> pass: cannot be taken (level N)`
sinon. Vérification : `tools/game_diff … "version,login,voyagers_ui,trinity_ui:1"` — les deux commandes sont identiques octet
pour octet (`remainSeconds` à la tolérance d'horloge) ; `voyagers_claim:1:0,voyagers_claim:0:0,trinity_claim:1:0,
trinity_claim:0:0` — récompense du niveau 1, statuts, fenêtres et journaux identiques.

## Achievements et titres (`achievement.py`)

`achievement.rs` porte ce que demande `AchievementListRequest` : l'état du profil (`achievements` : scores, ensembles,
niveaux, dates, titres, titre choisi), la synchronisation (`sync` : niveau du pilote et du P.E.T., vue 3D
`displayUse2d`, objets équipés et designs de drones) mesurée comme le fork (`Level` avec l'incident `LEVEL`,
`Uses3D`, `EquipItem`), les niveaux dont la condition est tenue (titres ajoutés, ligne de journal
`   achievement: <id> level N (+P points, unvan …)`), et la liste (`AchievementListCommand` : achevés, en cours, sept
suivants, `displayTitleId`, titres possédés). La requête applique d'abord un changement de titre (`displayTitleId` :
`0` aucun, `-1` retrait avec le texte `0|n|trm`, l'id d'un titre possédé avec `0|n|t|…`, journal `unvan: …` ou
`title not selected: …`), puis synchronise et renvoie la liste. Les notices de réussite (`0|A|ACG`) restent en
attente tant que la carte n'est pas chargée, comme le fork. Les autres événements de jeu (combat, boîtes, portes,
quêtes, temps de jeu…) viendront avec le monde : `measure` ne comprend encore que les classes de la synchronisation.
Vérification : `tools/game_diff … achievements,achievements:1138,achievements:-1` — trois listes, les textes de titre
et les journaux identiques octet pour octet (`lastUpdate` à la tolérance d'horloge).

## Deep Space Echoes (`echoes.py`)

`expedition.rs` porte deux refus de l'expédition et la liste des vaisseaux : une sélection vide répond
`ExpeditionSelectShipCommand` en échec (pile générique) et `ExpeditionShowUiCommand` type 6 (« choisissez un
vaisseau ») ; un vaisseau hors du roster répond l'écran « This ship cannot be used. » ; `ExpeditionShipListRequest`
liste les vaisseaux du hangar avec coque, bouclier, nano-coque, slots et l'état « détruit » du run. Les réponses partent avec la
note `mod: <requête>`. `ExpeditionInfoRequest` construit l'information (niveau, permis, classement, récompenses du mois, première fois,
temps, fin du mois, récompenses normales) ; `ExpeditionResetRequest` remet le niveau à 1 et vide le roster (journal
`Echoes reset`) ; `ExpeditionBuyTicketRequest` achète le permis (8 000 U, refus et succès) ; `ExpeditionJumpTargetLevelRequest`
refuse un saut impossible (cible, bloc, uridium) avec le texte brut. Vérification : `tools/game_diff …
exp_select,exp_activate:0,exp_ships,exp_info,exp_reset,exp_ticket,exp_jump:6` — commandes, écrans, informations et
journaux identiques octet pour octet (et l'achat du permis avec `--money`). 

`echoes.rs` porte les niveaux : le roster, le départ (permis, ordre tiré au sort dans un bloc de cinq, carte), les vagues, le
vaisseau à protéger ou à escorter, les récompenses, le coffre Echo. `lo-net::modes` ouvre les fenêtres du hall et joue le niveau ;
`lo-world` détourne la moitié des tirs vers le vaisseau allié (`shot_at_ally`) et tient les groupes en embuscade (`ambush`).
Comparé par `tools/mode_diff/echoes_compare.py` (en direct) et `crates/lo-game/tests/echoes_run.rs` (les 50 niveaux, même graine).

## Entrées de Voyagers et Trinity (`VoyagersGateEnterRequest`, `TrinityTrialsGateEnterRequest`)

`arena.rs` porte les refus d'entrée des deux modes : une difficulté impossible ou une arène fermée répond la fenêtre du
mode (`VoyagersGateWindowCommand` avec étoiles, secondes, jetons, entrées gratuites ; `TrinityTrialsGateWindowCommand`
avec les arènes du jour, l'arène ouverte, l'entrée gratuite) et l'écran « You cannot enter this difficulty right now. »
ou « This arena or difficulty is not available right now. », avec le journal `cannot enter (...)`. L'état du jour
(`pve.<mode>.day`, `entries`) et les fenêtres sont ceux du fork. Vérification : `tools/game_diff …
voyagers_enter:0:0,trinity_enter:0:0` — fenêtres, écrans et journaux identiques octet pour octet. Les entrées réelles
(carte, vagues, étoiles, paliers, récompenses) sont dans `mode_run.rs`, `arena.rs` et `lo-net::modes`, comparées par
`tools/mode_diff/arena_compare.py` et `crates/lo-game/tests/arena_run.rs`.

BLOQUÉ : `ExpeditionBackRequest` ne renvoie rien par lui-même ; la session change de carte (`game.change_map` :
arrêt du monde, `JumpToServerCommand`, paquet d'entrée de la carte de la station et position enregistrée). Le
changement de carte de `world.py` n'est pas porté, donc la requête ne peut pas être servie fidèlement.

## Astral Ascension (`astral.py`)

`astral.rs` répond à trois requêtes : un loadout inconnu (`RogueLiteSelectShipRequest`) donne l'écran « This ship
cannot be selected. » ; sans run, `RogueLiteSelectRewardRequest` et `RogueLiteChangeEquipmentRequest` renvoient une
liste vide, que `game.py` envoie et journalise tout de même (`mod: … (0 messages, 0 bytes)`). La connexion suit aussi
`pve_modes.login_replace` : `RogueLiteInfoCommand` vient de `astral.info_cmd` (isAtGate faux, clés du CPU Astral,
highscore = somme des trois meilleurs runs du profil, sortie de run vide) et `RogueLiteRankEventInfoCommand` de
`rank_cmd` (le mois en cours, le joueur seul sans bots, plages de récompenses de la table 9). Vérification :
`tools/game_diff … rl_select:0,rl_reward,rl_change` et `version,login` — écran, réponses vides, indicateur et
classement identiques octet pour octet.

Le reste du mode : `astral.rs` tient le CPU et son portail, le vaisseau prêté (les vaisseau, drones et munitions du pilote
sont mis de côté pendant la partie, rendus à la sortie, à la mort ou à la fin), les 15 failles, les portails de récompense,
le choix d'un gain et l'équipement prêté ; `mode_run.rs` déroule les vagues et `lo-net::modes` fait les sauts.
`mode_run::Hangar` donne aux modes le changement de vaisseau de la boutique. Celui-ci (`Shop::activate`) emmenait toujours le
pilote à la position enregistrée du nouveau vaisseau ; comme dans OpenOrbit, seul le hangar le fait maintenant (paramètre
`travel`), ce qui corrige aussi le départ d'un niveau d'Echoes avec un autre vaisseau. Un badge VIP acheté en boutique
renvoie la fenêtre du passe Voyagers ou Trinity (`PveModes.bought`). Vérification : `crates/lo-game/tests/astral_run.rs`
(cinq parties, dont deux jusqu'au dernier boss, même graine) et `tools/mode_diff/astral_compare.py` (25 étapes, 0 écart).

## Eternal Black Light, choix sans run (`EternalBlacklightChooseOptionRequest`)

`ebl.rs` répond au choix de booster quand aucun run n'existe : `EternalBlacklightBoosterInfoCommand` avec trois options
vides (`boosterType` 0, `value` 0), `skillPoint` 0 et aucune liste de boosters actifs, comme `booster_cmd`. La
connexion suit `pve_modes.login_replace` : `EternalBlacklightInfoCommand` vient de `info_cmd` (vagues du profil,
compte du CPU EBL, boosters) et le classement de `rank_cmd` (vague la plus loin, joueur seul sans bots, plages de la
table 7, `lastUpdateTime` formaté depuis `best_at`). Notes `mod: <requête>`. Vérification : `tools/game_diff …
ebl_choose:1` et `version,login` — commande, indicateur, classement et journaux identiques octet pour octet. Le run
(vagues, points, boosters, carte) est dans `ebl.rs`, `mode_run.rs` et `lo-net::modes`, comparé par `tools/mode_diff/ebl_compare.py` et
`crates/lo-game/tests/ebl_run.rs`.

## Team Deathmatch et Sector Control, réponses sans match

Les deux modes sont maintenant complets (voir « Team Deathmatch » et « Sector Control » plus bas). Les réponses sans match des deux modes d'équipe : un match inconnu (`matchId` hors des paires)
répond `TeamDeathMatchErrorCommand` NO_MATCH ; une entrée avec un niveau hors des brackets répond
`TeamDeathMatchErrorCommand`/`SectorControlErrorCommand` ERR_LEVEL ; sans file ni match, la confirmation de draft et
la sortie ne répondent rien ; le détail d'un match inconnu de Sector Control ne répond rien non plus. L'aperçu du
lobby et les sorties de file répondent la fenêtre de l'événement ouvert : `TeamDeathMatchOverviewInitRequest` rend
`TeamDeathMatchOverviewInitCommand` puis `TeamDeathMatchOverviewCommand` (les matchs de la compagnie, `matchId` 1 et
3 pour la compagnie 1, `matchState` 0, compteurs à zéro, bracket du niveau ou premier bracket), les deux requêtes de
sortie de file rendent la même fenêtre (`TeamDeathMatchOverviewCommand` ou `SectorControlMatchOverviewCommand` avec
les `matches` du bracket). Le profil reçoit `tdm` (période, scores, matchs simulés vides) et `sc.matches` comme
`state`/`sim` quand aucun bot ne joue. Hors événement, les réponses restent ERR_ENDED (TDM) ou la fenêtre vide
(Sector Control). Les réponses partent avec la note `event: <requête>` (extra_events). Vérification :
`tools/game_diff … tdm_overview,tdm_leave,tdm_detail:999,tdm_join:1,tdm_draft,tdm_exit,sc_overview,sc_leave,
sc_detail:999,sc_join:1,sc_draft,sc_exit` — fenêtres, erreurs et silences identiques octet pour octet.

Cette comparaison-ci tourne sans bots, comme le serveur seul.

## Season Pass (`season.py`)

`season.rs` porte le Season Pass de la sauvegarde : la saison choisie parmi `tickets.json season.calendar` et les
saisons connues d'`event_appearances` (la plus récente qui n'est pas finie, ou la plus ancienne en mode progressif),
`begin` (état du profil, récompenses réclamées, valeur, quêtes saisonnières), les listes quotidiennes et
hebdomadaires tirées par `random.Random('<période>|<jour>').sample` (`lo_core::pyrandom`), la fermeture d'une saison
finie (récompenses des niveaux atteints, capitaines N.O.V.A. en attente), l'activation des Gold Pass en réserve, et
les fenêtres `SeasonPassStatusCommand` (coûts des points et de l'uridium, image et nom de la saison, temps restant),
`SeasonPassMissionInfoCommand` (états des conditions par `quest::with_state`, info de rafraîchissement),
`SeasonPointsInfoCommand` et `SeasonPassRewardInfoCommand` (trois pistes, niveaux réclamés). Le groupe `PASS_LOGIN`
« season » de la connexion vient de `login_msgs` (statut, missions, points, récompenses, capitaines en attente),
filtré par les messages présents dans l'enregistrement ; le journal `   Season Pass season started: …` suit `ensure`.
Les requêtes : `SeasonPassRewardClaimRequest` (récompense d'un niveau atteint, refus `sp_error_no-claimable-rewards`,
`SeasonPassRewardClaimCommand`, limite N.O.V.A.), `SeasonPassRewardClaimAllRequest` (tout ce qui est réclamable par
piste, capitaines en attente, `SeasonPassRewardInfoCommand`), `SeasonPassRefreshRequest` (quête journalière ou
hebdomadaire non terminée remplacée depuis le pool, première gratuite puis `refresh_ladder`, journal
`   Season Pass quest refreshed: …`) et `SeasonPassLevelPurchaseRequest` (achat borné au niveau maximum, coût en
uridium, refus ou succès avec points, grille et argent). Vérification : `tools/game_diff … version,login,
season_claim:1,season_claim:0,season_claim_all,season_refresh:999999,season_level:0,season_level:1` — fenêtres de
connexion, réclamations, refus et journaux identiques octet pour octet. Le tirage de la quête remplacée vient du
`random` global non semé du fork (non comparable octet pour octet). Restent à porter : la progression des quêtes par
les événements (`event`/`_event`, `quest_tracker.advance`), l'événement de niveau (succès), le `grant` de la boutique
(points achetés, Gold Pass) et le panneau (`catalog`, `switch_state`).

## Skylab, page d'un module (`SkylabViewModuleRequest`)

`skylab.rs` reprend la page d'un module : état du profil (`skylab.modules` depuis `start`, stockage, robots, transport),
prix de l'amélioration suivante (groupe, `costs`, frais de service du panneau), production horaire (collecteurs avec
efficacité et multiplicateur, raffineries, Xeno), productivité d'un collecteur (prix des robots, robots actifs et en
réserve), rangées de stockage (capacité actuelle et suivante, augmentation) et informations Xeno. Sur une sauvegarde
neuve, six modules comparés (base, collecteur, stockage, raffinerie, Xeno, transport) donnent des
`SkylabViewModuleBackCommand` identiques octet pour octet. L'achat de robots (`SkylabPurchaseRobotRequest`) ne répond rien pour un module qui n'en prend pas ou un type invalide,
comme `buy_robot` ; l'achat réel et les actions réelles (`SkylabActionRequest`) restent à porter.

## Skylab, production hors ligne et actions (`SkylabActionRequest`)

`skylab.rs` suit aussi l'horloge du module : l'état est créé à la connexion avec `last` (`game.py` le lit dans la
première boucle du monde), `advance` produit depuis `last` (collecteurs selon le niveau et l'efficacité, Xeno,
raffineries dans l'ordre `REFINE_ORDER` avec les entrées du stockage et les plafonds de capacité), puis remet `last`
à maintenant. Les montants sont des flottants comme dans le fork, et les modules absents du profil sont créés à
niveau 0 par la page (`Skylab.module`, un `setdefault`). `SkylabActionRequest` avec une sous-action vide renvoie
`SkylabMainViewCommand` (12 modules, énergie solaire et consommation, huit rangées de stockage) puis
`SkylabUnifiedReceiptCommand` ; une sous-action inconnue journalise `   Skylab: unknown operation '…'` et répond la
même fenêtre ; une sous-action connue non vide rend la requête sans réponse (les actions ne sont pas portées). Les
vues de collecteur, stockage, transport, Xeno et raffinerie utilisent désormais la même production et les robots du
profil (`robotsLeftTimeList`).

Vérification : `tools/game_diff … skylab_view:…,skylab_action:BASE_MODULE:,skylab_action:BASE_MODULE:bogus,
skylab_action:PROMETIUM_COLLECTOR:bogus --skylab-last=864000` — vues, fenêtre, reçu et journaux identiques octet pour
octet (796 et 801 octets). `--skylab-last=N` crée l'état Skylab dans la sauvegarde de test avec `last` N secondes
plus tôt : la production hors ligne remplit le stockage à sa capacité, donc le montant ne dépend plus du hasard de
l'horloge entre les deux serveurs (sur une sauvegarde neuve, la première unité produite suit l'heure de connexion).
Les actions réelles — upgrade, instantUpgrade, instantFinishUpgrade, abortUpgrade, setActive/setInactive,
startTransport — restent à porter.

## Systèmes d'événement hors période et systèmes annexes

`event_requests.rs` complète le R-Zone (`refraction_zone.py`) : `RzoneSignUpRequest` met en file
(`RzoneQueueingStatusModule`), et l'annulation, la confirmation (jamais reçue), le retrait et la sortie de carte
répondent l'état d'inscription (`RzoneRegistrationStatusModule`), comme `RefractionZone.handle`.

`event_systems.rs` porte les réponses déterministes de plusieurs systèmes hors de leur état de jeu : Galactic Trek
(`SpaceSearchRequest` silencieux hors événement, comme `galaxy_trek.handle`) ; la mission urgente
(`DiminishingQuestAcceptQuestRequest` silencieuse sans mission en attente) ; le warp de vaisseau
(`ShipWarpRequest`, porté en entier depuis, voir « Changer de vaisseau » ; sans favori : `msg_swnoactiveships` et `ShipWarpNotAllowedCommand`, journal
`   warp refused: msg_swnoactiveships`) ; le N.O.V.A. (`CaptainActionRequest` `getRosterList` → roster du profil,
`getResources` → ressource `nova.chip`) ; l'Hyperforge (`QuantumFluidCoreRequest` sans QFC : journal
`   Hyperforge: no such QFC (N)` et `QuantumFluidCoreDataListCommand` vide) ; et les verrous de sous-attributs
(`LockAttributeItemRerollRequest` sans drive/lens : `LockAttributeItemRerollCommand` en échec, liste vide, journal
`   Singularity Drive re-roll: <loot|None> failed`). Les notes suivent `game.py` : `event:` pour les systèmes
d'événement, `sosyal:` pour le warp, `yeni sistem:` pour le N.O.V.A., l'Hyperforge et les verrous. Vérification :
`tools/game_diff … cc_command,space_search:0,urgent_accept:1,ship_warp:1,captain:getRosterList,captain:getResources,
qfc:0,lock_reroll:0,lock_reroll:98780933,rzone_signup,rzone_cancel_signup,rzone_confirm,rzone_cancel,rzone_leave` —
messages et journaux identiques octet pour octet.

BLOQUÉ à ce moment-là (`ApotheosisProgressRequest` et `PublicWorldBossRequest` sont portés depuis) :
`ExpeditionBackRequest` (changement de carte de `world.py`).

## Lasers et boîtes à butin (`lasers.py`, `loot.py`)

`lasers.rs` porte les propriétés des lasers (`items.json` `lasers`) : `name_match` avec frontière de mot, `hit` (plage
de dégâts tirée au hasard, bonus alien, multiplicateur de cible, PvP), `flat_extra`, les munitions d'événement
(`event_ammo`, multiplicateur le plus grand des événements ouverts), `set_bonus`, `crit_chance`/`crit_damage`,
`overdrive`, `range_factor`, `hp_bonus`, `slow_proc` et le Fervor d'Asmodeus. Vérification :
`crates/lo-game/tests/lasers.rs` contre `tests/fixtures/lasers.json` écrit par `tools/lasers_diff/gen_fixture.py`
(tirs avec le même germe, tables de cibles, bonus, critiques, portée, PV, ralentissement, munitions, Fervor).

`loot.rs` porte les boîtes à butin (`boxes.json` et les lignes locales d'`event_appearances.box_rows`) : apparition
par carte et calendrier, délai de réapparition, objets uniques possédés, `design`/`gone`, tirage `pick_all`/`pick`
(paquets épiques, designs locaux, cache Blacklight et ses 10 000 uridium si le design est déjà possédé, boîte Battle
Pass sans événement qui rend la clé) et le compteur HUD `key_line`. Vérification : `crates/lo-game/tests/loot.rs`
contre `tests/fixtures/loot.json` écrit par `tools/loot_diff/gen_fixture.py` (apparitions, délais, objets uniques,
tirages avec le même germe, compteurs). La collecte réelle par le monde (`CollectBoxRequest` avec clés, achat
automatique) reste à faire avec `world.py`.

## Calendrier du panneau (`event_schedule.py`)

`event_schedule.rs` porte le calendrier du panneau : intervalles des événements (`event_calendar.intervals`), choix
manuel de l'état (`on` ouvre tout l'intervalle, `off` le vide), sessions des sections de carte (celles qui ont leurs
propres horaires ou périodes, avec leur type `map`/`alien`/`box` et leurs cartes), et sessions des contenus majeurs
(`major_content.json` : Vortex et sa session à double récompense, World Boss, Kristallon Apotheosis, Mimesis et son
délai d'entrée, `extra_events.json` : Title Frenzy), découpées par les intervalles ouverts de l'événement.
`next` rend le prochain intervalle d'un événement. Vérification : `crates/lo-game/tests/event_schedule.rs` contre
`tests/fixtures/event_schedule.json` écrit par `tools/schedule_diff/gen_fixture.py` (trois fenêtres dont une avec
choix manuels et une toujours ouverte, sept « prochains intervalles ») — identiques. L'endpoint `/api/calendar` du
panneau reste à porter avec les autres.

## Effets de statut (`status_effects.py`)

`status_effects.rs` porte les effets temporaires d'une entité : ajout, lecture des effets en cours, retrait par type
ou par source, expiration (types à recalculer), valeurs combinées (ralentissement le plus fort, infection, gel,
perte de précision plafonnée à 1, multiplicateur de bouclier, bonus de dégâts, invulnérabilité, plafond de vitesse,
effet d'aptitude, facteur de vitesse), les coups de poison (valeur, montée, maximum, restant, prochain coup) et les
bonus de profil qui en découlent (`mods`). Vérification : `crates/lo-game/tests/status_effects.rs` contre
`tests/fixtures/status_effects.json` écrit par `tools/status_diff/gen_fixture.py` (dix-huit effets, valeurs
combinées, poison, expiration, retraits, bonus) — identiques. Le monde appliquera ces effets.

## Points d'événement (`event_points.py`)

`event_points.rs` porte les événements à score : configuration (`events.json scoring`), état de la période (une
nouvelle période déplace l'ancienne dans `_unpaid`), progression (`add` : ligne `0|LM|ST|EPP|n`, paliers atteints avec
récompenses et écran `… - N points reached!`, remise à zéro des paliers quand l'événement le demande), points de
classement (`score`), points par alien tué (`on_kill`, avec le double sur la carte de sa compagnie) et par porte
terminée (`gate`) ; la fin d'un événement donne la participation et la récompense de classement (1er en solo,
`EventRewardConfirmationCommand`), journalise `   <nom> ended: points …, progress …` et rend l'argent. Le tick de 5 s
(`tick`) est lancé au démarrage du monde, comme `world.session_tick`. Vérification :
`crates/lo-game/tests/event_points.rs` contre `tests/fixtures/event_points.json` écrit par
`tools/points_diff/gen_fixture.py` (événements forcés : Blacklight Surge, Pirate Raid, Hatching Out ; deux paliers,
kills allié/ennemi, porte, puis fin des quatre événements à score) — messages, états et journaux identiques.

## Fin d'événement (`event_end.py`)

`event_end.rs` convertit en honneur les monnaies restantes quand un événement se termine (bonbons et bonbons dorés,
luminium plafonnée à 10 000, éclats de la Saint-Valentin, clé de Battle Pass de tout événement avec `BattlePass`),
supprime les CPU d'événement (`event_gates.json cpu`), supprime le Byte Remnant 24 h après la fin de Mimesis Mutiny
(`event_cleanup`) et donne le titre du Labyrinthe gelé (Elite Marksman) au premier. Les événements vus ouverts sont
notés dans `event_end` ; la conversion part au premier tick après leur fermeture, avec les messages d'inventaire, la
ligne `0|LM|ST|HON|n|total`, l'entrée de carnet et le journal du fork. Le tick d'une seconde est lancé au démarrage
du monde, comme `extra.tick`. Vérification : `crates/lo-game/tests/event_end.rs` contre
`tests/fixtures/event_end.json` écrit par `tools/eventend_diff/gen_fixture.py` (Halloween + Empyrian vus ouverts puis
fermés, CPU de Plutus, Byte Remnant, titre du Labyrinthe) — messages, journaux et état identiques.

## Classements mensuels (`monthly_rankings.py`)

`monthly_rankings.rs` tient les classements mensuels d'Astral Ascension (meilleurs trois runs) et d'Eternal Black Light
(vague la plus lointaine) : enregistrement d'un run, enregistrement d'un bot (état du bot), valeur du mois (`month` ou
`prev`), lignes et tableau (le joueur seul sans bots), titre de set du mois (`title_for`) et paiement d'un mois fini
(rang, récompenses de la plage, monnaie par `gain`, titre). Le paiement se fait à la connexion et toutes les minutes,
comme `MonthlyRankings.login_msgs`/`tick` ; le gain d'uridium passe par `ranks::gain_currency` et la banque. Vérification :
`crates/lo-game/tests/monthly_rankings.rs` contre `tests/fixtures/monthly_rankings.json` écrit par
`tools/monthly_diff/gen_fixture.py` (enregistrements, lignes, tableau, titres, paiement de deux mois) — messages,
journaux, gains et états identiques.

## Astuces (`tips.py`)

`tips.rs` complète les astuces : `owned_items`/`used` (CPU d'emplacement, lance-roquettes, design de vaisseau, porte
entamée), `for_purchase` (changement de vaisseau, premier équipement), `show` (fenêtre `HintWindowAddComand` une
seule fois, types connus du client, astuces fermées et réglage `hints`), `level` (première invitation non encore vue
jusqu'au niveau atteint, une fenêtre à la fois) et `event_tips` (description d'un événement de carte une fois par
période, `NormalTipsCommand`). Vérification : `crates/lo-game/tests/tips.rs` contre `tests/fixtures/tips.json` écrit
par `tools/tips_diff/gen_fixture.py` (fenêtres, fermeture, niveaux 1 à 13, fonctions utilisées, notifications) —
messages, journaux et états identiques. Les appels par la montée de niveau (`world.py`/quêtes) et par les
notifications d'événement (`event_maps.py`) restent à brancher.

## Enchères, rivaux virtuels (`auction.py`)

`auction.rs` complète les rivaux virtuels : `plan` (intérêt, budget selon le prix ou la fourchette, pas de mise,
moment des mises, nom et identifiant, tous tirés par `random.Random('<type>|<loot>|<fin>|<niveau>')`), `rival`
(mises du plan jusqu'à `now`, blocage des Timid/Moderate sur la mise du joueur, réponse des Competitive/Aggressive
après un délai de réaction tiré par `random.Random('<graine>|<instant>')`, au plus tard 5 s avant la fin), et
l'intégration au calcul des fenêtres (`highestBid`, nom et identifiant du plus offrant, minimum d'offre) et
l'historique (gagnés et perdus du profil, puis les gagnants rivaux des périodes terminées). Vérification :
`crates/lo-game/tests/auction_rivals.rs` contre `tests/fixtures/auction_rivals.json` écrit par
`tools/auction_diff/gen_fixture.py` (trois lots heure/jour/semaine × quatre niveaux, plans et mises à trois instants
avec et sans mise du joueur) — identiques. Restent le règlement de fin de période (récompense, courrier), les
auto-enchères et alarmes du panneau et les événements.

`refraction_zone.py` : l'état de file est conservé par la session (`rzone_queued`) et renvoyé par le paquet de départ
du monde (`attach`) comme `RzoneStatusCommand` avec `RzoneQueueingStatusModule` ; les annulations le remettent à
l'état d'inscription (vérifié par les requêtes ; le paquet « ready » complet reste à comparer avec le monde).

## Menus du panneau pendant le jeu (`panel_channel.py`)

`lo-net::panel_channel` ouvre le même serveur HTTP local (127.0.0.1:8098, clé tirée à chaque démarrage dans `panel_channel.json`, lisible
par ce seul utilisateur). Une demande du panneau part dans la session du joueur (`FromMap::Panel`), qui la traite comme un paquet du client :
mêmes prix, règles et compteurs, et le client reçoit aussi les réponses. `?record=` choisit la sauvegarde d'un joueur supplémentaire. Les pages
(Boutique, Hangar, Skylab, Enchères) sont dans `lo-game::panel_view`, `Skylab::panel` et `Auction::panel` ; `lo-panel::game_api` relaie
`/api/game/*`, et la passerelle distante s'en sert déjà pour ses menus. Restent les routes des bots (`/bot/*` répond comme sans bots).

`tools/panel_diff/channel_compare.py` compare les deux serveurs : 252 étapes, 0 écart. Il a aussi fait corriger ce qui manquait en jeu :
l'abonnement aux boosters (achat, arrêt, renouvellement toutes les 5 s, pause faute d'argent ; le renouvellement n'est pas comparé), le prix
des emplacements du P.E.T., la munition choisie des CPU d'achat automatique, le niveau 1 des équipements du P.E.T., le refus d'un niveau trop
haut en boutique, et l'argent écrit en nombre décimal dans la sauvegarde.

## Bots : langues, noms et personnalités (`bot/language_data.py`, `name_style.py`, `personality.py`)

Premier morceau de `lo-bots` : effectif d'un pack (nom, compagnie, archétype, traits, habitudes, style d'écriture), humeur, mémoire des
autres pilotes, fuseau horaire et heures de jeu.

Vérification : `crates/lo-bots/tests/personality.rs`, mêmes graines qu'OpenOrbit (effectifs, noms décorés, humeurs, mémoires, choix).

## Bots : catalogue (`bot/catalog.py`)

`lo-bots::catalog` et `lo-bots::gear` : prix de la boutique, force d'un équipement (compétences, améliorations, modules, noyaux quantiques,
armes à particules, P.E.T.), rendement et danger d'une carte, trajets, minerais. Le catalogue standard de la boutique, qui était dans le
panneau, est maintenant dans `lo-game::shop_catalog` pour servir aux deux.

Vérification : `crates/lo-bots/tests/catalog.rs` (400 équipements tirés, tous les prix, 500 évaluations de cartes, 500 trajets).

### Dossier et style de jeu d'un bot (`bot/state.py`, `bot/playstyle.py`, `bot/game_settings.py`)

`lo-bots::bot` : fiche du pilote (progression, dépenses, bonus, statistiques, événements), horloge réelle ou simulée. `lo-bots::playstyle` :
talents, goûts, manies, façon de dépenser, apprentissage, motivation, sessions, forfaits d'uridium, cartes évitées après une mort.
`lo-bots::rules` : réglages de jeu propres au pack. L'humeur, la mémoire et le style vivent à part pendant l'exécution et retournent dans la
fiche à l'enregistrement.

Vérification : `crates/lo-bots/tests/state.rs`, 45 pilotes suivis sur 45 étapes chacun, toutes les réponses comparées après chaque étape.

### Économie des bots (`weapons`, `extras`, `modules`, `particles`, `progression`, `lab`, `skylab`, `technology`, `loot`, `builds`, `appearance`, `pet`, `goals/shopping`)

Munitions et réapprovisionnement, extras et CPU, modules de vaisseau, noyaux quantiques et Hyperforge, armes à particules, arbre de
compétences, améliorations, raffinage et laboratoire, Skylab, technologies, lance-roquettes, coffres à clé, assemblage, hangar et vaisseau
souhaité, apparence, P.E.T., choix des achats. Les tirages qu'OpenOrbit fait avec le générateur global se font ici avec celui du pilote.


Vérification : `crates/lo-bots/tests/economy.rs`, 48 pilotes sur 60 étapes chacun, réponses et fiches identiques.

### Activités des bots (`galaxy_gates`, `modes`, `events`, `palladium`, `blacklight`, quêtes de `goals/quest`)

Générateur de portails, estimation d'une porte ou d'un mode à partir de ses vagues, entrée, récompenses et limites, Dispatch, Galaxy Trek,
extraterrestres et coffres d'événement, Battle Pass et Season Pass, Palladium et son échange, équipe Black Light, avancement des quêtes.

Comportements d'OpenOrbit gardés tels quels : ses bots n'entrent jamais dans le Frozen Labyrinth (ses heures sont des paires) ni dans les portes
d'Invasion sans niveau maximal, et ne gagnent rien au Galaxy Trek (les noms des récompenses ne sont pas ceux des données).

Vérification : `crates/lo-bots/tests/activities.rs`, 48 pilotes sur 70 étapes chacun, réponses et fiches identiques.

### Décisions des bots et vie hors carte (`brain`, `abstract_sim`, `goals/`, `manager`, `simple`, matchs de `modes`)

`lo-bots::crowd` (l'effectif d'un pack : inscriptions, connexions, sessions, décisions, `state.json`), `brain` (choix d'un objectif selon le
caractère, l'humeur et les événements), `goals` (achats, repos, quêtes, portes, chasse, exploration, modes, PvP, vente, entraide, raids,
Palladium, files et matchs), `off_map` (trajets, chasse, morts et rencontres d'un bot sans vaisseau sur une carte), `matches` (Team
Deathmatch et Sector Control entre bots), `fights` (combats entre compagnies et guerres de clans), `simple` (mode simple). Le reste du serveur
(groupes, clans) passe par le trait `Society`. Côté règles, `lo-game::galactic_strife` contient les points, les séries et les paliers.

Le gestionnaire est lancé par le serveur (voir plus bas, « Bots sur les cartes »).

Restent à porter de ces fichiers : les ordres d'un groupe ou d'un clan écrits dans le tchat, les avertissements, le tchat
(l'appel à la bataille, les bonjours et au revoir sont seulement signalés par `Crowd::cues`), les matchs où un joueur
attend des bots, la partie du joueur de Galactic Strife (fenêtres, coffres, protections).

Vérification : `crates/lo-bots/tests/crowd.rs`, dix packs joués par le gestionnaire d'OpenOrbit et par celui de LibreOrbit avec les mêmes graines
(débutants, vétérans, retour après une absence, départ avancé, mode simple, et les cinq événements entre pilotes) : 367 pilotes suivis du
début à la fin, aucune différence. Les groupes et les relations de clans y sont simulés des deux côtés ; tchat et vie sociale sont coupés.

### Bots sur les cartes (`bot/ship.py`)

`lo-net::bots` lance le gestionnaire du pack nommé par `OO_BOT` et donne un vaisseau aux bots des cartes où se trouve un joueur : ils
rejoignent la carte par les mêmes `MapCmd` qu'un joueur, sans socket. `lo-world::scene` est la vue d'une carte (vaisseaux, aliens, boîtes,
minerais) ; `lo-bots::ship` en tire les gestes de chaque bot, dans l'ordre d'OpenOrbit : se réparer, se déconnecter, s'abriter, ramasser,
suivre son objectif, fuir, partir par un portail, riposter, attaquer un pilote, chasser ou se reposer. `ship/fight.rs` porte les combats
(lasers, roquettes, lance-roquettes, mines, approche, choix d'une cible, appel à la défense), `ship/work.rs` la chasse, les boîtes, le vol
de cargaison et le Palladium, `rank.rs` le rang par compagnie. `state.json` est écrit chaque minute et à l'arrêt.

Un vaisseau dont l'équipement change n'est pas redessiné chez ceux qui le voient déjà (`MapCmd::NextLook`), comme dans OpenOrbit.
Corrigé au passage pour tous les joueurs : à l'arrivée d'un vaisseau, les autres vaisseaux en vol disparaissaient puis revenaient (leur
position était calculée à l'instant 0).

Un coup ne retarde jamais la décision d'un bot : seul celui d'un joueur la rapproche, comme dans OpenOrbit.

Restent à porter : les appels à l'aide et les compagnons de porte. Le clan d'un bot n'est pas montré tant que ses clans ne sont pas portés.

#### Capacités de vaisseau (`bot/abilities.py`)

`lo-bots::ship::ability` : le choix du moment (soin, défense, attaque, contrôle, zone, vitesse, camouflage, protection d'un allié), le temps
de réaction, les oublis et les erreurs du pilote, les effets et leur fin, les recharges gardées d'un vaisseau à l'autre. Les effets passent
par les règles de la carte (`Defense`, effets de statut, tirs) et par `MapCmd::Mend` pour le soin d'un joueur. Un soigneur vole vers l'allié
qui a besoin de lui.

Limites : le poison et le rayon de particules s'arrêtent si leur auteur quitte la carte ; la part de dégâts prise par la Protection d'un
Citadel ne couvre que les bots ; un joueur est « sous le feu » quand un alien proche le poursuit ; `request` (ordres des tactiques d'équipe)
et le marqueur sur la minicarte des alliés restent à faire. Les alliés sont ceux du clan et du groupe, donc presque aucun avant la vie sociale.

#### Objets actifs et armes à particules (`bot/active_items.py`, combat de `bot/particles.py`)

`lo-bots::ship::active` : Insta-Shield, Smart Bomb, EMP, camouflage, CPU de visée, technologies (Backup Shields, Battle Repair, Energy Leech,
Chain Impulse), roquettes qui ralentissent ou gèlent un joueur, canons à particules (éclats de Helios, chaîne d'Indra, corrosion de Nidhogg,
immobilisation de Midas) et champ du Singularity Drive. Les briseurs et les lentilles de la cible, bot ou joueur, réduisent les dégâts.
`MapCmd::Jam` fait perdre la cible à ceux qui visent le bot et les empêche de le reprendre pendant 3 s.

Limites : la carte ne sait pas qui un joueur a sélectionné, donc l'EMP d'un bot part si le joueur l'a touché récemment ; Backup Shields ne
dépasse pas le bouclier maximal du vaisseau.

Vérification : `crates/lo-bots/tests/ship.rs` (chasse, riposte, fuite, boîtes, compagnies, soin, défense, poison, renvoi de dégâts, chaque objet actif, chaque canon) et `tools/bots_diff/ships_compare.py` (même pack
et même état sur les deux serveurs, un joueur regarde : apparences comparées, messages comptés ; les tirages diffèrent, donc les nombres aussi).

### Groupes des bots (`bot/society.py`, `bot/group_orders.py`, plans de groupe de `bot/builds.py`, `goals/group.py`, `goals/duel.py`)

`lo-bots::society` : rencontres entre chasseurs, invitations acceptées ou refusées selon le caractère, groupes entre bots, consignes du chef,
membre imprudent prévenu puis exclu, rôles et vaisseau de chacun, recrutement d'un rôle manquant. Seul, un bot reprend le vaisseau de son
hangar qui vaut le plus. `society::orders` tient les ordres d'un joueur (suivre, chasser tel alien sur telle carte, libre), `goals/group.rs`
les objectifs groupe et duel, `ship/mates.rs` ce qu'un bot fait sur la carte à côté du joueur : tirer sur sa cible, chasser les aliens de
l'ordre près de lui, rester à portée. `speech.rs` écrit leurs phrases, envoyées dans le salon du groupe.

Les bots utilisent les mêmes groupes que les joueurs (`lo-game::group`), par le trait `Society` ; `Hub::wings` donne leur état à la fenêtre
de groupe. Une récompense n'est partagée que si un joueur du groupe est sur la carte, comme dans OpenOrbit. Les réparations de groupe d'un
joueur soignent aussi ses bots.

Reste avec le tchat : comprendre les ordres et les défis écrits par un joueur, les promesses (« invite-moi »).

Vérification : `crates/lo-bots/tests/society.rs` (deux packs et un joueur qui invite, ordonne, change de carte, exclut et part, avec les mêmes
graines : 70 bots, 4 400 pas, identiques) et `tools/bots_diff/group_compare.py` (un vrai joueur invite des bots et combat avec eux sur les
deux serveurs : fenêtre du groupe identique ; les tirages diffèrent, donc le reste est compté).

### Clans des bots (`clan_actions` et `diplomacy` de `bot/society.py`, `bot/clan_management.py`)

`lo-bots::society::clans` : fonder un clan (nom et sigle), postuler, répondre aux candidatures, payer la taxe, faire et accepter des offres de
diplomatie, partir. `society::clan_management` : les cinq grades et leurs droits, le rôle de chacun, la description, les nouvelles, la taxe,
les versements de la semaine, les demandes d'argent dans le tchat du clan, les exclusions, la passation et la fin d'un clan. Dans le clan d'un
joueur, un bot ne fait que ce que son grade permet.

Les bots passent par les mêmes demandes et le même registre (`lo-game::clan::Book`) que les joueurs, grâce à `Society::clans` ; `lo-net::bots`
transmet les nouvelles dans les deux sens (`Hub::bot_people`, `Hub::bot_clans`). Leur clan et leur sigle sont sur leurs vaisseaux, dans la
fenêtre de groupe et dans le tchat. En solo, les clans sont gardés dans le dossier du pack (`clans.json`), comme dans OpenOrbit.

Reste : les ordres de clan et les promesses écrits dans le tchat.

Vérification : `crates/lo-bots/tests/society.rs` (45 bots et un joueur qui fonde, postule, accepte, négocie et part ; registre des clans
identique, aussi avec cinq autres tirages) et `tools/bots_diff/clan_compare.py` (un vrai joueur entre dans un clan de bots et en repart sur les deux
serveurs : listes, sigles et grades identiques ; les tirages diffèrent, donc le reste est compté).

### Stations de clan des bots (`bot/clan_stations.py`, `bot/goals/station.py`)

Quand le pack permet `clan` et `clan_cbs`, il n'y a plus de clan rival virtuel : les astéroïdes s'ouvrent vides et les clans de bots font la
course. `lo-bots::society::clan_stations` : choix de l'astéroïde, plan des dix modules selon le caractère du chef, achat avec la part « station »
de la trésorerie, équipe appelée sur place (aucun module n'est posé sans membre présent, plus d'équipiers si un autre clan est là), construction
par le premier clan complet, réparation et montée de niveau des modules, défense par vagues, nouvelles et courrier du clan. L'objectif `station`
range l'équipe à côté de l'astéroïde ; deux équipes de compagnies différentes se battent.

`lo-game::cbs::Yard` (`cbs/bots.rs`) change les astéroïdes communs pour eux ; `Society::clans` le donne avec le registre des clans, dans l'ordre
des verrous (stations, puis clans). Les astéroïdes sont alors communs aussi pour un joueur seul, et le restent dès qu'un clan de bots a couru
(`bot_clans`). Un joueur qui construit rend leurs modules aux clans en course ; celui qui tire sur une station de bots est connu du clan.

Les ordres d'un joueur écrits dans le tchat du clan viendront avec le tchat ; le résumé destiné au modèle de langage n'est pas porté.

Vérification : `crates/lo-bots/tests/society.rs` (45 bots, cinq clans et un joueur qui abat des stations : bots, clans et astéroïdes identiques) et
`tools/bots_diff/station_compare.py` (un joueur à côté d'un astéroïde où une équipe arrive et construit, sur les deux serveurs).

### Enchères des bots (`auction`, `lot_importance` et `settle_bot` de `bot/society.py`)

`lo-bots::society::auction` : l'intérêt de chaque lot pour le bot, son plafond, la défense d'une enchère dépassée et le résultat à la fin de la
période. `lo-game::auction` garde ce que tout le monde a misé (`post`, `best`) : les mises des autres joueurs et des bots comptent maintenant
dans la fenêtre, la mise minimale, le remboursement, le gagnant d'une période (décidé une seule fois) et l'historique. Quand les bots
enchérissent, il n'y a pas de rival virtuel, comme dans OpenOrbit.

Vérification : `crates/lo-bots/tests/society.rs` (30 bots et un joueur qui enchérit ; sa fenêtre est comparée à chaque visite, aussi avec quatre
autres tirages, sur des périodes d'une heure, d'un jour et d'une semaine). Pas comparé avec un vrai client sur les deux serveurs.

### Tchat et courrier des bots (`chat_engine.py`, `interaction.py`, `moderation.py`, `admin_warnings.py`, `talk/`, `speech.py`)

`lo-bots::talk` lit un message (langue, intention, sujet) et écrit dans les huit langues ; `chat` décide qui répond, où et quand ; `requests`
traite les demandes (groupe, clan, duel, suivre, aide, ami, diplomatie), `orders` les ordres écrits au groupe et au clan, `moderation` les
avertissements et la sourdine, `moments` les conversations entre bots. `lo-bots::society::mail` lit et écrit les lettres, avec les mêmes décisions.
`lo-chat` prévient les bots par le trait `Listener` ; `lo-net::bot_chat` écrit leurs lignes. Seul le mode normal est porté : le mode avec modèle
de langage ne l'est pas. Le message « System » d'une annonce est maintenant celui d'OpenOrbit, et attend que le salon soit inscrit.

Vérification : pack `talk` de `crates/lo-bots/tests/society.rs` (45 bots, trois clans, un joueur qui parle dans tous les salons, chuchote, écrit
et enfreint les règles : lignes, lettres et fiches identiques ; aussi sur de longues parties avec d'autres graines) et
`tools/bots_diff/chat_compare.py` (les deux serveurs côte à côte, le vrai protocole du tchat).

### Canons à particules et Singularity Drive du joueur (`particle.py`, classe `Shot`)

`lo-net::particles` : choix et tir d'un slug ou d'un GSP depuis la barre, refus notés dans le journal, recharges des groupes 60 et 61, tir
automatique avec les lasers (CPU RG-SL et AGS-X), éclats de Helios, corrosion de Nidhogg (elle augmente tous les dégâts du pilote sur la cible,
`Blow.more`), chaîne d'Indra, immobilisation de Midas, champ du Singularity Drive et ses changements par le Strike Resonator (Expansion, Collapse,
Evernight, Aftershock, Stagnation, Adhesion), Quantum Amplifier de l'Hyperion. Les dégâts sont dans `lo-game::particle` (`cannon_shot`,
`drive_power`, `resonate`) et `lo-game::resonator` (`strike_mods`). Comme dans OpenOrbit, ces armes visent les aliens et les vaisseaux des
bots, pas un autre joueur ; les briseurs et les lentilles des bots comptent (`Defense.shell`), et leurs alliés sont épargnés si le panneau le demande.

Vérification : `tools/shot_diff/particle_compare.py` (mêmes tirs et mêmes champs avec la même graine) et `tools/shot_diff/particle_flight_compare.py`
(en jeu sur les deux serveurs : messages, refus, recharges, fin des effets). La première a révélé un bug plus ancien, corrigé : le bonus de vaisseau
d'un Strike Resonator neuf n'était pas tiré comme `random.randrange` avec un pas.

## Team Deathmatch (`team_deathmatch.py`)

`lo-game::deathmatch` tient les règles : période et scores de l'événement, matchs des autres dans le lobby, file, match (`Match` : vies, points,
zone de départ, phase d'attaque, réapparition, réparation gratuite, fin), récompenses et bonus de compagnie de 24 h. `lo-net::deathmatch` est le
côté du joueur : maître de bataille sur les X-1, file, confirmation, saut sur sa propre copie de la carte 81 ou 82, points de sortie, radiation
hors de la zone pendant la phase de départ, écran de mort avec l'option 8, résultat et retour.

Les autres pilotes sont des bots. La session et la tâche des bots (`lo-net::bots`) partagent le `Match` ; la session lui envoie des ordres
(`Order` : prendre un lobby, choisir un pilote, enrôler, donner la carte). `lo-bots::drafts` enrôle et libère les bots, `lo-bots::ship::tactics`
les fait jouer en équipe : plan de chaque camp une fois par seconde, rôles, cible commune, aide à un allié, regroupement, recul. Si la session
disparaît, le match est fermé et ses bots rentrent.

Les bonus de compagnie d'un jour (Team Deathmatch, Spaceball) et l'heure de Capture the Beacon comptent maintenant dans les statistiques du
vaisseau (`stats::company_bonuses`) ; ils manquaient.

Vérification : `crates/lo-game/tests/deathmatch_run.rs` (12 lobbys et 12 matchs entiers avec la même graine), `crates/lo-bots/tests/ship.rs`
(phase de départ, tir, pas de tir ami) et `tools/mode_diff/deathmatch_compare.py` (en jeu sur les deux serveurs, avec un pack de bots).

Limites : `sector_control.py` et le reste de `tactics.py` restent à porter ; le tchat des équipes attend la vie sociale des bots. Les victoires au
score et à la fin du temps sont vérifiées par le test à graine, pas par la comparaison en jeu.

## Sector Control (`sector_control.py`)

`lo-game::sector_control` tient les règles : lobby avec les matchs des bots, attente, match (`Match` : tickets des trois compagnies, quatre
points de contrôle, capture et retour au neutre, fonte des tickets et accélération, bonus de dégâts d'une compagnie en retard, réapparition,
fin et prime des vainqueurs). `lo-net::sector_control` est le côté du joueur : balise au milieu des X-1, attente, confirmation, sa copie de la
carte 201 ou 202 avec zones et portes, compte à rebours (radiation hors de la zone de départ), fenêtre du match, barre de capture, réparation
de la zone de départ, écran de mort avec l'option 4, porte de sortie et retour. Rejoindre un match que les bots jouent déjà le reprend avec
ses pilotes, ses tickets et son heure de début.

Les bots voient les deux modes à travers un même trait, `lo_game::team_match::TeamMatch`. `lo-bots::ship::tactics::sector` les fait jouer :
une fois par seconde chaque compagnie répartit ses pilotes entre les points (prendre, défendre, garder), ceux qui restent attaquent ensemble un
point gardé après s'être regroupés, les blessés vont se réparer et repartent à plusieurs. Une compagnie sans ticket rentre avant la fin.

Vérification : `crates/lo-game/tests/sector_run.rs` (12 lobbys, 60 attentes et 16 matchs avec la même graine), `crates/lo-bots/tests/ship.rs` et
`tools/mode_diff/sector_compare.py` (en jeu sur les deux serveurs, avec un pack de bots).

Limite : si le dernier coup du match est du joueur, l'EP de ce coup peut compter dans la prime, selon l'ordre d'arrivée des messages ;
OpenOrbit ne la compte jamais. La victoire n'est vérifiée que par le test à graine.

## Capture the Beacon et Spaceball avec les bots (`bot/tactics.py`)

`lo-bots::ship::tactics::beacon` tient le côté des bots. Un raid : un voleur et jusqu'à deux escortes d'une compagnie ennemie viennent prendre la
balise de leur couleur sur la carte X-2 du joueur ; le voleur, ralenti, fuit par le portail le plus proche ; les bots de la carte le chassent.
Quand un joueur porte une balise, la compagnie volée le chasse et la sienne le défend. Sur 4-4, chaque bot décide pour un moment s'il joue pour
le ballon ; une partie de ceux qui jouent tire sur la compagnie qui mène.

`lo-net::beacons` est le côté du joueur : la session ouvre le raid et garde la réception de ses nouvelles ; quand elle change de carte ou se
ferme, la tâche des bots le voit et renvoie les voleurs chez eux. Le porteur est maintenant ralenti, son camouflage tombe, et la balise revient
sur son vaisseau après un rechargement. Les livraisons simulées de l'heure suivent les bots présents sur les cartes X-2. Les coups des bots
comptent pour le ballon même hors de la vue du joueur (avant, un coup vu était compté pour la compagnie du joueur). Les boîtes « Mayhem » de la
Space Cup sont portées.

Vérification : `crates/lo-bots/tests/ship.rs`, tests de `lo-game` (`ctb.rs`, `spaceball.rs`) et `tools/mode_diff/beacon_compare.py`, avec et sans
`--ball`.

Limites : à la mort du porteur, l'écran de destruction arrive avant le retour de la balise (l'inverse dans OpenOrbit, sans effet visible) ; la
protection d'arrivée d'un joueur ne tombe pas quand il prend une balise ; avec plusieurs joueurs sur 4-4, chacun compte ses propres buts ; les
boîtes « Mayhem » se voient aussi chez les autres joueurs, qui ne peuvent pas les prendre.

## Escortes des bots (`ship.start_escort`, `ship.escort`)

Un bot sans rien à chasser accompagne parfois, une à trois minutes, un joueur de sa compagnie tout proche ou un ami bot (`lo-bots::ship::escort`).
Il vole à côté et tire sur la cible de son meneur. La session dit à la carte ce que le joueur vise (`MapCmd::Selects`) et le bot qui il aide
(`MapCmd::Help`) : ses coups sur cette cible comptent pour le joueur (marque, récompense, boîte), comme `is_helping`. L'escorte rend aussi les
deux vaisseaux alliés pour les soins et les protections.

Vérification : `crates/lo-bots/tests/ship.rs`, `crates/lo-world/src/share.rs`. Une escorte est un tirage rare : elle n'est pas comparée en jeu.
