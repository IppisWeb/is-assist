//! IS Assist (IppisWeb): "azioni del tecnico".
//!
//! Mentre il tecnico e' collegato e il cliente ha accettato, IS Hub puo' chiedere a
//! questo computer un controllo in SOLA LETTURA scelto da un elenco chiuso
//! (analisi del disco, ricerca di un file, inventario). Il battito
//! (`hbbs_http/sync.rs`) riceve `azione: {id, tipo, parametri}` e chiama
//! `avvia`. Nessun codice arriva dal server: gli script stanno dentro il
//! programma (`res/is-assist-azioni`), il server sceglie solo il tipo e le
//! parole, che qui si validano di nuovo. Il risultato (JSON, limitato) torna a
//! `<API>/api/azioni/risultato`.
//!
//! Il cliente lo vede: finche' il controllo gira, il file `is-assist-azione.json`
//! nella cartella temporanea dice cosa si sta facendo e la finestra di IS Assist
//! (`flutter/lib/desktop/pages/is_assist_home.dart`) mostra «Il tecnico sta
//! facendo: ...».

use crate::is_assist_stop::{self, AvvisoControllo, STOP};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[cfg(windows)]
const SCRIPT: &str = include_str!("../res/is-assist-azioni/azioni.ps1");
#[cfg(not(windows))]
const SCRIPT: &str = include_str!("../res/is-assist-azioni/azioni.sh");
/// La pulizia ha il suo script: l'unico che puo' cancellare, e solo dentro cartelle fisse.
#[cfg(windows)]
const SCRIPT_PULIZIA: &str = include_str!("../res/is-assist-azioni/pulizia.ps1");
#[cfg(not(windows))]
const SCRIPT_PULIZIA: &str = include_str!("../res/is-assist-azioni/pulizia.sh");

/// Le voci della pulizia (elenco CHIUSO, uguale a quello di IS Hub) e come le legge il cliente.
pub const VOCI_PULIZIA: [(&str, &str); 8] = [
    ("temp_utente", "file temporanei"),
    ("temp_sistema", "file temporanei di Windows"),
    ("aggiornamenti_scaricati", "aggiornamenti di Windows gia scaricati"),
    ("cache_browser", "cache dei browser"),
    ("miniature", "miniature delle immagini"),
    ("report_errori", "report degli errori"),
    ("cache_programmi", "cache dei programmi"),
    ("cestino", "Cestino"),
];

/// Il risultato piu' grande che si manda (IS Hub accetta 200 000).
const RISULTATO_MAX: usize = 190_000;
const MAX_PAROLE: usize = 10;
const PAROLA_MIN: usize = 2;
const PAROLA_MAX: usize = 60;

static IN_CORSO: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tipo {
    MappaDisco,
    CercaFile,
    Inventario,
    PuliziaAnteprima,
    Pulizia,
}

