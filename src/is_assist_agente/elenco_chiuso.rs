//! IS Assist per Claude: la modalita' A ELENCO CHIUSO (P10-17), parte PURA.
//!
//! Lo stesso elenco di IS Hub (`src/lib/computer-use/allowlist.ts`, P10-05, versione 1):
//! 11 comandi, ognuno con i suoi campi e i suoi limiti. Un comando che non e' in elenco,
//! un campo in piu', una versione diversa e una radice non autorizzata si rifiutano,
//! chiunque li abbia ordinati (Claude, il demone locale o il server): il motore non si
//! fida della validazione dell'adapter e la rifa' qui. Non esiste un comando ne' un
//! campo per shell, script o comandi liberi (ADR P10 §3), e nessun campo del comando
//! («origine», «approvato», «forza»...) puo' saltare il controllo.
//!
//! In questa versione la modalita' e' solo A SECCO: legge lo schema e risponde cosa
//! farebbe, senza toccare collegamenti, schermo, mouse, tastiera o file. Si accende con
//! `IS_ASSIST_ELENCO_CHIUSO=1` (spenta di serie: senza la variabile il motore resta
//! com'era). Nessuna rete, nessuno schermo: si prova con `cargo test`.

use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use unicode_normalization::UnicodeNormalization;

/// La variabile che accende la modalita' (solo il valore `1`).
pub(crate) const VARIABILE: &str = "IS_ASSIST_ELENCO_CHIUSO";
/// La versione dello schema di IS Hub (`VERSIONE_ALLOWLIST`).
pub(crate) const VERSIONE_ELENCO: u64 = 1;
/// Come IS Hub (`TESTO_MAX`, `PERCORSO_MAX`), misurati in caratteri come zod e come `SCRIVI_MAX`.
pub(crate) const TESTO_MAX: usize = 2000;
pub(crate) const PERCORSO_MAX: usize = 1024;
pub(crate) const COORDINATA_MAX: i64 = 20_000;
/// `tasti`: solo tasti singoli innocui, nessuna combinazione (ADR P10 §3).
pub(crate) const TASTI_AMMESSI: [&str; 7] = ["invio", "tab", "esc", "su", "giu", "sinistra", "destra"];
/// Le azioni a elenco chiuso del tecnico (`TIPI_AZIONE` di IS Hub).
pub(crate) const TIPI_AZIONE: [&str; 5] = ["mappa_disco", "cerca_file", "inventario", "pulizia_anteprima", "pulizia"];
/// Le voci della pulizia (`VOCI_PULIZIA` di IS Hub, stesso ordine).
pub(crate) const VOCI_PULIZIA: [&str; 8] = [
    "temp_utente",
    "temp_sistema",
    "aggiornamenti_scaricati",
    "cache_browser",
    "miniature",
    "report_errori",
    "cache_programmi",
    "cestino",
];
const MAX_PAROLE: usize = 10;
const PAROLA_MIN: usize = 2;
const PAROLA_MAX: usize = 60;

/// Il livello del comando (ADR P10 §5): leggere lo stato e' L0, `termina` L1 (lo stop
/// deve essere sempre possibile), tutto il resto L3 (con approvazione).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Livello {
    L0,
    L1,
    L3,
}

