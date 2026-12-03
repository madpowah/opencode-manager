//! Connexion à un service OpenCode distant via un tunnel SSH.
//!
//! Le service OpenCode distant écoute généralement sur `127.0.0.1`. On ouvre
//! donc un tunnel TCP local vers cetains ports via une session SSH, puis on
//! utilise l'API HTTP normale à travers le tunnel.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use russh::client::{self, Handle};
use russh::keys::known_hosts::{check_known_hosts, learn_known_hosts};
use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate, load_secret_key};
use russh::{ChannelMsg, Disconnect};
use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use crate::api::Api;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: RemoteAuth,
    /// Chemin distant facultatif vers `service.json`.
    pub service_file: Option<String>,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 22,
            user: std::env::var("USER").unwrap_or_else(|_| "root".to_string()),
            auth: RemoteAuth::default(),
            service_file: None,
        }
    }
}

impl RemoteConfig {
    pub fn label(&self) -> String {
        format!("{}@{}:{}", self.user, self.host, self.port)
    }

    pub fn validate(&self) -> Result<()> {
        if self.host.trim().is_empty() {
            bail!(crate::tr!("hôte SSH manquant"));
        }
        if self.user.trim().is_empty() {
            bail!(crate::tr!("utilisateur SSH manquant"));
        }
        if self.port == 0 {
            bail!(crate::tr!("port SSH invalide"));
        }
        match &self.auth {
            RemoteAuth::Key { path, .. } if path.trim().is_empty() => {
                bail!(crate::tr!("chemin de clé SSH manquant"))
            }
            RemoteAuth::Password { password } if password.is_empty() => {
                bail!(crate::tr!("mot de passe SSH manquant"))
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "lowercase")]
pub enum RemoteAuth {
    Key {
        path: String,
        passphrase: Option<String>,
    },
    Password {
        password: String,
    },
}

impl Default for RemoteAuth {
    fn default() -> Self {
        Self::Key {
            path: "~/.ssh/id_ed25519".to_string(),
            passphrase: None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(tag = "mode", content = "remote", rename_all = "lowercase")]
pub enum ConnectionConfig {
    #[default]
    Local,
    Remote(RemoteConfig),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EnvironmentConfig {
    pub id: String,
    pub name: String,
    pub remote: Option<RemoteConfig>,
}

impl Default for EnvironmentConfig {
    fn default() -> Self {
        Self::local()
    }
}

impl EnvironmentConfig {
    pub fn local() -> Self {
        Self {
            id: "local".to_string(),
            name: "Local".to_string(),
            remote: None,
        }
    }

    pub fn from_remote(remote: RemoteConfig, name: Option<String>) -> Self {
        let id = ConnectionConfig::Remote(remote.clone()).host_key();
        let name = name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| remote.label());
        Self {
            id,
            name,
            remote: Some(remote),
        }
    }

    pub fn is_local(&self) -> bool {
        self.remote.is_none()
    }

    pub fn label(&self) -> String {
        if self.name.trim().is_empty() {
            self.remote
                .as_ref()
                .map(RemoteConfig::label)
                .unwrap_or_else(|| "Local".to_string())
        } else {
            self.name.clone()
        }
    }

    pub fn host_label(&self) -> String {
        self.remote
            .as_ref()
            .map(RemoteConfig::label)
            .unwrap_or_else(|| "local".to_string())
    }
}

impl ConnectionConfig {
    #[cfg(test)]
    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Remote(_))
    }

    /// Identité stable d'un hôte : locale ou endpoint SSH.
    pub fn host_key(&self) -> String {
        match self {
            Self::Local => "local".to_string(),
            Self::Remote(config) => format!(
                "ssh://{}@{}",
                config.user.trim(),
                config.host.trim().to_lowercase()
            ),
        }
    }
}

pub struct RemoteConnection {
    pub api: Api,
    pub tunnel: JoinHandle<()>,
    pub label: String,
    /// URL du service distant (avant tunnel), pour l'affichage.
    pub service_url: String,
    pub shell: RemoteShell,
}

/// Accès SSH minimal pour les opérations qui ne passent pas par l'API HTTP,
/// comme recréer temporairement un répertoire de session supprimé.
#[derive(Clone)]
pub struct RemoteShell {
    session: Arc<Handle<ClientHandler>>,
}

impl RemoteShell {
    /// Crée le répertoire s'il n'existe pas. Renvoie `true` si ce processus l'a
    /// créé (et qu'il faudra donc le retirer ensuite).
    pub async fn ensure_dir(&self, path: &str) -> Result<bool> {
        let quoted = shell_quote(path);
        let command = format!(
            "if [ -d {quoted} ]; then echo EXISTS; elif mkdir -p -- {quoted}; then echo CREATED; else echo FAILED; exit 1; fi"
        );
        let output = exec_capture(&self.session, &command).await?;
        Ok(output.exit_status == Some(0) && output.stdout.trim() == "CREATED")
    }

    /// Retire le répertoire uniquement s'il est vide, sans toucher aux parents.
    pub async fn remove_dir_if_empty(&self, path: &str) {
        let quoted = shell_quote(path);
        let _ = exec_capture(
            &self.session,
            &format!("rmdir -- {quoted} 2>/dev/null || true"),
        )
        .await;
    }
}

struct ClientHandler {
    host: String,
    port: u16,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = server_key.public_key();
        match check_known_hosts(&self.host, self.port, &key) {
            Ok(true) => Ok(true),
            Ok(false) => {
                // Premier contact : on enregistre la clé (TOFU), comme
                // `StrictHostKeyChecking=accept-new`.
                let _ = learn_known_hosts(&self.host, self.port, &key);
                Ok(true)
            }
            Err(err) => {
                eprintln!(
                    "[ssh] clé d'hôte refusée pour {}:{} ({err})",
                    self.host, self.port
                );
                Ok(false)
            }
        }
    }
}

pub async fn connect(config: &RemoteConfig) -> Result<RemoteConnection> {
    config.validate()?;
    tokio::time::timeout(Duration::from_secs(35), connect_inner(config))
        .await
        .context(crate::tr!("délai de connexion SSH dépassé"))?
}

async fn connect_inner(config: &RemoteConfig) -> Result<RemoteConnection> {
    let ssh_config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(300)),
        nodelay: true,
        ..Default::default()
    });
    let handler = ClientHandler {
        host: config.host.clone(),
        port: config.port,
    };

    let mut session = client::connect(ssh_config, (config.host.as_str(), config.port), handler)
        .await
        .with_context(|| crate::tr!("connexion SSH à {}", config.label()))?;

    let authenticated = match &config.auth {
        RemoteAuth::Key { path, passphrase } => {
            let path = expand_path(path);
            let key = load_secret_key(&path, passphrase.as_deref())
                .with_context(|| format!("chargement de la clé SSH {}", path.display()))?;
            let hash = session.best_supported_rsa_hash().await?.flatten();
            session
                .authenticate_publickey(
                    config.user.clone(),
                    PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                )
                .await?
                .success()
        }
        RemoteAuth::Password { password } => session
            .authenticate_password(config.user.clone(), password.clone())
            .await?
            .success(),
    };
    if !authenticated {
        bail!(crate::tr!(
            "authentification SSH refusée pour {}",
            config.label()
        ));
    }

    let (service_url, service_password) =
        read_remote_service(&session, config.service_file.as_deref()).await?;
    let parsed = reqwest::Url::parse(&service_url)
        .with_context(|| crate::tr!("URL du service distant invalide : {}", service_url))?;
    let remote_host = match parsed.host_str() {
        Some("localhost") | Some("0.0.0.0") | Some("::") | None => "127.0.0.1".to_string(),
        Some(host) => host.to_string(),
    };
    let remote_port = parsed
        .port_or_known_default()
        .context(crate::tr!("port du service distant introuvable"))?;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context(crate::tr!("ouverture du tunnel local impossible"))?;
    let local_port = listener.local_addr()?.port();
    let api = Api::new(
        format!("http://127.0.0.1:{local_port}"),
        service_password,
        "opencode".to_string(),
    )?;

    let session = Arc::new(session);
    let shell = RemoteShell {
        session: session.clone(),
    };
    let label = config.label();
    let tunnel = tokio::spawn(tunnel_loop(
        listener,
        session,
        remote_host,
        remote_port,
        label.clone(),
    ));

    Ok(RemoteConnection {
        api,
        tunnel,
        label,
        service_url,
        shell,
    })
}

