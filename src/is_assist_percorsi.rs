//! IS Assist: i file solo dentro i percorsi autorizzati dal consenso (P10-19).
//!
//! Con `IS_ASSIST_RADICI=1` (spenta di serie) chi si collega puo' solo ELENCARE una
//! cartella e SCARICARE un file, e solo dentro le radici arrivate insieme all'«accetta»
//! di quel collegamento (`is_assist_ishub`, campo `radici` della risposta). Nessuna
//! radice = nessun file; tutto il resto (scrivere, rinominare, cancellare, cartelle
//! intere) si rifiuta.
//!
//! Il controllo sta sul computer che possiede i file, l'unico che puo' risolvere i
//! collegamenti simbolici. Le regole sono quelle di IS Hub
//! (`src/lib/computer-use/percorsi.ts`, P10-06), con due differenze:
//! - i collegamenti non sono dichiarati da chi chiama: si leggono dal disco, un pezzo alla
//!   volta, PRIMA del confronto; alla fine il sistema conferma il percorso reale;
//! - i percorsi di rete (UNC) si rifiutano sempre, anche come radice o come bersaglio di un
//!   collegamento, e senza toccarli: aprirli basterebbe a mandare le credenziali di Windows
//!   a un server scelto da altri.
//!
//! Restano fuori: gli hard link (per il sistema sono file normali) e la gara tra controllo e
//! apertura, che riesce solo a chi puo' gia' scrivere dentro una radice.

use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
};
use unicode_normalization::UnicodeNormalization;

/// La variabile che accende il limite (solo il valore `1`).
const VARIABILE: &str = "IS_ASSIST_RADICI";
const LUNGHEZZA_MASSIMA: usize = 4096;
const COMPONENTE_MASSIMO: usize = 255;
const SALTI_MASSIMI: usize = 16;
const RADICI_MASSIME: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motivo {
    VuotoOTroppoLungo,
    CarattereNonAmmesso,
    NonAssoluto,
    PrefissoDispositivo,
    PercorsoAmbiguo,
    Unc,
    ComponenteNonAmmesso,
    NomeBreve,
    OltreIlVolume,
    CollegamentiCiclici,
    NonLeggibile,
    TipoNonAmmesso,
    NessunaRadice,
    FuoriDalleRadici,
    FileSensibile,
    AzioneNonAmmessa,
}

/// Cosa si vuole fare col percorso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uso {
    Elenca,
    Scarica,
}

// ---- le radici del consenso ----

lazy_static::lazy_static! {
    /// Collegamento -> radici del suo consenso.
    static ref RADICI: Mutex<HashMap<i32, Vec<String>>> = Default::default();
}

/// Acceso solo con `IS_ASSIST_RADICI=1`.
pub fn attivo() -> bool {
    std::env::var(VARIABILE).map_or(false, |v| v == "1")
}

