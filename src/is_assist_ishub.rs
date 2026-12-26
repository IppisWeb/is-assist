//! IS Assist dentro IS Hub (variabile `IS_ASSIST_IN_ISHUB=1`).
//!
//! Lanciato da IS Hub per computer, il motore non apre la finestra del connection manager
//! (la scelta «Accetta / Rifiuta» sta nella finestra di IS Hub) e non mostra l'icona nella
//! barra. Senza la variabile questo modulo non fa niente e il motore si comporta come prima.
//!
//! Contratto della chiamata (lato app: `desktop/ASSISTENZA.md` di IS Hub):
//! `POST $IS_ASSIST_ISHUB_URL` con `Authorization: Bearer $IS_ASSIST_ISHUB_TOKEN` e corpo
//! `{"tecnico": "...", "id": "..."}`; risposta `{"decisione": "accetta" | "rifiuta", ...}`.
//! Si collega solo con «accetta»: ogni altra cosa (errore, timeout, risposta strana, variabili
//! mancanti, indirizzo non locale) vale rifiuto.
//! Con «accetta» puo' arrivare `"radici": ["<cartella>", ...]`, le cartelle autorizzate per i file
//! di quel collegamento: contano solo con `IS_ASSIST_RADICI=1` (`is_assist_percorsi`).

use crate::ipc::Data;
use hbb_common::{
    log,
    tokio::{self, sync::mpsc},
    ResultType,
};
use std::time::Duration;

/// L'app aspetta la persona al massimo 30 s; il motore aspetta almeno 35 s.
const ATTESA: Duration = Duration::from_secs(40);
const MAX_TESTO: usize = 60;

/// Vero solo con `IS_ASSIST_IN_ISHUB=1`.
pub fn attivo() -> bool {
    std::env::var("IS_ASSIST_IN_ISHUB").map_or(false, |v| v == "1")
}

fn tronca(s: &str) -> String {
    s.chars().take(MAX_TESTO).collect()
}

/// Solo `http://127.0.0.1:<porta>/...`: il segreto non esce mai dal computer.
fn url_locale(url: &str) -> bool {
    url.strip_prefix("http://127.0.0.1:")
        .map_or(false, |r| r.chars().next().map_or(false, |c| c.is_ascii_digit()))
}

fn accetta(corpo: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(corpo)
        .ok()
        .and_then(|v| v.get("decisione").and_then(|d| d.as_str()).map(|d| d == "accetta"))
        .unwrap_or(false)
}

/// `Some(radici)` = accettato, con le cartelle autorizzate; `None` = rifiutato.
async fn chiedi(tecnico: String, id: String) -> Option<Vec<String>> {
    let (Ok(url), Ok(token)) = (
        std::env::var("IS_ASSIST_ISHUB_URL"),
        std::env::var("IS_ASSIST_ISHUB_TOKEN"),
    ) else {
        log::warn!("IS Hub: indirizzo o segreto mancanti, rifiuto");
        return None;
    };
    if !url_locale(&url) || token.is_empty() {
        log::warn!("IS Hub: indirizzo non locale, rifiuto");
        return None;
    }
    let client = match reqwest::Client::builder()
        .no_proxy()
        .timeout(ATTESA)
        .build()
    {
        Ok(c) => c,
        Err(_) => return None,
    };
    let corpo = serde_json::json!({ "tecnico": tronca(&tecnico), "id": tronca(&id) });
    let risposta = client
        .post(&url)
        .bearer_auth(token)
        .json(&corpo)
        .send()
        .await;
    match risposta {
        Ok(r) if r.status().is_success() => r
            .text()
            .await
            .ok()
            .filter(|t| accetta(t))
            .map(|t| crate::is_assist_percorsi::dal_consenso(&t)),
        _ => None,
    }
}

/// Al posto di `start_ipc`: risponde alla richiesta di collegamento al posto del connection
/// manager, chiedendo l'ok a IS Hub. Una sola richiesta per collegamento.
pub async fn ponte(
    mut rx_to_cm: mpsc::UnboundedReceiver<Data>,
    tx_from_cm: mpsc::UnboundedSender<Data>,
) -> ResultType<()> {
    let mut richiesta: Option<tokio::task::JoinHandle<()>> = None;
    let mut collegamento: Option<i32> = None;
    while let Some(data) = rx_to_cm.recv().await {
        if let Data::Login {
            id,
            authorized: false,
            name,
            peer_id,
            ..
        } = data
        {
            if richiesta.is_some() {
                continue;
            }
            collegamento = Some(id);
            let tx = tx_from_cm.clone();
            richiesta = Some(tokio::spawn(async move {
                let risposta = if let Some(radici) = chiedi(name, peer_id).await {
                    // Prima le radici, poi l'ok: il primo comando le trova gia'.
                    crate::is_assist_percorsi::consenti(id, radici);
                    Data::Authorize
                } else {
                    Data::Close
                };
                tx.send(risposta).ok();
            }));
        }
    }
    // Il collegamento è finito: la richiesta ancora aperta non serve più.
    if let Some(r) = richiesta {
        r.abort();
        // Se stava rispondendo proprio adesso, prima finisce lei.
        r.await.ok();
    }
    if let Some(id) = collegamento {
        crate::is_assist_percorsi::dimentica(id);
    }
    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn solo_accetta_collega() {
        assert!(accetta(r#"{"decisione":"accetta","motivo":"persona"}"#));
        assert!(!accetta(r#"{"decisione":"rifiuta","motivo":"timeout"}"#));
        assert!(!accetta(r#"{"decisione":"Accetta"}"#));
        assert!(!accetta(r#"{"accetta":true}"#));
        assert!(!accetta("accetta"));
        assert!(!accetta(""));
    }

    #[test]
    fn solo_indirizzi_locali() {
        assert!(url_locale("http://127.0.0.1:5000/richiesta"));
        assert!(!url_locale("http://127.0.0.1.evil.com/richiesta"));
        assert!(!url_locale("http://127.0.0.1:/x"));
        assert!(!url_locale("https://127.0.0.1:5000/x"));
        assert!(!url_locale("http://localhost:5000/x"));
        assert!(!url_locale("http://evil.com/http://127.0.0.1:5/"));
    }

    #[test]
    fn testo_tagliato() {
        assert_eq!(tronca(&"è".repeat(100)).chars().count(), MAX_TESTO);
    }
}
