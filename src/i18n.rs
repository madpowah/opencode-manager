//! Traductions de l'interface (français / anglais).
//!
//! Les chaînes françaises servent de clés. `tr!` renvoie la version anglaise
//! quand la langue active est l'anglais, sinon la chaîne française.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Fr,
    En,
}

impl Language {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fr => "Français",
            Self::En => "English",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn language() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::En,
        _ => Language::Fr,
    }
}

pub fn set_language(language: Language) {
    CURRENT.store(
        match language {
            Language::Fr => 0,
            Language::En => 1,
        },
        Ordering::Relaxed,
    );
}

static EN: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    [
        // --- Barre supérieure -------------------------------------------------
        ("Tableau de bord", "Dashboard"),
        ("Les sessions sont regroupées par environnement", "Sessions are grouped by environment"),
        ("{} / {} environnement(s) connecté(s)", "{} / {} environment(s) connected"),
        ("{} / {} connectés", "{} / {} connected"),
        ("•  temps réel ({})", "•  live ({})"),
        ("Environnement", "Environment"),
        ("Environnements", "Environments"),
        ("ENVIRONNEMENT", "ENVIRONMENT"),
        ("Environnement : {}", "Environment: {}"),
        ("LOCAL", "LOCAL"),
        ("SSH", "SSH"),
        ("local", "local"),
        ("Connecter", "Connect"),
        ("Déconnecter", "Disconnect"),
        ("Reconnecter", "Reconnect"),
        ("Retirer", "Remove"),
        ("Quitter", "Leave"),
        ("Connexion…", "Connecting…"),
        ("connexion…", "connecting…"),
        ("hors ligne", "offline"),
        ("Nom", "Name"),
        ("Quitter cet environnement ?", "Leave this environment?"),
        ("Ajouter un environnement SSH", "Add an SSH environment"),
        ("Ajouter et connecter", "Add and connect"),
        ("Aucune session suivie sur cet environnement.", "No tracked session on this environment."),
        ("Cet environnement n'est pas connecté. Reconnecte-le pour lister ses sessions.", "This environment is not connected. Reconnect it to list its sessions."),
        ("Cet environnement n'est pas connecté : la création échouera tant que la connexion n'est pas rétablie.", "This environment is not connected: creation will fail until the connection is restored."),
        ("Couper la connexion sans oublier les sessions suivies", "Disconnect without forgetting tracked sessions"),
        ("Retirer cet environnement et ses sessions du tableau de bord", "Remove this environment and its sessions from the dashboard"),
        ("Défaut de cet environnement : {} — le défaut du projet choisi reste prioritaire.", "Default for this environment: {} — the selected project default still takes precedence."),
        ("La session sera créée sur l'environnement et dans le répertoire choisis, puis ajoutée au tableau de bord.", "The session will be created on the selected environment and directory, then added to the dashboard."),
        ("Le local est toujours présent. Chaque environnement SSH ajoute ses propres sessions, affichées dans une section séparée.", "Local is always present. Each SSH environment adds its own sessions, shown in a separate section."),
        ("La connexion sera fermée et les {} session(s) suivie(s) sur cet environnement disparaîtront du tableau de bord. Les sessions continuent d'exister côté OpenCode.", "The connection will close and the {} tracked session(s) on this environment will disappear from the dashboard. The sessions keep existing in OpenCode."),
        ("La clé d'hôte est vérifiée via ~/.ssh/known_hosts (TOFU). Le mot de passe SSH est stocké dans le fichier de configuration local (chmod 600).", "The host key is checked via ~/.ssh/known_hosts (TOFU). The SSH password is stored in the local configuration file (chmod 600)."),
        ("facultatif (ex. serveur de build)", "optional (e.g. build server)"),
        ("Environnement non connecté.", "Environment not connected."),
        ("Question de l'agent", "Question from the agent"),
        ("L'agent attend ta réponse avant de continuer.", "The agent is waiting for your answer before continuing."),
        ("Répondre", "Answer"),
        ("Réponse envoyée, en attente de l'agent…", "Answer sent, waiting for the agent…"),
        ("Refuser", "Decline"),
        ("Renvoyer", "Resend"),
        ("5h", "5h"),
        ("7j", "7d"),
        ("30j", "30d"),
        ("Forfait", "Plan"),
        ("Forfait…", "Plan…"),
        ("Forfait !", "Plan !"),
        ("Forfait indisponible", "Plan unavailable"),
        ("FORFAIT", "PLAN"),
        ("Détails", "Details"),
        ("Nouveau dossier", "New folder"),
        ("Nom du dossier", "Folder name"),
        ("Créer le dossier", "Create folder"),
        ("Nom de dossier invalide (évite /, \\ et ..).", "Invalid folder name (avoid /, \\ and ..)."),
        ("Mettre en arrière-plan", "Move to background"),
        ("Arrière-plan", "Background"),
        ("Déplacer la tâche bloquante en arrière-plan et continuer la session", "Move the blocking task to the background and keep the session running"),
        ("Tâche envoyée en arrière-plan — la session continue.", "Task moved to the background — the session continues."),
        ("reste {}", "{} left"),
        ("{} restant", "{} remaining"),
        ("reset imminent", "reset imminent"),
        ("Forfait OpenCode Go", "OpenCode Go plan"),
        ("Forfait OpenCode Go : 5 h, hebdomadaire et mensuel", "OpenCode Go plan: 5h, weekly and monthly"),
        ("Chargement du forfait…", "Loading plan…"),
        ("Actualiser le forfait", "Refresh plan"),
        ("Actualiser", "Refresh"),
        ("Ouvrir le suivi du forfait", "Open plan tracking"),
        ("Ouvrir le suivi sur opencode.ai", "Open tracking on opencode.ai"),
        ("Voir les forfaits OpenCode Go", "View OpenCode Go plans"),
        ("Voir le détail du forfait", "View plan details"),
        ("barres = requêtes / 5 h", "bars = requests / 5h"),
        ("{} : {} requêtes / 5 h — reste ~{}", "{}: {} requests / 5h — ~{} left"),
        ("Quotas OpenCode Go sur les fenêtres 5 h, hebdomadaire et mensuelle. Le pourcentage affiché est le reste disponible.", "OpenCode Go quotas over the 5h, weekly and monthly windows. The percentage shown is the remaining amount."),
        ("Forfait indisponible : connecte-toi à OpenCode Console (ou ta clé OpenCode Go a peut-être expiré).", "Plan unavailable: sign in to OpenCode Console (or your OpenCode Go key may have expired)."),
        ("Forfait indisponible pour l'instant. Connecte-toi à OpenCode Console pour afficher les quotas 5 h / hebdomadaire / mensuel.", "Plan unavailable for now. Sign in to OpenCode Console to show the 5h / weekly / monthly quotas."),
        ("5 heures", "5 hours"),
        ("Hebdomadaire", "Weekly"),
        ("Mensuel", "Monthly"),
        ("LIMITE ATTEINTE", "LIMIT REACHED"),
        ("utilisé {}", "{} used"),
        ("réinitialisation dans {}", "resets in {}"),
        ("réinitialisation imminente", "resetting soon"),
        ("actualisé {}", "updated {}"),
        ("GO", "GO"),
        ("Limite mensuelle : Go {} · Go Plus {}", "Monthly limit: Go {} · Go Plus {}"),
        ("Clé OpenCode Go expirée ou invalide. Crée une nouvelle clé dans OpenCode Console.", "OpenCode Go key expired or invalid. Create a new key in OpenCode Console."),
        ("Aucun abonnement OpenCode Go actif pour cette clé.", "No active OpenCode Go subscription for this key."),
        ("Réponse de quotas OpenCode Go invalide.", "Invalid OpenCode Go usage response."),
        ("Forfait OpenCode Go indisponible.", "OpenCode Go plan unavailable."),
        ("Go {} · Go Plus {} requêtes / 5 h", "Go {} · Go Plus {} requests / 5h"),
        ("reste ~{} / {}", "left ~{} / {}"),
        ("BROUILLON", "DRAFT"),
        ("Notifications", "Notifications"),
        ("Notifications de bureau (question, permission, fin de session)", "Desktop notifications (question, permission, session end)"),
        ("Icône dans la barre système", "System tray icon"),
        ("Tester les notifications", "Test notifications"),
        ("OpenCode Manager", "OpenCode Manager"),
        ("Ceci est une notification de test.", "This is a test notification."),
        ("Action requise : {}", "Action required: {}"),
        ("attend une réponse", "is waiting for an answer"),
        ("Session terminée : {}", "Session finished: {}"),
        ("Session en échec : {}", "Session failed: {}"),
        ("{} sessions nécessitent une action", "{} sessions need action"),
        ("Appairer", "Pair"),
        ("Connecter un appareil", "Connect a device"),
        ("Afficher un QR code pour connecter un téléphone ou une tablette", "Show a QR code to connect a phone or tablet"),
        ("Génère un lien et un QR code pour connecter un téléphone ou une tablette à OpenCode.", "Generate a link and QR code to connect a phone or tablet to OpenCode."),
        ("Le mode --remote expose temporairement ton serveur sur Internet via OpenTunnel. Les liens sont à usage unique et expirent après 5 minutes.", "The --remote mode temporarily exposes your server to the Internet through OpenTunnel. Links work once and expire after 5 minutes."),
        ("Aucun lien généré pour l'instant.", "No link generated yet."),
        ("L'appairage utilise le service OpenCode local de cette machine.", "Pairing uses the local OpenCode service on this machine."),
        ("Création du lien distant…", "Creating remote link…"),
        ("Lien expiré, régénère-le.", "Link expired, regenerate it."),
        ("Scanne ce QR code avec ton téléphone.", "Scan this QR code with your phone."),
        ("Copier le lien", "Copy link"),
        ("Expire dans {}", "Expires in {}"),
        ("Autres liens", "Other links"),
        ("Générer le QR code", "Generate QR code"),
        ("Régénérer", "Regenerate"),
        ("Prêt à scanner.", "Ready to scan."),
        ("Impossible de générer le QR code.", "Unable to generate the QR code."),
        ("La commande d'appairage s'est arrêtée de façon inattendue.", "The pairing command stopped unexpectedly."),
        ("Impossible de lancer `{} pair` : {}", "Unable to run `{} pair`: {}"),
        ("`{} pair` a échoué ({}) :\n{}", "`{} pair` failed ({}):\n{}"),
        ("Aucun lien de connexion trouvé dans la sortie de `{} pair` :\n{}", "No connection link found in `{} pair` output:\n{}"),
        ("Ouvre OpenCode Manager pour répondre.", "Open OpenCode Manager to answer."),
        ("Renommer", "Rename"),
        ("Renommer la session", "Rename session"),
        ("Renommer cette session", "Rename this session"),
        ("✏  Renommer la session", "✏  Rename session"),
        ("Titre de la session", "Session title"),
        ("Le nouveau titre est enregistré dans OpenCode.", "The new title is saved in OpenCode."),
        ("Annuler la demande : l'agent continuera sans réponse", "Cancel the request: the agent will continue without an answer"),
        ("Autre réponse…", "Other answer…"),
        ("Toutes les questions doivent avoir une réponse", "All questions need an answer"),
        ("{} QUESTION(S)", "{} QUESTION(S)"),
        ("{} question(s)", "{} question(s)"),
        ("! {} question(s) en attente", "! {} question(s) pending"),
        ("! {} question(s) en attente (dont {} via sous-agent)", "! {} question(s) pending ({} via subagent)"),
        ("! {} question(s) en attente dans un sous-agent. Ouvre-le depuis le panneau de droite pour répondre.", "! {} question(s) pending in a subagent. Open it from the right panel to answer."),
        ("QUESTION", "QUESTION"),
        ("←  Tableau de bord", "←  Dashboard"),
        ("Connecté", "Connected"),
        ("Hors ligne", "Offline"),
        ("•  temps réel", "•  live"),
        ("temps réel", "live"),
        ("{}\nFlux temps réel : {}", "{}\nLive stream: {}"),
        ("URL inconnue", "Unknown URL"),
        ("connecté", "connected"),
        ("déconnecté", "disconnected"),
        ("thème {} · {}", "theme {} · {}"),
        (
            "Configuration OpenCode CLI : {}\nMode demandé : {}\nThème chargé : {}\nFichier de thème : {}",
            "OpenCode CLI configuration: {}\nRequested mode: {}\nLoaded theme: {}\nTheme file: {}",
        ),
        ("+  Nouvelle", "+  New"),
        ("Créer une nouvelle session OpenCode", "Create a new OpenCode session"),
        ("Suivre", "Follow"),
        ("Suivre une session existante", "Follow an existing session"),
        ("Rafraîchir", "Refresh"),
        (
            "Recharger l'état de toutes les sessions",
            "Reload all session states",
        ),
        ("{} en attente", "{} waiting"),
        ("Paramètres", "Settings"),
        ("Réglages", "Settings"),
        // --- Tableau de bord --------------------------------------------------
        ("Sessions suivies", "Tracked sessions"),
        ("{} en cours", "{} running"),
        ("{} inactive(s)", "{} inactive"),
        ("synchronisation…", "syncing…"),
        ("synchronisé {}", "synced {}"),
        ("Aucune session suivie", "No tracked sessions"),
        (
            "Aucune session suivie sur cet hôte",
            "No tracked sessions on this host",
        ),
        ("Hôte : {}", "Host: {}"),
        (
            "Les sessions des autres hôtes sont masquées. Suis ou crée une session sur cet hôte pour la voir ici.",
            "Sessions from other hosts are hidden. Follow or create a session on this host to see it here.",
        ),
        (
            "Choisis une ou plusieurs sessions OpenCode à surveiller. Tu pourras voir leur état, leurs sous-agents et leur contexte en un coup d'œil.",
            "Choose one or more OpenCode sessions to monitor. See their status, subagents and context at a glance.",
        ),
        ("+  Nouvelle session", "+  New session"),
        (
            "Le service OpenCode n'est pas joignable. Lance `opencode` puis clique sur Réessayer.",
            "The OpenCode service is unreachable. Start `opencode`, then click Retry.",
        ),
        ("Réessayer la connexion", "Retry connection"),
        ("Réessayer", "Retry"),
        // --- Cartes -----------------------------------------------------------
        ("Sous-agents", "Subagents"),
        ("aucun", "none"),
        ("{} actif{} · {} au total", "{} active · {} total"),
        ("Contexte", "Context"),
        ("depuis {}", "for {}"),
        ("session supprimée", "session deleted"),
        ("terminée · non consultée", "finished · unread"),
        ("activité {}", "activity {}"),
        ("tentative {} · {}", "attempt {} · {}"),
        ("Ne plus suivre cette session", "Stop following this session"),
        ("SUPPRIMÉE", "DELETED"),
        ("ACTION REQUISE", "ACTION REQUIRED"),
        ("EN COURS", "RUNNING"),
        ("NOUVELLE TENTATIVE", "RETRYING"),
        ("ÉCHEC", "FAILED"),
        ("INTERROMPU", "INTERRUPTED"),
        ("TERMINÉE", "FINISHED"),
        ("INACTIVE", "INACTIVE"),
        ("{} PERM.", "{} PERM."),
        // --- Vue détaillée ----------------------------------------------------
        ("SESSION", "SESSION"),
        ("En cours depuis {}", "Running for {}"),
        ("Interrompre l'exécution", "Interrupt execution"),
        ("×  Ne plus suivre cette session", "×  Stop following this session"),
        ("CONTEXTE", "CONTEXT"),
        ("DÉTAILS", "DETAILS"),
        ("Titre", "Title"),
        ("Répertoire", "Directory"),
        ("Agent", "Agent"),
        ("Modèle", "Model"),
        ("Créée", "Created"),
        ("Coût", "Cost"),
        ("Session", "Session"),
        ("ID copiable avec Ctrl+C", "ID can be copied with Ctrl+C"),
        ("SOUS-AGENTS ({})", "SUBAGENTS ({})"),
        (
            "! {} permission(s) en attente (dont {} via sous-agent)",
            "! {} permission request(s) pending ({} via subagent)",
        ),
        (
            "! {} permission(s) en attente",
            "! {} permission request(s) pending",
        ),
        (
            "Session introuvable côté OpenCode.",
            "Session not found in OpenCode.",
        ),
        ("Changer de modèle", "Change model"),
        ("Ouvrir cette sous-session", "Open this subagent session"),
        ("HORS LIGNE", "OFFLINE"),
        ("Hors ligne", "Offline"),
        ("Chargement de la session…", "Loading session…"),
        (
            "Les 150 derniers messages sont affichés.",
            "Showing the latest 150 messages.",
        ),
        ("Réflexion en cours…", "Thinking…"),
        ("L'agent travaille…", "Agent is working…"),
        (
            "Aucun message dans cette session.",
            "No messages in this session.",
        ),
        ("Assistant", "Assistant"),
        ("Vous", "You"),
        ("Réflexion", "Reasoning"),
        ("Entrée", "Input"),
        ("[fichier] {}", "[file] {}"),
        ("Sortie", "Output"),
        ("Erreur : {}", "Error: {}"),
        ("Erreur", "Error"),
        ("{} fichier(s) joint(s)", "{} attachment(s)"),
        ("Compaction du contexte · {}", "Context compaction · {}"),
        ("outil", "tool"),
        ("en cours", "running"),
        ("terminé", "done"),
        ("erreur", "error"),
        ("préparation", "preparing"),
        ("inconnu", "unknown"),
        ("Permission demandée : {}", "Permission requested: {}"),
        ("… et {} autre(s) ressource(s)", "… and {} more resource(s)"),
        ("Autoriser une fois", "Allow once"),
        ("Toujours autoriser", "Always allow"),
        ("Refuser", "Deny"),
        (
            "… et {} autre(s) demande(s) de permission",
            "… and {} more permission request(s)",
        ),
        (
            "! {} action(s) requise(s) dans un sous-agent. Ouvre-le depuis le panneau de droite pour répondre.",
            "! {} action(s) required in a subagent. Open it from the right panel to respond.",
        ),
        (
            "Écrire un message…  (Entrée pour envoyer, Maj+Entrée pour un saut de ligne)",
            "Write a message…  (Enter to send, Shift+Enter for a new line)",
        ),
        ("Envoyer", "Send"),
        ("Interrompre", "Interrupt"),
        ("Ctrl+Entrée", "Ctrl+Enter"),
        ("Entrée", "Enter"),
        // --- Sélecteur de sessions -------------------------------------------
        ("Suivre une session", "Follow a session"),
        (
            "Rechercher un titre, un dossier, un ID…",
            "Search a title, directory, ID…",
        ),
        ("Inclure les sous-agents", "Include subagents"),
        ("SUIVIE", "TRACKED"),
        ("Aucune session ne correspond.", "No session matches."),
        ("échec", "failed"),
        ("interrompu", "interrupted"),
        ("inactive", "inactive"),
        // --- Confirmation -----------------------------------------------------
        (
            "Ne plus suivre cette session ?",
            "Stop following this session?",
        ),
        (
            "La session continue de tourner dans OpenCode. Elle disparaîtra simplement de ton tableau de bord.",
            "The session keeps running in OpenCode. It will simply disappear from your dashboard.",
        ),
        ("Ne plus suivre", "Stop following"),
        ("Annuler", "Cancel"),
        // --- Création ---------------------------------------------------------
        ("Nouvelle session", "New session"),
        (
            "Une nouvelle session OpenCode sera créée dans le répertoire choisi, puis ajoutée au tableau de bord.",
            "A new OpenCode session will be created in the selected directory and added to the dashboard.",
        ),
        ("RÉPERTOIRE DE TRAVAIL", "WORKING DIRECTORY"),
        ("/chemin/absolu/du/projet", "/absolute/path/to/project"),
        ("Parcourir…", "Browse…"),
        ("MODÈLE", "MODEL"),
        ("Défaut OpenCode", "OpenCode default"),
        (
            "Défaut global : {} — le défaut du projet choisi reste prioritaire.",
            "Global default: {} — the selected project's default takes precedence.",
        ),
        ("Chargement des modèles…", "Loading models…"),
        ("Créer la session", "Create session"),
        ("Création en cours…", "Creating…"),
        // --- Navigateur de dossiers ------------------------------------------
        ("Choisir un répertoire", "Choose a directory"),
        ("/chemin/absolu", "/absolute/path"),
        ("Aller", "Go"),
        ("Maison", "Home"),
        ("Racine", "Root"),
        ("Dossiers cachés", "Hidden folders"),
        ("Lecture du répertoire…", "Reading directory…"),
        ("Aucun sous-dossier.", "No subfolders."),
        ("Chargement…", "Loading…"),
        ("Choisir ce dossier", "Choose this folder"),
        // --- Sélecteur de modèle ---------------------------------------------
        ("Choisir un modèle", "Choose a model"),
        (
            "Rechercher un modèle, un provider…",
            "Search a model, provider…",
        ),
        (
            "Modèle par défaut du répertoire de création, recommandé.",
            "Default model for the creation directory, recommended.",
        ),
        ("Modèle actuel : {}", "Current model: {}"),
        (
            "OpenCode choisit le modèle par défaut du projet",
            "OpenCode picks the project's default model",
        ),
        ("Aucun modèle ne correspond.", "No model matches."),
        ("ACTUEL", "CURRENT"),
        // --- Connexion --------------------------------------------------------
        ("hôte ou IP", "hostname or IP"),
        ("hôte SSH manquant", "missing SSH host"),
        ("utilisateur SSH manquant", "missing SSH user"),
        ("port SSH invalide", "invalid SSH port"),
        ("chemin de clé SSH manquant", "missing SSH key path"),
        ("mot de passe SSH manquant", "missing SSH password"),
        ("connexion SSH à {}", "SSH connection to {}"),
        (
            "authentification SSH refusée pour {}",
            "SSH authentication refused for {}",
        ),
        ("chargement de la clé SSH {}", "loading SSH key {}"),
        (
            "URL du service distant invalide : {}",
            "invalid remote service URL: {}",
        ),
        (
            "port du service distant introuvable",
            "remote service port not found",
        ),
        (
            "ouverture du tunnel local impossible",
            "could not open local tunnel",
        ),
        (
            "service.json distant illisible ou invalide",
            "remote service.json unreadable or invalid",
        ),
        (
            "champ `url` absent du service distant",
            "`url` field missing from remote service",
        ),
        (
            "champ `password` absent du service distant",
            "`password` field missing from remote service",
        ),
        (
            "ouverture du canal SSH impossible",
            "could not open SSH channel",
        ),
        (
            "exécution de la commande distante impossible",
            "could not run remote command",
        ),
        (
            "commande distante échouée : {}",
            "remote command failed: {}",
        ),
        (
            "délai de connexion SSH dépassé",
            "SSH connection timed out",
        ),
        ("Connexion", "Connection"),
        ("Local", "Local"),
        ("Distant (SSH)", "Remote (SSH)"),
        ("Hôte", "Host"),
        ("Port", "Port"),
        ("Utilisateur", "User"),
        ("Authentification", "Authentication"),
        ("Clé privée", "Private key"),
        ("Mot de passe", "Password"),
        ("Phrase de passe", "Passphrase"),
        ("Fichier service distant", "Remote service file"),
        ("Appliquer et se connecter", "Apply and connect"),
        ("Connexion SSH…", "Connecting over SSH…"),
        ("Erreur de connexion", "Connection error"),
        ("Connecté à {}", "Connected to {}"),
        (
            "La clé d'hôte est vérifiée via ~/.ssh/known_hosts (TOFU).",
            "The host key is verified via ~/.ssh/known_hosts (TOFU).",
        ),
        (
            "Le mot de passe SSH est stocké dans le fichier de configuration local (chmod 600).",
            "The SSH password is stored in the local config file (chmod 600).",
        ),
        // --- Paramètres -------------------------------------------------------
        ("Langue", "Language"),
        ("Français", "French"),
        ("English", "English"),
        (
            "D'autres options seront ajoutées prochainement.",
            "More options coming soon.",
        ),
        ("Fermer", "Close"),
        ("Recharger", "Reload"),
        ("Suivre OpenCode ({})", "Follow OpenCode ({})"),
        ("Version", "Version"),
        ("Thème", "Theme"),
        // --- Erreurs / moteur -------------------------------------------------
        (
            "service.json distant introuvable. Démarre `opencode` sur le distant ou renseigne le chemin du fichier.",
            "Remote service.json not found. Start `opencode` on the remote host or set the file path.",
        ),
        (
            "commande distante échouée (code {}) : {}",
            "remote command failed (code {}): {}",
        ),
        (
            "lecture du service.json distant impossible (commande : {} ; SFTP : {})",
            "could not read remote service.json (command: {}; SFTP: {})",
        ),
        (
            "ouverture du sous-système SFTP impossible",
            "could not open SFTP subsystem",
        ),
        ("initialisation SFTP impossible", "could not initialize SFTP"),
        (
            "service.json introuvable en SFTP ({})",
            "remote service.json not found over SFTP ({})",
        ),
        (
            "canal SSH fermé sans statut de sortie (exec accepté : {}, {} octet(s) de sortie, erreur : {})",
            "SSH channel closed without exit status (exec accepted: {}, {} byte(s) of output, error: {})",
        ),
        ("aucun chemin candidat", "no candidate path"),
        ("délai SFTP dépassé", "SFTP timed out"),
        (
            "délai de la commande distante dépassé",
            "remote command timed out",
        ),
        (
            "statut de la commande distante inconnu : {}",
            "unknown remote command status: {}",
        ),
        (
            "service.json distant vide. Vérifie que le service OpenCode distant est lancé.",
            "Remote service.json is empty. Check that the remote OpenCode service is running.",
        ),
        ("service.json distant vide", "Remote service.json is empty"),
        ("Service OpenCode non connecté.", "OpenCode service is not connected."),
        (
            "Connexion au service OpenCode perdue : {}",
            "Lost connection to the OpenCode service: {}",
        ),
        (
            "Service OpenCode injoignable ({}) : {}",
            "OpenCode service unreachable ({}): {}",
        ),
        ("nouvelle tentative", "retrying"),
        ("Tunnel SSH interrompu.", "SSH tunnel interrupted."),
        (
            "OPENCODE_URL est défini mais OPENCODE_PASSWORD manque",
            "OPENCODE_URL is set but OPENCODE_PASSWORD is missing",
        ),
        (
            "service OpenCode introuvable ({}). Lance `opencode` une première fois. ({})",
            "OpenCode service not found ({}). Run `opencode` once. ({})",
        ),
        ("{} invalide: {}", "{} invalid: {}"),
        ("champ `url` absent de {}", "`url` field missing from {}"),
        (
            "champ `password` absent de {}",
            "`password` field missing from {}",
        ),
        ("réponse JSON invalide: {}", "invalid JSON response: {}"),
        (
            "le flux d'événements a été refusé",
            "the event stream was refused",
        ),
        (
            "réponse de création de session invalide",
            "invalid session creation response",
        ),
        ("modèle inconnu", "unknown model"),
        ("action inconnue", "unknown action"),
        ("agent ?", "agent?"),
        ("à l'instant", "just now"),
        ("il y a {}", "{} ago"),
        // --- Paramètres / divers ---------------------------------------------
        ("Les sessions suivies sont enregistrées localement.", "Tracked sessions are stored locally."),
    ]
    .into_iter()
    .collect()
});

