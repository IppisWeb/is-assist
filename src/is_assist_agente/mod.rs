//! IS Assist per Claude (8/12/2026): vedere e guidare lo schermo di un cliente da
//! riga di comando, SENZA finestra e solo dopo il suo «Accetta».
//!
//! Il programma e' `is-assist-agente` (`src/is_assist_agente_main.rs`) e ha due modi:
//! - `mcp`: server MCP su stdio, per Claude Code (strumenti con nomi italiani);
//! - `demone`: la stessa cosa su `127.0.0.1` con un segreto locale, per prove a mano (curl).
//!
//! Il collegamento e' la sessione normale di IS Assist verso `assist.ippisweb.com`
//! con la nostra chiave: il cliente vede la richiesta «Accetta» e senza il suo clic
//! non passa niente. Ogni comando resta nel registro `agente.log` accanto ai file scaricati.
//!
//! Con `IS_ASSIST_ELENCO_CHIUSO=1` (spenta di serie) ogni comando, da qualunque parte
//! arrivi, passa dall'elenco chiuso di IS Hub (`elenco_chiuso.rs`, P10-17) e resta a secco:
//! fuori elenco si rifiuta, in elenco si descrive senza eseguirlo. `elenco` e `verifica`
//! leggono lo schema e controllano comandi senza collegarsi a niente.
//!
//! Con `IS_ASSIST_LIMITI=1` (spenta di serie) valgono i limiti di `limiti.rs` (P10-20):
//! schermate solo dentro la finestra autorizzata, nessun comando ripetuto a rete caduta,
//! chiusura da sola quando il computer del cliente non da' piu' segnali.

mod comandi;
mod condiviso;
mod elenco_chiuso;
mod fronte;
mod limiti;
mod sessione;

use crate::is_assist_stop::{self, Interruttore};
use comandi::*;
use hbb_common::rendezvous_proto::ConnType;
use limiti::{Esito, Limiti, Rettangolo};
use serde_json::{json, Value};
use sessione::Collegamento;
#[cfg(test)]
use sessione::Fotogramma;
use std::{
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// Dopo tanto tempo senza comandi il collegamento si chiude da solo.
pub(crate) const INATTIVITA_MAX: Duration = Duration::from_secs(30 * 60);
const ATTESA_ACCETTA: Duration = Duration::from_secs(120);
const INTERROTTO: &str = "Comando interrotto: il collegamento e' stato chiuso.";
const FERMATO: &str = "Fermato da chi sta al computer (stop locale). Nessun comando parte piu': non riprovare, per ripartire una persona deve riavviare is-assist-agente.";

pub(crate) struct Risposta {
    pub testo: String,
    pub immagine: Option<Vec<u8>>,
}

impl Risposta {
    fn testo(t: impl Into<String>) -> Self {
        Risposta { testo: t.into(), immagine: None }
    }
}

pub(crate) struct Agente {
    dati: PathBuf,
    desk: Mutex<Option<Arc<Collegamento>>>,
    file: Mutex<Option<Arc<Collegamento>>>,
    ultimo_uso: Mutex<Instant>,
    lavoro: AtomicI32,
    /// Conta le interruzioni: un comando cominciato prima di una di queste non va avanti.
    stop: Interruttore,
    /// Dopo lo stop locale resta fermo finche' una persona non riavvia il programma.
    fermato: AtomicBool,
    /// Un comando alla volta: lo schermo del cliente e' uno solo.
    uno_alla_volta: Mutex<()>,
    /// La modalita' a elenco chiuso e a secco (P10-17): `None` = spenta (di serie).
    elenco_chiuso: Option<elenco_chiuso::ElencoChiuso>,
    /// Schermate minimizzate, chiavi e battito (P10-20): `None` = spenti (di serie).
    limiti: Option<Limiti>,
}

/// La cartella dei dati dell'agente (registro e file scaricati), fuori dal repo.
pub(crate) fn cartella_dati() -> PathBuf {
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".to_owned());
    #[cfg(target_os = "macos")]
    let base = PathBuf::from(home).join("Library/Application Support/IS-Assist-Agente");
    #[cfg(not(target_os = "macos"))]
    let base = PathBuf::from(home).join(".is-assist-agente");
    base
}

fn testo_di<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(|x| x.as_str())
}
fn numero_di(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|s| s.trim().parse().ok())))
}

impl Agente {
    pub fn nuovo() -> Arc<Agente> {
        let dati = cartella_dati();
        let _ = std::fs::create_dir_all(&dati);
        Arc::new(Agente {
            limiti: Limiti::da_ambiente(),
            ..Self::con(dati, elenco_chiuso::ElencoChiuso::da_ambiente())
        })
    }

    fn con(dati: PathBuf, elenco_chiuso: Option<elenco_chiuso::ElencoChiuso>) -> Agente {
        Agente {
            dati,
            desk: Mutex::new(None),
            file: Mutex::new(None),
            ultimo_uso: Mutex::new(Instant::now()),
            lavoro: AtomicI32::new(1000),
            stop: Interruttore::nuovo(),
            fermato: AtomicBool::new(false),
            uno_alla_volta: Mutex::new(()),
            elenco_chiuso,
            limiti: None,
        }
    }