async fn read_remote_service(
    session: &Handle<ClientHandler>,
    service_file: Option<&str>,
) -> Result<(String, String)> {
    let exec_result = match tokio::time::timeout(
        Duration::from_secs(10),
        read_remote_service_exec(session, service_file),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!(crate::tr!(
            "délai de la commande distante dépassé"
        ))),
    };
    match exec_result {
        Ok(value) => Ok(value),
        Err(exec_error) => {
            let sftp_result = match tokio::time::timeout(
                Duration::from_secs(8),
                read_remote_service_sftp(session, service_file),
            )
            .await
            {
                Ok(result) => result,
                Err(_) => Err(anyhow::anyhow!(crate::tr!("délai SFTP dépassé"))),
            };
            match sftp_result {
                Ok(raw) => parse_service_json(&raw),
                Err(sftp_error) => {
                    bail!(crate::tr!(
                        "lecture du service.json distant impossible (commande : {} ; SFTP : {})",
                        exec_error,
                        sftp_error
                    ));
                }
            }
        }
    }
}

async fn read_remote_service_sftp(
    session: &Handle<ClientHandler>,
    service_file: Option<&str>,
) -> Result<String> {
    let channel = session
        .channel_open_session()
        .await
        .context(crate::tr!("ouverture du canal SSH impossible"))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .context(crate::tr!("ouverture du sous-système SFTP impossible"))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .context(crate::tr!("initialisation SFTP impossible"))?;
    let home = sftp
        .canonicalize(".")
        .await
        .map(|path| path.to_string())
        .unwrap_or_else(|_| ".".to_string());

    let candidates: Vec<String> = match service_file.filter(|path| !path.trim().is_empty()) {
        Some(path) => vec![expand_remote_path(path, &home)],
        None => vec![
            format!("{home}/.local/state/opencode/service.json"),
            format!("{home}/.config/opencode/service.json"),
            format!("{home}/.opencode/service.json"),
            "/root/.local/state/opencode/service.json".to_string(),
            "/root/.config/opencode/service.json".to_string(),
        ],
    };

    let mut last_error = None;
    for path in candidates {
        match sftp.read(&path).await {
            Ok(bytes) => return Ok(String::from_utf8_lossy(&bytes).to_string()),
            Err(err) => last_error = Some(format!("{path}: {err}")),
        }
    }
    bail!(crate::tr!(
        "service.json introuvable en SFTP ({})",
        last_error.unwrap_or_else(|| "aucun chemin candidat".to_string())
    ));
}

