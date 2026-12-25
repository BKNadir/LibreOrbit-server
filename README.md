# LibreOrbit-server

Serveur DarkOrbit libre, écrit en Rust, pour le client Unity original. LibreOrbit est une
réécriture inspirée d'[OpenOrbit](https://github.com/kaanumay/OpenOrbit) (Kaan UMAY, licence MIT),
avec ses propres objectifs : un serveur commun léger (jusqu'à un Raspberry Pi), des sauvegardes
officielles ou modifiées, des transferts entre serveurs et un mode créatif admin journalisé.

La règle du projet est la **parité avec OpenOrbit** : mêmes fichiers (sauvegardes, réglages,
données), mêmes ports, mêmes réponses, même journal. Chaque système porté est comparé au code Python
d'OpenOrbit, qui sert de référence de comportement.

> **État (décembre 2026)** : LibreOrbit démarre seul, sans Python (`libreorbit serve`), et le jeu est
> jouable : connexion du client, carte, combat, aliens, butin, portails, mort et réparation, P.E.T.,
> boutique, quêtes, passes et événements. Le PvP fonctionne entre joueurs présents sur la même carte.
> Le détail case par case est dans [`PARITY.md`](PARITY.md) ; le travail restant est ordonné dans
> [`docs/backlog.md`](docs/backlog.md).

## Fonctionnalités

### Connexion et protocole

* **Protocole du client** : 1 387 messages décodés, encodés, tramés et compressés, vérifiés octet
  par octet contre `protocol.py` (2 748 messages et 6 000 décodages enregistrés ; testé aussi sur
  16 488 messages et 200 000 décodages).
* **Protocole texte** (`0|LM|…`) encore employé par le client pour les entités, clés et lignes de
  butin.
* **Connexion complète** : `VersionRequest`, `LoginRequest`, `ReadyRequest`, paquets « entry » et
  « ready » du modèle de connexion, marqueurs `@gemi`, `@arayuz`, `@isaret`, `@ayarlar`, `@tuslar`,
  `@madenler`, `@formasyon`, `@giris_yaniti` produits depuis la sauvegarde, et `patch_template`
  appliqué au profil (vaisseau, menu, raccourcis, boosters, P.E.T., laboratoire…).

### Serveur web de connexion (`lo-web`)

* Mêmes routes que `web.py` : `links.php`, `login.php`, `maps.php`, `setLang.php`, guides des
  portails et de Galaxy Trek, pages d'information, fichiers CDN et téléchargement des images du jeu
  à la première demande.
* Sessions multi-clients, langues, en-têtes, CORS et journaux (`http.log`, `unknown.log`, `tcp.log`,
  `web_settings.json`) identiques ; les ports 843, 9339 et 8082 sont ouverts et journalisés.
* Comparé par `tools/web_diff/compare.py` : 38 requêtes, mêmes réponses et fichiers, dans le monde
  standard et un monde du World Editor.

### Serveur de jeu et monde (`lo-net`, `lo-game`, `lo-world`)

* **Une tâche par carte** à 10 Hz : déplacement, visibilité (1 500 unités), entrées et sorties de
  carte. Une seule autorité sur l'état du monde.
* **Aliens** : poursuite, agressivité, riposte, respawn, bouclier et régénération ; invocations,
  kamikaze, fuite et réparation, rayon de mort, EMP périodique et critique, soins des alliés,
  vitesse adaptée, singularité, bombe collante, roquettes et salves de lanceur, mines, explosion au
  contact, contrôles inversés, tirs ralentissants, dispersion des invocations, capsules et
  disparitions de l'Emperor Sibelon, invulnérabilité tant que les invocations vivent.
* **Combat** : lasers (dégâts, portée, cadence, tirage, critiques, overdrive, munitions),
  roquettes, bouclier absorbé avant les PV, mort, `KillScreen` (tueur et cause), réparation,
  protection de réparation au sol et retour en station.
* **Butin** : boîtes uniques, paquets, clés, boîtes à clé et boîtes bonus, achat automatique de la
  clé verte, minerais, mines, compteurs du HUD et ligne `0|LM|ST|LOT|…`.
* **Portails et sauts** : portail le plus proche, vérification de niveau et de clé, délai de saut,
  changement de carte, portails d'événement, d'arène, Echoes et portails supplémentaires par carte.
* **PvP** : lasers et roquettes entre joueurs, sélection d'un vaisseau, règles de compagnie,
  récompense du tueur et pénalité de tir allié.
* **Effets de statut** : gel, lenteur, bonus de dégâts, invulnérabilité, poison, faiblesse, perte de
  précision et expiration à chaque tick ; zone de radiation hors carte.
* **P.E.T.** : lancement, arrêt et suivi en espace, carburant et jauge HEAT, XP et niveaux, gears
  (liste et raccourcis), tir de garde, collecteurs automatiques de boîtes et de minerais, G-REP,
  Combo Repair, HP Link, Heat Release, Kamikaze, Mega Mine, réparation d'un P.E.T. détruit et
  rafraîchissement après un changement de hangar.
* **Événements** : calendrier (`event_calendar`, `event_schedule`, `event_appearances`), Capture the
  Beacon, Spaceball, Fervor, Chromin, points et fin d'événement, semaine de l'Apotheosis et fenêtres
  de collecte.

### Progression et systèmes du jeu

* **Progression** : bus d'événements ordonné, compteurs et rangs, quêtes (accepter, progresser,
  récompenses, restrictions, minuteur), succès et titres, Season Pass, Battle Pass, récompenses
  quotidiennes Unity/Mini Client/Monthly Deluxe.