impl Tipo {
    fn da_nome(n: &str) -> Option<Tipo> {
        match n {
            "mappa_disco" => Some(Tipo::MappaDisco),
            "cerca_file" => Some(Tipo::CercaFile),
            "inventario" => Some(Tipo::Inventario),
            "pulizia_anteprima" => Some(Tipo::PuliziaAnteprima),
            "pulizia" => Some(Tipo::Pulizia),
            _ => None,
        }
    }
    fn nome(self) -> &'static str {
        match self {
            Tipo::MappaDisco => "mappa_disco",
            Tipo::CercaFile => "cerca_file",
            Tipo::Inventario => "inventario",
            Tipo::PuliziaAnteprima => "pulizia_anteprima",
            Tipo::Pulizia => "pulizia",
        }
    }
    /// Quello che legge il cliente.
    pub fn etichetta(self) -> &'static str {
        match self {
            Tipo::MappaDisco => "Analisi del disco",
            Tipo::CercaFile => "Ricerca di un file",
            Tipo::Inventario => "Inventario del computer",
            Tipo::PuliziaAnteprima => "Controllo di cosa si puo pulire",
            Tipo::Pulizia => "Pulizia del computer",
        }
    }
    fn timeout(self) -> Duration {
        match self {
            Tipo::Inventario => Duration::from_secs(5 * 60),
            _ => Duration::from_secs(22 * 60),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Azione {
    pub id: String,
    pub tipo: Tipo,
    pub parole: Vec<String>,
    /// Solo per `Pulizia`: le voci scelte (elenco chiuso).
    pub voci: Vec<String>,
}

/// Le voci come le vuole l'elenco chiuso: solo nomi noti, senza doppioni, nell'ordine dell'elenco.
pub fn pulisci_voci(grezze: &[String]) -> Vec<String> {
    VOCI_PULIZIA
        .iter()
        .filter(|(id, _)| grezze.iter().any(|g| g == id))
        .map(|(id, _)| (*id).to_owned())
        .collect()
}

/// Le parole come le vuole il server (2-60 caratteri, al massimo 10, senza
/// caratteri di controllo e senza doppioni): una seconda barriera.
pub fn pulisci_parole(grezze: &[String]) -> Vec<String> {
    let mut fuori: Vec<String> = Vec::new();
    for g in grezze {
        let p: String = g
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let p: String = p.chars().take(PAROLA_MAX).collect::<String>().trim().to_owned();
        if p.chars().count() < PAROLA_MIN {
            continue;
        }
        if fuori.iter().any(|x| x.to_lowercase() == p.to_lowercase()) {
            continue;
        }
        fuori.push(p);
        if fuori.len() >= MAX_PAROLE {
            break;
        }
    }
    fuori
}

/// L'azione dal battito: id da uuid (finisce in un nome di file), tipo dell'elenco, parole pulite.
pub fn leggi_azione(v: &Value) -> Result<Azione, String> {
    let id = v["id"].as_str().unwrap_or_default();
    if id.len() != 36 || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err("id non valido".to_owned());
    }
    let tipo = v["tipo"]
        .as_str()
        .and_then(Tipo::da_nome)
        .ok_or_else(|| "azione non prevista".to_owned())?;
    let mut parole = Vec::new();
    if tipo == Tipo::CercaFile {
        let grezze: Vec<String> = v["parametri"]["parole"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        parole = pulisci_parole(&grezze);
        if parole.is_empty() {
            return Err("nessuna parola da cercare".to_owned());
        }
    }
    let mut voci = Vec::new();
    if tipo == Tipo::Pulizia {
        // La pulizia parte solo con la conferma esplicita del tecnico, scritta dal server
        // (`conferma: true`) e solo per voci dell'elenco chiuso: una seconda barriera.
        if v["parametri"]["conferma"] != Value::Bool(true) {
            return Err("pulizia senza conferma".to_owned());
        }
        let grezze: Vec<String> = v["parametri"]["voci"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        voci = pulisci_voci(&grezze);
        if voci.is_empty() {
            return Err("nessuna voce da pulire".to_owned());
        }
    }
    Ok(Azione {
        id: id.to_owned(),
        tipo,
        parole,
        voci,
    })
}

/// Quello che legge il cliente mentre il controllo gira (per la pulizia anche le voci scelte).
fn avviso(a: &Azione) -> AvvisoControllo {
    let mut etichetta = a.tipo.etichetta().to_owned();
    if a.tipo == Tipo::Pulizia {
        let nomi: Vec<&str> = VOCI_PULIZIA.iter().filter(|(id, _)| a.voci.iter().any(|v| v == id)).map(|(_, n)| *n).collect();
        etichetta = format!("{}: {}", etichetta, nomi.join(", "));
    }
    AvvisoControllo::mostra(etichetta, a.tipo != Tipo::Pulizia)
}

/// Chiamata dal battito. Un solo controllo alla volta; il resto parte in un thread.
pub fn avvia(v: Value) {
    let azione = match leggi_azione(&v) {
        Ok(a) => a,
        Err(e) => {
            hbb_common::log::warn!("IS Assist azione scartata: {e}");
            return;
        }
    };
    // Il segno si prende prima di guardare se si puo' partire: uno stop in mezzo ferma lo stesso.
    let segno = STOP.segno();
    if !is_assist_stop::controlli_ammessi() {
        hbb_common::log::warn!("IS Assist azione scartata: nessun collegamento aperto");
        return;
    }
    if IN_CORSO.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let esito = esegui(&azione, segno);
        invia_risultato(&azione, esito);
        IN_CORSO.store(false, Ordering::SeqCst);
    });
}

#[cfg(windows)]
fn servizio_di_sistema() -> bool {
    // Come servizio il programma gira come SYSTEM (nome utente «COMPUTER$»): vedrebbe un altro profilo e il cliente non vedrebbe l'avviso.
    std::env::var("USERNAME").map(|u| u.ends_with('$')).unwrap_or(false)
}

fn esegui(a: &Azione, segno: u64) -> Result<Value, String> {
    #[cfg(windows)]
    if servizio_di_sistema() {
        return Err("IS Assist e' avviato come servizio: il controllo si fa solo dal programma aperto dall'utente.".to_owned());
    }
    #[cfg(target_os = "linux")]
    {
        let _ = (a, segno, avviso, esegui_script);
        return Err("Controllo non disponibile su questo sistema.".to_owned());
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _avviso = avviso(a);
        esegui_script(a, segno)
    }
}

/// Aspetta la fine del controllo; allo scadere del tempo o allo stop lo interrompe.
fn aspetta(figlio: &mut Child, timeout: Duration, fermato: impl Fn() -> bool) -> Result<ExitStatus, String> {
    let inizio = Instant::now();
    loop {
        match figlio.try_wait() {
            Ok(Some(stato)) => return Ok(stato),
            Ok(None) => {
                let motivo = if fermato() {
                    "controllo fermato da chi sta al computer"
                } else if inizio.elapsed() > timeout {
                    "il controllo ha impiegato troppo ed e' stato fermato"
                } else {
                    std::thread::sleep(is_assist_stop::PASSO);
                    continue;
                };
                #[cfg(unix)]
                {
                    let _ = Command::new("pkill").args(["-P", &figlio.id().to_string()]).status();
                }
                let _ = figlio.kill();
                let _ = figlio.wait();
                return Err(motivo.to_owned());
            }
            Err(e) => return Err(format!("controllo interrotto: {e}")),
        }
    }
}

fn esegui_script(a: &Azione, segno: u64) -> Result<Value, String> {
    let dir = std::env::temp_dir();
    let estensione = if cfg!(windows) { "ps1" } else { "sh" };
    let script = dir.join(format!("is-assist-{}.{estensione}", a.id));
    let uscita = dir.join(format!("is-assist-{}.json", a.id));
    let pulizia = |s: &PathBuf, u: &PathBuf| {
        let _ = std::fs::remove_file(s);
        let _ = std::fs::remove_file(u);
    };
    // Con il segno dell'ordine dei byte: PowerShell 5 legge cosi' le lettere accentate.
    let mut testo = String::from('\u{feff}');
    testo.push_str(if matches!(a.tipo, Tipo::Pulizia | Tipo::PuliziaAnteprima) { SCRIPT_PULIZIA } else { SCRIPT });
    if let Err(e) = std::fs::write(&script, testo) {
        return Err(format!("non riesco a preparare il controllo: {e}"));
    }
    let _ = std::fs::remove_file(&uscita);

    let mut cmd;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let radice = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_owned());
        let exe = format!("{radice}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
        cmd = Command::new(if std::path::Path::new(&exe).exists() { exe } else { "powershell.exe".to_owned() });
        cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .env("IS_ASSIST_PARAMS", json!({ "tipo": a.tipo.nome(), "parole": a.parole, "voci": a.voci, "conferma": a.tipo == Tipo::Pulizia }).to_string())
            .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    {
        cmd = Command::new("/bin/sh");
        cmd.arg(&script)
            .env("IS_ASSIST_TIPO", a.tipo.nome())
            .env("IS_ASSIST_PAROLE", a.parole.join("\n"))
            .env("IS_ASSIST_VOCI", a.voci.join("\n"))
            .env("IS_ASSIST_CONFERMA", if a.tipo == Tipo::Pulizia { "si" } else { "no" });
    }
    cmd.env("IS_ASSIST_OUT", &uscita)
        .env("IS_ASSIST_MINUTI", "18")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let mut figlio = match cmd.spawn() {
        Ok(f) => f,
        Err(e) => {
            pulizia(&script, &uscita);
            return Err(format!("non riesco ad avviare il controllo: {e}"));
        }
    };
    let finito = aspetta(&mut figlio, a.tipo.timeout(), || STOP.fermato_da(segno));
    let letto = std::fs::read(&uscita);
    pulizia(&script, &uscita);
    let stato = finito?;
    let byte = letto.map_err(|_| format!("il controllo non ha prodotto un risultato (codice {})", stato.code().unwrap_or(-1)))?;
    risultato_da_byte(&byte)
}

/// Il file del risultato: UTF-8 (anche col segno dell'ordine dei byte), JSON, di dimensione limitata.
pub fn risultato_da_byte(byte: &[u8]) -> Result<Value, String> {
    let senza_bom = byte.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(byte);
    if senza_bom.len() > RISULTATO_MAX {
        return Err("risultato troppo grande".to_owned());
    }
    let v: Value = serde_json::from_slice(senza_bom).map_err(|_| "risultato non leggibile".to_owned())?;
    if !v.is_object() {
        return Err("risultato non leggibile".to_owned());
    }
    if let Some(e) = v["errore"].as_str() {
        return Err(e.to_owned());
    }
    Ok(v)
}

fn invia_risultato(a: &Azione, esito: Result<Value, String>) {
    let mut corpo = json!({
        "id": hbb_common::config::Config::get_id(),
        "uuid": crate::encode64(hbb_common::get_uuid()),
        "azione": a.id,
    });
    match esito {
        Ok(v) => {
            corpo["ok"] = json!(true);
            corpo["risultato"] = v;
        }
        Err(e) => {
            hbb_common::log::warn!("IS Assist azione {} non riuscita: {e}", a.tipo.nome());
            corpo["ok"] = json!(false);
            corpo["errore"] = json!(e.chars().take(300).collect::<String>());
        }
    }
    let corpo = corpo.to_string();
    for _ in 0..4 {
        match crate::post_request_sync(format!("{}/api/azioni/risultato", crate::is_assist::API), corpo.clone(), "") {
            Ok(r) => {
                let ok = serde_json::from_str::<Value>(&r).map(|v| v["ok"] == Value::Bool(true)).unwrap_or(false);
                if ok {
                    return;
                }
                hbb_common::log::warn!("IS Assist azione: il risultato non e' stato accettato");
                return;
            }
            Err(e) => {
                hbb_common::log::warn!("IS Assist azione: invio fallito: {e}");
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0b6e2c1a-93f4-4d6e-8c2a-5b1f6a7d9e10";

    #[test]
    fn solo_azioni_dell_elenco() {
        assert_eq!(leggi_azione(&json!({"id": ID, "tipo": "mappa_disco"})).unwrap().tipo, Tipo::MappaDisco);
        assert_eq!(leggi_azione(&json!({"id": ID, "tipo": "inventario"})).unwrap().tipo, Tipo::Inventario);
        assert!(leggi_azione(&json!({"id": ID, "tipo": "cancella_tutto"})).is_err());
        assert!(leggi_azione(&json!({"id": ID, "tipo": "powershell", "parametri": {"comando": "dir"}})).is_err());
        assert!(leggi_azione(&json!({"tipo": "mappa_disco"})).is_err());
    }

    #[test]
    fn id_non_finisce_in_un_percorso() {
        assert!(leggi_azione(&json!({"id": "..\\..\\evil", "tipo": "mappa_disco"})).is_err());
        assert!(leggi_azione(&json!({"id": "0b6e2c1a-93f4-4d6e-8c2a-5b1f6a7d9e1/", "tipo": "mappa_disco"})).is_err());
    }

    #[test]
    fn parole_pulite_e_limitate() {
        let a = leggi_azione(&json!({"id": ID, "tipo": "cerca_file", "parametri": {"parole": ["  tagliafuoco ", "TAGLIAFUOCO", "a", "254.789", "san\u{0}\ngiovanni"]}})).unwrap();
        assert_eq!(a.parole, vec!["tagliafuoco", "254.789", "san giovanni"]);
        let molte: Vec<String> = (0..30).map(|i| format!("parola{i}")).collect();
        assert_eq!(pulisci_parole(&molte).len(), MAX_PAROLE);
        assert!(leggi_azione(&json!({"id": ID, "tipo": "cerca_file", "parametri": {"parole": []}})).is_err());
        let lunga = "x".repeat(200);
        assert_eq!(pulisci_parole(&[lunga])[0].chars().count(), PAROLA_MAX);
    }

    #[cfg(unix)]
    #[test]
    fn lo_stop_interrompe_il_controllo_in_corso() {
        let stop = is_assist_stop::Interruttore::nuovo();
        let segno = stop.segno();
        let mut figlio = Command::new("/bin/sh").args(["-c", "sleep 30; true"]).spawn().unwrap();
        let inizio = Instant::now();
        let esito = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                stop.ferma();
            });
            aspetta(&mut figlio, Duration::from_secs(20), || stop.fermato_da(segno))
        });
        assert_eq!(esito.unwrap_err(), "controllo fermato da chi sta al computer");
        assert!(inizio.elapsed() < Duration::from_secs(5));
        // Il processo non c'e' piu'.
        assert!(figlio.try_wait().unwrap().is_some());
    }

    #[test]
    fn risultato_limitato_e_json() {
        assert!(risultato_da_byte(b"{\"tipo\":\"mappa_disco\"}").is_ok());
        assert!(risultato_da_byte(b"\xef\xbb\xbf{\"tipo\":\"mappa_disco\"}").is_ok());
        assert!(risultato_da_byte(b"non json").is_err());
        assert!(risultato_da_byte(b"[1,2]").is_err());
        assert_eq!(risultato_da_byte(b"{\"errore\":\"Nessuna parola valida.\"}").unwrap_err(), "Nessuna parola valida.");
        let grande = format!("{{\"x\":\"{}\"}}", "a".repeat(RISULTATO_MAX));
        assert!(risultato_da_byte(grande.as_bytes()).is_err());
    }

    #[test]
    fn gli_script_sono_dentro_e_in_sola_lettura() {
        // Gli script incorporati non cancellano, non spostano, non scrivono altrove.
        let s = SCRIPT.to_lowercase();
        for vietato in ["remove-item", "move-item", "set-content", "out-file", "rm -rf", "invoke-expression", "iex ", "invoke-webrequest", "start-process"] {
            assert!(!s.contains(vietato), "lo script contiene {vietato}");
        }
    }

    #[test]
    fn pulizia_solo_con_conferma_e_voci_dell_elenco() {
        let base = |conferma: Value, voci: Value| json!({"id": ID, "tipo": "pulizia", "parametri": {"conferma": conferma, "voci": voci}});
        assert!(leggi_azione(&base(json!(false), json!(["temp_utente"]))).is_err());
        assert!(leggi_azione(&base(json!("true"), json!(["temp_utente"]))).is_err());
        assert!(leggi_azione(&json!({"id": ID, "tipo": "pulizia", "parametri": {"voci": ["temp_utente"]}})).is_err());
        assert!(leggi_azione(&base(json!(true), json!([]))).is_err());
        assert!(leggi_azione(&base(json!(true), json!(["C:\\Users", "..", "tutto"]))).is_err());
        let a = leggi_azione(&base(json!(true), json!(["cestino", "temp_utente", "temp_utente", "C:\\x"]))).unwrap();
        assert_eq!(a.tipo, Tipo::Pulizia);
        assert_eq!(a.voci, vec!["temp_utente", "cestino"]);
    }

    #[test]
    fn anteprima_non_ha_parametri_e_non_pulisce() {
        let a = leggi_azione(&json!({"id": ID, "tipo": "pulizia_anteprima", "parametri": {"voci": ["cestino"], "conferma": true}})).unwrap();
        assert_eq!(a.tipo, Tipo::PuliziaAnteprima);
        assert!(a.voci.is_empty());
    }

    #[test]
    fn le_voci_sono_quelle_di_is_hub() {
        let ids: Vec<&str> = VOCI_PULIZIA.iter().map(|(i, _)| *i).collect();
        assert_eq!(ids, vec!["temp_utente", "temp_sistema", "aggiornamenti_scaricati", "cache_browser", "miniature", "report_errori", "cache_programmi", "cestino"]);
    }

    #[test]
    fn gli_script_di_pulizia_non_toccano_i_file_dell_utente() {
        for (nome, s) in [("pulizia.sh", include_str!("../res/is-assist-azioni/pulizia.sh")), ("pulizia.ps1", include_str!("../res/is-assist-azioni/pulizia.ps1"))] {
            let s = s.to_lowercase();
            for vietato in ["documents", "desktop", "onedrive", "\\downloads", "/downloads", "rm -rf", "rm -r", "remove-item", "invoke-expression", "iex ", "invoke-webrequest", "start-process", "curl ", "sudo", "chmod", "format-volume"] {
                assert!(!s.contains(vietato), "{nome} contiene {vietato}");
            }
        }
        // E senza conferma non fanno niente.
        assert!(include_str!("../res/is-assist-azioni/pulizia.sh").contains("IS_ASSIST_CONFERMA\" = \"si"));
        assert!(include_str!("../res/is-assist-azioni/pulizia.ps1").contains("$p.conferma -ne $true"));
    }
}