impl Livello {
    pub fn nome(self) -> &'static str {
        match self {
            Livello::L0 => "L0",
            Livello::L1 => "L1",
            Livello::L3 => "L3",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Tipo {
    Intero(i64, i64),
    Uno(&'static [&'static str]),
    Id,
    Testo,
    Radice,
    Percorso,
    Parametri,
}

#[derive(Debug, Clone, Copy)]
struct Campo {
    nome: &'static str,
    tipo: Tipo,
    obbligatorio: bool,
    /// Il valore di serie, in JSON.
    predefinito: Option<&'static str>,
}

const fn obbl(nome: &'static str, tipo: Tipo) -> Campo {
    Campo { nome, tipo, obbligatorio: true, predefinito: None }
}
const fn fac(nome: &'static str, tipo: Tipo) -> Campo {
    Campo { nome, tipo, obbligatorio: false, predefinito: None }
}
const fn pred(nome: &'static str, tipo: Tipo, predefinito: &'static str) -> Campo {
    Campo { nome, tipo, obbligatorio: false, predefinito: Some(predefinito) }
}

const COORD: Tipo = Tipo::Intero(0, COORDINATA_MAX);
const DIREZIONI: &[&str] = &["su", "giu", "sinistra", "destra"];

struct Comando {
    nome: &'static str,
    livello: Livello,
    campi: &'static [Campo],
}

/// L'elenco chiuso. Ogni comando nuovo chiede prima una riga nell'ADR P10 §3 e in P10-05.
static ELENCO: [Comando; 11] = [
    Comando { nome: "connetti", livello: Livello::L3, campi: &[obbl("id", Tipo::Id)] },
    Comando { nome: "stato", livello: Livello::L0, campi: &[] },
    Comando {
        nome: "schermata",
        livello: Livello::L3,
        campi: &[fac("schermo", Tipo::Intero(0, 15)), fac("larghezza", Tipo::Intero(200, 3840))],
    },
    Comando {
        nome: "clic",
        livello: Livello::L3,
        campi: &[obbl("x", COORD), obbl("y", COORD), pred("tipo", Tipo::Uno(&["sinistro", "destro", "doppio"]), "\"sinistro\"")],
    },
    Comando {
        nome: "scorri",
        livello: Livello::L3,
        campi: &[obbl("direzione", Tipo::Uno(DIREZIONI)), pred("quantita", Tipo::Intero(1, 30), "3"), fac("x", COORD), fac("y", COORD)],
    },
    Comando { nome: "scrivi", livello: Livello::L3, campi: &[obbl("testo", Tipo::Testo)] },
    Comando { nome: "tasti", livello: Livello::L3, campi: &[obbl("combinazione", Tipo::Uno(&TASTI_AMMESSI))] },
    Comando { nome: "elenca_file", livello: Livello::L3, campi: &[obbl("radice", Tipo::Radice), obbl("cartella", Tipo::Percorso)] },
    Comando { nome: "scarica_file", livello: Livello::L3, campi: &[obbl("radice", Tipo::Radice), obbl("percorso", Tipo::Percorso)] },
    Comando { nome: "termina", livello: Livello::L1, campi: &[] },
    Comando {
        nome: "azione_tecnico",
        livello: Livello::L3,
        campi: &[obbl("tipo", Tipo::Uno(&TIPI_AZIONE)), pred("parametri", Tipo::Parametri, "{}")],
    },
];

/// I nomi dei comandi in elenco, nell'ordine di IS Hub.
#[cfg(test)]
pub(crate) fn nomi() -> Vec<&'static str> {
    ELENCO.iter().map(|c| c.nome).collect()
}

/// Un comando che ha passato l'elenco chiuso, con i valori di serie e i parametri puliti.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Validato {
    pub nome: &'static str,
    pub livello: Livello,
    pub comando: Value,
}

impl Validato {
    pub fn richiede_approvazione(&self) -> bool {
        self.livello == Livello::L3
    }
}

fn lunghezza(t: &str) -> usize {
    t.chars().count()
}

/// Un numero intero (anche scritto `3.0`, come in JavaScript); mai un testo.
fn intero(v: &Value) -> Option<i64> {
    let f = v.as_f64()?;
    (f.is_finite() && f.fract() == 0.0 && f.abs() <= 9.0e15).then_some(f as i64)
}

/// `testo` di `scrivi`: niente caratteri di controllo tranne tab e a capo.
fn controllo_vietato(c: char) -> bool {
    c <= '\u{8}' || ('\u{b}'..='\u{1f}').contains(&c) || c == '\u{7f}'
}

fn radice_valida(t: &str) -> bool {
    let b = t.as_bytes();
    !b.is_empty() && b.len() <= 64 && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// Come `relativoSicuro` di IS Hub: solo relativo alla radice, con «/», senza «..», senza
/// pezzi vuoti o che finiscono con punto o spazio (Windows li riscrive). Si controlla
/// anche la forma NFKC, che ferma i punti e le barre «a larghezza piena».
fn relativo_sicuro(p: &str) -> bool {
    let forma = |t: &str| {
        if t == "." {
            return true;
        }
        if t.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}' || c == '\\' || c == ':') || t.starts_with('/') || t.starts_with('~') {
            return false;
        }
        t.split('/').all(|pezzo| !pezzo.is_empty() && !pezzo.ends_with(|c| c == '.' || c == ' '))
    };
    forma(p) && forma(&p.nfkc().collect::<String>())
}

/// Le parole da cercare come le pulisce il motore (`is_assist_azioni::pulisci_parole`):
/// 2-60 caratteri, al massimo 10, senza caratteri di controllo e senza doppioni.
pub(crate) fn pulisci_parole(grezze: &[String]) -> Vec<String> {
    let mut fuori: Vec<String> = Vec::new();
    for g in grezze {
        let p: String = g.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        let p: String = p.chars().take(PAROLA_MAX).collect::<String>().trim().to_owned();
        if p.chars().count() < PAROLA_MIN || fuori.iter().any(|x| x.to_lowercase() == p.to_lowercase()) {
            continue;
        }
        fuori.push(p);
        if fuori.len() >= MAX_PAROLE {
            break;
        }
    }
    fuori
}

