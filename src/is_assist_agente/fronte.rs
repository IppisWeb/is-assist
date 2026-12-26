//! IS Assist per Claude: i due modi di parlare con l'agente.
//! - MCP su stdio (righe JSON-RPC), per Claude Code;
//! - HTTP su 127.0.0.1 con un segreto locale, per prove a mano.

use super::{Agente, Risposta};
use crate::is_assist_stop;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    time::Duration,
};

fn avvia_guardia(a: &Arc<Agente>) {
    if a.limiti.is_some() {
        let a = a.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            a.controlla_battito();
        });
    }
    let a = a.clone();
    // Lo stop locale: scorciatoia da tastiera oppure `is-assist-agente ferma`.
    let richieste = is_assist_stop::Richieste::da_ora(&super::cartella_dati());
    std::thread::spawn(move || {
        is_assist_stop::guardia(richieste, is_assist_stop::tasti_premuti, || true, || a.controlla_inattivita(), || a.ferma());
    });
}

fn schema(proprieta: Value, richiesti: &[&str]) -> Value {
    json!({ "type": "object", "properties": proprieta, "required": richiesti })
}

/// Gli strumenti che Claude Code vede (nomi italiani); il campo `comando` dell'agente e' il nome.
pub(crate) fn strumenti() -> Value {
    json!([
        { "name": "connetti", "description": "Si collega al computer di un cliente con il suo ID IS Assist. Il cliente vede la richiesta «Accetta»: senza il suo clic non si vede e non si tocca niente. Aspetta fino a 2 minuti.",
          "inputSchema": schema(json!({ "id": { "type": "string", "description": "L'ID del cliente (6-12 cifre)" } }), &["id"]) },
        { "name": "stato", "description": "Stato del collegamento e schermi disponibili.", "inputSchema": schema(json!({}), &[]) },
        { "name": "schermata", "description": "Immagine dello schermo del cliente (PNG ridotto). Le coordinate di clic e scorri sono quelle dell'ultima immagine ricevuta.",
          "inputSchema": schema(json!({ "schermo": { "type": "integer", "description": "Numero dello schermo (0 = principale)" }, "larghezza": { "type": "integer", "description": "Larghezza dell'immagine in pixel (200-3840, di serie 1280)" } }), &[]) },
        { "name": "clic", "description": "Clic del mouse nel punto (x, y) dell'ultima schermata.",
          "inputSchema": schema(json!({ "x": { "type": "number" }, "y": { "type": "number" }, "tipo": { "type": "string", "enum": ["sinistro", "destro", "doppio"] } }), &["x", "y"]) },
        { "name": "scorri", "description": "Gira la rotella del mouse (opzionalmente dopo aver spostato il puntatore in x, y).",
          "inputSchema": schema(json!({ "direzione": { "type": "string", "enum": ["su", "giu", "sinistra", "destra"] }, "quantita": { "type": "integer", "description": "Scatti (1-30, di serie 3)" }, "x": { "type": "number" }, "y": { "type": "number" } }), &["direzione"]) },
        { "name": "scrivi", "description": "Scrive un testo sul computer del cliente (nel campo che ha il cursore). Al massimo 2000 caratteri.",
          "inputSchema": schema(json!({ "testo": { "type": "string" } }), &["testo"]) },
        { "name": "tasti", "description": "Preme una combinazione di tasti, per esempio ctrl+v, win+r, alt+f4, invio, ctrl+shift+esc.",
          "inputSchema": schema(json!({ "combinazione": { "type": "string" } }), &["combinazione"]) },
        { "name": "elenca_file", "description": "Elenca una cartella del computer del cliente (sola lettura). Usa un secondo collegamento: il cliente deve premere «Accetta» anche per quello.",
          "inputSchema": schema(json!({ "cartella": { "type": "string" } }), &["cartella"]) },
        { "name": "scarica_file", "description": "Scarica UN file dal computer del cliente verso questo Mac (solo lettura verso il Mac: niente si carica sul cliente). Ritorna il percorso locale.",
          "inputSchema": schema(json!({ "percorso": { "type": "string" } }), &["percorso"]) },
        { "name": "termina", "description": "Chiude il collegamento. Da fare sempre a fine intervento.", "inputSchema": schema(json!({}), &[]) }
    ])
}

