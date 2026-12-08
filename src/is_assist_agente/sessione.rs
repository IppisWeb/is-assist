//! IS Assist per Claude: il collegamento al computer del cliente, senza finestra.
//!
//! Riusa la sessione di IS Assist (`Session<T>` + `io_loop`, quella che alimenta
//! l'interfaccia): qui `T` e' un gestore che non disegna niente ma tiene l'ultimo
//! fotogramma, lo stato del collegamento e gli elenchi di file in una struttura
//! condivisa. Il cliente vede la solita richiesta «Accetta»: senza il suo clic il
//! computer non manda niente.

use super::comandi::*;
use crate::client::{Data, FileManager};
use crate::ui_session_interface::{io_loop, InvokeUiSession, Session};
use base::message_proto::*;
use hbb_common::{log, rendezvous_proto::ConnType};
use std::{
    collections::HashMap,
    sync::{
        atomic::AtomicUsize,
        Arc, Condvar, Mutex, MutexGuard, RwLock,
    },
    time::{Duration, Instant},
};

/// Un fotogramma gia' in RGBA, byte per pixel R,G,B,A.
#[derive(Clone)]
pub(crate) struct Fotogramma {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    pub numero: u64,
}

#[derive(Default)]
pub(crate) struct Stato {
    /// Il cliente ha accettato e il computer ha mandato le sue informazioni.
    pub connesso: bool,
    pub chiuso: bool,
    pub attesa_accetta: bool,
    pub errore: Option<String>,
    pub ultimo_messaggio: String,
    pub piattaforma: String,
    pub nome_computer: String,
    pub schermi: Vec<(i32, i32, i32, i32, String)>,
    pub corrente: usize,
    /// Origine e misura dello schermo in uso, come le dice il computer del cliente.
    pub origine: (i32, i32),
    pub misura: (i32, i32),
    pub vuole_fotogramma: bool,
    pub fotogrammi: HashMap<usize, Fotogramma>,
    pub contatore: u64,
    /// Elenco di una cartella remota: (percorso, voci) dell'ultima risposta.
    pub cartella: Option<(String, Vec<(String, bool, u64)>)>,
    pub lavori_finiti: Vec<i32>,
    pub lavori_errore: HashMap<i32, String>,
    pub avanzamento: HashMap<i32, f64>,
}

pub(crate) struct Condiviso {
    pub m: Mutex<Stato>,
    pub cv: Condvar,
}

impl Default for Condiviso {
    fn default() -> Self {
        Condiviso {
            m: Mutex::new(Stato::default()),
            cv: Condvar::new(),
        }
    }
}

impl Condiviso {
    pub fn blocca(&self) -> MutexGuard<'_, Stato> {
        self.m.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Aspetta che `pronto` diventi vero (o il tempo scada). Ritorna il valore di `pronto` alla fine.
    pub fn attendi(&self, durata: Duration, mut pronto: impl FnMut(&Stato) -> bool) -> bool {
        let fine = Instant::now() + durata;
        let mut g = self.blocca();
        loop {
            if pronto(&g) {
                return true;
            }
            let ora = Instant::now();
            if ora >= fine {
                return false;
            }
            let (ng, _) = self.cv.wait_timeout(g, fine - ora).unwrap_or_else(|e| e.into_inner());
            g = ng;
        }
    }
}

/// Il gestore: nessuna finestra, solo lo stato condiviso.
#[derive(Clone, Default)]
pub(crate) struct Gestore {
    pub c: Arc<Condiviso>,
}

fn rgba_da(r: &scrap::ImageRgb) -> Option<Vec<u8>> {
    if r.w == 0 || r.h == 0 || r.raw.len() < r.w * 4 {
        return None;
    }
    let stride = (r.raw.len() / r.h).max(r.w * 4);
    let mut fuori = Vec::with_capacity(r.w * r.h * 4);
    for y in 0..r.h {
        let riga = r.raw.get(y * stride..y * stride + r.w * 4)?;
        match r.fmt {
            // libyuv: ABGR = in memoria R,G,B,A; ARGB = in memoria B,G,R,A.
            scrap::ImageFormat::ARGB => {
                for p in riga.chunks_exact(4) {
                    fuori.extend_from_slice(&[p[2], p[1], p[0], 255]);
                }
            }
            _ => {
                for p in riga.chunks_exact(4) {
                    fuori.extend_from_slice(&[p[0], p[1], p[2], 255]);
                }
            }
        }
    }
    Some(fuori)
}