/// Un campo semplice: il valore pulito, o il motivo del rifiuto (senza ripetere il valore).
fn leggi_campo(tipo: Tipo, v: &Value) -> Result<Value, &'static str> {
    match tipo {
        Tipo::Intero(min, max) => match intero(v) {
            Some(n) if (min..=max).contains(&n) => Ok(json!(n)),
            Some(_) => Err("fuori misura"),
            None => Err("serve un numero intero"),
        },
        Tipo::Uno(scelte) => match v.as_str() {
            Some(t) if scelte.contains(&t) => Ok(json!(t)),
            _ => Err("valore non in elenco"),
        },
        Tipo::Id => match v.as_str() {
            Some(t) if (6..=12).contains(&t.len()) && t.bytes().all(|c| c.is_ascii_digit()) => Ok(json!(t)),
            _ => Err("ID da 6 a 12 cifre"),
        },
        Tipo::Testo => match v.as_str() {
            Some(t) if t.is_empty() || lunghezza(t) > TESTO_MAX => Err("lunghezza non ammessa"),
            Some(t) if t.chars().any(controllo_vietato) => Err("caratteri di controllo non ammessi"),
            Some(t) => Ok(json!(t)),
            None => Err("serve un testo"),
        },
        Tipo::Radice => match v.as_str() {
            Some(t) if radice_valida(t) => Ok(json!(t)),
            _ => Err("nome di radice non valido"),
        },
        Tipo::Percorso => match v.as_str() {
            Some(t) if !t.is_empty() && lunghezza(t) <= PERCORSO_MAX && relativo_sicuro(t) => Ok(json!(t)),
            _ => Err("percorso non ammesso: solo relativo alla radice, con «/», senza «..»"),
        },
        Tipo::Parametri => Err("campo letto a parte"),
    }
}

