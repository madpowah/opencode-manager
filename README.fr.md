# OpenCode Manager

[![CI](https://github.com/madpowah/opencode-manager/actions/workflows/ci.yml/badge.svg)](https://github.com/madpowah/opencode-manager/actions/workflows/ci.yml)
[![Release](https://github.com/madpowah/opencode-manager/actions/workflows/release.yml/badge.svg)](https://github.com/madpowah/opencode-manager/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

[English](README.md) · **Français**

Un tableau de bord desktop **100 % Rust** (egui/eframe) pour suivre et piloter
plusieurs sessions OpenCode en même temps.

Chaque session suivie apparaît dans une tuile avec son état en direct, ses
sous-agents, son temps d'exécution et l'occupation de sa fenêtre de contexte.
Un clic ouvre la session en grand pour lire l'historique, le flux en direct et
envoyer de nouveaux messages. Le suivi peut être fermé à tout moment sans
interrompre la session.

<p align="center">
  <img src="docs/screenshot-dashboard.png" width="900"
       alt="Tableau de bord OpenCode Manager : environnements local et SSH distant, tuiles de session avec état, sous-agents, occupation du contexte et coût">
</p>

## Fonctionnalités

- **Tableau de bord multi-sessions** : grille responsive de cartes.
- **État temps réel** : en cours / inactive / échec / interrompue / nouvelle
  tentative, avec la durée d'exécution en cours.
- **Code couleur des cartes** : ambre = action utilisateur requise, vert = en
  cours, gris = inactive (bordure, fond teinté et bandeau latéral).
- **Tri par urgence** : les sessions en attente d'une action passent en
  premier, puis celles en cours, puis les inactives.
- **Action requise par un sous-agent** : la session parente remonte aussi en
  ambre ; le sous-agent concerné est cliquable dans le panneau latéral pour
  ouvrir sa session et répondre à la permission.
- **Sous-agents** : nombre de sous-agents actifs et total, avec prise en
  compte des sous-agents imbriqués lorsque leur hiérarchie est visible dans le
  catalogue récent.
- **Contexte** : tokens utilisés / limite du modèle, avec une jauge colorée.
- **Vue détaillée** : historique des messages, appels d'outils repliables,
  raisonnement replié, streaming de la réponse en direct.
- **Rendu Markdown complet** : titres, listes, cases à cocher, tableaux,
  citations, liens, images, blocs de code colorés (syntaxe) et alertes GFM.
- **Thème du vrai CLI OpenCode** : l'app lit `cli.json` et applique le thème
  sélectionné par défaut. Un sélecteur dans **Paramètres** permet de choisir
  parmi les 34 thèmes intégrés et les thèmes custom, ou de revenir au thème
  OpenCode. Application immédiate.
- **Interaction** : envoi de prompt, interruption de l'exécution, réponse aux
  demandes de permission (`une fois`, `toujours`, `refuser`).
- **Création de session** : choix de l'**environnement**, du répertoire via un
  navigateur de dossiers intégré (API OpenCode) et du modèle avec le défaut
  OpenCode en premier. Choisir le défaut résout le modèle configuré pour le
  projet (ou le défaut global), donc la nouvelle carte affiche immédiatement le
  vrai modèle au lieu de « modèle inconnu ». Le navigateur de dossiers permet
  aussi de **créer un nouveau dossier** dans l'environnement sélectionné
  (local ou SSH) et de le choisir immédiatement.
- **Changement de modèle** : clic sur le nom du modèle dans l'en-tête ou le
  panneau latéral d'une session.
- **Tri lisible** : action requise, puis en cours, puis inactives ; à statut
  égal, la session la plus récemment utilisée passe en premier (y compris
  juste après la fin d'une exécution).
- **Renommage** : renomme une session depuis sa carte (icône ✏) ou le panneau
  latéral ; le titre est enregistré dans OpenCode et reste recherchable.
- **Sélecteur de sessions** : recherche par titre, dossier, agent ou ID,
  filtre pour inclure ou masquer les sous-agents.
- **Suivi persistant** : la liste des sessions suivies est conservée entre deux
  lancements.
- **Reconnexion automatique** : si le service OpenCode redémarre, l'application
  retrouve le nouveau port et se reconnecte.
- **Environnements multiples** : le local et plusieurs hôtes SSH sont affichés
  côte à côte, dans des sections délimitées et toujours local en premier. Chaque
  section a ses propres sessions, stats et boutons **Nouvelle** / **Suivre**.
- **Connexion distante SSH** : gère un service OpenCode distant via un tunnel
  SSH, avec authentification par **clé privée** ou **mot de passe**. Un
  environnement peut être déconnecté ou quitté (retiré du tableau de bord).
- **Questions de l'agent** : quand OpenCode utilise l'outil `question`, le
  formulaire s'affiche directement dans la session (choix simple, choix
  multiple, réponse libre) avec **Répondre** et **Refuser**. La carte passe en
  « action requise » et la session ne reste plus bloquée sans retour visuel.
- **Notifications et tray** : notification quand une session attend une
  réponse, une permission ou se termine, avec une icône de barre système et le
  compteur de sessions en attente.
- **Brouillons par session** : chaque session garde son message non envoyé ;
  changer de session ne mélange plus les textes.
- **Tâches en arrière-plan** : déplace un outil ou un sous-agent bloquant en
  arrière-plan depuis une session ouverte et continue la même conversation.
- **Forfait OpenCode Go** : quotas restants 5 h, hebdomadaire et mensuel, et
  estimation du nombre de requêtes par modèle avec barres comparatives dans le
  sélecteur.
- **Appairage d'appareil** : un bouton **Appairer** lance
  `opencode pair --remote` et affiche un QR code à scanner depuis un téléphone
  ou une tablette.
- **Français / English** : interface bilingue avec un bouton **Paramètres**
  (d'autres options y seront ajoutées).
- **Mode diagnostic** : `--probe` affiche l'état de la connexion sans ouvrir de
  fenêtre.

## Prérequis

- Rust stable (édition 2024, testé avec rustc 1.99).
- OpenCode **V2** installé et lancé au moins une fois pour que le service
  d'arrière-plan soit disponible.
- Linux avec X11 ou Wayland (testé sous WSLg). Le rendu utilise OpenGL
  (`glow`) et bascule sur le rendu logiciel si nécessaire.

## Lancer l'application

```sh
cargo run --release
```

Ou pour compiler puis lancer :

```sh
cargo build --release
./target/release/opencode-manager
```

Diagnostic sans interface :

```sh
cargo run -- --probe
```

### Dépannage graphique (WSL / pilotes OpenGL)

Sous WSLg, le pilote OpenGL matériel est souvent instable : avertissements
`libEGL`, écran noir ou fermeture de l'application au redimensionnement. Depuis
la v0.3.0, l'application détecte WSL et utilise automatiquement :

- le **rendu logiciel** (`LIBGL_ALWAYS_SOFTWARE=1`) ;
- le backend **X11** (XWayland) plutôt que Wayland.

Ces réglages peuvent être forcés ou annulés :

```sh
# Forcer le rendu logiciel
OPENCODE_MANAGER_GL=software cargo run --release

# Revenir au rendu OpenGL matériel
OPENCODE_MANAGER_GL=native cargo run --release

# Forcer X11 (comportement WSL par défaut)
OPENCODE_MANAGER_BACKEND=x11 cargo run --release

# Garder Wayland
OPENCODE_MANAGER_BACKEND=wayland cargo run --release
```

## Utilisation

### Suivre une session existante

1. Clique sur **Suivre**.
2. Cherche la session voulue, puis clique sur **Suivre**.
3. Répète l'opération pour chaque session à surveiller.
4. Clique sur une carte pour ouvrir la session en grand.
5. Écris un message et valide avec **Envoyer** ou `Entrée`. `Maj+Entrée` insère un saut de ligne.
6. `Échap` ou **← Tableau de bord** revient à la grille.
7. La croix `×` d'une carte, ou **× Ne plus suivre cette session** dans le
   panneau latéral, ferme le suivi. La session continue de tourner dans
   OpenCode.

### Créer une session

1. Clique sur **+ Nouvelle** (ou **+ Nouvelle session** sur l'écran vide).
2. Saisis le répertoire de travail, ou clique sur **Parcourir…** pour ouvrir le
   navigateur de dossiers intégré (liste fournie par l'API OpenCode).
3. Choisis le modèle : **Défaut OpenCode** est proposé en premier, puis la
   liste des modèles disponibles avec recherche.
4. Clique sur **Créer la session**. Elle est créée via
   `POST /api/session`, ajoutée au suivi et ouverte directement.

Le dernier répertoire utilisé est mémorisé dans la configuration de
l'application.

### Paramètres, langue et connexion distante

Le bouton **Paramètres** de la barre supérieure ouvre une fenêtre qui permet :

- de choisir **Français** ou **English** (appliqué immédiatement et mémorisé) ;
- de gérer les **environnements OpenCode** :
  - **Local** : toujours présent, lit `~/.local/state/opencode/service.json` ;
  - **Distant (SSH)** : ajoute un environnement avec hôte, port, utilisateur,
    authentification par clé privée (chemin local + phrase de passe) ou mot de
    passe, chemin optionnel du `service.json` distant.
- Chaque environnement distant peut être **déconnecté** (les sessions suivies
  restent en mémoire et réapparaissent à la reconnexion) ou **retiré**
  (quitter l'environnement : sa connexion est fermée et ses sessions suivies
  disparaissent du tableau de bord).
- Clique sur **Ajouter et connecter** pour ouvrir le tunnel SSH. Le service
  OpenCode distant doit tourner et le serveur SSH doit autoriser le transfert
  TCP (`AllowTcpForwarding`, activé par défaut).

L'application lit automatiquement le `service.json` distant (par commande SSH,
avec repli SFTP si l'exécution de commandes est restreinte) pour récupérer le
port et le mot de passe du service, puis crée un tunnel local
`127.0.0.1:<port>` → `127.0.0.1:<port distant>`. Toutes les fonctions (chat,
permissions, sous-agents, modèles, navigateur de dossiers, SSE) passent par ce
tunnel.

La clé d'hôte SSH est vérifiée via `~/.ssh/known_hosts` avec un premier
enregistrement automatique (TOFU). Le mot de passe SSH est stocké dans le
fichier de configuration local, protégé en `chmod 600`.

#### Dépannage SSH

- **`service.json distant introuvable`** : le service OpenCode n'est pas lancé
  sur l'hôte distant, ou le fichier est dans un autre `HOME` /
  `XDG_STATE_HOME`. Vérifie avec :
  ```sh
  ssh user@host 'cat ~/.local/state/opencode/service.json'
  ```
  puis renseigne le chemin exact dans **Fichier service distant**.
- **`service.json distant vide`** : le service est en cours de démarrage ou le
  fichier est vide.
- **`Connection refused`** : mauvais hôte/port ou serveur SSH absent.
- **`Permission denied`** : clé, phrase de passe, mot de passe ou utilisateur
  incorrect.

Chaque session suivie est rattachée à l'environnement sur lequel elle a été
ajoutée (local ou SSH). Le tableau de bord affiche une section par
environnement, dans l'ordre : local, puis les hôtes SSH dans leur ordre
d'ajout. La création d'une session et le sélecteur **Suivre** demandent
l'environnement cible ; le bouton **Nouvelle** d'une section le préremplit.

Cette fenêtre accueillera les prochaines options de l'application.

### Renommer une session

Clique sur l'icône **✏** en haut à droite d'une carte, ou sur **✏ Renommer la
session** dans le panneau latéral d'une session ouverte. Saisis le nouveau
titre puis valide avec **Entrée** ou **Renommer**. Le titre est enregistré
côté OpenCode (il apparaît aussi dans le TUI) et le tri par dernière
utilisation n'est pas modifié.

### Répondre aux questions de l'agent

Quand l'agent utilise l'outil `question`, un encadré ambré apparaît au-dessus
du champ de message :

- chaque question affiche son intitulé, son explication et ses options ;
- les questions à choix multiple se cochent, les autres se sélectionnent ;
- le champ **Autre réponse…** permet une réponse libre ;
- **Répondre** envoie toutes les réponses, **Refuser** annule la demande pour
  que l'agent continue sans réponse.

Si la question vient d'un sous-agent, la session parente passe aussi en action
requise ; ouvre le sous-agent depuis le panneau de droite pour y répondre.

### Forfait OpenCode Go et estimations par modèle

Clique sur **Forfait** dans une section d'environnement pour ouvrir la fenêtre
des quotas. Elle affiche, pour chaque environnement, le pourcentage restant sur
les fenêtres **5 h**, **hebdomadaire** et **mensuelle**, l'heure de
réinitialisation et un lien vers OpenCode Console.
Les trois mêmes jauges sont affichées à côté du nom de chaque environnement sur
le tableau de bord, et dans la barre de droite d'une session ouverte, avec un
bouton de rafraîchissement et l'heure de dernière mise à jour.
Chaque jauge est affichée sur sa propre ligne et indique le pourcentage restant
**et le temps restant avant la réinitialisation** de la fenêtre (par exemple
`30j 18% · reste 1 j 02 h`). Les quotas se rafraîchissent automatiquement chaque
minute et à l'ouverture d'une session.

Pour l'environnement local, l'app interroge d'abord l'endpoint public des
quotas Go avec la clé OpenCode Go active stockée dans la base SQLite d'OpenCode
v2 (table `credential`, `active = 1`). Elle retombe ensuite sur `account.json` /
`auth.json`, puis sur l'API locale d'OpenCode. C'est la clé réellement utilisée
par OpenCode, donc une ancienne clé expirée dans `auth.json` ne masque plus ton
forfait. Une clé expirée est signalée explicitement.

Le sélecteur de modèles est regroupé **par provider**. Pour `opencode-go`, les
modèles sont triés par **nombre de requêtes décroissant** (ceux qui permettent
le plus en premier, les illimités en tête) et chaque ligne affiche des **barres
comparatives Go et Go Plus** sur 5 h, avec le nombre approximatif restant quand
les quotas sont disponibles. Le tableau est intégré depuis
<https://opencode.ai/go> (relevé du 2026-12-02).

### Appairer un téléphone ou une tablette

Le bouton **Appairer** de la barre supérieure lance :

```sh
opencode pair --remote --yes
```

et affiche le lien de connexion à usage unique sous forme de **QR code**. Scanne
le code avec un téléphone ou une tablette pour ouvrir l'app web OpenCode.

- Les liens sont à usage unique et expirent après **5 minutes** ; utilise
  **Régénérer** pour en créer un nouveau.
- **Copier le lien** copie l'URL distante.
- `--remote` expose le serveur via **OpenTunnel** pendant la validité du lien.
  L'app affiche un avertissement avant de le générer.
- L'appairage utilise le service OpenCode **local** de cette machine.
- La variable `OPENCODE_BIN` permet d'indiquer un exécutable OpenCode
  non standard.

### Mettre une tâche en arrière-plan

Dans une session en cours, clique sur **Mettre en arrière-plan** (panneau
latéral) ou **Arrière-plan** (à côté du bouton d'envoi). L'app appelle
l'endpoint OpenCode `/api/session/{id}/background`, qui déplace les outils
bloquants actifs (comme les sous-agents) en observation arrière-plan. Une
confirmation verte apparaît et l'agent peut continuer dans le même prompt ;
le travail en arrière-plan continue et remontera son résultat plus tard.

**Interrompre** reste disponible pour arrêter l'exécution en cours.

### Notifications, tray et brouillons

- **Paramètres** contient des cases pour les notifications de bureau et
  l'icône de barre système.
- Une notification est envoyée quand une session passe en *action requise* ou
  se termine.
- Chaque session garde son brouillon ; la carte affiche un badge **BROUILLON**.
- Sur WSL ou sans hôte de notification/tray, l'app continue de fonctionner et
  ignore simplement la notification.

### Changer de modèle

Dans une session ouverte, clique sur le nom du modèle :

- dans l'en-tête de la conversation (souligné) ;
- ou dans la ligne **Modèle** du panneau latéral.

La fenêtre de choix s'ouvre avec le modèle actuel marqué `ACTUEL`. La sélection
est appliquée immédiatement via `POST /api/session/{id}/model`.

## Comment ça fonctionne

L'application ne lance pas OpenCode : elle se connecte au **service
d'arrière-plan** déjà utilisé par le TUI.

1. Elle lit `~/.local/state/opencode/service.json` (ou
   `$XDG_STATE_HOME/opencode/service.json`) pour récupérer l'URL et le mot de
   passe.
2. L'authentification est en Basic Auth avec l'utilisateur `opencode`.
3. Un moteur Tokio interroge périodiquement :
   - `GET /api/session` : catalogue des sessions récentes ;
   - `GET /api/session/active` : sessions en cours ;
   - `GET /api/session/{id}` : état, titre, modèle, tokens cumulés ;
   - `GET /api/session?parentID={id}` : sous-agents ;
   - `GET /api/session/{id}/message` : historique et dernier contexte ;
   - `GET /api/session/{id}/permission` : permissions en attente ;
   - `GET /api/model` : limites de contexte des modèles.
4. Un flux SSE `GET /api/event` met à jour l'état en temps réel
   (`session.status`, `session.execution.*`, `session.text.delta`,
   `session.tool.*`, `permission.*`, `session.updated`, etc.).
5. Les actions utilisent `POST /api/session/{id}/prompt`,
   `POST /api/session/{id}/interrupt` et
   `POST /api/session/{id}/permission/{requestID}/reply`.

### Calcul du contexte

Le contexte affiché correspond au dernier message assistant terminé :

```text
input + cache.read + cache.write + output
```

La limite provient de `limit.context` du modèle dans `/api/model`. Le contexte
est rafraîchi un peu moins souvent que le statut (toutes les ~6 s) pour limiter
les requêtes.

### Sous-agents

Les sous-agents sont des sessions enfants (`parentID`). L'application construit
la chaîne des parents pour compter aussi les sous-agents imbriqués. Le compteur
affiche `actifs / total`.

### Rendu Markdown et thème CLI

Le chat utilise `egui_commonmark` (CommonMark + GFM) pour un rendu complet :
titres, emphases, listes imbriquées, cases à cocher, tableaux, citations,
liens cliquables, images, blocs de code avec coloration syntaxique et alertes
GitHub (`[!NOTE]`, `[!WARNING]`, etc.).

L'habillage et les couleurs Markdown sont résolus depuis la configuration du
vrai client OpenCode :

1. lecture de `$XDG_CONFIG_HOME/opencode/cli.json` (ou
   `~/.config/opencode/cli.json`) ;
2. fusion de `OPENCODE_CLI_CONFIG_CONTENT` par-dessus, comme le fait le CLI ;
3. lecture de `theme.name` (défaut `opencode`) et `theme.mode`
   (`system`, `dark`, `light`) ;
4. thème custom prioritaire dans `.opencode/themes/<nom>.json` (projet), puis
   `~/.config/opencode/themes/<nom>.json` (global) ;
5. sinon, thème intégré parmi les 34 thèmes OpenCode embarqués
   (`opencode`, `tokyonight`, `catppuccin`, `gruvbox`, `dracula`, `nord`,
   `github`, `solarized`, etc.).

Le mode `system` utilise le fond de terminal publié par OpenCode dans
`~/.local/state/opencode/latest/tui/system-theme.json` pour choisir entre clair
et sombre. Les couleurs de fond, panneaux, bordures, textes, accents, liens,
fonds de code et la coloration syntaxique suivent le thème résolu. Les titres
Markdown reprennent la couleur de texte (limite du moteur de rendu
`egui_commonmark`, qui n'expose pas une couleur par type d'élément).

Le rendu Markdown applique les couleurs `markdown.*` du thème par élément :
titres, gras, italique, code inline et citations. Cela passe par un petit patch
local de `egui_commonmark_backend` (dossier `vendor/`). Les puces de listes et
les règles horizontales peuvent encore utiliser les couleurs egui par défaut.

Le thème suit par défaut celui du CLI OpenCode. Dans **Paramètres → Thème**,
tu peux choisir un autre thème parmi les thèmes intégrés et les thèmes custom
présents dans `~/.config/opencode/themes` ou `.opencode/themes`. L'option
**Suivre OpenCode** revient au thème du CLI. Le bouton **Recharger** relit
`cli.json` sans redémarrer l'application.

Le choix est propre à OpenCode Manager ; il ne modifie pas la configuration
du CLI OpenCode.

Les sessions distantes dont le répertoire de projet a été supprimé (par exemple
les sessions de workers temporaires sous `/tmp`) peuvent quand même être
renommées : l'app recrée le répertoire en SSH le temps du renommage, puis le
retire s'il est resté vide.

Les thèmes intégrés (`assets/themes.json`) sont les assets du projet OpenCode
(distribué sous licence MIT).

## Configuration et variables d'environnement

La liste des sessions suivies, le dernier répertoire utilisé et la langue de
l'interface sont enregistrés dans :

```text
~/.config/opencode-manager/config.json
```

Variables utiles :

| Variable | Rôle |
| --- | --- |
| `OPENCODE_URL` | Force l'URL du service (ex. `http://127.0.0.1:49374`). |
| `OPENCODE_PASSWORD` | Mot de passe Basic Auth si `OPENCODE_URL` est forcé. |
| `OPENCODE_USERNAME` | Utilisateur Basic Auth (défaut : `opencode`). |
| `OPENCODE_SERVICE_FILE` | Chemin alternatif vers `service.json`. |
| `OPENCODE_MANAGER_CONFIG_DIR` | Répertoire de configuration de l'application. |
| `OPENCODE_CLI_CONFIG_CONTENT` | JSON inline fusionné sur `cli.json` (thème, etc.). |
| `OPENCODE_MANAGER_GL` | `software` ou `native` : force le rendu OpenGL. |
| `OPENCODE_MANAGER_BACKEND` | `x11` ou `wayland` : force le backend graphique. |

La liste des environnements (`local` + SSH avec `host`, `port`, `user`,
méthode d'authentification), l'environnement de chaque session suivie et la
dernière session ouverte par environnement sont enregistrés dans le même
fichier. Les anciennes configurations à connexion unique sont migrées
automatiquement.

## Structure du code

```text
src/
  main.rs      point d'entrée, fenêtre eframe, mode --probe
  api.rs       client HTTP de l'API OpenCode + découverte du service
  engine.rs    runtime Tokio, polling, flux SSE, commandes
  theme.rs     résolution du thème et de la conf OpenCode CLI
  remote.rs    connexion SSH, découverte du service distant et tunnel TCP
  model.rs     structures de données et helpers d'affichage
  state.rs     état partagé entre le moteur et l'UI
  config.rs    persistance des sessions suivies, du répertoire et de la langue
  i18n.rs      traductions françaises / anglaises
  ui/mod.rs    tableau de bord, vue détaillée, sélecteur, rendu du chat
vendor/
  egui_commonmark_backend/  patch local pour les couleurs Markdown par élément
assets/
  themes.json  thèmes intégrés OpenCode (34 thèmes) embarqués
```

Le moteur et l'interface communiquent via :

- un `Arc<Mutex<Shared>>` pour l'état (lecture par l'UI, écriture par le
  moteur) ;
- un canal `tokio::sync::mpsc` pour les commandes de l'UI vers le moteur.

## Limites connues

- L'historique du chat est chargé par pages de 150 messages (les plus récents).
- Le catalogue du sélecteur contient les 500 sessions les plus récentes ; les
  sessions plus anciennes ne sont pas listées.
- Le contexte est une estimation basée sur le dernier message assistant
  terminé ; pendant qu'un tour est en cours, la valeur peut être légèrement en
  retard.
- Les formulaires génériques (`/api/session/{id}/form`) ne sont pas encore
  rendus ; seules les permissions sont gérées.
- L'envoi de pièces jointes, de skills et de commandes slash n'est pas exposé
  dans le composeur (texte uniquement).
- Le navigateur de dossiers liste les répertoires mais ne permet pas d'en
  créer un nouveau.
- La liste des modèles est celle du service OpenCode global ; le modèle par
  défaut, lui, est résolu par OpenCode pour le répertoire choisi.
- Les couleurs par élément Markdown (titres, `strong`, `emphasis`, citations)
  ne sont pas toutes exposées par `egui_commonmark` ; le texte, les liens, les
  fonds de code et la coloration syntaxique suivent bien le thème CLI.
- Les images Markdown distantes sont chargées par le loader HTTP d'egui ; les
  images locales utilisent `file://` ou un chemin résolu par egui.
- L'application est prévue pour un service OpenCode local ou distant via SSH.
  Elle lit le mot de passe local ou distant et ne l'envoie qu'au service
  configuré, à travers le tunnel SSH.
- La connexion SSH utilise une clé privée ou un mot de passe. L'agent SSH, les
  jump hosts et l'authentification keyboard-interactive ne sont pas encore
  gérés. Le mot de passe SSH est stocké localement (fichier `chmod 600`).

## Licence

MIT. Les thèmes intégrés dans `assets/themes.json` proviennent du projet
[OpenCode](https://github.com/anomalyco/opencode) (MIT).

## Pistes d'évolution

- Notifications système quand une session suivie se termine.
- Réorganisation des cartes par glisser-déposer.
- Filtres « en cours uniquement » et historique des sessions terminées.
- Support des formulaires interactifs et des commandes slash.
- Vue terminal PTY intégrée.
