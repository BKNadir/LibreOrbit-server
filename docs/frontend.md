# Interfaces du panneau

Les interfaces sont **versionnées** dans `frontend/` à la racine du dépôt : chaque modification est commitée et
poussée comme le reste du code. `frontend/openorbit/` vient de `server/panel/ui` d'OpenOrbit (fork
`BKNadir/OpenOrbit-patch`, branche `server-only`, commit `3dfda7f`), adaptée pour LibreOrbit. Seul le client du jeu reste hors du dépôt.

Le panneau d'administration (`lo-panel`, port 8077) sert une interface web choisie parmi les dossiers
de `frontend/`. Chaque interface est un dossier autonome de fichiers statiques qui parle au panneau par la même
API HTTP ; on peut donc en ajouter une sans toucher au serveur.

| Dossier | Contenu |
| --- | --- |
| `openorbit/` | l'interface d'OpenOrbit, copiée telle quelle (`server/panel/ui`, branche `server-only`, commit `3dfda7f`) |

## Règles

* Une interface ne contient que des fichiers statiques : `index.html` à la racine, puis ses scripts,
  styles, traductions et images.
* Elle n'utilise que l'API décrite dans [`docs/panel-api.md`](panel-api.md). Si une nouvelle
  interface a besoin d'un nouveau point d'accès, on l'ajoute à l'API, pas en contournant le panneau.
* `openorbit/` reste la copie d'OpenOrbit : elle sert de référence de compatibilité. Les améliorations (actions
  en lot de l'éditeur, etc.) vont dans la nouvelle interface ou, pendant la transition, dans un correctif
  séparé et documenté.

## Écarts de la copie locale `openorbit/` (adaptation pour LibreOrbit)

Seuls deux fichiers diffèrent de `server/panel/ui` :

* `index.html` : titre et marque LibreOrbit, chargement de `libreorbit.js` avant `panel.js`.
* `libreorbit.js` (ajouté) :
  * **réservé à LibreOrbit** : la page reste masquée tant que `/api/ping` n'a pas répondu depuis LibreOrbit. Le
    panneau Python d'OpenOrbit (en-tête `Server: DarkOrbitPanel/… Python/…`), un autre serveur ou une ouverture
    du fichier en local affichent « Cette interface ne fonctionne qu'avec LibreOrbit ». Les ports ne changent pas ;
    le panneau de LibreOrbit n'envoie pas d'en-tête `Server` ;
  * couche de compatibilité : toutes les requêtes vont au panneau Rust ; une route pas encore portée (réponse 404 « not ported »)
    affiche une erreur claire. Pages masquées : Amis, Gérer, Bots, Client, Pilote et les menus du jeu.

Pour suivre une nouvelle version d'OpenOrbit : recopier `server/panel/ui` dans `frontend/openorbit/` **sans écraser**
ces deux fichiers (ou les restaurer avec `git checkout -- frontend/openorbit/index.html frontend/openorbit/libreorbit.js`).
Les autres restent identiques octet pour octet (fins de ligne LF), ce que vérifie `tools/parity/gen.py`.