/// `parametri` di `azione_tecnico`: solo `parole`, `voci` (dell'elenco) e `conferma: true`,
/// poi le regole di IS Hub (`validaAzione`): un parametro che il tipo non usa si rifiuta.
fn leggi_parametri(tipo: &str, v: &Value) -> Result<Value, String> {
    let o = v.as_object().ok_or("parametri: serve un oggetto")?;
    if o.keys().any(|k| !matches!(k.as_str(), "parole" | "voci" | "conferma")) {
        return Err("parametri: campi non previsti".to_owned());
    }
    let testi = |k: &str, ammessi: Option<&[&str]>| -> Result<Option<Vec<String>>, String> {
        match o.get(k) {
            None => Ok(None),
            Some(Value::Array(a)) => a
                .iter()
                .map(|x| match x.as_str() {
                    Some(t) if ammessi.map_or(true, |el| el.contains(&t)) => Ok(t.to_owned()),
                    _ => Err(format!("parametri.{k}: valore non ammesso")),
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(_) => Err(format!("parametri.{k}: serve un elenco")),
        }
    };
    let parole = testi("parole", None)?;
    let voci = testi("voci", Some(&VOCI_PULIZIA[..]))?;
    let conferma = match o.get("conferma") {
        None => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err("parametri.conferma: solo true".to_owned()),
    };
    let fuori = match tipo {
        "pulizia" => {
            let scelte = voci.unwrap_or_default();
            let voci: Vec<&str> = VOCI_PULIZIA.iter().copied().filter(|x| scelte.iter().any(|s| s == x)).collect();
            if voci.is_empty() {
                return Err("parametri: scegli almeno una voce da pulire".to_owned());
            }
            if !conferma {
                return Err("parametri: la pulizia parte solo con la conferma esplicita del tecnico".to_owned());
            }
            json!({ "voci": voci, "conferma": true })
        }
        "cerca_file" => {
            let parole = pulisci_parole(&parole.unwrap_or_default());
            if parole.is_empty() {
                return Err("parametri: almeno una parola da cercare (da 2 caratteri)".to_owned());
            }
            json!({ "parole": parole })
        }
        _ => json!({}),
    };
    if o.keys().any(|k| fuori.get(k).is_none()) {
        return Err("parametri: non previsti per questa azione".to_owned());
    }
    Ok(fuori)
}

/// Valida un comando qualunque contro l'elenco chiuso. Senza radici autorizzate (il caso
/// di serie) i comandi sui file si rifiutano sempre. Gli errori non ripetono i valori.
pub(crate) fn valida(v: &Value, radici: &[String]) -> Result<Validato, Vec<String>> {
    let fuori_elenco = || vec!["comando non in elenco".to_owned()];
    let o = v.as_object().ok_or_else(fuori_elenco)?;
    let c = o.get("comando").and_then(Value::as_str).and_then(|n| ELENCO.iter().find(|c| c.nome == n)).ok_or_else(fuori_elenco)?;

    let mut errori = Vec::new();
    if o.get("versione").and_then(Value::as_f64) != Some(VERSIONE_ELENCO as f64) {
        errori.push("versione: non supportata".to_owned());
    }
    if o.keys().any(|k| k != "versione" && k != "comando" && !c.campi.iter().any(|f| f.nome == k)) {
        errori.push("(radice): campi non previsti".to_owned());
    }
    let mut pulito = Map::new();
    pulito.insert("versione".to_owned(), json!(VERSIONE_ELENCO));
    pulito.insert("comando".to_owned(), json!(c.nome));
    for f in c.campi {
        let dato = match (o.get(f.nome), f.predefinito) {
            (Some(x), _) => x.clone(),
            (None, Some(p)) => serde_json::from_str(p).unwrap_or(Value::Null),
            (None, None) if f.obbligatorio => {
                errori.push(format!("{}: obbligatorio", f.nome));
                continue;
            }
            (None, None) => continue,
        };
        if let Tipo::Parametri = f.tipo {
            // Si leggono dopo, quando il tipo dell'azione e' valido.
            pulito.insert(f.nome.to_owned(), dato);
            continue;
        }
        match leggi_campo(f.tipo, &dato) {
            Ok(x) => {
                pulito.insert(f.nome.to_owned(), x);
            }
            Err(e) => errori.push(format!("{}: {e}", f.nome)),
        }
    }
    if !errori.is_empty() {
        return Err(errori);
    }
    if let Some(r) = pulito.get("radice").and_then(Value::as_str) {
        if !radici.iter().any(|x| x == r) {
            return Err(vec!["radice non autorizzata".to_owned()]);
        }
    }
    if c.nome == "azione_tecnico" {
        let tipo = pulito.get("tipo").and_then(Value::as_str).unwrap_or_default().to_owned();
        let p = leggi_parametri(&tipo, pulito.get("parametri").unwrap_or(&Value::Null)).map_err(|e| vec![e])?;
        pulito.insert("parametri".to_owned(), p);
    }
    Ok(Validato { nome: c.nome, livello: c.livello, comando: Value::Object(pulito) })
}

/// Il comando letto, da mostrare: il testo di `scrivi` non torna indietro (come nel registro).
fn mostrabile(ok: &Validato) -> Value {
    let mut comando = ok.comando.clone();
    if let Some(t) = comando.get_mut("testo") {
        *t = json!(format!("[testo di {} caratteri]", t.as_str().map_or(0, |s| s.chars().count())));
    }
    comando
}

/// Il nome da scrivere nel registro: quello dell'elenco, mai un testo arrivato da fuori.
pub(crate) fn nome_per_registro(v: &Value) -> &'static str {
    v.get("comando").and_then(Value::as_str).and_then(|n| ELENCO.iter().find(|c| c.nome == n)).map_or("fuori elenco", |c| c.nome)
}

/// Il verdetto a secco di un comando, in JSON: mai eseguito, e gli errori non ripetono i valori.
pub(crate) fn verdetto(v: &Value, radici: &[String]) -> Value {
    match valida(v, radici) {
        Ok(ok) => json!({
            "ok": true,
            "eseguito": false,
            "comando": mostrabile(&ok),
            "livello": ok.livello.nome(),
            "approvazione": ok.richiede_approvazione(),
        }),
        Err(errori) => json!({ "ok": false, "eseguito": false, "errori": errori }),
    }
}

/// La modalita' a elenco chiuso del motore, a secco. Spenta di serie.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ElencoChiuso {
    /// Le radici dei file autorizzate. In questa versione nessuna: i comandi sui file si rifiutano.
    pub radici: Vec<String>,
}

impl ElencoChiuso {
    /// Accesa solo con `IS_ASSIST_ELENCO_CHIUSO=1`.
    pub fn da_ambiente() -> Option<ElencoChiuso> {
        Self::da_valore(std::env::var(VARIABILE).ok().as_deref())
    }

    fn da_valore(v: Option<&str>) -> Option<ElencoChiuso> {
        (v == Some("1")).then(ElencoChiuso::default)
    }

