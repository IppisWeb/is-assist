//! IS Assist (IppisWeb): lo stop locale e l'indicatore sempre visibile (P10-18).
//!
//! Chi sta davanti al computer deve poter fermare tutto da solo, senza rete e senza
//! chiedere a nessuno. Tre modi, stesso effetto:
//! - la scorciatoia Ctrl+Alt+Maiusc+S (sul Mac Control+Opzione+Maiusc+S);
//! - il pulsante «Ferma subito» accanto a «Il tecnico sta facendo: ...», nella finestra di
//!   IS Assist, che scrive il file `is-assist-stop.json` nella cartella temporanea;
//! - la voce «Ferma l'assistenza» nel menu dell'icona in barra (stesso file).
//!
//! Lo stop chiude tutti i collegamenti aperti, interrompe il controllo in corso
//! (`is_assist_azioni.rs`) e dimentica le credenziali di sessione tenute in memoria: chi era
//! collegato non rientra da solo, serve un nuovo «Accetta» (o la password permanente, se quel
//! computer ne ha una).
//!
//! L'indicatore e' lo stesso file `is-assist-azione.json` dei controlli del tecnico: con
//! questa modalita' accesa resta per tutta la durata del collegamento, non solo durante
//! un controllo, e l'icona in barra non si puo' nascondere.
//!
//! Sul computer del cliente e' spento di serie: si accende con `IS_ASSIST_STOP_LOCALE=1`.
//! Senza, il motore si comporta come prima. Chiunque possa scrivere nella cartella
//! temporanea puo' solo FERMARE l'assistenza, mai avviarla.

use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, MutexGuard,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Il file letto dalla finestra di IS Assist (stessa cartella temporanea per lo stesso utente).
pub const FILE_AVVISO: &str = "is-assist-azione.json";
/// Il file che chiede lo stop: conta che ci sia, non cosa contiene.
pub const FILE_STOP: &str = "is-assist-stop.json";
/// Quello che legge il cliente quando c'e' un collegamento ma nessun controllo in corso.
const ETICHETTA_COLLEGATO: &str = "collegato a questo computer";
/// Ogni quanto si guardano tasti e file: lo stop deve sembrare immediato.
pub const PASSO: Duration = Duration::from_millis(100);
/// Ogni quanto si riscrive l'avviso: la finestra ignora quelli rimasti da un arresto brusco.
const BATTITO: Duration = Duration::from_secs(20);

/// Vero solo con `IS_ASSIST_STOP_LOCALE=1`.
pub fn attivo() -> bool {
    std::env::var("IS_ASSIST_STOP_LOCALE").map_or(false, |v| v == "1")
}

fn blocca<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Conta gli stop. Chi comincia un lavoro prende il numero (`segno`) e lo confronta
/// durante il lavoro: se e' cambiato, qualcuno ha fermato e il lavoro si interrompe.
pub struct Interruttore(AtomicU64);

impl Interruttore {
    pub const fn nuovo() -> Self {
        Interruttore(AtomicU64::new(0))
    }
    pub fn segno(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
    pub fn ferma(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    pub fn fermato_da(&self, segno: u64) -> bool {
        self.segno() != segno
    }
}

/// Lo stop di questo computer (lato cliente).
pub static STOP: Interruttore = Interruttore::nuovo();

/// La scorciatoia scatta una volta per pressione: tenerla premuta non ripete lo stop.
#[derive(Default)]
pub struct Scorciatoia {
    era_premuta: bool,
}

impl Scorciatoia {
    pub fn scatta(&mut self, premuta: bool) -> bool {
        let scatta = premuta && !self.era_premuta;
        self.era_premuta = premuta;
        scatta
    }
}

/// Ctrl+Alt+Maiusc+S premuti adesso, in qualunque programma.
#[cfg(target_os = "macos")]
pub fn tasti_premuti() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(stato: i32, tasto: u16) -> bool;
    }
    // Stato hardware (1). Tasti: Control 59/62, Opzione 58/61, Maiusc 56/60, S 1.
    let giu = |t: u16| unsafe { CGEventSourceKeyState(1, t) };
    giu(1) && (giu(59) || giu(62)) && (giu(58) || giu(61)) && (giu(56) || giu(60))
}