fn expand_remote_path(path: &str, home: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else {
        path.to_string()
    }
}

async fn read_remote_service_exec(
    session: &Handle<ClientHandler>,
    service_file: Option<&str>,
) -> Result<(String, String)> {
    let command = match service_file.filter(|path| !path.trim().is_empty()) {
        Some(path) => {
            let quoted = shell_quote(path);
            format!(
                "sh -c {}",
                shell_quote(&format!(
                    "if [ -f {quoted} ]; then cat -- {quoted}; else echo SERVICE_FILE_NOT_FOUND >&2; exit 2; fi"
                ))
            )
        }
        None => {
            r#"sh -c '
if [ -n "$OPENCODE_SERVICE_FILE" ] && [ -f "$OPENCODE_SERVICE_FILE" ]; then
  cat -- "$OPENCODE_SERVICE_FILE"; exit 0
fi
for f in "${XDG_STATE_HOME:-$HOME/.local/state}/opencode/service.json" "$XDG_RUNTIME_DIR/opencode/service.json" "$HOME/.config/opencode/service.json" "$HOME/.opencode/service.json" /root/.local/state/opencode/service.json /root/.config/opencode/service.json; do
  if [ -f "$f" ]; then cat -- "$f"; exit 0; fi
done
for f in /home/*/.local/state/opencode/service.json /home/*/.config/opencode/service.json; do
  if [ -f "$f" ]; then cat -- "$f"; exit 0; fi
done
echo SERVICE_FILE_NOT_FOUND >&2
exit 2
'"#
                .to_string()
        }
    };
    let output = exec_capture(session, &command).await?;
    match output.exit_status {
        Some(0) => {}
        Some(code) => {
            if output.stderr.contains("SERVICE_FILE_NOT_FOUND") {
                bail!(crate::tr!(
                    "service.json distant introuvable. Démarre `opencode` sur le distant ou renseigne le chemin du fichier."
                ));
            }
            bail!(crate::tr!(
                "commande distante échouée (code {}) : {}",
                code,
                output.stderr.trim()
            ));
        }
        None => {
            bail!(crate::tr!(
                "statut de la commande distante inconnu : {}",
                output.stderr.trim()
            ));
        }
    }
    if output.stdout.trim().is_empty() {
        bail!(crate::tr!(
            "service.json distant vide. Vérifie que le service OpenCode distant est lancé."
        ));
    }
    parse_service_json(&output.stdout)
}