    /// Il comando a elenco chiuso e a secco: rifiutato (con i motivi), oppure la
    /// descrizione di cosa farebbe. Non apre collegamenti e non esegue niente.
    pub fn a_secco(&self, v: &Value) -> Result<String, String> {
        match valida(v, &self.radici) {
            Ok(ok) => Ok(format!(
                "Elenco chiuso, a secco: «{}» e' in elenco (livello {}{}), NON eseguito. Comando letto: {}",
                ok.nome,
                ok.livello.nome(),
                if ok.richiede_approvazione() { ", con approvazione" } else { "" },
                mostrabile(&ok)
            )),
            Err(e) => Err(format!("Comando rifiutato dall'elenco chiuso: {}.", e.join("; "))),
        }
    }
}

/// Lo schema in sola lettura (`is-assist-agente elenco`): versione, comandi, livelli e campi.
pub(crate) fn schema() -> Value {
    let tipo = |t: Tipo| -> Value {
        match t {
            Tipo::Intero(a, b) => json!({ "tipo": "intero", "min": a, "max": b }),
            Tipo::Uno(s) => json!({ "tipo": "uno di", "valori": s }),
            Tipo::Id => json!({ "tipo": "testo", "regola": "da 6 a 12 cifre" }),
            Tipo::Testo => json!({ "tipo": "testo", "max": TESTO_MAX, "regola": "niente caratteri di controllo tranne tab e a capo" }),
            Tipo::Radice => json!({ "tipo": "testo", "regola": "nome di una radice autorizzata" }),
            Tipo::Percorso => json!({ "tipo": "testo", "max": PERCORSO_MAX, "regola": "relativo alla radice, con «/», senza «..»" }),
            Tipo::Parametri => json!({ "tipo": "oggetto", "campi": ["parole", "voci", "conferma"], "voci": VOCI_PULIZIA }),
        }
    };
    let comandi: Vec<Value> = ELENCO
        .iter()
        .map(|c| {
            let campi: Vec<Value> = c
                .campi
                .iter()
                .map(|f| {
                    let mut x = tipo(f.tipo);
                    x["nome"] = json!(f.nome);
                    x["obbligatorio"] = json!(f.obbligatorio);
                    if let Some(p) = f.predefinito {
                        x["predefinito"] = serde_json::from_str(p).unwrap_or(Value::Null);
                    }
                    x
                })
                .collect();
            json!({ "nome": c.nome, "livello": c.livello.nome(), "approvazione": c.livello == Livello::L3, "campi": campi })
        })
        .collect();
    json!({ "versione": VERSIONE_ELENCO, "a_secco": true, "comandi": comandi })
}