    fn registra(&self, riga: &str) {
        let ora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dati.join("agente.log")) {
            let pulita: String = riga.chars().filter(|c| !c.is_control()).take(400).collect();
            let _ = writeln!(f, "{ora} {pulita}");
        }
    }

    fn collegamento(&self) -> Result<Arc<Collegamento>, String> {
        let g = self.desk.lock().unwrap();
        match g.as_ref() {
            Some(c) if c.vivo() => Ok(c.clone()),
            Some(_) => Err("Il collegamento e' chiuso (il cliente l'ha chiuso o e' caduta la rete). Usa «connetti» di nuovo.".to_owned()),
            None => Err("Non c'e' nessun collegamento: usa prima «connetti» con l'ID del cliente.".to_owned()),
        }
    }

    /// Chiude i collegamenti fermi da troppo. Chiamata dal ciclo dei fronti.
    pub fn controlla_inattivita(&self) {
        if self.ultimo_uso.lock().unwrap().elapsed() > INATTIVITA_MAX {
            let aperto = self.desk.lock().unwrap().is_some() || self.file.lock().unwrap().is_some();
            if aperto {
                self.registra("chiusura per inattivita'");
                self.chiudi_tutto();
            }
        }
    }

    /// Chiude da solo quando il computer del cliente non da' segnali da troppo. Interrompe anche
    /// il comando in corso e non si ricollega: per ripartire serve un altro «Accetta».
    pub fn controlla_battito(&self) {
        let Some(l) = &self.limiti else { return };
        let muto = [&self.desk, &self.file].iter().any(|posto| {
            let c = posto.lock().unwrap().clone();
            c.map_or(false, |c| c.c.muto_da(l.battito_max))
        });
        if muto {
            self.registra("chiusura: nessun segnale dal computer del cliente");
            self.termina();
        }
    }

    fn chiudi_tutto(&self) {
        for slot in [&self.desk, &self.file] {
            if let Some(c) = slot.lock().unwrap().take() {
                c.chiudi();
            }
        }
    }

    /// Chiude subito, anche con un comando in corso: non aspetta il turno (`uno_alla_volta`).
    pub fn termina(&self) {
        // Prima il segno, poi la chiusura: un collegamento che si sta aprendo proprio adesso
        // o viene chiuso qui, o vede il segno cambiato e si chiude da solo (`apri`).
        self.stop.ferma();
        self.chiudi_tutto();
    }

    /// Lo stop locale: chiude tutto, dimentica le credenziali e non accetta altri comandi.
    pub fn ferma(&self) {
        self.fermato.store(true, Ordering::SeqCst);
        self.termina();
        self.registra("stop locale");
    }

    /// Perche' un comando cominciato al segno `segno` non puo' andare avanti.
    fn interrotto(&self, segno: u64) -> Option<String> {
        if self.fermato.load(Ordering::SeqCst) {
            Some(FERMATO.to_owned())
        } else if self.stop.fermato_da(segno) {
            Some(INTERROTTO.to_owned())
        } else {
            None
        }
    }

    /// Apre un collegamento e lo mette al suo posto; se intanto e' arrivato uno stop lo richiude.
    fn apri(&self, posto: &Mutex<Option<Arc<Collegamento>>>, id: &str, tipo: ConnType, segno: u64) -> Result<Arc<Collegamento>, String> {
        let c = Arc::new(Collegamento::apri(id, tipo));
        *posto.lock().unwrap() = Some(c.clone());
        let esito = match self.interrotto(segno) {
            Some(e) => Err(e),
            None => c.attendi_accetta(ATTESA_ACCETTA),
        };
        if let Err(e) = esito {
            posto.lock().unwrap().take();
            c.chiudi();
            return Err(e);
        }
        Ok(c)
    }

    /// Un comando (JSON `{"comando": "...", ...}`).
    pub fn esegui(&self, v: &Value) -> Result<Risposta, String> {
        let segno = self.stop.segno();
        if self.elenco_chiuso.is_none() && testo_di(v, "comando") == Some("termina") {
            self.registra("termina");
            self.termina();
            return Ok(Risposta::testo("Collegamento chiuso."));
        }
        let _una = self.uno_alla_volta.lock().unwrap_or_else(|e| e.into_inner());
        // Uno stop arrivato mentre il comando era in coda vale anche per lui.
        if let Some(e) = self.interrotto(segno) {
            return Err(e);
        }
        *self.ultimo_uso.lock().unwrap() = Instant::now();
        let comando = testo_di(v, "comando").unwrap_or_default().to_owned();
        let sintesi = match comando.as_str() {
            // A elenco chiuso nel registro va solo il nome: un comando rifiutato puo' contenere di tutto.
            _ if self.elenco_chiuso.is_some() => format!("a secco: {}", elenco_chiuso::nome_per_registro(v)),
            "scrivi" => "scrivi [testo non registrato]".to_owned(),
            _ if self.limiti.is_some() => format!("nei limiti: {}", elenco_chiuso::nome_per_registro(v)),
            _ => format!("{} {}", comando, v.to_string().chars().take(200).collect::<String>()),
        };
        self.registra(&sintesi);
        // A elenco chiuso niente arriva a `esegui_comando`: ne' i comandi fuori elenco
        // (anche se li ordina il server) ne' quelli in elenco, che restano a secco.
        let r = match (&self.elenco_chiuso, &self.limiti) {
            (Some(elenco), _) => elenco.a_secco(v).map(Risposta::testo),
            (None, Some(l)) => self.esegui_una_volta(l, &comando, v, segno),
            (None, None) => self.esegui_comando(&comando, v, segno),
        };
        // Fermato a meta': quello che il comando ha in mano (anche una schermata) non esce.
        let r = match self.interrotto(segno) {
            Some(e) => Err(match r {
                Err(r) if r == limiti::INCERTO => format!("{e} {r}"),
                _ => e,
            }),
            None => r,
        };
        if let Err(e) = &r {
            self.registra(&format!("errore: {e}"));
        }
        r
    }

    /// Nei limiti: il comando parte solo se la sua chiave e' nuova, e l'esito resta segnato.
    fn esegui_una_volta(&self, l: &Limiti, comando: &str, v: &Value, segno: u64) -> Result<Risposta, String> {
        let chiave = if limiti::serve_chiave(comando) { Some(l.prenota(v)?) } else { None };
        let r = match comando {
            c if limiti::agisce(c) => self.agisci(l, comando, v, segno),
            "schermata" => self.schermata_minima(l, v),
            "connetti" => {
                l.nuovo_collegamento(None);
                let r = self.esegui_comando(comando, v, segno);
                if r.is_ok() {
                    l.nuovo_collegamento(testo_di(v, "finestra"));
                }
                r
            }
            _ => self.esegui_comando(comando, v, segno),
        };
        if let Some(k) = chiave {
            l.concludi(&k, match &r {
                Ok(_) => Esito::Riuscito,
                Err(e) if e == limiti::INCERTO => Esito::Incerto,
                Err(_) => Esito::Fallito,
            });
        }
        r
    }

    /// Mouse e tastiera: partono solo a rete viva e riescono solo se dopo la rete e' ancora viva.
    fn agisci(&self, l: &Limiti, comando: &str, v: &Value, segno: u64) -> Result<Risposta, String> {
        let c = self.collegamento()?;
        if c.c.muto_da(l.segnale_recente) {
            return Err(limiti::RETE_FERMA.to_owned());
        }
        let mut v = v.clone();
        if matches!(comando, "clic" | "scorri") {
            let corrente = c.c.blocca().corrente;
            let (x, y) = l.punto(corrente, numero_di(&v, "x"), numero_di(&v, "y"))?;
            v["x"] = json!(x);
            v["y"] = json!(y);
        }
        // Un errore qui e' un comando sbagliato, trovato prima di mandare qualcosa.
        let r = self.esegui_comando(comando, &v, segno)?;
        // Il segnale dice che la rete regge, non che il comando ha avuto effetto.
        if c.c.segnale_dopo(Instant::now(), l.attesa_conferma) {
            Ok(r)
        } else {
            Err(limiti::INCERTO.to_owned())
        }
    }

    /// Solo la regione chiesta, dentro la finestra autorizzata e con le aree coperte. Niente su disco.
    fn schermata_minima(&self, l: &Limiti, v: &Value) -> Result<Risposta, String> {
        let c = self.collegamento()?;
        let i = l.valuta_schermata(v, Instant::now())?;
        // Solo un'immagine di adesso: l'elenco delle finestre vale per adesso.
        c.c.blocca().fotogrammi.clear();
        let preso = c.fotogramma(v.get("schermo").and_then(Value::as_u64).map(|n| n as usize));
        let schermi = {
            let mut s = c.c.blocca();
            s.fotogrammi.clear();
            s.schermi.clone()
        };
        let (n, f) = preso?;
        let Some(d) = schermi.get(n).filter(|d| (d.2 as usize, d.3 as usize) == (f.w, f.h)) else {
            return Err("Schermata rifiutata: la misura dello schermo non torna.".to_owned());
        };
        let regione = Rettangolo { x: i.regione.x - d.0 as i64, y: i.regione.y - d.1 as i64, ..i.regione };
        let tagliata = limiti::taglia_e_copri(&f.rgba, f.w, f.h, &regione, &i.oscura)?;
        let (w, h) = (regione.l as u32, regione.a as u32);
        let png = codifica_png(&tagliata, w, h, w, h)?;
        c.scala.lock().unwrap().insert(n, 1.0);
        l.consegnata(n, regione, i.oscura);
        Ok(Risposta {
            testo: format!("Schermo {n}: finestra autorizzata, immagine {w}x{h}. Le coordinate di clic e scorri sono quelle di questa immagine."),
            immagine: Some(png),
        })
    }

    fn esegui_comando(&self, comando: &str, v: &Value, segno: u64) -> Result<Risposta, String> {
        match comando {
            "connetti" => {
                let id = leggi_id(testo_di(v, "id").unwrap_or_default())?;
                self.chiudi_tutto();
                let c = self.apri(&self.desk, &id, ConnType::DEFAULT_CONN, segno)?;
                let s = c.c.blocca();
                Ok(Risposta::testo(format!(
                    "Collegato a {} ({}). Schermi: {}. Il cliente ha premuto «Accetta»; per chiudere usa «termina».",
                    if s.nome_computer.is_empty() { id.as_str() } else { s.nome_computer.as_str() },
                    s.piattaforma,
                    s.schermi.len().max(1)
                )))
            }
            "stato" => {
                let g = self.desk.lock().unwrap();
                match g.as_ref() {
                    None => Ok(Risposta::testo("Nessun collegamento.")),
                    Some(c) => {
                        let s = c.c.blocca();
                        let schermi: Vec<String> = s.schermi.iter().enumerate().map(|(i, d)| format!("{i}: {}x{} {}", d.2, d.3, d.4)).collect();
                        Ok(Risposta::testo(format!(
                            "Cliente {} · {} · {} · da {} s · schermi [{}] · in uso {}{}",
                            c.id,
                            s.nome_computer,
                            if s.chiuso { "CHIUSO" } else if s.connesso { "collegato" } else if s.attesa_accetta { "in attesa dell'Accetta" } else { "in connessione" },
                            c.inizio.elapsed().as_secs(),
                            schermi.join(", "),
                            s.corrente,
                            s.errore.as_ref().map(|e| format!(" · errore: {e}")).unwrap_or_default()
                        )))
                    }
                }
            }
            "schermata" => {
                let c = self.collegamento()?;
                let schermo = numero_di(v, "schermo").map(|x| x.max(0.0) as usize);
                let larghezza = numero_di(v, "larghezza").map(|x| x.max(0.0) as u32);
                let (n, f) = c.fotogramma(schermo)?;
                let (nw, nh, scala) = dimensioni_uscita(f.w, f.h, larghezza);
                c.scala.lock().unwrap().insert(n, scala);
                let png = codifica_png(&f.rgba, f.w as u32, f.h as u32, nw, nh)?;
                Ok(Risposta {
                    testo: format!(
                        "Schermo {n}: immagine {nw}x{nh} (originale {}x{}). Le coordinate di clic e scorri sono quelle di questa immagine.",
                        f.w, f.h
                    ),
                    immagine: Some(png),
                })
            }
            "clic" => {
                let c = self.collegamento()?;
                let x = numero_di(v, "x").ok_or("Manca x.")?;
                let y = numero_di(v, "y").ok_or("Manca y.")?;
                if x < 0.0 || y < 0.0 || x > 20000.0 || y > 20000.0 {
                    return Err("Coordinate fuori misura.".to_owned());
                }
                let tipo = testo_di(v, "tipo").unwrap_or("sinistro").to_lowercase();
                let (destro, doppio) = match tipo.as_str() {
                    "sinistro" | "" => (false, false),
                    "destro" => (true, false),
                    "doppio" => (false, true),
                    _ => return Err("tipo: sinistro, destro o doppio.".to_owned()),
                };
                c.clic(x, y, destro, doppio);
                Ok(Risposta::testo(format!("Clic {tipo} in ({x:.0}, {y:.0}). Fai una schermata per vedere l'effetto.")))
            }
            "scorri" => {
                let c = self.collegamento()?;
                let d = leggi_direzione(testo_di(v, "direzione").unwrap_or("giu"))?;
                let q = numero_di(v, "quantita").unwrap_or(3.0) as i32;
                c.scorri(numero_di(v, "x"), numero_di(v, "y"), d, q);
                Ok(Risposta::testo(format!("Scorso {:?} di {q}.", d)))
            }
            "scrivi" => {
                let c = self.collegamento()?;
                let t = testo_da_scrivere(testo_di(v, "testo").unwrap_or_default())?;
                c.scrivi(&t);
                Ok(Risposta::testo(format!("Scritti {} caratteri.", t.chars().count())))
            }
            "tasti" => {
                let c = self.collegamento()?;
                let comb = leggi_combinazione(testo_di(v, "combinazione").unwrap_or_default())?;
                c.tasti(&comb);
                Ok(Risposta::testo("Tasti premuti."))
            }
            "elenca_file" => {
                let cartella = percorso_remoto(testo_di(v, "cartella").unwrap_or_default())?;
                let f = self.collegamento_file(segno)?;
                let voci = f.elenca(&cartella)?;
                let mut righe: Vec<String> = voci
                    .iter()
                    .take(500)
                    .map(|(nome, cartella, byte)| if *cartella { format!("[cartella] {nome}") } else { format!("{byte:>12}  {nome}") })
                    .collect();
                if voci.len() > 500 {
                    righe.push(format!("... e altre {} voci", voci.len() - 500));
                }
                Ok(Risposta::testo(if righe.is_empty() { "Cartella vuota.".to_owned() } else { righe.join("\n") }))
            }
            "scarica_file" => {
                let remoto = percorso_remoto(testo_di(v, "percorso").unwrap_or_default())?;
                let f = self.collegamento_file(segno)?;
                let cartella = self.dati.join("scaricati").join(&f.id);
                std::fs::create_dir_all(&cartella).map_err(|e| format!("Non riesco a preparare la cartella locale: {e}"))?;
                let ora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let locale = cartella.join(format!("{ora}-{}", nome_locale(&remoto)));
                let id = self.lavoro.fetch_add(1, Ordering::SeqCst);
                let esito = f.scarica(id, &remoto, &locale.to_string_lossy());
                if esito.is_err() && self.limiti.is_some() {
                    // Un file a meta' non resta sul disco (il motore lo scrive come `.download`).
                    f.chiudi();
                    f.c.attendi_finito(Duration::from_secs(2));
                    let _ = std::fs::remove_file(&locale);
                    let _ = std::fs::remove_file(format!("{}.download", locale.display()));
                }
                esito?;
                let byte = std::fs::metadata(&locale).map(|m| m.len()).unwrap_or(0);
                self.registra(&format!("scaricato {remoto} -> {}", locale.display()));
                Ok(Risposta::testo(format!("Scaricato ({byte} byte) in {}", locale.display())))
            }
            "" => Err("Manca il comando.".to_owned()),
            altro => Err(format!("Comando «{altro}» non previsto.")),
        }
    }

    /// Il collegamento per i file e' un secondo collegamento (come in IS Assist: un'altra richiesta di «Accetta»).
    fn collegamento_file(&self, segno: u64) -> Result<Arc<Collegamento>, String> {
        let id = self.collegamento()?.id.clone();
        {
            let g = self.file.lock().unwrap();
            if let Some(f) = g.as_ref() {
                if f.vivo() && f.id == id {
                    return Ok(f.clone());
                }
            }
        }
        if let Some(vecchio) = self.file.lock().unwrap().take() {
            vecchio.chiudi();
        }
        self.apri(&self.file, &id, ConnType::FILE_TRANSFER, segno)
            .map_err(|e| format!("{e} (i file passano da un secondo collegamento: il cliente deve premere «Accetta» anche per quello)"))
    }
}