impl InvokeUiSession for Gestore {
    fn set_cursor_data(&self, _cd: CursorData) {}
    fn set_cursor_id(&self, _id: String) {}
    fn set_cursor_position(&self, _cp: CursorPosition) {}
    fn set_display(&self, x: i32, y: i32, w: i32, h: i32, _cursor_embedded: bool, _scale: f64) {
        let mut s = self.c.blocca();
        s.origine = (x, y);
        s.misura = (w, h);
        self.c.cv.notify_all();
    }
    fn switch_display(&self, display: &SwitchDisplay) {
        let mut s = self.c.blocca();
        s.corrente = display.display.max(0) as usize;
        s.origine = (display.x, display.y);
        s.misura = (display.width, display.height);
        self.c.cv.notify_all();
    }
    fn set_peer_info(&self, pi: &PeerInfo) {
        let mut s = self.c.blocca();
        s.connesso = true;
        s.attesa_accetta = false;
        s.piattaforma = pi.platform.clone();
        s.nome_computer = pi.hostname.clone();
        s.corrente = pi.current_display.max(0) as usize;
        s.schermi = pi.displays.iter().map(|d| (d.x, d.y, d.width, d.height, d.name.clone())).collect();
        if let Some(d) = pi.displays.get(s.corrente) {
            s.origine = (d.x, d.y);
            s.misura = (d.width, d.height);
        }
        self.c.cv.notify_all();
    }
    fn set_displays(&self, displays: &Vec<DisplayInfo>) {
        let mut s = self.c.blocca();
        s.schermi = displays.iter().map(|d| (d.x, d.y, d.width, d.height, d.name.clone())).collect();
        self.c.cv.notify_all();
    }
    fn set_platform_additions(&self, _data: &str) {}
    fn on_connected(&self, _conn_type: ConnType) {
        let mut s = self.c.blocca();
        s.attesa_accetta = false;
        self.c.cv.notify_all();
    }
    fn update_privacy_mode(&self) {}
    fn set_permission(&self, _name: &str, _value: bool) {}
    fn close_success(&self) {}
    fn update_quality_status(&self, _qs: crate::client::QualityStatus) {}
    fn set_connection_type(&self, _is_secured: bool, _direct: bool, _stream_type: &str) {}
    fn set_fingerprint(&self, _fingerprint: String) {}
    fn job_error(&self, id: i32, err: String, _file_num: i32) {
        let mut s = self.c.blocca();
        s.lavori_errore.insert(id, err);
        self.c.cv.notify_all();
    }
    fn job_done(&self, id: i32, _file_num: i32) {
        let mut s = self.c.blocca();
        s.lavori_finiti.push(id);
        self.c.cv.notify_all();
    }
    fn clear_all_jobs(&self) {}
    fn new_message(&self, _msg: String) {}
    fn update_transfer_list(&self) {}
    fn load_last_job(&self, _cnt: i32, _job_json: &str, _auto_start: bool) {}
    fn update_folder_files(&self, _id: i32, entries: &Vec<FileEntry>, path: String, is_local: bool, only_count: bool) {
        if is_local || only_count {
            return;
        }
        let voci = entries
            .iter()
            .map(|e| (e.name.clone(), e.entry_type.enum_value_or_default() != FileType::File, e.size))
            .collect();
        let mut s = self.c.blocca();
        s.cartella = Some((path, voci));
        self.c.cv.notify_all();
    }
    fn confirm_delete_files(&self, _id: i32, _i: i32, _name: String) {}
    fn override_file_confirm(&self, _id: i32, _file_num: i32, _to: String, _is_upload: bool, _is_identical: bool) {}
    fn update_block_input_state(&self, _on: bool) {}
    fn job_progress(&self, id: i32, _file_num: i32, _speed: f64, finished_size: f64) {
        let mut s = self.c.blocca();
        s.avanzamento.insert(id, finished_size);
    }
    fn adapt_size(&self) {}
    fn on_rgba(&self, display: usize, rgba: &mut scrap::ImageRgb) {
        {
            let s = self.c.blocca();
            if !s.vuole_fotogramma {
                return;
            }
        }
        let Some(dati) = rgba_da(rgba) else { return };
        let mut s = self.c.blocca();
        s.contatore += 1;
        let numero = s.contatore;
        s.fotogrammi.insert(display, Fotogramma { w: rgba.w, h: rgba.h, rgba: dati, numero });
        self.c.cv.notify_all();
    }
    fn msgbox(&self, msgtype: &str, title: &str, text: &str, _link: &str, _retry: bool) {
        let mut s = self.c.blocca();
        let riga = format!("{msgtype}: {title} {text}").trim().to_owned();
        log::info!("IS Assist agente: {riga}");
        s.ultimo_messaggio = riga;
        match msgtype {
            "input-password" | "wait-remote-accept-nook" => s.attesa_accetta = true,
            t if t.contains("error") || t == "re-input-password" => {
                // «Password Required» non e' un errore: il cliente puo' ancora premere Accetta.
                s.errore = Some(format!("{title} {text}").trim().to_owned());
                s.attesa_accetta = false;
            }
            _ => {}
        }
        self.c.cv.notify_all();
    }
    fn cancel_msgbox(&self, _tag: &str) {}
    fn switch_back(&self, _id: &str) {}
    fn portable_service_running(&self, _running: bool) {}
    fn on_voice_call_started(&self) {}
    fn on_voice_call_closed(&self, _reason: &str) {}
    fn on_voice_call_waiting(&self) {}
    fn on_voice_call_incoming(&self) {}
    fn get_rgba(&self, _display: usize) -> *const u8 {
        std::ptr::null()
    }
    fn next_rgba(&self, _display: usize) {}
    // Nella build con Flutter il tratto chiede anche questi due (l'agente non li usa).
    #[cfg(all(feature = "vram", feature = "flutter"))]
    fn on_texture(&self, _display: usize, _texture: *mut std::ffi::c_void) {}
    fn set_multiple_windows_session(&self, _sessions: Vec<WindowsSession>) {}
    fn set_current_display(&self, disp_idx: i32) {
        let mut s = self.c.blocca();
        s.corrente = disp_idx.max(0) as usize;
        self.c.cv.notify_all();
    }
    #[cfg(feature = "flutter")]
    fn is_multi_ui_session(&self) -> bool {
        false
    }
    fn update_record_status(&self, _start: bool) {}
    fn printer_request(&self, _id: i32, _path: String) {}
    fn handle_screenshot_resp(&self, _sid: String, _msg: String) {}
    fn handle_terminal_response(&self, _response: TerminalResponse) {}
}