/// Con `IS_ASSIST_LIMITI=1` i comandi vogliono la chiave, e `schermata` non c'e': un'immagine
/// del cliente non va a un modello cloud. Senza immagine non ci sono nemmeno clic e scorri.
fn strumenti_nei_limiti() -> Value {
    let mut t = strumenti();
    if let Some(elenco) = t.as_array_mut() {
        elenco.retain(|x| !matches!(x["name"].as_str(), Some("schermata" | "clic" | "scorri")));
        for x in elenco.iter_mut().filter(|x| x["name"].as_str().map_or(false, super::limiti::serve_chiave)) {
            x["inputSchema"]["properties"]["chiave"] = json!({ "type": "string", "description": "Una chiave nuova per ogni comando (16-128 caratteri). Con la stessa chiave il comando non si ripete: se l'esito e' incerto non rifarlo." });
            if let Some(r) = x["inputSchema"]["required"].as_array_mut() {
                r.push(json!("chiave"));
            }
        }
    }
    t
}

fn contenuto(r: Result<Risposta, String>) -> Value {
    match r {
        Ok(r) => {
            let mut c = vec![json!({ "type": "text", "text": r.testo })];
            if let Some(png) = r.immagine {
                c.push(json!({ "type": "image", "data": crate::encode64(png), "mimeType": "image/png" }));
            }
            json!({ "content": c, "isError": false })
        }
        Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
    }
}

