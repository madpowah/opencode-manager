//! Notifications de bureau, envoyées hors du thread d'interface pour ne
//! jamais bloquer le rendu si le démon de notifications est lent ou absent.

use std::sync::mpsc::{self, Sender};
use std::thread;

pub struct Notifier {
    tx: Sender<Notice>,
}

pub struct Notice {
    pub summary: String,
    pub body: String,
}

impl Notifier {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<Notice>();
        let _ = thread::Builder::new()
            .name("opencode-notify".into())
            .spawn(move || {
                let mut failures = 0u32;
                for notice in rx {
                    match notify_rust::Notification::new()
                        .appname("OpenCode Manager")
                        .summary(&notice.summary)
                        .body(&notice.body)
                        .timeout(notify_rust::Timeout::Milliseconds(8000))
                        .show()
                    {
                        Ok(_) => failures = 0,
                        Err(err) => {
                            // Sur WSL ou sans démon, l'échec est normal : on
                            // évite de polluer les logs à chaque notification.
                            failures += 1;
                            if failures <= 3 {
                                eprintln!("[notify] notification impossible: {err}");
                            }
                        }
                    }
                }
            });
        Self { tx }
    }

    pub fn send(&self, summary: impl Into<String>, body: impl Into<String>) {
        let _ = self.tx.send(Notice {
            summary: summary.into(),
            body: body.into(),
        });
    }
}