* **Boutique et inventaire** : achats, filtre d'inventaire, objets libres et prêtés, comptes par
  réserve, vaisseaux de rechange, améliorations, facteurs et badges, formations de drones et leurs
  minuteries.
* **Vaisseau** : statistiques et bonus (`stats`, `apply_stats`, laboratoire, drones, designs),
  modules de vaisseau et modules instables (reroll, Restabilize, recyclage), canons à particules.
* **Autres systèmes** : Armory Unlock, Assembly, enchères, banque d'uridium, Dispatch, N.O.V.A.,
  pilote automatique, contacts, courrier et social, calendrier de connexion, passes de mode
  (Voyagers/Trinity), arbre de compétences, classements du jour et du mois, réglages du jeu (schéma
  complet, multiplicateurs, écriture du fichier).
* **Tchat** (`lo-chat`, port 7771) : poignée de main AChat, salons, messages, chuchotements, salons
  privés, annonces système et signalements (`chat_reports.jsonl`). Démarré par le serveur de jeu.

### Sauvegardes et panneau

* **Sauvegardes** : mêmes `profile.json` qu'OpenOrbit, réécrits **octet pour octet** ; emplacements
  multiples, nouveau profil depuis la graine du modèle de connexion, migration des anciens profils,
  écriture atomique, sauvegarde automatique toutes les 10 s et à l'arrêt, copies de sécurité et
  journal d'interventions (`audit.jsonl`). Une sauvegarde passe de LibreOrbit à OpenOrbit sans
  conversion.
* **Panneau** (`lo-panel`, port 8077) : sert l'interface d'OpenOrbit
  ([`frontend/openorbit/`](frontend/openorbit/), adaptée pour LibreOrbit) et 79 des 148 points
  d'accès de l'API : ping, réglages, sauvegardes et copies, calendrier, événements, statut, ports,
  page Client, éditeur de personnage, éditeur de monde et codes de partage. Les autres répondent
  une erreur claire (« The game is not running. » pour le proxy `/api/game/*`, « not ported »
  sinon) sans casser l'interface.

### Ce qui reste à porter

* Social et multijoueur : clans, groupes, communauté, serveur d'amis, cartes partagées, stations de
  clan (CBS).
* Événements et modes encore partiels ou absents : astral, portes galactiques, Galaxy Trek, EBL,
  labyrinthe, invasion, World Boss, Mimesis, Apotheosis complète, etc.
* Serveur dédié, comme la branche `server-only` d'OpenOrbit-patch : panneau protégé par mot de passe, Docker ; menus en jeu
  du client distant.