fn risposta_mcp(a: &Agente, richiesta: &Value) -> Option<Value> {
    let id = richiesta.get("id").cloned();
    let metodo = richiesta.get("method").and_then(|m| m.as_str()).unwrap_or_default();
    let esito: Result<Value, (i32, String)> = match metodo {
        "initialize" => Ok(json!({
            "protocolVersion": richiesta.pointer("/params/protocolVersion").and_then(|v| v.as_str()).unwrap_or("2024-11-05"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "is-assist", "version": "1.5.3-is.5" },
            "instructions": "Collegamento al computer di un cliente IppisWeb con IS Assist. Si parte da «connetti»; il cliente deve premere «Accetta». Fai «termina» a fine intervento."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": if a.limiti.is_some() { strumenti_nei_limiti() } else { strumenti() } })),
        "tools/call" => {
            let nome = richiesta.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or_default();
            let mut args = richiesta.pointer("/params/arguments").cloned().unwrap_or_else(|| json!({}));
            let noto = strumenti().as_array().map(|t| t.iter().any(|x| x["name"] == nome)).unwrap_or(false);
            if !noto {
                Err((-32602, format!("Strumento «{nome}» sconosciuto.")))
            } else {
                if let Some(o) = args.as_object_mut() {
                    o.insert("comando".to_owned(), json!(nome));
                    if a.limiti.is_some() && nome == "schermata" {
                        // Chi parla MCP e' un modello che qui non si riconosce: vale come cloud.
                        o.insert("fornitore".to_owned(), json!("mcp"));
                    }
                }
                Ok(contenuto(a.esegui(&args)))
            }
        }
        m if m.starts_with("notifications/") => return None,
        _ => Err((-32601, format!("Metodo «{metodo}» non supportato."))),
    };
    let id = id?;
    Some(match esito {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((codice, msg)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": codice, "message": msg } }),
    })
}

/// Server MCP su stdio: una riga JSON per messaggio.
pub(crate) fn mcp(a: Arc<Agente>) -> i32 {
    avvia_guardia(&a);
    let stdin = std::io::stdin();
    let mut fuori = std::io::stdout();
    for riga in stdin.lock().lines() {
        let Ok(riga) = riga else { break };
        if riga.trim().is_empty() {
            continue;
        }
        let Ok(richiesta) = serde_json::from_str::<Value>(&riga) else { continue };
        if let Some(r) = risposta_mcp(&a, &richiesta) {
            let _ = writeln!(fuori, "{r}");
            let _ = fuori.flush();
        }
    }
    a.termina();
    0
}

// ---- demone locale ----

fn uguali_a_tempo_costante(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn segreto_locale() -> std::io::Result<String> {
    let dir = super::cartella_dati();
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("segreto");
    if let Ok(s) = std::fs::read_to_string(&file) {
        if s.trim().len() >= 32 {
            return Ok(s.trim().to_owned());
        }
    }
    let s = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&file)?;
        f.write_all(s.as_bytes())?;
    }
    #[cfg(not(unix))]
    std::fs::write(&file, &s)?;
    Ok(s)
}

fn gestisci(a: &Agente, segreto: &str, mut flusso: TcpStream) {
    let _ = flusso.set_read_timeout(Some(Duration::from_secs(10)));
    let mut lettore = BufReader::new(flusso.try_clone().unwrap());
    let mut prima = String::new();
    if lettore.read_line(&mut prima).is_err() {
        return;
    }
    let mut lunghezza = 0usize;
    let mut chiave = String::new();
    loop {
        let mut h = String::new();
        if lettore.read_line(&mut h).is_err() || h.trim().is_empty() {
            break;
        }
        let basso = h.to_lowercase();
        if let Some(v) = basso.strip_prefix("content-length:") {
            lunghezza = v.trim().parse().unwrap_or(0);
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("x-segreto") {
                chiave = v.trim().to_owned();
            }
        }
    }
    let invia = |flusso: &mut TcpStream, codice: u16, corpo: Value| {
        let c = corpo.to_string();
        let _ = write!(flusso, "HTTP/1.1 {codice} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{c}", c.len());
    };
    if !uguali_a_tempo_costante(chiave.as_bytes(), segreto.as_bytes()) {
        return invia(&mut flusso, 401, json!({ "ok": false, "errore": "Non autorizzato." }));
    }
    if !prima.starts_with("POST /comando") || lunghezza == 0 || lunghezza > 100_000 {
        return invia(&mut flusso, 400, json!({ "ok": false, "errore": "POST /comando con un corpo JSON." }));
    }
    let _ = flusso.set_read_timeout(None);
    let mut corpo = vec![0u8; lunghezza];
    if lettore.read_exact(&mut corpo).is_err() {
        return;
    }
    let Ok(v) = serde_json::from_slice::<Value>(&corpo) else {
        return invia(&mut flusso, 400, json!({ "ok": false, "errore": "JSON non valido." }));
    };
    match a.esegui(&v) {
        Ok(r) => invia(&mut flusso, 200, json!({ "ok": true, "testo": r.testo, "png_base64": r.immagine.map(crate::encode64) })),
        Err(e) => invia(&mut flusso, 200, json!({ "ok": false, "errore": e })),
    }
}

/// Comandi su 127.0.0.1 (mai fuori dal Mac): `POST /comando` con l'intestazione `X-Segreto`.
pub(crate) fn demone(a: Arc<Agente>, porta: Option<u16>) -> i32 {
    let segreto = match segreto_locale() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Non riesco a preparare il segreto locale: {e}");
            return 1;
        }
    };
    let porta = porta.unwrap_or(47821);
    let ascolto = match TcpListener::bind(("127.0.0.1", porta)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Porta {porta} non disponibile: {e}");
            return 1;
        }
    };
    eprintln!("IS Assist per Claude: in ascolto su 127.0.0.1:{porta}. Segreto in {}", super::cartella_dati().join("segreto").display());
    avvia_guardia(&a);
    for flusso in ascolto.incoming().flatten() {
        let a = a.clone();
        let segreto = segreto.clone();
        std::thread::spawn(move || gestisci(&a, &segreto, flusso));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strumenti_con_nomi_italiani_e_schema() {
        let t = strumenti();
        let nomi: Vec<&str> = t.as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
        for n in ["connetti", "schermata", "clic", "scorri", "scrivi", "tasti", "elenca_file", "scarica_file", "termina"] {
            assert!(nomi.contains(&n), "{n}");
        }
        for x in t.as_array().unwrap() {
            assert_eq!(x["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn nei_limiti_mcp_vuole_la_chiave_e_non_da_schermate() {
        let t = strumenti_nei_limiti();
        let uno = |n: &str| t.as_array().unwrap().iter().find(|x| x["name"] == n).cloned();
        assert!(uno("schermata").is_none() && uno("clic").is_none() && uno("scorri").is_none());
        assert!(uno("scrivi").unwrap()["inputSchema"]["required"].as_array().unwrap().contains(&json!("chiave")));
        assert_eq!(uno("termina").unwrap()["inputSchema"]["required"], json!([]));
    }

    #[test]
    fn confronto_segreto() {
        assert!(uguali_a_tempo_costante(b"abc", b"abc"));
        assert!(!uguali_a_tempo_costante(b"abc", b"abd"));
        assert!(!uguali_a_tempo_costante(b"abc", b"abcd"));
    }

    #[test]
    fn mcp_risponde_a_initialize_e_list_senza_collegamento() {
        let a = Agente::nuovo();
        let r = risposta_mcp(&a, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } })).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        let l = risposta_mcp(&a, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        assert!(l["result"]["tools"].as_array().unwrap().len() >= 9);
        assert!(risposta_mcp(&a, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
        let c = risposta_mcp(&a, &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "schermata", "arguments": {} } })).unwrap();
        assert_eq!(c["result"]["isError"], true);
        let s = risposta_mcp(&a, &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "rm", "arguments": {} } })).unwrap();
        assert!(s["error"].is_object());
    }
}