fn parse_service_json(raw: &str) -> Result<(String, String)> {
    let raw = raw.trim_start_matches('\u{feff}').trim();
    if raw.is_empty() {
        bail!(crate::tr!("service.json distant vide"));
    }
    // Tolère un éventuel banner/MOTD autour de l'objet JSON.
    let json = match (raw.find('{'), raw.rfind('}')) {
        (Some(start), Some(end)) if start < end => &raw[start..=end],
        _ => raw,
    };
    let value: Value = serde_json::from_str(json)
        .context(crate::tr!("service.json distant illisible ou invalide"))?;
    let url = value["url"]
        .as_str()
        .context(crate::tr!("champ `url` absent du service distant"))?
        .trim_end_matches('/')
        .to_string();
    let password = value["password"]
        .as_str()
        .context(crate::tr!("champ `password` absent du service distant"))?
        .to_string();
    Ok((url, password))
}

struct ExecOutput {
    stdout: String,
    stderr: String,
    exit_status: Option<u32>,
}

async fn exec_capture(session: &Handle<ClientHandler>, command: &str) -> Result<ExecOutput> {
    let mut channel = session
        .channel_open_session()
        .await
        .context(crate::tr!("ouverture du canal SSH impossible"))?;
    channel
        .exec(true, command)
        .await
        .context(crate::tr!("exécution de la commande distante impossible"))?;

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut exit_status = None;
    let mut exec_accepted = None;
    while let Some(msg) = channel.wait().await {
        match msg {
            ChannelMsg::Data { data } => stdout.extend_from_slice(&data),
            ChannelMsg::ExtendedData { data, .. } => stderr.extend_from_slice(&data),
            ChannelMsg::ExitStatus { exit_status: code } => exit_status = Some(code),
            ChannelMsg::Success => exec_accepted = Some(true),
            ChannelMsg::Failure => exec_accepted = Some(false),
            ChannelMsg::Eof | ChannelMsg::Close => break,
            _ => {}
        }
    }
    let stdout = String::from_utf8_lossy(&stdout).to_string();
    let stderr = String::from_utf8_lossy(&stderr).to_string();
    if exit_status.is_none() {
        bail!(crate::tr!(
            "canal SSH fermé sans statut de sortie (exec accepté : {}, {} octet(s) de sortie, erreur : {})",
            format!("{exec_accepted:?}"),
            stdout.len(),
            stderr.trim()
        ));
    }
    Ok(ExecOutput {
        stdout,
        stderr,
        exit_status,
    })
}

async fn tunnel_loop(
    listener: TcpListener,
    session: Arc<Handle<ClientHandler>>,
    target_host: String,
    target_port: u16,
    label: String,
) {
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let session = Arc::clone(&session);
                let host = target_host.clone();
                let label = label.clone();
                tokio::spawn(async move {
                    if let Err(err) = forward(session, stream, peer, host, target_port).await {
                        eprintln!("[ssh {label}] tunnel interrompu : {err:#}");
                    }
                });
            }
            Err(err) => {
                eprintln!("[ssh {label}] accept impossible : {err}");
                break;
            }
        }
    }
}