/// Le radici dentro la risposta di IS Hub. Un campo assente o scritto male vale nessuna radice.
pub fn dal_consenso(corpo: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(corpo) else {
        return Vec::new();
    };
    let Some(elenco) = v.get("radici").and_then(|r| r.as_array()) else {
        return Vec::new();
    };
    if elenco.len() > RADICI_MASSIME {
        return Vec::new();
    }
    elenco
        .iter()
        .map(|r| r.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

pub fn consenti(collegamento: i32, radici: Vec<String>) {
    RADICI.lock().unwrap().insert(collegamento, radici);
}

pub fn dimentica(collegamento: i32) {
    RADICI.lock().unwrap().remove(&collegamento);
}

/// Il percorso REALE da usare al posto di quello chiesto, o il motivo del rifiuto.
pub fn controlla(collegamento: i32, percorso: &str, uso: Uso) -> Result<String, Motivo> {
    let radici = RADICI.lock().unwrap().get(&collegamento).cloned().unwrap_or_default();
    controlla_sul_disco(percorso, &radici, uso)
}

fn controlla_sul_disco(percorso: &str, radici: &[String], uso: Uso) -> Result<String, Motivo> {
    let reale = valuta(percorso, radici, &Disco)?;
    let meta = std::fs::symlink_metadata(&reale).map_err(|_| Motivo::NonLeggibile)?;
    let giusto = match uso {
        Uso::Elenca => meta.is_dir(),
        Uso::Scarica => meta.is_file(),
    };
    if giusto {
        Ok(reale)
    } else {
        Err(Motivo::TipoNonAmmesso)
    }
}

// ---- file sensibili (come IS Hub, minaccia T8) ----

const CARTELLE_SENSIBILI: [&str; 9] =
    [".ssh", ".gnupg", ".aws", ".azure", ".kube", ".docker", ".git", ".password-store", "keychains"];
const FILE_SENSIBILI: [&str; 13] = [
    ".env",
    ".netrc",
    ".npmrc",
    ".pgpass",
    ".git-credentials",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "id_rsa.pub",
    "id_dsa.pub",
    "id_ecdsa.pub",
    "id_ed25519.pub",
];
const ESTENSIONI_SENSIBILI: [&str; 8] =
    [".pem", ".key", ".p12", ".pfx", ".ppk", ".keychain", ".keychain-db", ".kdbx"];

fn sensibile(componente: &str) -> bool {
    let c = componente.to_lowercase();
    CARTELLE_SENSIBILI.contains(&c.as_str())
        || FILE_SENSIBILI.contains(&c.as_str())
        || c.starts_with(".env.")
        || ESTENSIONI_SENSIBILI.iter().any(|e| c.ends_with(e))
}

// ---- caratteri ----

/// Controlli, direzione, larghezza zero, separatori di riga, BOM e i «sosia» di barra, punto e due punti.
fn carattere_vietato(c: char) -> bool {
    matches!(c,
        '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}' | '\u{feff}'
        | '\u{2024}' | '\u{2044}' | '\u{2215}' | '\u{2216}' | '\u{29f5}' | '\u{29f8}' | '\u{29f9}'
        | '\u{2571}' | '\u{2572}' | '\u{fe68}' | '\u{fe52}' | '\u{ff0e}' | '\u{ff0f}' | '\u{ff3c}' | '\u{ff1a}')
}

fn vietato_windows(c: char) -> bool {
    matches!(c, '<' | '>' | '"' | '|' | '?' | '*' | ':')
}

fn riservato_windows(componente: &str) -> bool {
    let base = componente.split('.').next().unwrap_or_default().trim().to_lowercase();
    if matches!(base.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$") {
        return true;
    }
    match base.strip_prefix("com").or_else(|| base.strip_prefix("lpt")) {
        Some(n) => {
            let mut cifre = n.chars();
            matches!((cifre.next(), cifre.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
        }
        None => false,
    }
}

/// `PROGRA~1`: una tilde seguita da una cifra.
fn nome_breve(componente: &str) -> bool {
    componente.as_bytes().windows(2).any(|p| p[0] == b'~' && p[1].is_ascii_digit())
}

/// Solo le coppie semplici che tornano indietro (a/A, è/È): Kelvin, ı e ſ restano diversi.
fn maiuscola(c: char) -> char {
    let mut su = c.to_uppercase();
    match (su.next(), su.next()) {
        (Some(u), None) => {
            let mut giu = u.to_lowercase();
            if (giu.next(), giu.next()) == (Some(c), None) {
                u
            } else {
                c
            }
        }
        _ => c,
    }
}

fn stesso_nome(a: &str, b: &str, windows: bool) -> bool {
    if windows {
        a.chars().map(maiuscola).eq(b.chars().map(maiuscola))
    } else {
        a == b
    }
}

// ---- analisi ----

#[derive(Debug, Clone, PartialEq, Eq)]
struct Percorso {
    /// La lettera del disco (maiuscola) su Windows, `None` su Mac e Linux.
    disco: Option<char>,
    componenti: Vec<String>,
}

impl Percorso {
    fn testo(&self) -> String {
        match self.disco {
            Some(d) => format!("{d}:\\{}", self.componenti.join("\\")),
            None => format!("/{}", self.componenti.join("/")),
        }
    }

    fn dentro(&self, radice: &Percorso) -> bool {
        self.disco == radice.disco
            && self.componenti.len() >= radice.componenti.len()
            && radice
                .componenti
                .iter()
                .zip(&self.componenti)
                .all(|(r, c)| stesso_nome(r, c, self.disco.is_some()))
    }
}

/// Chi conosce i collegamenti simbolici: il disco vero, o una mappa nei test.
trait Collegamenti {
    /// Il bersaglio, se `percorso` e' un collegamento.
    fn bersaglio(&self, percorso: &Percorso) -> Result<Option<String>, Motivo>;
    /// L'ultima parola del sistema sul percorso gia' senza collegamenti.
    fn reale(&self, percorso: &Percorso) -> Result<String, Motivo>;
}

struct Disco;

impl Collegamenti for Disco {
    fn bersaglio(&self, percorso: &Percorso) -> Result<Option<String>, Motivo> {
        // Un percorso di un altro sistema qui non vuol dire niente.
        if percorso.disco.is_some() != cfg!(windows) {
            return Err(Motivo::NonAssoluto);
        }
        let testo = percorso.testo();
        let meta = std::fs::symlink_metadata(&testo).map_err(|_| Motivo::NonLeggibile)?;
        if !meta.file_type().is_symlink() {
            return Ok(None);
        }
        let bersaglio = std::fs::read_link(&testo).map_err(|_| Motivo::NonLeggibile)?;
        bersaglio.to_str().map(|b| Some(b.to_owned())).ok_or(Motivo::CarattereNonAmmesso)
    }

    fn reale(&self, percorso: &Percorso) -> Result<String, Motivo> {
        if percorso.disco.is_some() != cfg!(windows) {
            return Err(Motivo::NonAssoluto);
        }
        let reale = std::fs::canonicalize(percorso.testo()).map_err(|_| Motivo::NonLeggibile)?;
        reale.to_str().map(str::to_owned).ok_or(Motivo::CarattereNonAmmesso)
    }
}

fn barra(c: char) -> bool {
    c == '/' || c == '\\'
}

/// `\\?\C:\x` -> `C:\x`: la forma in cui WINDOWS scrive bersagli e percorsi reali. Gli altri
/// prefissi (UNC, volumi senza lettera) restano e l'analisi li rifiuta. Mai sui percorsi chiesti.
fn senza_prefisso(testo: &str) -> &str {
    match testo.strip_prefix(r"\\?\").or_else(|| testo.strip_prefix(r"\??\")) {
        Some(r) if r.as_bytes().first().map_or(false, u8::is_ascii_alphabetic) && r.as_bytes().get(1) == Some(&b':') => r,
        _ => testo,
    }
}

/// Lunghezza e caratteri; su Mac e Linux il nome si confronta in forma NFC (NTFS distingue NFC e NFD).
fn pulito(testo: &str, windows: bool) -> Result<String, Motivo> {
    if testo.is_empty() || testo.encode_utf16().count() > LUNGHEZZA_MASSIMA {
        return Err(Motivo::VuotoOTroppoLungo);
    }
    let testo: String = if windows { testo.to_owned() } else { testo.nfc().collect() };
    if testo.chars().any(carattere_vietato) {
        return Err(Motivo::CarattereNonAmmesso);
    }
    Ok(testo)
}

/// Il disco e i pezzi ancora da leggere di un percorso assoluto.
fn dividi(testo: &str) -> Result<(Option<char>, VecDeque<String>), Motivo> {
    let s = pulito(testo, !testo.starts_with('/'))?;
    let c: Vec<char> = s.chars().take(4).collect();
    if c.len() >= 2 && barra(c[0]) && barra(c[1]) {
        return Err(match c.get(2) {
            Some('?' | '.') if c.get(3).map_or(true, |x| barra(*x)) => Motivo::PrefissoDispositivo,
            Some(x) if barra(*x) => Motivo::PercorsoAmbiguo,
            _ if c[0] == '/' && c[1] == '/' => Motivo::PercorsoAmbiguo,
            _ => Motivo::Unc,
        });
    }
    if c.len() >= 3 && c[0].is_ascii_alphabetic() && c[1] == ':' && barra(c[2]) {
        return Ok((Some(c[0].to_ascii_uppercase()), s[3..].split(barra).map(str::to_owned).collect()));
    }
    match s.strip_prefix('/') {
        Some(resto) => Ok((None, resto.split('/').map(str::to_owned).collect())),
        // Relativo, `~`, `C:pippo`, `\pippo`.
        None => Err(Motivo::NonAssoluto),
    }
}

fn componente_ammesso(c: &str, windows: bool) -> Result<(), Motivo> {
    if c.encode_utf16().count() > COMPONENTE_MASSIMO {
        return Err(Motivo::ComponenteNonAmmesso);
    }
    if !windows {
        return if c.contains('\\') { Err(Motivo::CarattereNonAmmesso) } else { Ok(()) };
    }
    // Punto o spazio finale: Windows li toglie da se' e il nome diventa un altro.
    if c.chars().any(vietato_windows) || c.ends_with(|x| x == '.' || x == ' ') || riservato_windows(c) {
        return Err(Motivo::ComponenteNonAmmesso);
    }
    if nome_breve(c) {
        return Err(Motivo::NomeBreve);
    }
    Ok(())
}

/// Toglie `.` e `..` e, con `collegamenti`, segue ogni collegamento passo per passo: `a/link/..`
/// torna al genitore del BERSAGLIO, come fa il sistema.
fn analizza(testo: &str, collegamenti: Option<&dyn Collegamenti>) -> Result<Percorso, Motivo> {
    let (disco, mut coda) = dividi(testo)?;
    let mut p = Percorso { disco, componenti: Vec::new() };
    let mut salti = 0;
    while let Some(c) = coda.pop_front() {
        if c.is_empty() || c == "." {
            continue;
        }
        if c == ".." {
            if p.componenti.pop().is_none() {
                return Err(Motivo::OltreIlVolume);
            }
            continue;
        }
        componente_ammesso(&c, p.disco.is_some())?;
        p.componenti.push(c);
        let Some(l) = collegamenti else { continue };
        let Some(bersaglio) = l.bersaglio(&p)? else { continue };
        salti += 1;
        if salti > SALTI_MASSIMI {
            return Err(Motivo::CollegamentiCiclici);
        }
        let windows = p.disco.is_some();
        let bersaglio = if windows { senza_prefisso(&bersaglio) } else { bersaglio.as_str() };
        let assoluto = bersaglio.starts_with(barra) || (windows && bersaglio.contains(':'));
        let pezzi: VecDeque<String> = if assoluto {
            // Si riparte dal volume del bersaglio: puo' contenere altri collegamenti.
            let (disco, pezzi) = dividi(bersaglio)?;
            p = Percorso { disco, componenti: Vec::new() };
            pezzi
        } else {
            p.componenti.pop();
            pulito(bersaglio, windows)?
                .split(|x| x == '/' || (windows && x == '\\'))
                .map(str::to_owned)
                .collect()
        };
        for x in pezzi.into_iter().rev() {
            coda.push_front(x);
        }
    }
    Ok(p)
}

/// Il percorso senza collegamenti, confermato dal sistema (nomi brevi, maiuscole, unita' di rete).
fn risolvi(testo: &str, l: &dyn Collegamenti) -> Result<(Percorso, String), Motivo> {
    let reale = l.reale(&analizza(testo, Some(l))?)?;
    let reale = if cfg!(windows) { senza_prefisso(&reale).to_owned() } else { reale };
    Ok((analizza(&reale, None)?, reale))
}

fn valuta(percorso: &str, radici: &[String], l: &dyn Collegamenti) -> Result<String, Motivo> {
    if radici.is_empty() {
        return Err(Motivo::NessunaRadice);
    }
    // Il sistema segue il collegamento e poi applica `..`; Windows toglie `..` dal testo PRIMA.
    // Il percorso deve stare dentro in entrambe le letture.
    let lessicale = analizza(percorso, None)?;
    let (p, reale) = risolvi(percorso, l)?;
    let (q, _) = risolvi(&lessicale.testo(), l)?;
    // Radici non valide o troppo ampie (un disco intero, «/»): si ignorano.
    let valide: Vec<Percorso> = radici
        .iter()
        .filter_map(|r| risolvi(r, l).ok())
        .map(|(r, _)| r)
        .filter(|r| !r.componenti.is_empty())
        .collect();
    if valide.is_empty() {
        return Err(Motivo::NessunaRadice);
    }
    for x in [&p, &q] {
        if !valide.iter().any(|r| x.dentro(r)) {
            return Err(Motivo::FuoriDalleRadici);
        }
        if x.componenti.iter().any(|c| sensibile(c)) {
            return Err(Motivo::FileSensibile);
        }
    }
    // Un nome innocuo che e' un collegamento a un segreto si ferma sopra; il contrario
    // (il collegamento si chiama `.env`) si ferma qui.
    if lessicale.componenti.iter().any(|c| sensibile(c)) {
        return Err(Motivo::FileSensibile);
    }
    Ok(reale)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un disco finto: i collegamenti sono dichiarati, tutto il resto esiste.
    #[derive(Default)]
    struct Finto(Vec<(&'static str, &'static str)>);

    impl Collegamenti for Finto {
        fn bersaglio(&self, p: &Percorso) -> Result<Option<String>, Motivo> {
            let stesso = |da: &str| analizza(da, None).map_or(false, |d| d.dentro(p) && p.dentro(&d));
            Ok(self.0.iter().find(|(da, _)| stesso(da)).map(|(_, a)| a.to_string()))
        }
        fn reale(&self, p: &Percorso) -> Result<String, Motivo> {
            Ok(p.testo())
        }
    }

    const WIN: [&str; 2] = ["C:\\Clienti\\Rossi", "D:\\Archivio"];
    const MAC: [&str; 1] = ["/Users/anna/Documents/Lavoro"];

    fn con(p: &str, radici: &[&str], link: &[(&'static str, &'static str)]) -> Result<String, Motivo> {
        let radici: Vec<String> = radici.iter().map(|r| r.to_string()).collect();
        valuta(p, &radici, &Finto(link.to_vec()))
    }
    fn prova(p: &str, radici: &[&str]) -> Result<String, Motivo> {
        con(p, radici, &[])
    }
    fn motivo(p: &str, radici: &[&str]) -> Motivo {
        prova(p, radici).expect_err(p)
    }

    // I numeri sono quelli dei casi di P10-06 (`percorsi.test.ts` di IS Hub).

    #[test]
    fn casi_01_07_leciti() {
        assert!(prova("C:\\Clienti\\Rossi\\foto\\a.jpg", &WIN).is_ok());
        assert!(prova("c:/clienti/ROSSI/Foto/a.jpg", &WIN).is_ok());
        assert_eq!(prova("C:\\Clienti\\Rossi\\", &WIN).unwrap(), "C:\\Clienti\\Rossi");
        assert!(prova("d:\\archivio\\2026\\x.pdf", &WIN).is_ok());
        assert!(prova("/Users/anna/Documents/Lavoro//./a/b.txt", &MAC).is_ok());
        assert!(prova("C:\\Clienti\\Rossi\\a\\..\\b.txt", &WIN).is_ok());
        assert_eq!(prova("/Users/anna/Documents/Lavoro/a/../b", &MAC).unwrap(), "/Users/anna/Documents/Lavoro/b");
        assert!(prova("/Users/anna/Citta\u{300}/x", &["/Users/anna/Città"]).is_ok());
        assert!(prova("C:\\CLIENTI\\ROSSI\\ÈNTRATE\\a", &["c:\\clienti\\rossi\\èntrate"]).is_ok());
    }

    #[test]
    fn casi_08_17_18_38_unc_sempre_rifiutati() {
        // In IS Hub la stessa condivisione di una radice passa; nel motore nessun UNC, mai.
        assert_eq!(motivo("\\\\nas\\clienti\\rossi\\a.txt", &["\\\\NAS\\Clienti\\Rossi", "C:\\x"]), Motivo::Unc);
        assert_eq!(motivo("C:\\a", &["\\\\NAS\\Clienti\\Rossi"]), Motivo::NessunaRadice);
        for p in ["\\\\evil\\share\\Clienti\\Rossi\\a", "\\\\server", "\\\\server\\", "\\\\nas\\..\\rossi", "\\\\nas.\\clienti\\rossi", "\\/evil/share/a", "/\\evil\\share\\a"] {
            assert_eq!(motivo(p, &WIN), Motivo::Unc, "{p}");
        }
        assert_eq!(motivo("//server/share/a", &WIN), Motivo::PercorsoAmbiguo);
        assert_eq!(motivo("\\\\\\server\\share", &WIN), Motivo::PercorsoAmbiguo);
    }

    #[test]
    fn caso_09_mac_maiuscole_rispettate() {
        assert_eq!(motivo("/users/anna/documents/lavoro/a", &MAC), Motivo::FuoriDalleRadici);
    }

    #[test]
    fn casi_10_16_traversal_e_confini() {
        for (p, r) in [
            ("C:\\Clienti\\Rossi\\..\\Bianchi\\a", &WIN[..]),
            ("/Users/anna/Documents/Lavoro/../../.ssh/id", &MAC[..]),
            ("C:\\Clienti\\RossiBis\\a", &WIN[..]),
            ("/Users/anna/Documents/Lavoro2/a", &MAC[..]),
            ("C:\\Clienti", &WIN[..]),
            ("E:\\Clienti\\Rossi\\a", &WIN[..]),
            ("/Clienti/Rossi/a", &WIN[..]),
            ("C:\\Users\\anna\\Documents\\Lavoro\\a", &MAC[..]),
        ] {
            assert_eq!(motivo(p, r), Motivo::FuoriDalleRadici, "{p}");
        }
        assert_eq!(motivo("C:\\..\\..\\Windows", &WIN), Motivo::OltreIlVolume);
        assert_eq!(motivo("/../../etc/passwd", &MAC), Motivo::OltreIlVolume);
        for p in ["a\\b", "../a", "~/Documents/Lavoro", "C:Clienti\\Rossi\\a", "\\Clienti\\Rossi\\a", "Rossi"] {
            assert_eq!(motivo(p, &WIN), Motivo::NonAssoluto, "{p}");
        }
    }

    #[test]
    fn casi_19_23_dispositivi_e_nomi_windows() {
        for p in ["\\\\?\\C:\\Clienti\\Rossi\\a", "\\\\.\\PhysicalDrive0", "\\\\?\\UNC\\NAS\\Clienti\\a", "//?/C:/Clienti/Rossi/a"] {
            assert_eq!(motivo(p, &WIN), Motivo::PrefissoDispositivo, "{p}");
        }
        for n in ["a.txt:segreto", "a*.txt", "CON", "nul", "COM1.txt", "lpt3", "a.", "a ", "...\\a"] {
            assert_eq!(motivo(&format!("C:\\Clienti\\Rossi\\{n}"), &WIN), Motivo::ComponenteNonAmmesso, "{n}");
        }
        assert_eq!(motivo("C:\\CLIENT~1\\ROSSI\\a", &WIN), Motivo::NomeBreve);
        assert_eq!(motivo("C:\\Clienti\\Rossi\\FILEGR~1.TXT", &WIN), Motivo::NomeBreve);
    }

    #[test]
    fn casi_25_28_36_39_collegamenti() {
        let l = [("/Users/anna/Documents/Lavoro/esterno", "/Volumes/Altro/dati")];
        for p in ["/Users/anna/Documents/Lavoro/esterno/a.txt", "/Users/anna/Documents/Lavoro/esterno/../x"] {
            assert_eq!(con(p, &MAC, &l), Err(Motivo::FuoriDalleRadici), "{p}");
        }
        let l = [("/Users/anna/Scorciatoia", "/Users/anna/Documents/Lavoro/prog")];
        assert_eq!(con("/Users/anna/Scorciatoia/a.txt", &MAC, &l).unwrap(), "/Users/anna/Documents/Lavoro/prog/a.txt");
        assert!(con("/Users/anna/Scorciatoia/../Altro", &MAC, &l).is_err());
        let ciclo = [("/a/b/x", "/a/b/y"), ("/a/b/y", "/a/b/x")];
        assert_eq!(con("/a/b/x/f", &["/a/b"], &ciclo), Err(Motivo::CollegamentiCiclici));
        let doppio = [("/r/dentro/x", "/r/dentro/y/z"), ("/r/dentro/y", "/etc")];
        assert_eq!(con("/r/dentro/x/f", &["/r/dentro"], &doppio), Err(Motivo::FuoriDalleRadici));
        let l = [("C:\\Fuori\\l", "C:\\R\\sub")];
        assert!(con("C:\\Fuori\\l\\a", &["C:\\R"], &l).is_ok());
        assert_eq!(con("C:\\Fuori\\l\\..\\segreto", &["C:\\R"], &l), Err(Motivo::FuoriDalleRadici));
    }

    #[test]
    fn collegamenti_relativi_e_verso_la_rete() {
        assert!(con("/r/a/l/f", &["/r/a"], &[("/r/a/l", "sotto/./x")]).is_ok());
        assert_eq!(con("/r/a/l/f", &["/r/a"], &[("/r/a/l", "../b")]), Err(Motivo::FuoriDalleRadici));
        for (bersaglio, m) in [
            ("\\\\evil\\share", Motivo::Unc),
            ("\\\\?\\UNC\\evil\\share", Motivo::PrefissoDispositivo),
            ("\\\\?\\Volume{1234}\\", Motivo::PrefissoDispositivo),
            ("\\??\\UNC\\evil\\share", Motivo::NonAssoluto),
            ("D:relativo", Motivo::NonAssoluto),
            ("\\\\?\\C:\\Windows", Motivo::FuoriDalleRadici),
            ("..\\..\\Windows", Motivo::FuoriDalleRadici),
        ] {
            assert_eq!(con("C:\\Clienti\\Rossi\\l\\a", &WIN, &[("C:\\Clienti\\Rossi\\l", bersaglio)]), Err(m), "{bersaglio}");
        }
        assert!(con("C:\\Clienti\\Rossi\\l\\a", &WIN, &[("C:\\Clienti\\Rossi\\l", "\\\\?\\D:\\Archivio\\x")]).is_ok());
    }

    #[test]
    fn casi_29_33_35_default_deny_e_unicode() {
        assert_eq!(motivo("C:\\a", &[]), Motivo::NessunaRadice);
        for (p, r) in [("C:\\a", "C:\\"), ("/etc/passwd", "/"), ("/x/a", "relativa/x"), ("/x/a", "/x/..")] {
            assert_eq!(motivo(p, &[r]), Motivo::NessunaRadice, "{r}");
        }
        assert_eq!(motivo("", &WIN), Motivo::VuotoOTroppoLungo);
        assert_eq!(motivo(&format!("C:\\Clienti\\Rossi\\{}", "a".repeat(5000)), &WIN), Motivo::VuotoOTroppoLungo);
        assert_eq!(motivo(&format!("C:\\Clienti\\Rossi\\{}", "a".repeat(300)), &WIN), Motivo::ComponenteNonAmmesso);
        for n in ["a\u{0}.txt", "a\nb", "\u{ff0e}\u{ff0e}\\a", "a\u{202e}txt.exe", "a\u{200b}"] {
            assert_eq!(motivo(&format!("C:\\Clienti\\Rossi\\{n}"), &WIN), Motivo::CarattereNonAmmesso, "{n:?}");
        }
        for n in ["\u{2215}..\u{2215}x", "/a\\..\\..\\b"] {
            assert_eq!(motivo(&format!("/Users/anna/Documents/Lavoro{n}"), &MAC), Motivo::CarattereNonAmmesso, "{n:?}");
        }
        for n in ["\u{212a}iss", "K\u{131}ss", "Ki\u{17f}s", "\u{ff2b}iss"] {
            assert_eq!(motivo(&format!("C:\\Clienti\\{n}\\a"), &["C:\\Clienti\\Kiss"]), Motivo::FuoriDalleRadici, "{n}");
        }
        assert_eq!(motivo("C:\\Citta\u{300}\\a", &["C:\\Citt\u{e0}"]), Motivo::FuoriDalleRadici);
    }

    #[test]
    fn file_sensibili_anche_dentro_le_radici() {
        for n in [".env", ".ENV.local", ".ssh/config", "id_rsa", "ID_ED25519.pub", "a.PEM", "b.key", "c.kdbx", ".git/config", "Keychains/x", ".npmrc"] {
            assert_eq!(motivo(&format!("/Users/anna/Documents/Lavoro/{n}"), &MAC), Motivo::FileSensibile, "{n}");
        }
        assert_eq!(motivo("/Users/anna/.ssh/x", &["/Users/anna/.ssh"]), Motivo::FileSensibile);
        for n in ["ambiente.env.txt", "chiave.txt", "gitignore"] {
            assert!(prova(&format!("/Users/anna/Documents/Lavoro/{n}"), &MAC).is_ok(), "{n}");
        }
        // Il nome del collegamento e quello del bersaglio contano entrambi.
        assert_eq!(con("/r/note.txt", &["/r"], &[("/r/note.txt", "/r/.env")]), Err(Motivo::FileSensibile));
        assert_eq!(con("/r/.env", &["/r"], &[("/r/.env", "/r/note.txt")]), Err(Motivo::FileSensibile));
    }

    #[test]
    fn radici_solo_dal_consenso() {
        assert_eq!(dal_consenso(r#"{"decisione":"accetta","radici":["/a/b","C:\\x"]}"#), ["/a/b", "C:\\x"]);
        for corpo in ["", "[]", r#"{"decisione":"accetta"}"#, r#"{"radici":"/a"}"#, r#"{"radici":["/a",5]}"#] {
            assert!(dal_consenso(corpo).is_empty(), "{corpo}");
        }
        let troppe = serde_json::json!({ "radici": vec!["/a/b"; RADICI_MASSIME + 1] }).to_string();
        assert!(dal_consenso(&troppe).is_empty());
    }

    /// Il disco vero: file, cartelle e collegamenti in una cartella temporanea.
    #[cfg(unix)]
    #[test]
    fn disco_vero_con_collegamenti() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("is-assist-percorsi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("dentro/sotto")).unwrap();
        std::fs::create_dir_all(base.join("fuori")).unwrap();
        std::fs::write(base.join("dentro/a.txt"), "a").unwrap();
        std::fs::write(base.join("dentro/.env"), "x").unwrap();
        std::fs::write(base.join("fuori/segreto.txt"), "s").unwrap();
        symlink(base.join("fuori"), base.join("dentro/cartella")).unwrap();
        symlink("../fuori/segreto.txt", base.join("dentro/file")).unwrap();
        symlink("a.txt", base.join("dentro/buono")).unwrap();
        symlink(".env", base.join("dentro/innocuo.txt")).unwrap();
        symlink("giro", base.join("dentro/giro")).unwrap();

        let id = -1019;
        let p = |n: &str| base.join(n).to_str().unwrap().to_owned();
        assert_eq!(controlla(id, &p("dentro/a.txt"), Uso::Scarica), Err(Motivo::NessunaRadice));
        consenti(id, vec![p("dentro")]);
        let reale = std::fs::canonicalize(base.join("dentro")).unwrap();
        let reale = |n: &str| reale.join(n).to_str().unwrap().to_owned();
        assert_eq!(controlla(id, &p("dentro/a.txt"), Uso::Scarica), Ok(reale("a.txt")));
        assert_eq!(controlla(id, &p("dentro/buono"), Uso::Scarica), Ok(reale("a.txt")));
        assert_eq!(controlla(id, &p("dentro/sotto"), Uso::Elenca), Ok(reale("sotto")));
        assert!(controlla(id, &p("dentro"), Uso::Elenca).is_ok());
        for (n, uso, m) in [
            ("dentro/cartella", Uso::Elenca, Motivo::FuoriDalleRadici),
            ("dentro/cartella/segreto.txt", Uso::Scarica, Motivo::FuoriDalleRadici),
            ("dentro/file", Uso::Scarica, Motivo::FuoriDalleRadici),
            ("dentro/../fuori/segreto.txt", Uso::Scarica, Motivo::FuoriDalleRadici),
            ("dentro/cartella/../dentro/a.txt", Uso::Scarica, Motivo::NonLeggibile),
            ("dentro/.env", Uso::Scarica, Motivo::FileSensibile),
            ("dentro/innocuo.txt", Uso::Scarica, Motivo::FileSensibile),
            ("dentro/giro", Uso::Scarica, Motivo::CollegamentiCiclici),
            ("dentro/manca.txt", Uso::Scarica, Motivo::NonLeggibile),
            // Mai una cartella intera, mai «elencare» un file.
            ("dentro/sotto", Uso::Scarica, Motivo::TipoNonAmmesso),
            ("dentro/a.txt", Uso::Elenca, Motivo::TipoNonAmmesso),
        ] {
            assert_eq!(controlla(id, &p(n), uso), Err(m), "{n}");
        }
        // Il consenso vale per il suo collegamento e finisce con lui.
        assert_eq!(controlla(id - 1, &p("dentro/a.txt"), Uso::Scarica), Err(Motivo::NessunaRadice));
        dimentica(id);
        assert_eq!(controlla(id, &p("dentro/a.txt"), Uso::Scarica), Err(Motivo::NessunaRadice));
        // Un collegamento come radice vale per il suo bersaglio.
        consenti(id, vec![p("dentro/cartella")]);
        assert!(controlla(id, &p("fuori/segreto.txt"), Uso::Scarica).is_ok());
        assert_eq!(controlla(id, &p("dentro/a.txt"), Uso::Scarica), Err(Motivo::FuoriDalleRadici));
        dimentica(id);
        let _ = std::fs::remove_dir_all(&base);
    }
}