* Bots et pilote (`lo-bots`), relais
  `/api/game/*` du panneau vers le serveur de jeu, gestionnaire de processus, serveur d'amis et
  boîtes de dialogue natives (69 points d'accès bloqués).
* Le compte exact des modules à porter est dans `PARITY.md`.

## Prérequis

* **Rust 1.85 ou plus récent** (édition 2024), installé avec [rustup](https://rustup.rs).
  * **Windows** : les *Build Tools* de Visual Studio (charge de travail « Développement Desktop en
    C++ »), installés par rustup ou séparément.
  * **Linux** : un éditeur de liens C (`build-essential` ou `gcc`).
* Rien d'autre : LibreOrbit n'a pas besoin de Python. Les outils de comparaison, eux, demandent
  Python 3 et une copie d'OpenOrbit.
* `data/` (47 fichiers), `cdn/` et `frontend/openorbit/` sont fournis dans le dépôt.
* Le **client DarkOrbit** (Unity 1.1.120) n'est pas distribué : il reste hors du dépôt.

## Compiler

Les deux systèmes utilisent la même commande, depuis la racine du dépôt :

```sh
cargo build --release
```

L'exécutable est `target/release/libreorbit.exe` sous Windows et `target/release/libreorbit` sous
Linux. Si la variable `CARGO_TARGET_DIR` est définie, remplacez `target` par son contenu. Pour un
premier essai, `cargo run --release -- serve logs` fonctionne aussi.

## Lancer

### Windows (PowerShell)

```powershell
# depuis la racine du dépôt
.\target\release\libreorbit.exe serve logs
```

Si PowerShell bloque le lancement pour raison de sécurité, utilisez `.\target\release\libreorbit.exe`
en entier (le `.\` est obligatoire) ou ouvrez un terminal `cmd`.

### Linux

```sh
# depuis la racine du dépôt
./target/release/libreorbit serve logs
```

Le client a besoin du port 80 pour ses appels `unityApi` (`login.php`, `maps.php`…), réservé à root.
Deux solutions, au choix :

```sh
# autoriser l'exécutable à ouvrir le port 80 (recommandé, à refaire après chaque recompilation)
sudo setcap 'cap_net_bind_service=+ep' target/release/libreorbit

# ou autoriser pour toute la session les ports non privilégiés à partir de 80
sudo sysctl -w net.ipv4.ip_unprivileged_port_start=80
```

Si le port 80 ne peut pas être ouvert, LibreOrbit écrit l'erreur dans `logs/errors.log` et les
autres services continuent ; la connexion du client, elle, en a besoin.

### Ce que `serve` démarre

`libreorbit serve <dossier_de_journaux>` lance **un seul processus** contenant le panneau, la
connexion web, le serveur de jeu et son tchat, sans Python :

| Port | Service |
| ---: | --- |
| **8077** | panneau d'administration (interface web) |
| 8090 | page de connexion du navigateur intégré (`http://127.0.0.1:8090/#darkorbit://`) |
| 80 | API web du client (`links.php`, `login.php`, `maps.php`) |
| 8081 | serveur de jeu |
| 7771 | tchat |
| 843, 9339, 8082 | ouverts et journalisés, aucune réponse (comme les serveurs officiels) |

Une fois lancé, ouvrez **<http://127.0.0.1:8077/>** pour le panneau.

### Accès à distance (`lo-gateway`)

Avec « Accès à distance » actif dans le panneau, `serve` ouvre aussi la **passerelle** (port 8443 par défaut) : le client
OpenOrbit joue sur ce serveur par ce seul port. Mettez un proxy HTTPS devant (WebSocket autorisé), ou donnez un certificat.
Avec l'adresse publique et les identifiants d'une application Discord, les joueurs se connectent **via Discord** et ne voient
que leurs sauvegardes ; l'adresse de retour à déclarer chez Discord est `<adresse>/auth/discord/callback`. La page Gérer du
panneau relie une sauvegarde à un compte. `libreorbit gateway` lance la passerelle seule (réglages : `OO_GATEWAY`, en JSON).

### Premier lancement et sauvegarde

Sans sauvegarde existante, le serveur de jeu en crée une à partir de la graine du modèle de
connexion (`data/defaults/login.json`) dans `save/` (ou l'emplacement actif du panneau). Le profil
est enregistré toutes les 10 s et à l'arrêt.

Pour réutiliser une sauvegarde OpenOrbit (ou une autre installation), pointez le dossier de
sauvegardes :

```sh
# Linux
OO_SAVE_DIR=/chemin/vers/OpenOrbit/server/save ./target/release/libreorbit serve logs
```

```powershell
# Windows PowerShell
$env:OO_SAVE_DIR = "C:\chemin\vers\OpenOrbit\server\save"
.\target\release\libreorbit.exe serve logs
```

### Client de jeu

Le client DarkOrbit n'est pas fourni. LibreOrbit fonctionne avec le client Unity **1.1.120**. Le
serveur et le client sont séparés : les joueurs utiliseront
[LibreOrbit-client](https://github.com/BKNadir/LibreOrbit-client) (téléchargement, correctif et lancement du jeu,
**connexion via Discord**), dès que la passerelle distante sera portée ici.

En attendant, la page Client du panneau expose ses réglages, sa résolution, sa commande de lancement et l'état du
correctif, mais le choix du dossier et le lancement automatique (`/api/client/select`, `/api/play`)
ne sont pas encore portés. Lancez donc le client à la main contre la page de connexion :

```powershell
# Windows
DarkOrbit.exe "http://127.0.0.1:8090/#darkorbit://"
```

```sh
# Linux, via Wine ou Proton
wine DarkOrbit.exe "http://127.0.0.1:8090/#darkorbit://"
```

### Services séparés

Chaque service peut aussi tourner seul (arguments d'`OpenOrbit`, plus les options propres à
LibreOrbit) :

```sh
libreorbit panel [--port=8077] [--frontend=frontend/openorbit]
libreorbit web   logs [--profile=…] [--session=…] [--address=…] [--chat=…] [--remote=…]
                       [--http-ports=80,8090] [--portal-port=8090] [--tcp-ports=843,9339,8082]
libreorbit game  logs [--profile=…] [--settings=…] [--stop-file=…]
                       [--port=8081] [--no-popups] [--near-npc] [--invulnerable] [--control] [--multiplayer]
```

`libreorbit game` démarre lui-même le tchat sur le port 7771. Arrêter `serve` ou `game` avec
`Ctrl+C` enregistre la sauvegarde ; `--stop-file=<fichier>` permet de l'arrêter proprement depuis un
autre processus.

### Variables d'environnement

| Variable | Effet |
| --- | --- |
| `LO_ROOT` | dossier d'installation (`data/`, `cdn/`, `frontend/`) ; sinon détecté au-dessus de l'exécutable ou dans le dossier courant |
| `OO_SAVE_DIR` | dossier des sauvegardes (même variable qu'OpenOrbit, pour partager une partie) |
| `OO_LOG_DIR` | dossier des journaux vu par le panneau (défaut : `<root>/logs`) |
| `OO_WORLD` | monde du World Editor à charger |

## Développement

```sh
cargo fmt --all
cargo clippy --all-targets          # aucun avertissement
cargo test                          # tests unitaires et de sauvegarde (le scénario réseau est ignoré)
```

Le scénario réseau complet (serveur réel + `lo-probe` : connexion, vol, alien tué, ramassage, saut,
retour) se lance avec :

```sh
cargo test -p lo-testkit --test network_scenario -- --ignored
```

### Comparaisons avec OpenOrbit

Les outils demandent Python 3 et une copie d'OpenOrbit à côté du dépôt (`../OpenOrbit`) :

```sh
tools/protocol_diff/run.sh ../OpenOrbit                                            # protocole, cas aléatoires
sudo python3 -I tools/web_diff/compare.py ../OpenOrbit target/release/libreorbit . # serveur web (port 80)
python3 -I tools/game_diff/compare.py ../OpenOrbit target/release/libreorbit \
        target/release/lo-probe . "version,login,ready"                            # serveur de jeu
python3 -I tools/panel_diff/compare.py ../OpenOrbit target/release/libreorbit .    # panneau
python3 -I tools/calendar_diff/compare.py ../OpenOrbit [--quick]                   # calendrier des événements
python3 -I tools/map_diff/compare.py ../OpenOrbit                                  # cartes et portails
python3 -I tools/settings_diff/compare.py ../OpenOrbit                             # réglages du jeu
python3 -I tools/ship_module_diff/compare.py ../OpenOrbit                          # modules de vaisseau
python3 -I tools/pet_diff/compare.py ../OpenOrbit                                  # P.E.T.
python3 -I tools/inventory_diff/compare.py ../OpenOrbit                            # inventaire et boutique
python3 -I tools/profile_diff/compare.py ../OpenOrbit                              # modèle de connexion et équipement
```

Les autres modules (tchat, lasers, butin, enchères, points et calendrier d'événements, rangs
mensuels, particules, récompenses…) ont une fixture générée dans `tools/<module>_diff/` et un test
dans `crates/lo-game/tests/` ou `crates/lo-chat/tests/`. La liste complète et les commandes de
référence sont dans [`docs/backlog.md`](docs/backlog.md).

`tools/parity/gen.py` régénère [`PARITY.md`](PARITY.md) à partir des tables `DONE` / `DONE_MODULES`
du script (ne pas éditer `PARITY.md` à la main).

Pour essayer LibreOrbit dans le panneau d'OpenOrbit :
[`tools/openorbit_bridge`](tools/openorbit_bridge/README.md).

## Organisation

```
crates/lo-core       emplacements, JSON façon Python, journaux, heure locale, réglages, effets de statut
crates/lo-protocol   protocole du client (décodage, encodage, tramage)
crates/lo-data       catalogue immuable des données (GameData) et patches du World Editor
crates/lo-store      persistance (SaveStore, JsonFileStore) et journal d'interventions
crates/lo-world      simulation d'une carte (MapState, tick, combat, aliens, butin, portails, P.E.T.)
crates/lo-save       sauvegardes (même format que profile.json, migrations)
crates/lo-game       règles du jeu (boutique, hangar, quêtes, passes, événements, équipement…)
crates/lo-net        couche réseau du serveur de jeu (port 8081) : sessions, routage
crates/lo-web        serveur web de connexion (ports 8090 et 80)
crates/lo-chat       tchat (port 7771)
crates/lo-panel      panneau d'administration (port 8077) et son API HTTP
crates/lo-server     assemblage des services (`libreorbit serve`)
crates/lo-probe      client de test scripté, pour comparer les serveurs
crates/lo-testkit    exemples de comparaison et scénario réseau
crates/libreorbit    l'exécutable (`libreorbit web|game|panel|serve`)
crates/lo-client, lo-bots
                     crates de l'architecture cible, encore vides (voir MIGRATION.md)
frontend/            interface du panneau (celle d'OpenOrbit adaptée pour LibreOrbit)
data/, cdn/          données et fichiers CDN repris d'OpenOrbit (voir NOTICE.md)
docs/                architecture, décisions, API du panneau, backlog
tools/               comparaisons avec OpenOrbit, génération de PARITY.md, lancement depuis le panneau
```

Le plan complet et les choix techniques sont dans [`docs/architecture.md`](docs/architecture.md),
les décisions de conception dans [`docs/conception.md`](docs/conception.md), le portage du serveur
de jeu dans [`docs/portage-jeu.md`](docs/portage-jeu.md).

## Licence et mentions

LibreOrbit est sous [PolyForm Noncommercial 1.0.0](LICENSE) : utilisation, copie, modification et
partage libres pour un usage personnel ou non commercial. Toute utilisation commerciale (vente,
produit ou service payant) demande l'accord écrit de BKNadir.

Les parties reprises d'OpenOrbit (Kaan UMAY) restent sous licence MIT
([`LICENSES/MIT-OpenOrbit.txt`](LICENSES/MIT-OpenOrbit.txt)) : l'interface d'OpenOrbit
(`frontend/openorbit/`, adaptée pour LibreOrbit), les données de `data/` et ce qui est porté de son
code. DarkOrbit, son client, ses graphismes et ses textes appartiennent à Bigpoint GmbH ; LibreOrbit
n'y est pas affilié et ne distribue pas le client. Détails dans [`NOTICE.md`](NOTICE.md).