/// RGBA -> PNG alla misura richiesta.
pub(crate) fn codifica_png(rgba: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Result<Vec<u8>, String> {
    use image::{imageops, ImageBuffer, ImageOutputFormat, Rgba};
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(w, h, rgba.to_vec()).ok_or("Immagine non valida.")?;
    let img = if (nw, nh) != (w, h) { imageops::resize(&img, nw, nh, imageops::FilterType::Triangle) } else { img };
    let mut fuori = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut fuori), ImageOutputFormat::Png)
        .map_err(|e| format!("PNG non riuscito: {e}"))?;
    Ok(fuori)
}

/// Il punto d'ingresso del programma `is-assist-agente`.
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Solo lettura dello schema e verifica a secco: prima di tutto, senza rete ne' configurazione.
    match args.first().map(String::as_str) {
        Some("ferma") => {
            return match is_assist_stop::chiedi_stop(&cartella_dati()) {
                Ok(()) => {
                    println!("Stop inviato a tutti gli is-assist-agente aperti su questo computer.");
                    0
                }
                Err(e) => {
                    eprintln!("Stop non inviato: {e}");
                    1
                }
            };
        }
        Some("elenco") => {
            println!("{:#}", elenco_chiuso::schema());
            return 0;
        }
        Some("verifica") => return elenco_chiuso::verifica(std::io::stdin().lock(), &mut std::io::stdout(), &args[1..]),
        _ => {}
    }
    if crate::common::global_init() {
        crate::load_custom_client();
    }
    match args.first().map(String::as_str) {
        Some("mcp") => fronte::mcp(Agente::nuovo()),
        Some("demone") => fronte::demone(Agente::nuovo(), args.get(1).and_then(|p| p.parse().ok())),
        _ => {
            eprintln!(
                "IS Assist per Claude\n\n  is-assist-agente mcp              server MCP (stdio) per Claude Code\n  is-assist-agente demone [porta]   comandi su 127.0.0.1 con segreto locale (prove a mano)\n  is-assist-agente ferma            stop locale: chiude tutto e blocca gli agenti aperti (anche Ctrl+Alt+Maiusc+S)\n  is-assist-agente elenco           l'elenco chiuso dei comandi (schema di IS Hub, sola lettura)\n  is-assist-agente verifica [radice...]  un comando JSON per riga da stdin: verdetto a secco, nessun collegamento\n\n  IS_ASSIST_ELENCO_CHIUSO=1         ogni comando passa dall'elenco chiuso e resta a secco (non si esegue)\n  IS_ASSIST_LIMITI=1                schermate solo nella finestra autorizzata, comandi con chiave mai ripetuti, chiusura senza segnali\n"
            );
            2
        }
    }
}