pub fn tr(fr: &'static str) -> &'static str {
    if language() == Language::En {
        match EN.get(fr) {
            Some(value) => value,
            None => {
                #[cfg(debug_assertions)]
                eprintln!("[i18n] traduction anglaise manquante : {fr:?}");
                fr
            }
        }
    } else {
        fr
    }
}

/// Traduit un gabarit puis remplace ses `{}` par les arguments, dans l'ordre.
pub fn trf(template: &'static str, args: &[&dyn Display]) -> String {
    render_template(tr(template), args)
}

fn render_template(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut chars = template.chars().peekable();
    let mut args = args.iter();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '{' if chars.peek() == Some(&'}') => {
                chars.next();
                match args.next() {
                    Some(value) => out.push_str(&value.to_string()),
                    None => out.push_str("{}"),
                }
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            _ => out.push(c),
        }
    }
    out
}

#[macro_export]
macro_rules! tr {
    ($s:literal $(,)?) => {
        $crate::i18n::tr($s)
    };
    ($s:literal, $($arg:expr),+ $(,)?) => {
        $crate::i18n::trf($s, &[$(&$arg as &dyn std::fmt::Display),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_positional_placeholders() {
        assert_eq!(
            render_template("{} sessions, {} running", &[&3, &1]),
            "3 sessions, 1 running"
        );
        assert_eq!(render_template("literal {{ok}}", &[]), "literal {ok}");
    }

    fn extract_tr_literals(source: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = source;
        while let Some(index) = rest.find("tr!(") {
            rest = &rest[index + 4..];
            let trimmed = rest.trim_start();
            if !trimmed.starts_with('"') {
                continue;
            }
            let mut chars = trimmed[1..].chars();
            let mut raw = String::new();
            let mut escaped = false;
            for c in chars.by_ref() {
                if escaped {
                    raw.push('\\');
                    raw.push(c);
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    break;
                } else {
                    raw.push(c);
                }
            }
            out.push(unescape(&raw));
        }
        out
    }

    fn unescape(raw: &str) -> String {
        let mut out = String::new();
        let mut chars = raw.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn all_tr_keys_have_an_english_translation() {
        let sources = [
            ("ui", include_str!("ui/mod.rs")),
            ("engine", include_str!("engine.rs")),
            ("api", include_str!("api.rs")),
            ("model", include_str!("model.rs")),
            ("remote", include_str!("remote.rs")),
            ("usage", include_str!("usage.rs")),
            ("pairing", include_str!("pairing.rs")),
        ];
        let mut missing = Vec::new();
        for (name, source) in sources {
            for key in extract_tr_literals(source) {
                if !EN.contains_key(key.as_str()) {
                    missing.push(format!("{name}: {key:?}"));
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "traductions manquantes : {missing:#?}");
    }

    #[test]
    fn table_is_not_empty() {
        assert!(EN.len() > 100);
        assert_eq!(EN.get("Sessions suivies"), Some(&"Tracked sessions"));
    }
}
