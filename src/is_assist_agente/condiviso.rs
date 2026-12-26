//! IS Assist per Claude: lo stato condiviso tra il collegamento e i comandi (nessuna rete).
//! Chi aspetta qualcosa dal computer del cliente aspetta qui, e una chiusura lo sveglia subito.

use std::{
    collections::HashMap,
    sync::{Condvar, Mutex, MutexGuard},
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
    /// Chiuso: da noi, dal cliente o dalla rete. Da qui in poi non parte piu' niente.
    pub chiuso: bool,
    /// Il ciclo di rete e' uscito davvero.
    pub finito: bool,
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
    /// L'ultima volta che il computer del cliente si e' fatto vivo (mai un orologio nostro).
    pub ultimo_segnale: Option<Instant>,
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

    /// Chiude lo stato, butta le immagini gia' ricevute e sveglia chi aspetta.
    pub fn chiudi(&self) {
        let mut s = self.blocca();
        s.chiuso = true;
        s.fotogrammi.clear();
        self.cv.notify_all();
    }

    pub fn finito(&self) {
        let mut s = self.blocca();
        s.chiuso = true;
        s.finito = true;
        self.cv.notify_all();
    }

    /// Il computer del cliente ha mandato qualcosa.
    pub fn segnale(&self) {
        self.blocca().ultimo_segnale = Some(Instant::now());
        self.cv.notify_all();
    }

    /// Collegato, ma senza segnali da piu' di `durata`.
    pub fn muto_da(&self, durata: Duration) -> bool {
        let s = self.blocca();
        s.connesso && !s.chiuso && s.ultimo_segnale.map_or(true, |t| t.elapsed() > durata)
    }

    /// Aspetta un segnale arrivato dopo `da`, a collegamento ancora aperto.
    pub fn segnale_dopo(&self, da: Instant, durata: Duration) -> bool {
        self.attendi(durata, |s| !s.chiuso && s.errore.is_none() && s.ultimo_segnale.map_or(false, |t| t > da))
    }

    pub fn attendi_finito(&self, durata: Duration) -> bool {
        self.aspetta(durata, |s| s.finito, |_| false)
    }

    /// Aspetta che `pronto` diventi vero. Smette quando scade il tempo o il collegamento si chiude.
    /// Ritorna il valore di `pronto` alla fine.
    pub fn attendi(&self, durata: Duration, pronto: impl FnMut(&Stato) -> bool) -> bool {
        self.aspetta(durata, pronto, |s| s.chiuso)
    }

    fn aspetta(&self, durata: Duration, mut pronto: impl FnMut(&Stato) -> bool, smetti: impl Fn(&Stato) -> bool) -> bool {
        let fine = Instant::now() + durata;
        let mut g = self.blocca();
        loop {
            if pronto(&g) {
                return true;
            }
            let ora = Instant::now();
            if ora >= fine || smetti(&g) {
                return false;
            }
            let (ng, _) = self.cv.wait_timeout(g, fine - ora).unwrap_or_else(|e| e.into_inner());
            g = ng;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_chiusura_sveglia_chi_aspetta() {
        let c = Condiviso::default();
        let inizio = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                c.chiudi();
            });
            assert!(!c.attendi(Duration::from_secs(20), |_| false));
        });
        assert!(inizio.elapsed() < Duration::from_secs(5));
        // Quello che era gia' arrivato vale anche a collegamento chiuso.
        assert!(c.attendi(Duration::from_secs(20), |s| s.chiuso));
        assert!(!c.attendi_finito(Duration::from_millis(1)));
        c.finito();
        assert!(c.attendi_finito(Duration::from_secs(20)));
    }
}
