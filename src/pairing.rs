//! Lancement de `opencode pair --remote` et récupération du lien à afficher
//! sous forme de QR code.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Les liens d'appairage OpenCode sont valables cinq minutes.
pub const PAIR_TTL: Duration = Duration::from_secs(5 * 60);

pub struct PairInfo {
    /// Lien préféré (HTTPS distant si disponible, sinon le lien local).
    pub url: String,
    /// Tous les liens imprimés par OpenCode.
    pub urls: Vec<String>,
    pub created: Instant,
}

impl PairInfo {
    pub fn remaining(&self) -> Duration {
        PAIR_TTL.saturating_sub(self.created.elapsed())
    }
}

pub fn run(remote: bool) -> Result<PairInfo, String> {
    let binary = std::env::var("OPENCODE_BIN").unwrap_or_else(|_| "opencode".to_string());
    let mut command = Command::new(&binary);
    command.arg("pair");
    if remote {
        command.args(["--remote", "--yes"]);
    }
    let output = command
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0")
        .env("CLICOLOR_FORCE", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|err| {
            crate::tr!("Impossible de lancer `{} pair` : {}", binary, err).to_string()
        })?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        let detail = if stderr.trim().is_empty() {
            tail(&stdout)
        } else {
            tail(&stderr)
        };
        return Err(crate::tr!(
            "`{} pair` a échoué ({}) :\n{}",
            binary,
            output.status,
            detail
        )
        .to_string());
    }

    let urls = parse_urls(&stdout);
    let url = urls
        .iter()
        .find(|url| url.starts_with("https://"))
        .cloned()
        .or_else(|| urls.first().cloned())
        .ok_or_else(|| {
            crate::tr!(
                "Aucun lien de connexion trouvé dans la sortie de `{} pair` :\n{}",
                binary,
                tail(&stdout)
            )
            .to_string()
        })?;

    Ok(PairInfo {
        url,
        urls,
        created: Instant::now(),
    })
}

pub fn parse_urls(text: &str) -> Vec<String> {
    let text = strip_ansi(text);
    let mut urls: Vec<String> = Vec::new();
    for token in text.split_whitespace() {
        let token = token.trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '.'
            )
        });
        if (token.starts_with("http://") || token.starts_with("https://"))
            && token.contains("/auth/connect/")
            && !urls.iter().any(|url| url == token)
        {
            urls.push(token.to_string());
        }
    }
    urls
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

fn tail(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= 800 {
        return text.to_string();
    }
    let mut out: String = text.chars().rev().take(800).collect();
    out = out.chars().rev().collect();
    format!("…{out}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_pairing_urls_preferring_remote() {
        let output = r#"
  Open a link to connect. Links work once and expire in 5 minutes.

  http://127.0.0.1:49374/auth/connect/gOWEJcA9mbEBUIyvt5P1Lw
  https://abc.opentunnel.xyz/auth/connect/gOWEJcA9mbEBUIyvt5P1Lw

  █████████████████████████████████████████
"#;
        let urls = parse_urls(output);
        assert_eq!(urls.len(), 2);
        assert_eq!(
            urls[0],
            "http://127.0.0.1:49374/auth/connect/gOWEJcA9mbEBUIyvt5P1Lw"
        );
        assert!(urls[1].starts_with("https://abc.opentunnel.xyz/auth/connect/"));
    }

    #[test]
    #[ignore = "exposes the local server via OpenTunnel and creates a one-time link"]
    fn live_pairing_returns_a_remote_link() {
        let info = run(true).expect("pairing");
        assert!(info.url.starts_with("https://"), "{}", info.url);
        assert!(info.url.contains("/auth/connect/"), "{}", info.url);
    }

    #[test]
    fn strips_ansi_sequences() {
        let output = "\u{1b}[32mhttps://x.test/auth/connect/abc\u{1b}[0m";
        assert_eq!(parse_urls(output), vec!["https://x.test/auth/connect/abc"]);
    }
}