#[cfg(windows)]
pub fn tasti_premuti() -> bool {
    use winapi::um::winuser::{GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
    // Il bit alto = premuto adesso.
    let giu = |t: i32| unsafe { GetAsyncKeyState(t) } < 0;
    giu(b'S' as i32) && giu(VK_CONTROL) && giu(VK_MENU) && giu(VK_SHIFT)
}

/// Su Linux restano il pulsante e il menu.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn tasti_premuti() -> bool {
    false
}

/// Chiede lo stop a un altro processo (finestra, icona in barra, `is-assist-agente ferma`).
pub fn chiedi_stop(cartella: &Path) -> std::io::Result<()> {
    std::fs::write(cartella.join(FILE_STOP), "{}")
}

/// Si accorge di una richiesta di stop NUOVA: quella rimasta da prima non conta. Il file non
/// si cancella, cosi' lo vedono tutti i processi in ascolto (piu' `is-assist-agente` insieme).
pub struct Richieste {
    file: PathBuf,
    vista: Option<SystemTime>,
}

impl Richieste {
    pub fn da_ora(cartella: &Path) -> Self {
        let file = cartella.join(FILE_STOP);
        let vista = Self::ultima(&file);
        Richieste { file, vista }
    }
    fn ultima(file: &Path) -> Option<SystemTime> {
        std::fs::symlink_metadata(file).and_then(|m| m.modified()).ok()
    }
    pub fn nuova(&mut self) -> bool {
        let ora = Self::ultima(&self.file);
        let nuova = ora.is_some() && ora != self.vista;
        self.vista = ora;
        nuova
    }
}

fn adesso() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Controllo {
    etichetta: String,
    sola_lettura: bool,
    dal: u64,
}

/// Cosa mostra l'indicatore: i collegamenti aperti e l'eventuale controllo in corso.
#[derive(Default)]
struct Indicatore {
    /// Da quando c'e' almeno un collegamento (solo a modalita' accesa).
    collegato_dal: Option<u64>,
    controllo: Option<Controllo>,
}

impl Indicatore {
    /// Il contenuto del file, o `None` se non c'e' niente da mostrare.
    fn corpo(&self, ora: u64) -> Option<String> {
        let mut v = match (&self.controllo, self.collegato_dal) {
            (Some(c), _) => json!({ "azione": c.etichetta, "dal": c.dal, "sola_lettura": c.sola_lettura }),
            (None, Some(dal)) => json!({ "azione": ETICHETTA_COLLEGATO, "dal": dal, "sola_lettura": false }),
            (None, None) => return None,
        };
        if self.collegato_dal.is_some() {
            // Con lo stop acceso la finestra mostra «Ferma subito» e controlla che il motore sia vivo.
            v["fermabile"] = json!(true);
            v["vivo"] = json!(ora);
        }
        Some(v.to_string())
    }