/// `is-assist-agente verifica [radice...]`: un comando JSON per riga, un verdetto per riga.
/// Nessun collegamento. Esce con 0 se tutti i comandi sono in elenco, 1 se no.
pub(crate) fn verifica(ingresso: impl BufRead, uscita: &mut impl Write, radici: &[String]) -> i32 {
    let mut tutti_ok = true;
    for riga in ingresso.lines() {
        let Ok(riga) = riga else { break };
        if riga.trim().is_empty() {
            continue;
        }
        let v = match serde_json::from_str::<Value>(&riga) {
            Ok(v) => verdetto(&v, radici),
            Err(_) => json!({ "ok": false, "eseguito": false, "errori": ["JSON non valido"] }),
        };
        tutti_ok &= v["ok"] == true;
        let _ = writeln!(uscita, "{v}");
    }
    if tutti_ok {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(radici: &[&str]) -> Vec<String> {
        radici.iter().map(|x| (*x).to_owned()).collect()
    }
    fn ok(v: Value) -> Validato {
        valida(&v, &r(&["documenti"])).unwrap_or_else(|e| panic!("{v} rifiutato: {e:?}"))
    }
    fn no(v: Value) -> Vec<String> {
        valida(&v, &r(&["documenti"])).err().unwrap_or_else(|| panic!("{v} accettato"))
    }

    #[test]
    fn gli_undici_comandi_di_p10_05() {
        assert_eq!(
            nomi(),
            ["connetti", "stato", "schermata", "clic", "scorri", "scrivi", "tasti", "elenca_file", "scarica_file", "termina", "azione_tecnico"]
        );
        let livelli: Vec<&str> = ELENCO.iter().map(|c| c.livello.nome()).collect();
        assert_eq!(livelli, ["L3", "L0", "L3", "L3", "L3", "L3", "L3", "L3", "L3", "L1", "L3"]);
    }

    #[test]
    fn comando_fuori_elenco_rifiutato() {
        for nome in ["shell", "esegui", "script", "cmd", "powershell", "bash", "comando_libero", "apri_app", "Stato", "stato ", ""] {
            assert_eq!(no(json!({ "versione": 1, "comando": nome })), ["comando non in elenco"], "{nome}");
        }
        for v in [json!(null), json!([]), json!("stato"), json!({}), json!({ "versione": 1 }), json!({ "versione": 1, "comando": 3 }), json!({ "versione": 1, "comando": ["stato"] })] {
            assert_eq!(no(v.clone()), ["comando non in elenco"], "{v}");
        }
    }

    #[test]
    fn anche_se_ordinato_dal_server() {
        // Nessun campo del comando apre una porta: chi lo manda non conta.
        for extra in ["origine", "approvato", "forza", "shell", "script", "argomenti", "__proto__"] {
            let mut v = json!({ "versione": 1, "comando": "stato" });
            v[extra] = json!(true);
            assert_eq!(no(v), ["(radice): campi non previsti"], "{extra}");
        }
        let v = json!({ "versione": 1, "comando": "shell", "origine": "server", "approvato": true, "firma": "ok" });
        assert_eq!(no(v), ["comando non in elenco"]);
        // Un'azione del tecnico che non e' nell'elenco, o con parametri in piu', non passa.
        assert!(!no(json!({ "versione": 1, "comando": "azione_tecnico", "tipo": "esegui_script" })).is_empty());
        assert!(!no(json!({ "versione": 1, "comando": "azione_tecnico", "tipo": "inventario", "parametri": { "comando": "whoami" } })).is_empty());
    }

    #[test]
    fn versione_dello_schema() {
        assert_eq!(ok(json!({ "versione": 1, "comando": "stato" })).livello, Livello::L0);
        assert_eq!(ok(json!({ "versione": 1.0, "comando": "termina" })).livello, Livello::L1);
        for v in [json!({ "comando": "stato" }), json!({ "versione": 2, "comando": "stato" }), json!({ "versione": "1", "comando": "stato" }), json!({ "versione": null, "comando": "stato" })] {
            assert_eq!(no(v.clone()), ["versione: non supportata"], "{v}");
        }
    }

    #[test]
    fn campi_e_valori_di_serie() {
        let c = ok(json!({ "versione": 1, "comando": "clic", "x": 10, "y": 20.0 }));
        assert_eq!(c.comando, json!({ "versione": 1, "comando": "clic", "x": 10, "y": 20, "tipo": "sinistro" }));
        assert!(c.richiede_approvazione());
        let s = ok(json!({ "versione": 1, "comando": "scorri", "direzione": "giu" }));
        assert_eq!(s.comando["quantita"], 3);
        assert_eq!(ok(json!({ "versione": 1, "comando": "connetti", "id": "123456789" })).comando["id"], "123456789");
        assert_eq!(ok(json!({ "versione": 1, "comando": "schermata", "schermo": 0, "larghezza": 3840 })).nome, "schermata");
        assert_eq!(ok(json!({ "versione": 1, "comando": "scrivi", "testo": "ciao\tmondo\n" })).nome, "scrivi");
        for t in TASTI_AMMESSI {
            ok(json!({ "versione": 1, "comando": "tasti", "combinazione": t }));
        }
    }

    #[test]
    fn valori_fuori_misura() {
        for v in [
            json!({ "versione": 1, "comando": "clic", "x": 1.5, "y": 1 }),
            json!({ "versione": 1, "comando": "clic", "x": -1, "y": 1 }),
            json!({ "versione": 1, "comando": "clic", "x": 20001, "y": 1 }),
            json!({ "versione": 1, "comando": "clic", "x": "10", "y": 1 }),
            json!({ "versione": 1, "comando": "clic", "x": 1 }),
            json!({ "versione": 1, "comando": "clic", "x": 1, "y": 1, "tipo": "medio" }),
            json!({ "versione": 1, "comando": "scorri", "direzione": "diagonale" }),
            json!({ "versione": 1, "comando": "scorri", "direzione": "su", "quantita": 31 }),
            json!({ "versione": 1, "comando": "scorri", "direzione": "su", "x": null }),
            json!({ "versione": 1, "comando": "schermata", "schermo": 16 }),
            json!({ "versione": 1, "comando": "schermata", "larghezza": 199 }),
            json!({ "versione": 1, "comando": "connetti", "id": "12345" }),
            json!({ "versione": 1, "comando": "connetti", "id": "123456789@server" }),
            json!({ "versione": 1, "comando": "connetti", "id": "123 456 789" }),
            json!({ "versione": 1, "comando": "connetti", "id": 123456789 }),
            json!({ "versione": 1, "comando": "scrivi", "testo": "" }),
            json!({ "versione": 1, "comando": "scrivi", "testo": "x".repeat(TESTO_MAX + 1) }),
            json!({ "versione": 1, "comando": "scrivi", "testo": "a\u{0}b" }),
            json!({ "versione": 1, "comando": "scrivi", "testo": "a\u{1b}[2Jb" }),
            json!({ "versione": 1, "comando": "scrivi" }),
        ] {
            no(v);
        }
        // Le combinazioni non ci sono: solo i tasti singoli dell'elenco.
        for t in ["ctrl+v", "win+r", "alt+f4", "cmd+q", "cmd+space", "ctrl+shift+esc", "INVIO", "enter", "f1"] {
            assert_eq!(no(json!({ "versione": 1, "comando": "tasti", "combinazione": t })), ["combinazione: valore non in elenco"], "{t}");
        }
        // Caratteri, non unita' UTF-16 (come zod in IS Hub): 2000 emoji passano, 2001 no.
        ok(json!({ "versione": 1, "comando": "scrivi", "testo": "😀".repeat(TESTO_MAX) }));
        no(json!({ "versione": 1, "comando": "scrivi", "testo": "😀".repeat(TESTO_MAX + 1) }));
    }

    #[test]
    fn file_solo_relativi_a_una_radice_autorizzata() {
        // Di serie nessuna radice: i comandi sui file si rifiutano sempre.
        let v = json!({ "versione": 1, "comando": "elenca_file", "radice": "documenti", "cartella": "." });
        assert_eq!(valida(&v, &[]).unwrap_err(), ["radice non autorizzata"]);
        assert_eq!(ElencoChiuso::default().a_secco(&v).unwrap_err(), "Comando rifiutato dall'elenco chiuso: radice non autorizzata.");
        assert_eq!(no(json!({ "versione": 1, "comando": "elenca_file", "radice": "desktop", "cartella": "." })), ["radice non autorizzata"]);
        ok(v);
        ok(json!({ "versione": 1, "comando": "scarica_file", "radice": "documenti", "percorso": "Clienti/registro 2025.xlsx" }));
        for p in [
            "", "..", "../x", "a/../b", "a/..", "a/./b", "a//b", "a/", "/etc/passwd", "~/x", "C:\\Users", "C:/x", "a\\b", "a\nb", ".. ", "a/b.", "a/b ",
            // NFKC: punti e barre «a larghezza piena» e i puntini di sospensione diventano «..» e «/».
            "\u{ff0e}\u{ff0e}/x", "\u{ff0e}\u{ff0e}\u{ff0f}etc", "\u{2025}/x", "a/\u{2026}", "\u{ff5e}/x", "x\u{ff1a}y",
        ] {
            let errori = no(json!({ "versione": 1, "comando": "scarica_file", "radice": "documenti", "percorso": p }));
            assert_eq!(errori.len(), 1, "{p:?}");
        }
        no(json!({ "versione": 1, "comando": "elenca_file", "radice": "Documenti", "cartella": "." }));
        no(json!({ "versione": 1, "comando": "elenca_file", "radice": "documenti", "cartella": "x".repeat(PERCORSO_MAX + 1) }));
    }

    #[test]
    fn azioni_del_tecnico() {
        assert_eq!(ok(json!({ "versione": 1, "comando": "azione_tecnico", "tipo": "inventario" })).comando["parametri"], json!({}));
        let c = ok(json!({ "versione": 1, "comando": "azione_tecnico", "tipo": "cerca_file", "parametri": { "parole": ["  tagliafuoco ", "TAGLIAFUOCO", "a", "san\u{0}\ngiovanni"] } }));
        assert_eq!(c.comando["parametri"], json!({ "parole": ["tagliafuoco", "san giovanni"] }));
        let c = ok(json!({ "versione": 1, "comando": "azione_tecnico", "tipo": "pulizia", "parametri": { "voci": ["cestino", "temp_utente", "cestino"], "conferma": true } }));
        assert_eq!(c.comando["parametri"], json!({ "voci": ["temp_utente", "cestino"], "conferma": true }));
        for p in [
            json!({ "tipo": "cerca_file" }),
            json!({ "tipo": "cerca_file", "parametri": { "parole": ["a"] } }),
            json!({ "tipo": "cerca_file", "parametri": { "parole": "tagliafuoco" } }),
            json!({ "tipo": "cerca_file", "parametri": { "parole": ["ok", 3] } }),
            json!({ "tipo": "cerca_file", "parametri": { "parole": ["ok"], "conferma": true } }),
            json!({ "tipo": "pulizia", "parametri": { "voci": ["cestino"] } }),
            json!({ "tipo": "pulizia", "parametri": { "voci": ["cestino"], "conferma": false } }),
            json!({ "tipo": "pulizia", "parametri": { "voci": ["system32"], "conferma": true } }),
            json!({ "tipo": "pulizia", "parametri": { "voci": [], "conferma": true } }),
            json!({ "tipo": "mappa_disco", "parametri": { "parole": ["ok"] } }),
            json!({ "tipo": "inventario", "parametri": null }),
            json!({ "tipo": "inventario", "parametri": [] }),
            json!({ "tipo": "pulizia_anteprima", "parametri": { "percorso": "C:\\" } }),
        ] {
            let mut v = p.clone();
            v["versione"] = json!(1);
            v["comando"] = json!("azione_tecnico");
            assert_eq!(no(v).len(), 1, "{p}");
        }
    }

    #[test]
    fn a_secco_non_esegue_e_non_ripete_i_valori() {
        let e = ElencoChiuso::default();
        let t = e.a_secco(&json!({ "versione": 1, "comando": "clic", "x": 5, "y": 6 })).unwrap();
        assert!(t.contains("NON eseguito") && t.contains("L3"), "{t}");
        let v = verdetto(&json!({ "versione": 1, "comando": "scrivi", "testo": "password-segreta" }), &[]);
        assert_eq!(v["eseguito"], false);
        assert_eq!(v["comando"]["testo"], "[testo di 16 caratteri]");
        assert!(!v.to_string().contains("password-segreta"));
        let v = verdetto(&json!({ "versione": 1, "comando": "scrivi", "testo": "password-segreta\u{0}" }), &[]);
        assert_eq!(v["ok"], false);
        assert!(!v.to_string().contains("password-segreta"));
        let v = verdetto(&json!({ "versione": 1, "comando": "scarica_file", "radice": "documenti", "percorso": "../chiavi-segrete" }), &r(&["documenti"]));
        assert!(!v.to_string().contains("chiavi-segrete"));
        assert_eq!(nome_per_registro(&json!({ "comando": "scrivi", "testo": "x" })), "scrivi");
        assert_eq!(nome_per_registro(&json!({ "comando": "password-segreta" })), "fuori elenco");
        let rifiuto = e.a_secco(&json!({ "versione": 1, "comando": "shell", "testo": "rm -rf /" })).unwrap_err();
        assert_eq!(rifiuto, "Comando rifiutato dall'elenco chiuso: comando non in elenco.");
    }

    #[test]
    fn spenta_di_serie() {
        assert_eq!(ElencoChiuso::da_valore(None), None);
        assert_eq!(ElencoChiuso::da_valore(Some("0")), None);
        assert_eq!(ElencoChiuso::da_valore(Some("si")), None);
        assert_eq!(ElencoChiuso::da_valore(Some("1")), Some(ElencoChiuso { radici: vec![] }));
    }

    #[test]
    fn schema_in_sola_lettura() {
        let s = schema();
        assert_eq!(s["versione"], 1);
        assert_eq!(s["a_secco"], true);
        let comandi = s["comandi"].as_array().unwrap();
        assert_eq!(comandi.len(), 11);
        assert_eq!(comandi[3]["nome"], "clic");
        assert_eq!(comandi[3]["campi"][2]["predefinito"], "sinistro");
        assert_eq!(comandi[6]["campi"][0]["valori"], json!(TASTI_AMMESSI));
        assert!(comandi.iter().all(|c| c["nome"] != "shell"));
    }

    #[test]
    fn verifica_riga_per_riga() {
        let ingresso = "{\"versione\":1,\"comando\":\"stato\"}\n\n{\"versione\":1,\"comando\":\"shell\"}\nnon json\n";
        let mut uscita = Vec::new();
        assert_eq!(verifica(std::io::Cursor::new(ingresso), &mut uscita, &[]), 1);
        let righe: Vec<Value> = String::from_utf8(uscita).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(righe.len(), 3);
        assert_eq!(righe[0]["ok"], true);
        assert_eq!(righe[1]["errori"], json!(["comando non in elenco"]));
        assert_eq!(righe[2]["errori"], json!(["JSON non valido"]));
        let mut uscita = Vec::new();
        assert_eq!(verifica(std::io::Cursor::new("{\"versione\":1,\"comando\":\"termina\"}\n"), &mut uscita, &[]), 0);
    }
}