/// In un `Arc`, come `FlutterSession`: cbindgen (bridge Flutter) non sa istanziare `Session<Gestore>` da solo.
pub(crate) type Sess = Arc<Session<Gestore>>;

/// Un collegamento aperto.
pub(crate) struct Collegamento {
    pub id: String,
    pub sess: Sess,
    pub c: Arc<Condiviso>,
    /// Scala dell'ultima immagine consegnata, per schermo: pixel veri / pixel dell'immagine.
    pub scala: Mutex<HashMap<usize, f64>>,
    pub inizio: Instant,
}

impl Collegamento {
    /// Apre il collegamento (desktop o trasferimento file) e comincia a parlare col server.
    pub fn apri(id: &str, tipo: ConnType) -> Collegamento {
        let gestore = Gestore::default();
        let c = gestore.c.clone();
        let sessione: Session<Gestore> = Session {
            password: String::new(),
            ui_handler: gestore,
            server_keyboard_enabled: Arc::new(RwLock::new(true)),
            server_file_transfer_enabled: Arc::new(RwLock::new(true)),
            server_clipboard_enabled: Arc::new(RwLock::new(false)),
            reconnect_count: Arc::new(AtomicUsize::new(0)),
            ..Default::default()
        };
        sessione.lc.write().unwrap().initialize(id.to_owned(), tipo, None, false, None, None, None, "");
        if tipo == ConnType::DEFAULT_CONN {
            // Niente audio ne' appunti: servono solo schermo, mouse e tastiera.
            sessione.set_option("disable-audio".to_owned(), "Y".to_owned());
            sessione.set_option("disable-clipboard".to_owned(), "Y".to_owned());
            sessione.set_option("keyboard-mode".to_owned(), "legacy".to_owned());
        }
        let sess: Sess = Arc::new(sessione.clone());
        {
            let s = sessione;
            let condiviso = c.clone();
            std::thread::spawn(move || {
                let round = s.connection_round_state.lock().unwrap().new_round();
                io_loop(s, round);
                let mut st = condiviso.blocca();
                st.chiuso = true;
                condiviso.cv.notify_all();
            });
        }
        Collegamento {
            id: id.to_owned(),
            sess,
            c,
            scala: Mutex::new(HashMap::new()),
            inizio: Instant::now(),
        }
    }