    fn scrivi(&self, cartella: &Path) {
        let file = cartella.join(FILE_AVVISO);
        match self.corpo(adesso()) {
            Some(corpo) => {
                // Prima accanto, poi al suo posto: la finestra non legge mai un file a meta'.
                let bozza = cartella.join(format!("{FILE_AVVISO}.tmp"));
                if std::fs::write(&bozza, &corpo).is_err() || std::fs::rename(&bozza, &file).is_err() {
                    let _ = std::fs::write(&file, corpo);
                }
            }
            None => {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

static INDICATORE: Mutex<Indicatore> = Mutex::new(Indicatore { collegato_dal: None, controllo: None });

fn cartella() -> PathBuf {
    std::env::temp_dir()
}

/// L'avviso di un controllo del tecnico: sparisce a fine controllo, anche se va storto.
pub struct AvvisoControllo;

impl AvvisoControllo {
    pub fn mostra(etichetta: String, sola_lettura: bool) -> AvvisoControllo {
        let mut i = blocca(&INDICATORE);
        i.controllo = Some(Controllo { etichetta, sola_lettura, dal: adesso() });
        i.scrivi(&cartella());
        AvvisoControllo
    }
}

impl Drop for AvvisoControllo {
    fn drop(&mut self) {
        let mut i = blocca(&INDICATORE);
        i.controllo = None;
        // Se il collegamento e' ancora aperto l'indicatore resta, con la sua etichetta.
        i.scrivi(&cartella());
    }
}

/// La guardia: gira finche' `aperto` e' vero e chiama `ferma` a ogni stop, da tasti o da file.
pub fn guardia(mut richieste: Richieste, tasti: impl Fn() -> bool, aperto: impl Fn() -> bool, mut battito: impl FnMut(), mut ferma: impl FnMut()) {
    // Se i tasti sono gia' giu' quando si comincia, contano dalla prossima pressione.
    let mut scorciatoia = Scorciatoia { era_premuta: tasti() };
    let mut ultimo = Instant::now();
    while aperto() {
        // Si leggono sempre tutti e due: arrivati insieme fanno uno stop solo.
        let da_tasti = scorciatoia.scatta(tasti());
        let da_file = richieste.nuova();
        if da_tasti || da_file {
            ferma();
        }
        if ultimo.elapsed() >= BATTITO {
            ultimo = Instant::now();
            battito();
        }
        std::thread::sleep(PASSO);
    }
}

/// Il server lo dice a ogni collegamento accettato o chiuso. `chiudi` chiude tutti i
/// collegamenti e dimentica le loro credenziali. Si conta a indicatore bloccato: due
/// collegamenti che si aprono e si chiudono insieme non lasciano un conto vecchio.
pub fn collegamenti_cambiati(quanti: impl FnOnce() -> usize, chiudi: fn()) {
    if !attivo() {
        return;
    }
    let mut i = blocca(&INDICATORE);
    match (quanti() > 0, i.collegato_dal.is_some()) {
        (true, false) => {
            // Prima si guarda il file, poi si mostra «Ferma subito»: nessuna pressione va persa.
            let richieste = Richieste::da_ora(&cartella());
            i.collegato_dal = Some(adesso());
            i.scrivi(&cartella());
            drop(i);
            avvia_guardia(richieste, chiudi);
        }
        (false, true) => {
            i.collegato_dal = None;
            i.scrivi(&cartella());
        }
        _ => {}
    }
}

/// Vero se il tecnico puo' far partire un controllo: a modalita' accesa solo con un
/// collegamento aperto, quindi mai dopo uno stop finche' non c'e' un nuovo «Accetta».
pub fn controlli_ammessi() -> bool {
    !attivo() || blocca(&INDICATORE).collegato_dal.is_some()
}

/// Una guardia per ogni periodo di collegamento: finisce quando si chiude l'ultimo.
fn avvia_guardia(richieste: Richieste, chiudi: fn()) {
    static PERIODO: AtomicU64 = AtomicU64::new(0);
    let mio = PERIODO.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        guardia(
            richieste,
            tasti_premuti,
            || PERIODO.load(Ordering::SeqCst) == mio && blocca(&INDICATORE).collegato_dal.is_some(),
            || blocca(&INDICATORE).scrivi(&cartella()),
            || {
                hbb_common::log::info!("IS Assist: stop locale");
                STOP.ferma();
                chiudi();
            },
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn cartella_di_prova(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("is-assist-stop-{nome}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn la_scorciatoia_scatta_una_volta_per_pressione() {
        let mut s = Scorciatoia::default();
        let scatti: Vec<bool> = [false, true, true, true, false, true].iter().map(|p| s.scatta(*p)).collect();
        assert_eq!(scatti, [false, true, false, false, false, true]);
    }

    #[test]
    fn l_interruttore_ferma_solo_il_lavoro_gia_cominciato() {
        let i = Interruttore::nuovo();
        let prima = i.segno();
        assert!(!i.fermato_da(prima));
        i.ferma();
        assert!(i.fermato_da(prima));
        // Un lavoro cominciato dopo lo stop non e' fermato.
        assert!(!i.fermato_da(i.segno()));
    }

    #[test]
    fn conta_solo_la_richiesta_nuova_e_la_vedono_tutti() {
        let d = cartella_di_prova("file");
        chiedi_stop(&d).unwrap();
        // Rimasta da prima: non ferma il collegamento nuovo.
        let (mut a, mut b) = (Richieste::da_ora(&d), Richieste::da_ora(&d));
        assert!(!a.nuova() && !b.nuova());
        std::thread::sleep(Duration::from_millis(20));
        chiedi_stop(&d).unwrap();
        assert!(a.nuova() && b.nuova());
        assert!(!a.nuova() && !b.nuova());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Fa girare la guardia finche' non ferma, e conta gli stop.
    fn stop_della_guardia(nome: &str, tasti: bool, file: bool) -> usize {
        let d = cartella_di_prova(nome);
        let (stop, giri, letture) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        let richieste = Richieste::da_ora(&d);
        if file {
            chiedi_stop(&d).unwrap();
        }
        guardia(
            richieste,
            // La prima lettura e' quella d'inizio; poi i tasti restano giu'.
            || letture.fetch_add(1, Ordering::SeqCst) >= 1 && tasti,
            || giri.fetch_add(1, Ordering::SeqCst) < 4,
            || {},
            || {
                stop.fetch_add(1, Ordering::SeqCst);
            },
        );
        let _ = std::fs::remove_dir_all(&d);
        stop.load(Ordering::SeqCst)
    }

    #[test]
    fn la_guardia_ferma_una_volta_da_tasti_da_file_o_da_tutti_e_due() {
        assert_eq!(stop_della_guardia("niente", false, false), 0);
        assert_eq!(stop_della_guardia("tasti", true, false), 1);
        assert_eq!(stop_della_guardia("file", false, true), 1);
        assert_eq!(stop_della_guardia("tutti", true, true), 1);
    }

    #[test]
    fn l_indicatore_resta_per_tutto_il_collegamento() {
        let leggi = |i: &Indicatore| i.corpo(500).map(|c| serde_json::from_str::<serde_json::Value>(&c).unwrap());
        let mut i = Indicatore::default();
        assert!(leggi(&i).is_none());
        i.collegato_dal = Some(100);
        let v = leggi(&i).unwrap();
        assert_eq!((v["azione"].as_str(), v["vivo"].as_u64()), (Some(ETICHETTA_COLLEGATO), Some(500)));
        assert_eq!((&v["fermabile"], &v["sola_lettura"]), (&json!(true), &json!(false)));
        i.controllo = Some(Controllo { etichetta: "Analisi del disco".to_owned(), sola_lettura: true, dal: 200 });
        assert_eq!(leggi(&i).unwrap()["azione"], "Analisi del disco");
        // Finito il controllo l'indicatore non sparisce: il tecnico e' ancora collegato.
        i.controllo = None;
        assert_eq!(leggi(&i).unwrap()["azione"], ETICHETTA_COLLEGATO);
        i.collegato_dal = None;
        assert!(leggi(&i).is_none());
    }

    #[test]
    fn a_modalita_spenta_niente_stop_nell_avviso() {
        let i = Indicatore { collegato_dal: None, controllo: Some(Controllo { etichetta: "Inventario del computer".to_owned(), sola_lettura: true, dal: 7 }) };
        let v: serde_json::Value = serde_json::from_str(&i.corpo(500).unwrap()).unwrap();
        assert_eq!(v, json!({ "azione": "Inventario del computer", "dal": 7, "sola_lettura": true }));
    }

    #[test]
    fn l_avviso_su_disco_compare_e_sparisce() {
        let d = cartella_di_prova("avviso");
        let mut i = Indicatore { collegato_dal: Some(1), controllo: None };
        i.scrivi(&d);
        assert!(std::fs::read_to_string(d.join(FILE_AVVISO)).unwrap().contains(ETICHETTA_COLLEGATO));
        i.collegato_dal = None;
        i.scrivi(&d);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