#[allow(dead_code)]
fn _json(_: Value) -> Value {
    json!({})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_alla_misura() {
        let rgba: Vec<u8> = (0..(8 * 4 * 4)).map(|i| (i % 251) as u8).collect();
        let png = codifica_png(&rgba, 8, 4, 4, 2).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (4, 2));
        assert!(codifica_png(&rgba[..10], 8, 4, 4, 2).is_err());
    }

    #[test]
    fn elenco_chiuso_a_secco_nel_motore() {
        let dati = std::env::temp_dir().join(format!("is-assist-elenco-chiuso-{}", std::process::id()));
        std::fs::create_dir_all(&dati).unwrap();
        let a = Agente::con(dati.clone(), Some(elenco_chiuso::ElencoChiuso::default()));
        // Fuori elenco: rifiutato, anche se ordinato dal server.
        let e = a.esegui(&json!({ "versione": 1, "comando": "shell", "origine": "server", "testo": "valore-riservato" })).err().unwrap();
        assert!(e.contains("comando non in elenco"), "{e}");
        assert!(a.esegui(&json!({ "versione": 1, "comando": "stato", "approvato": true })).is_err());
        // In elenco: descritto e NON eseguito (nessun collegamento aperto).
        let r = a.esegui(&json!({ "versione": 1, "comando": "connetti", "id": "123456789" })).unwrap();
        assert!(r.testo.contains("NON eseguito") && r.immagine.is_none(), "{}", r.testo);
        assert!(a.desk.lock().unwrap().is_none() && a.file.lock().unwrap().is_none());
        // Nel registro solo i nomi: i valori di un comando rifiutato non ci finiscono.
        let registro = std::fs::read_to_string(dati.join("agente.log")).unwrap();
        assert!(registro.contains("a secco: fuori elenco") && registro.contains("a secco: connetti"), "{registro}");
        assert!(!registro.contains("valore-riservato") && !registro.contains("123456789"), "{registro}");
        let _ = std::fs::remove_dir_all(&dati);
    }

    /// Un agente con un collegamento gia' accettato e senza rete.
    fn collegato(nome: &str) -> (Agente, PathBuf) {
        let dati = std::env::temp_dir().join(format!("is-assist-{nome}-{}", std::process::id()));
        std::fs::create_dir_all(&dati).unwrap();
        let a = Agente::con(dati.clone(), None);
        *a.desk.lock().unwrap() = Some(Arc::new(Collegamento::di_prova("123456789")));
        *a.file.lock().unwrap() = Some(Arc::new(Collegamento::di_prova("123456789")));
        (a, dati)
    }

    #[test]
    fn stop_locale_interrompe_le_azioni_in_corso() {
        // Da soli questi comandi aspetterebbero il computer del cliente per 10 s, 30 s e 20 minuti.
        for v in [
            json!({ "comando": "schermata" }),
            json!({ "comando": "elenca_file", "cartella": "/prova" }),
            json!({ "comando": "scarica_file", "percorso": "/prova/a.txt" }),
        ] {
            let (a, dati) = collegato("stop");
            let desk = a.desk.lock().unwrap().clone().unwrap();
            let inizio = Instant::now();
            std::thread::scope(|s| {
                let in_corso = s.spawn(|| a.esegui(&v).err());
                std::thread::sleep(Duration::from_millis(200));
                assert!(!in_corso.is_finished(), "{v}");
                // Un secondo comando in coda dietro al primo: non deve partire nemmeno lui.
                let in_coda = s.spawn(|| a.esegui(&json!({ "comando": "clic", "x": 1, "y": 1 })).err());
                std::thread::sleep(Duration::from_millis(100));
                a.ferma();
                assert_eq!(in_corso.join().unwrap().as_deref(), Some(FERMATO), "{v}");
                assert_eq!(in_coda.join().unwrap().as_deref(), Some(FERMATO), "{v}");
            });
            assert!(inizio.elapsed() < Duration::from_secs(5), "{v}");
            assert!(!desk.vivo() && a.desk.lock().unwrap().is_none() && a.file.lock().unwrap().is_none());
            // Dopo lo stop non si ricollega da solo.
            assert_eq!(a.esegui(&json!({ "comando": "connetti", "id": "123456789" })).err().as_deref(), Some(FERMATO));
            let _ = std::fs::remove_dir_all(&dati);
        }
    }

    #[test]
    fn termina_interrompe_senza_bloccare_l_agente() {
        let (a, dati) = collegato("termina");
        std::thread::scope(|s| {
            let in_corso = s.spawn(|| a.esegui(&json!({ "comando": "schermata" })).err());
            std::thread::sleep(Duration::from_millis(200));
            assert!(a.esegui(&json!({ "comando": "termina" })).is_ok());
            assert_eq!(in_corso.join().unwrap().as_deref(), Some(INTERROTTO));
        });
        assert_eq!(a.esegui(&json!({ "comando": "stato" })).unwrap().testo, "Nessun collegamento.");
        let _ = std::fs::remove_dir_all(&dati);
    }

    type Inviati = hbb_common::tokio::sync::mpsc::UnboundedReceiver<crate::client::Data>;

    /// Un collegamento nei limiti, con in mano quello che parte verso il cliente.
    fn nei_limiti(nome: &str) -> (Agente, PathBuf, Inviati) {
        let (mut a, dati) = collegato(nome);
        a.limiti = Some(Limiti { attesa_conferma: Duration::from_secs(2), ..Default::default() });
        let inviati = ascolta(&a);
        (a, dati, inviati)
    }

    fn ascolta(a: &Agente) -> Inviati {
        let (tx, rx) = hbb_common::tokio::sync::mpsc::unbounded_channel();
        let c = a.desk.lock().unwrap().clone().unwrap();
        *c.sess.sender.write().unwrap() = Some(tx);
        c.c.segnale();
        a.file.lock().unwrap().take();
        rx
    }

    /// Come se l'ultimo segnale del cliente fosse di `s` secondi fa (niente attese vere).
    fn muto_da_secondi(c: &Collegamento, s: u64) {
        c.c.blocca().ultimo_segnale = Instant::now().checked_sub(Duration::from_secs(s));
    }

    /// Quanti messaggi sono partiti verso il computer del cliente (le chiusure non contano).
    fn partiti(rx: &mut Inviati) -> usize {
        std::iter::from_fn(|| rx.try_recv().ok()).filter(|d| !matches!(d, crate::client::Data::Close)).count()
    }

    /// Esegue `v` mentre il computer del cliente continua a dare segnali.
    fn a_rete_viva(a: &Agente, v: &Value) -> Result<Risposta, String> {
        let c = a.desk.lock().unwrap().clone().unwrap();
        let fine = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                while !fine.load(Ordering::SeqCst) {
                    c.c.segnale();
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
            let r = a.esegui(v);
            fine.store(true, Ordering::SeqCst);
            r
        })
    }

    #[test]
    fn rete_caduta_non_ripete_l_azione_e_chiude_la_sessione() {
        let (a, dati, mut inviati) = nei_limiti("rete");
        let tasto = |k: &str| json!({ "comando": "tasti", "combinazione": "invio", "chiave": k });

        // A rete viva: parte una volta, e la ripetizione con la stessa chiave no.
        assert!(a_rete_viva(&a, &tasto("prova-0000000001")).is_ok());
        assert!(partiti(&mut inviati) > 0);
        assert!(a_rete_viva(&a, &tasto("prova-0000000001")).err().unwrap().contains("gia' eseguito"));
        assert_eq!(partiti(&mut inviati), 0);

        // La rete cade a meta': il tasto e' partito, nessun segnale dopo. Esito incerto.
        let desk = a.desk.lock().unwrap().clone().unwrap();
        desk.c.segnale();
        assert_eq!(a.esegui(&tasto("prova-0000000002")).err().as_deref(), Some(limiti::INCERTO));
        assert!(partiti(&mut inviati) > 0);
        assert!(a.esegui(&tasto("prova-0000000002")).err().unwrap().contains("Non ripetuto"));
        // A rete ferma non parte nemmeno un comando nuovo.
        muto_da_secondi(&desk, 6);
        assert_eq!(a.esegui(&tasto("prova-0000000003")).err().as_deref(), Some(limiti::RETE_FERMA));
        assert_eq!(partiti(&mut inviati), 0);

        // Prima del tempo la sessione resta, dopo si chiude da sola.
        a.controlla_battito();
        assert!(desk.vivo());
        muto_da_secondi(&desk, 21);
        a.controlla_battito();
        assert!(!desk.vivo() && a.desk.lock().unwrap().is_none());
        assert_eq!(partiti(&mut inviati), 0);

        // Anche con un collegamento nuovo l'azione incerta non si rifa'.
        *a.desk.lock().unwrap() = Some(Arc::new(Collegamento::di_prova("123456789")));
        let mut inviati = ascolta(&a);
        assert!(a_rete_viva(&a, &tasto("prova-0000000002")).err().unwrap().contains("Non ripetuto"));
        assert_eq!(partiti(&mut inviati), 0);
        assert!(a_rete_viva(&a, &tasto("prova-0000000004")).is_ok());
        assert!(partiti(&mut inviati) > 0);
        let _ = std::fs::remove_dir_all(&dati);
    }

    #[test]
    fn senza_battito_si_interrompe_anche_il_comando_in_corso() {
        let (a, dati, _inviati) = nei_limiti("battito");
        let file = Arc::new(Collegamento::di_prova("123456789"));
        file.c.segnale();
        *a.file.lock().unwrap() = Some(file.clone());
        let v = json!({ "comando": "elenca_file", "cartella": "/prova", "chiave": "prova-0000000001" });
        let inizio = Instant::now();
        std::thread::scope(|s| {
            let in_corso = s.spawn(|| a.esegui(&v).err());
            // Il comando e' cominciato quando e' nel registro.
            while !std::fs::read_to_string(dati.join("agente.log")).unwrap_or_default().contains("elenca_file") {
                std::thread::sleep(Duration::from_millis(20));
            }
            muto_da_secondi(&file, 21);
            a.controlla_battito();
            assert_eq!(in_corso.join().unwrap().as_deref(), Some(INTERROTTO));
        });
        // Da solo il comando aspetterebbe 30 s.
        assert!(inizio.elapsed() < Duration::from_secs(20));
        assert!(a.esegui(&v).err().unwrap().contains("non ripetuto"));
        let _ = std::fs::remove_dir_all(&dati);
    }

    #[test]
    fn solo_i_segnali_del_cliente_contano() {
        use crate::{client::QualityStatus, ui_session_interface::InvokeUiSession};
        let (a, dati, _inviati) = nei_limiti("segnali");
        let c = a.desk.lock().unwrap().clone().unwrap();
        let prima = c.c.blocca().ultimo_segnale;
        // Il conteggio locale della velocita' gira anche a rete caduta.
        c.sess.ui_handler.update_quality_status(QualityStatus { speed: Some("0kB/s".to_owned()), ..Default::default() });
        assert_eq!(c.c.blocca().ultimo_segnale, prima);
        c.sess.ui_handler.update_quality_status(QualityStatus { delay: Some(12), ..Default::default() });
        assert!(c.c.blocca().ultimo_segnale > prima);
        // I byte di un file contano solo se crescono.
        c.sess.ui_handler.job_progress(1, 0, 0.0, 10.0);
        let dopo = c.c.blocca().ultimo_segnale;
        c.sess.ui_handler.job_progress(1, 0, 0.0, 10.0);
        assert_eq!(c.c.blocca().ultimo_segnale, dopo);
        let _ = std::fs::remove_dir_all(&dati);
    }

    #[test]
    fn schermata_solo_della_finestra_autorizzata() {
        let (a, dati, _inviati) = nei_limiti("minima");
        let c = a.desk.lock().unwrap().clone().unwrap();
        a.limiti.as_ref().unwrap().nuovo_collegamento(Some("w1"));
        // Secondo monitor: comincia a x = -40.
        c.c.blocca().schermi = vec![(-40, 0, 40, 20, "prova".to_owned())];
        let finestra = json!({ "id": "w1", "x": -30, "y": 5, "larghezza": 20, "altezza": 10 });
        let v = |k: &str| {
            json!({ "comando": "schermata", "chiave": k, "regione": { "x": -30, "y": 5, "larghezza": 20, "altezza": 10 },
                    "finestraAutorizzata": finestra, "finestre": [finestra], "campiPassword": [{ "x": -30, "y": 5, "larghezza": 2, "altezza": 1 }] })
        };
        let r = std::thread::scope(|s| {
            s.spawn(|| {
                while !c.c.blocca().vuole_fotogramma {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let mut st = c.c.blocca();
                let rgba = (0..40 * 20).flat_map(|i| [(i % 40) as u8, (i / 40) as u8, 7, 255]).collect();
                let numero = st.contatore + 1;
                st.contatore = numero;
                st.fotogrammi.insert(0, Fotogramma { w: 40, h: 20, rgba, numero });
                c.c.cv.notify_all();
            });
            a.esegui(&v("prova-0000000001"))
        });
        let img = image::load_from_memory(&r.unwrap().immagine.unwrap()).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (20, 10));
        assert_eq!((img.get_pixel(0, 0).0, img.get_pixel(2, 0).0), ([0, 0, 0, 255], [12, 5, 7, 255]));
        assert_eq!(img.get_pixel(19, 9).0, [29, 14, 7, 255]);
        // Niente resta in memoria, e su disco c'e' solo il registro col nome del comando.
        assert!(c.c.blocca().fotogrammi.is_empty());
        let file: Vec<_> = std::fs::read_dir(&dati).unwrap().map(|f| f.unwrap().file_name()).collect();
        assert_eq!(file, vec!["agente.log"]);
        assert!(std::fs::read_to_string(dati.join("agente.log")).unwrap().trim().ends_with("nei limiti: schermata"));
        assert!(a.esegui(&v("prova-0000000002")).err().unwrap().contains("ravvicinate"));
        let _ = std::fs::remove_dir_all(&dati);
    }

    #[test]
    fn parole_e_voci_come_le_azioni_del_tecnico() {
        let grezze: Vec<String> = ["  tagliafuoco ", "TAGLIAFUOCO", "a", "254.789", "san\u{0}\ngiovanni", "x".repeat(80).as_str()].iter().map(|s| s.to_string()).collect();
        assert_eq!(elenco_chiuso::pulisci_parole(&grezze), crate::is_assist_azioni::pulisci_parole(&grezze));
        let voci: Vec<&str> = crate::is_assist_azioni::VOCI_PULIZIA.iter().map(|(id, _)| *id).collect();
        assert_eq!(voci, elenco_chiuso::VOCI_PULIZIA);
    }
}