    /// Aspetta l'«Accetta» del cliente. Ok quando il computer ha mandato le sue informazioni.
    pub fn attendi_accetta(&self, durata: Duration) -> Result<(), String> {
        let fine = self.c.attendi(durata, |s| s.connesso || s.errore.is_some() || s.chiuso);
        let s = self.c.blocca();
        if s.connesso {
            return Ok(());
        }
        if let Some(e) = &s.errore {
            return Err(format!("Collegamento non riuscito: {e}"));
        }
        if s.chiuso {
            return Err("Collegamento chiuso (il cliente ha rifiutato o IS Assist e' spento).".to_owned());
        }
        let _ = fine;
        Err(if s.attesa_accetta {
            "Il cliente non ha premuto «Accetta» in tempo.".to_owned()
        } else {
            "Il computer del cliente non risponde (IS Assist chiuso o senza rete).".to_owned()
        })
    }

    pub fn vivo(&self) -> bool {
        let s = self.c.blocca();
        s.connesso && !s.chiuso && s.errore.is_none()
    }

    /// Un fotogramma nuovo (dopo questa chiamata) dello schermo indicato.
    pub fn fotogramma(&self, schermo: Option<usize>) -> Result<(usize, Fotogramma), String> {
        let attuale = self.c.blocca().corrente;
        let voluto = schermo.unwrap_or(attuale);
        {
            let s = self.c.blocca();
            if voluto >= s.schermi.len().max(1) {
                return Err(format!("Schermo {voluto} inesistente: il computer ne ha {}.", s.schermi.len().max(1)));
            }
        }
        if voluto != attuale {
            self.sess.switch_display(voluto as i32);
        }
        let prima = {
            let mut s = self.c.blocca();
            s.vuole_fotogramma = true;
            s.contatore
        };
        self.sess.refresh_video(voluto as i32);
        let arrivato = self.c.attendi(Duration::from_secs(10), |s| s.fotogrammi.get(&voluto).map(|f| f.numero > prima).unwrap_or(false));
        let mut s = self.c.blocca();
        s.vuole_fotogramma = false;
        match s.fotogrammi.get(&voluto) {
            Some(f) if arrivato || !f.rgba.is_empty() => Ok((voluto, f.clone())),
            _ => Err("Nessuna immagine dallo schermo del cliente (schermo spento o bloccato?). Riprova.".to_owned()),
        }
    }

    fn manda_mouse(&self, mask: i32, x: i32, y: i32) {
        crate::client::send_mouse(mask, x, y, false, false, false, false, &*self.sess);
    }

