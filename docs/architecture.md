# Architecture et plan de portage

## Principe : « la même chose qu'OpenOrbit, en Rust »

1. **Compatibilité totale des fichiers.** LibreOrbit lit et écrit les mêmes fichiers qu'OpenOrbit :
   sauvegardes (`profile.json` par emplacement), réglages, données du jeu (`data/*.json`), modèles de
   connexion (`login.json`, `maps.json`, `responses.json`). Une sauvegarde passe de l'un à l'autre sans conversion.
2. **Même interface.** Le panneau garde exactement la même interface web (`server/panel/ui`).
   Le serveur Rust expose les mêmes ports et accepte les mêmes arguments que `web.py` et `game.py`.
3. **Vérification par comparaison.** Chaque système porté est comparé au code Python d'OpenOrbit,
   qui sert de référence de comportement (le dépôt d'origine n'a pas de tests).

## Référence, serveur et client

La référence de portage est la branche `server-only` de `BKNadir/OpenOrbit-patch` : tout `main`, plus le serveur dédié.
LibreOrbit est le **serveur** ; ce qui tourne sur le PC du joueur (téléchargement du jeu, BepInEx, Wine, lancement) est dans
[LibreOrbit-client](https://github.com/BKNadir/LibreOrbit-client).

Les joueurs se connectent **via Discord** (OAuth2) : la passerelle distante échange le code avec Discord, ne garde que l'ID
lié à la sauvegarde (`slot.json`) et remet un jeton au client, envoyé ensuite à chaque requête. **À porter**
(`remote_gateway.py`, `remote_accounts.py`) ; le client est prêt.

## Composants d'OpenOrbit et leur équivalent

| OpenOrbit (Python) | Rôle | Ports | LibreOrbit |
| --- | --- | --- | --- |
| `protocol.py` | protocole du client | | `lo-protocol` ✅ |
| `web.py` | connexion web du client (links.php, login.php, maps.php), fichiers CDN | 8090, 80 (+843, 9339, 8082) | `lo-web` ✅ |
| `paths.py`, `game_data.py`, `platform_compat.py` | emplacements, données avec les patchs du World Editor | | `lo-core` ✅ + `lo-data` ✅ |
| `game.py` | sessions, connexion, paquets de bienvenue, routage des requêtes | 8081 | `lo-net` + `lo-game` (connexion et monde portés ; les modules restants sont suivis dans [`PARITY.md`](../PARITY.md)) |
| `settings.py` (lecture), `event_calendar.py`, `event_appearances.py` | réglages du jeu, calendrier des événements | | `lo-core::settings`, `lo-game` ✅ (réglages : partie événements) |
| `world.py` et une centaine de modules | simulation des cartes, combat, systèmes du jeu | | `lo-world` (carte) + `lo-game` (règles), en cours |
| `chat.py` | tchat (protocole « AChat » / Infinicast) | 7771 | `lo-chat` ✅ |
| `player_profile.py`, `save_*.py` | sauvegarde du joueur | | `lo-save` ✅ (`lo-store` pour la persistance) |
| `legacy_protocol.py` | ancien protocole texte (« 0\|LM\|… ») encore utilisé par le client | | `lo-protocol` ✅ |
| `panel/` (≈10 000 lignes) | panneau : processus, client, Wine, éditeur, mondes, amis | 8077 | `lo-panel` (même interface web, 79 / 148 points d'accès) |

Le tout est livré comme un seul exécutable (`libreorbit`), avec des sous-commandes pour chaque
service et `libreorbit serve` pour les démarrer ensemble.

## Organisation du dépôt

```
crates/
  lo-core/       emplacements, JSON façon Python, journaux, heure locale, réglages, effets ✅
  lo-protocol/   protocole du client                                   ✅
  lo-save/       sauvegardes (même format que profile.json d'OpenOrbit) ✅
  lo-store/      persistance (SaveStore, JsonFileStore), journal d'interventions ✅
  lo-web/        connexion web du client (8090, 80)                    ✅
  lo-chat/       tchat (7771)                                          ✅
  lo-data/       catalogue des données et patches du World Editor     ✅
  lo-world/      simulation d'une carte (tick, combat, aliens, butin)  en cours (noyau solo)
  lo-game/       règles du jeu (boutique, hangar, quêtes, passes…)      en cours
  lo-net/        couche réseau du serveur de jeu (8081)                ✅
  lo-panel/      panneau : API HTTP et interface web (8077)            ✅ (79 / 148 points d'accès)
  lo-server/     assemblage des services (`libreorbit serve`)          ✅
  lo-probe/      client de test scripté (outil de développement)        ✅
  lo-testkit/    exemples de comparaison et scénario réseau            ✅
  lo-bots/              bots (fiches, économie, activités, décisions, gestionnaire, vaisseaux sur les cartes)
  lo-client/            crate cible encore vide (voir MIGRATION.md)
  libreorbit/    l'exécutable (`web`, `game`, `panel`, `serve`)        ✅
frontend/        copie versionnée, voir docs/frontend.md
  openorbit/     interface d'OpenOrbit (server/panel/ui), inchangée
  <nouvelle>/    seconde interface, plus tard
data/            données du jeu reprises d'OpenOrbit
docs/            architecture, décisions, API du panneau
tools/           outils de développement (comparaison avec OpenOrbit)
```

Règles de dépendance : `lo-core`, `lo-protocol` et `lo-data` ne dépendent d'aucune autre crate du
projet ; `lo-save` s'appuie sur `lo-core` et `lo-store` sur les deux ; `lo-world` et `lo-chat`
s'appuient sur `lo-core` ; `lo-game` assemble `lo-data`, `lo-core`, `lo-protocol` et `lo-save` ;
`lo-net` relie ces crates au réseau ; `lo-web` lit `lo-data` et `lo-core` ; `lo-panel` lit
`lo-core`, `lo-save`, `lo-game` et `lo-data` ; `lo-server` assemble le tout pour l'exécutable. Seul
`libreorbit` démarre les services. Le panneau ne connaît les interfaces que comme des dossiers de
fichiers statiques : l'API est le seul contrat entre les deux ([`panel-api.md`](panel-api.md),
148 points d'accès).

## Séquence de connexion du client (étape 2)

D'après `game.py`, `web.py` et `chat.py` :

1. Le client est lancé avec l'adresse `http://127.0.0.1:8090/#darkorbit://`. La page web de connexion
   (8090) le redirige vers le jeu ; l'API web du client (port 80) répond à `links.php`, `login.php`
   (identifiant, vaisseau, carte, langue, 2D tirés de la sauvegarde) et `maps.php`.
2. Le client ouvre la connexion de jeu (8081). Premier paquet : `VersionRequest`, avec une longueur sur 4 octets.
3. `LoginRequest` : le serveur envoie le paquet « entry » de `login.json` (266 messages). Les marqueurs
   `@…` de ce modèle sont produits à partir de la sauvegarde (vaisseau, réglages, raccourcis, interface…).
4. `ReadyRequest` : le serveur envoie le paquet « ready » (35 messages) et démarre la simulation de la carte.
5. Le client se connecte au tchat (7771) avec l'adresse reçue dans `ChatParamCommand`.

Premier objectif concret : le client arrive sur la carte avec son vaisseau, sans aliens ni combat.
Ce qu'il faut pour ça : `lo-web`, la session de `game.py`, les modèles de connexion et la production
des marqueurs `@…` depuis la sauvegarde.

## Transition pour le panneau

Pour garder l'interface identique dès le début, deux étapes, toutes deux en place :

1. Le panneau Python d'OpenOrbit lance l'exécutable LibreOrbit au lieu de `web.py` et `game.py`, service par
   service ([`tools/openorbit_bridge`](../tools/openorbit_bridge/README.md) : un petit correctif de
   `panel/processes.py` et la variable `LIBREORBIT_EXE`). Cela permet de tester le serveur Rust dans les vraies
   conditions sans attendre le portage du panneau.
2. Le panneau est porté en Rust : il sert `frontend/openorbit/` (copie versionnée) et la même API HTTP ; les
   points d'accès pas encore portés répondent une erreur claire. Le Python n'est plus nécessaire ; une seconde
   interface pourra être ajoutée dans `frontend/`.

## Serveur web (`lo-web`)

* Mêmes routes, mêmes réponses et mêmes journaux que `web.py` (sessions multi-clients, langue de l'écran de
  connexion, guides des portails et de Galaxy Trek avec les patchs du monde choisi, fichiers CDN et
  téléchargement des images du jeu à la première demande, ports TCP 843/9339/8082 seulement journalisés).
* Vérification : `tools/web_diff/compare.py` lance `web.py` puis LibreOrbit sur les vrais ports avec une copie de
  la même sauvegarde, envoie 38 requêtes et compare statut, en-têtes, corps, `http.log`, `unknown.log`, `tcp.log`
  et `web_settings.json`, dans le monde standard et avec un monde du World Editor : aucune différence.
* Écart volontaire : une réponse 204 (préflight CORS) n'a pas d'en-tête `Content-Length`, comme l'exige HTTP ;
  `web.py` envoie `Content-Length: 0`. Les navigateurs acceptent les deux.
* Pas repris : la migration des sauvegardes des anciens formats v1/v2 (`save_migration.py`), faite par le panneau
  d'OpenOrbit ; LibreOrbit refuse ces sauvegardes avec un message clair.

## Protocole (`lo-protocol`)

* La description des messages vient de `data/protocol_read.json` (extraite du client par l'outil
  d'OpenOrbit). Les corrections manuelles d'OpenOrbit (`FIXES`) sont reprises.
* Les valeurs sont dynamiques (`Struct`, `Value`), comme les dictionnaires du code Python, pour que le
  portage suive le code d'origine. Des types Rust générés pour les messages les plus utilisés pourront
  venir plus tard.
* Vérification : `tests/differential.rs` compare à `protocol.py` les octets produits, les valeurs
  décodées, les octets restants et les erreurs. Jeu enregistré : 2 748 messages (deux par classe) et
  6 000 décodages de données aléatoires ou abîmées. Vérifié aussi sur 16 488 messages et 200 000 décodages.
* Écarts volontaires avec le Python, tous sur des entrées invalides : profondeur d'imbrication limitée
  à 64 au lieu de la limite de récursion de Python, et trame de plus de 16 Mio refusée.

## Serveur de jeu (`lo-game`)

* Les effets de statut (`status_effects.py`) vivent dans `lo-core` et non dans `lo-world` comme le prévoyait la
  note d'architecture : la carte (`lo-world`) et les bonus de profil (`lo-game`) partagent ainsi le même type
  `Effects` sans dépendance croisée entre les deux crates. `lo-game` le réexporte
  (`lo_game::status_effects::Effects`), donc les appelants existants ne changent pas.
* Les effets sont appliqués par la carte : gel et lenteur sur le déplacement des aliens, bonus de dégâts sur
  leurs tirs, invulnérabilité et poison (dégâts à la coque, mort sans tueur et respawn), faiblesse du joueur
  (capsule de dégâts de l'Emperor Sibelon, qui réduit ses lasers et roquettes), expiration à chaque tick ;
  `MapCmd::Effect` porte les effets qu'un système voudra poser. Restent la perte de précision, les contrôles
  inversés et les messages de statistiques du joueur quand un effet s'ajoute (jauge de vitesse), qui supposent de
  modéliser le tirage de touche et les bonus du profil.
* Deux écarts volontaires de la carte multi-sessions : la capsule de dégâts applique sa `weakness` à tous les
  vaisseaux de la carte (OpenOrbit a un monde par pilote, donc un seul « héros »), et une ligne de journal de la
  carte (`SessionMsg::Log`) est écrite par chaque session qui y est présente (autant de `gs.log` qu'en OpenOrbit).
* Écart volontaire des bots : leur Backup Shields s'arrête au bouclier maximal du vaisseau, comme chez un joueur ; dans OpenOrbit il le dépasse.
* Écart volontaire des stations de clan : avec des clans de bots, les astéroïdes deviennent communs dès le chargement du pack ; OpenOrbit attend
  qu'une session de joueur les lise. Un astéroïde libre a aussi son déflecteur vide écrit plus tôt dans la sauvegarde.
* Écart volontaire de Team Deathmatch : après la réparation gratuite, l'état du match part quand le client a rechargé la carte ; OpenOrbit
  l'écrit déjà pendant le chargement.
* Écart volontaire des bots : pendant le rattrapage d'une absence et le départ avancé d'un pack, tout lit l'heure simulée ; OpenOrbit lit
  parfois l'heure réelle.
* Écart volontaire, en attendant le reste du monde : un alien hors du champ de vue ne fait pas partir de
  `MoveCommand` vers le client (OpenOrbit les envoie quand même, et le client demande alors qui est cet alien par
  l'ancien protocole texte `i|<id>`). Sans combat ni autres joueurs, cela ne change rien à ce que montre le client.
* Le profil est aussi enregistré à la déconnexion, avec la dernière position du vaisseau (OpenOrbit attend
  l'enregistrement automatique suivant, toutes les 10 s).
* La tour des expériences de Plutus et l'alien qu'elle appelle quittent la carte avec le pilote (`lo-net::experiment`) ; dans
  OpenOrbit, une carte partagée les garde après son départ.