async fn forward(
    session: Arc<Handle<ClientHandler>>,
    mut stream: TcpStream,
    peer: std::net::SocketAddr,
    target_host: String,
    target_port: u16,
) -> Result<()> {
    let mut channel = session
        .channel_open_direct_tcpip(
            target_host,
            target_port.into(),
            peer.ip().to_string(),
            peer.port().into(),
        )
        .await?;
    let mut buffer = vec![0u8; 32 * 1024];
    let mut stream_closed = false;
    loop {
        tokio::select! {
            read = stream.read(&mut buffer), if !stream_closed => {
                match read {
                    Ok(0) => {
                        stream_closed = true;
                        channel.eof().await?;
                    }
                    Ok(n) => channel.data(&buffer[..n]).await?,
                    Err(err) => return Err(err.into()),
                }
            }
            message = channel.wait() => {
                match message {
                    Some(ChannelMsg::Data { data }) => stream.write_all(&data).await?,
                    Some(ChannelMsg::ExtendedData { data, .. }) => stream.write_all(&data).await?,
                    Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

fn expand_path(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest);
    }
    PathBuf::from(path)
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[allow(dead_code)]
async fn disconnect(session: &mut Handle<ClientHandler>) {
    let _ = session
        .disconnect(Disconnect::ByApplication, "", "English")
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quoting_handles_quotes() {
        assert_eq!(shell_quote("/tmp/a b"), "'/tmp/a b'");
        assert_eq!(shell_quote("/tmp/a'b"), "'/tmp/a'\\''b'");
    }

    #[test]
    fn expands_home() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(
            expand_path("~/.ssh/id_ed25519"),
            Path::new(&home).join(".ssh/id_ed25519")
        );
        assert_eq!(expand_path("/tmp/key"), PathBuf::from("/tmp/key"));
    }

    #[test]
    fn parses_remote_service() {
        let (url, password) =
            parse_service_json(r#"{"url":"http://127.0.0.1:49374","password":"secret"}"#).unwrap();
        assert_eq!(url, "http://127.0.0.1:49374");
        assert_eq!(password, "secret");
    }

    #[test]
    fn parses_remote_service_with_surrounding_output() {
        let (url, password) = parse_service_json(
            "Welcome to the server\n{\"url\":\"http://127.0.0.1:49374\",\"password\":\"secret\"}\n",
        )
        .unwrap();
        assert_eq!(url, "http://127.0.0.1:49374");
        assert_eq!(password, "secret");
    }

    #[test]
    fn environment_ids_are_stable() {
        let local = EnvironmentConfig::local();
        assert_eq!(local.id, "local");
        let remote = EnvironmentConfig::from_remote(
            RemoteConfig {
                host: "Example.ORG".into(),
                port: 2222,
                user: "alice".into(),
                auth: RemoteAuth::default(),
                service_file: None,
            },
            Some("Build server".into()),
        );
        assert_eq!(remote.id, "ssh://alice@example.org");
        assert_eq!(remote.label(), "Build server");
        assert!(remote.remote.is_some());
    }

    #[test]
    fn host_keys_are_stable_and_distinct() {
        let local = ConnectionConfig::Local;
        assert_eq!(local.host_key(), "local");
        let remote = ConnectionConfig::Remote(RemoteConfig {
            host: "Example.ORG".into(),
            port: 2222,
            user: "alice".into(),
            auth: RemoteAuth::default(),
            service_file: None,
        });
        assert_eq!(remote.host_key(), "ssh://alice@example.org");
        assert!(remote.is_remote());
    }

    #[test]
    fn connection_config_roundtrip() {
        let connection = ConnectionConfig::Remote(RemoteConfig {
            host: "example.org".into(),
            port: 22,
            user: "alice".into(),
            auth: RemoteAuth::Key {
                path: "~/.ssh/id_ed25519".into(),
                passphrase: None,
            },
            service_file: None,
        });
        let json = serde_json::to_string(&connection).unwrap();
        let back: ConnectionConfig = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, ConnectionConfig::Remote(config) if config.host == "example.org"));

        let local = ConnectionConfig::Local;
        let json = serde_json::to_string(&local).unwrap();
        let back: ConnectionConfig = serde_json::from_str(&json).unwrap();
        assert!(!back.is_remote());
    }

    #[tokio::test]
    #[ignore = "requires a real remote OpenCode host"]
    async fn live_remote_rename() {
        let cfg = crate::config::load();
        let env = cfg
            .normalized_environments()
            .into_iter()
            .find(|env| env.remote.is_some())
            .expect("remote environment");
        let id = cfg
            .tracked_hosts
            .iter()
            .find(|(_, host)| *host == &env.id)
            .map(|(id, _)| id.clone())
            .expect("tracked remote session");
        let conn = connect(env.remote.as_ref().expect("remote config"))
            .await
            .expect("remote connection");
        let before = conn
            .api
            .get_session(&id)
            .await
            .expect("get session")
            .expect("session");
        let title = format!("{} — rename test", before.title);
        crate::engine::rename_session_resilient(
            &conn.api,
            Some(conn.shell.clone()),
            &env.id,
            &id,
            &title,
        )
        .await
        .expect("remote rename");
        let after = conn
            .api
            .get_session(&id)
            .await
            .expect("get renamed session")
            .expect("renamed session");
        assert_eq!(after.title, title);
        crate::engine::rename_session_resilient(
            &conn.api,
            Some(conn.shell.clone()),
            &env.id,
            &id,
            &before.title,
        )
        .await
        .expect("revert remote rename");
        println!("remote rename OK: {id}");
    }

    #[test]
    fn remote_config_roundtrip() {
        let config = RemoteConfig {
            host: "example.org".into(),
            port: 2222,
            user: "alice".into(),
            auth: RemoteAuth::Password {
                password: "p@ss".into(),
            },
            service_file: None,
        };
        let json = serde_json::to_string(&config).unwrap();
        let back: RemoteConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.host, "example.org");
        assert_eq!(back.port, 2222);
        assert!(matches!(back.auth, RemoteAuth::Password { .. }));
    }
}