    /// Posizione assoluta sullo schermo in uso, dalle coordinate dell'ultima immagine vista.
    fn verso_assoluto(&self, x: f64, y: f64) -> (i32, i32) {
        let (corrente, origine) = {
            let s = self.c.blocca();
            (s.corrente, s.origine)
        };
        let scala = self.scala.lock().unwrap().get(&corrente).copied().unwrap_or(1.0);
        let (px, py) = verso_schermo(x, y, scala);
        (px + origine.0, py + origine.1)
    }

    pub fn clic(&self, x: f64, y: f64, destro: bool, doppio: bool) {
        use crate::input::*;
        let (ax, ay) = self.verso_assoluto(x, y);
        self.manda_mouse(MOUSE_TYPE_MOVE, ax, ay);
        std::thread::sleep(Duration::from_millis(80));
        let pulsante = if destro { MOUSE_BUTTON_RIGHT } else { MOUSE_BUTTON_LEFT } << 3;
        for _ in 0..(if doppio { 2 } else { 1 }) {
            self.manda_mouse(pulsante | MOUSE_TYPE_DOWN, ax, ay);
            std::thread::sleep(Duration::from_millis(40));
            self.manda_mouse(pulsante | MOUSE_TYPE_UP, ax, ay);
            std::thread::sleep(Duration::from_millis(60));
        }
    }

    pub fn scorri(&self, x: Option<f64>, y: Option<f64>, d: Direzione, quantita: i32) {
        use crate::input::*;
        if let (Some(x), Some(y)) = (x, y) {
            let (ax, ay) = self.verso_assoluto(x, y);
            self.manda_mouse(MOUSE_TYPE_MOVE, ax, ay);
            std::thread::sleep(Duration::from_millis(80));
        }
        let (dx, dy) = passi_rotella(d, quantita);
        self.manda_mouse(MOUSE_TYPE_WHEEL, dx, dy);
    }

    pub fn scrivi(&self, testo: &str) {
        self.sess.input_string(testo);
    }

    pub fn tasti(&self, c: &Combinazione) {
        self.sess.input_key(&c.tasto, false, true, c.alt, c.ctrl, c.shift, c.comando);
    }

    pub fn chiudi(&self) {
        self.sess.close();
    }

    // ---- file (collegamento di tipo trasferimento file) ----

    pub fn elenca(&self, cartella: &str) -> Result<Vec<(String, bool, u64)>, String> {
        {
            let mut s = self.c.blocca();
            s.cartella = None;
        }
        self.sess.read_remote_dir(cartella.to_owned(), true);
        let ok = self.c.attendi(Duration::from_secs(30), |s| s.cartella.is_some());
        let s = self.c.blocca();
        match (&s.cartella, ok) {
            (Some((_, voci)), true) => Ok(voci.clone()),
            _ => Err("Il computer non ha risposto: cartella inesistente o senza permesso.".to_owned()),
        }
    }

    pub fn scarica(&self, id_lavoro: i32, remoto: &str, locale: &str) -> Result<(), String> {
        {
            let mut s = self.c.blocca();
            s.lavori_finiti.retain(|x| *x != id_lavoro);
            s.lavori_errore.remove(&id_lavoro);
        }
        // `is_remote = true`: la sorgente e' il computer del cliente. Mai il verso opposto.
        self.sess.send_files(id_lavoro, 0, remoto.to_owned(), locale.to_owned(), 0, true, true);
        let fatto = self.c.attendi(Duration::from_secs(20 * 60), |s| s.lavori_finiti.contains(&id_lavoro) || s.lavori_errore.contains_key(&id_lavoro) || s.chiuso);
        let s = self.c.blocca();
        if s.lavori_finiti.contains(&id_lavoro) {
            Ok(())
        } else if let Some(e) = s.lavori_errore.get(&id_lavoro) {
            Err(format!("Trasferimento non riuscito: {e}"))
        } else if fatto {
            Err("Collegamento chiuso durante il trasferimento.".to_owned())
        } else {
            Err("Il trasferimento ha impiegato troppo.".to_owned())
        }
    }
}

#[allow(dead_code)]
fn _usa(_: Data) {}
