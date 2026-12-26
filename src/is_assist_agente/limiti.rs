//! IS Assist per Claude: schermate minimizzate e rete interrotta (P10-20), parte PURA.
//!
//! Con `IS_ASSIST_LIMITI=1` (spenta di serie):
//! - `schermata` consegna solo la regione chiesta, dentro la finestra autorizzata al momento
//!   di `connetti`, con le stesse regole di IS Hub (`src/lib/computer-use/schermata-regole.ts`,
//!   P10-07): misura e frequenza massime, campi password e altre finestre coperti di nero,
//!   mai a un modello che non sia quello locale. Un dato che manca ferma tutto. Resta in
//!   memoria: il motore non la scrive su disco;
//! - `clic` e `scorri` valgono solo dentro l'ultima immagine consegnata;
//! - ogni comando che fa qualcosa porta una `chiave` e con quella parte UNA volta. Se la rete
//!   cade a meta' l'esito e' «incerto» e la stessa chiave non lo rifa' mai;
//! - senza segnali dal computer del cliente per `BATTITO_MAX` il collegamento si chiude.
//!
//! Limite: qui si taglia quello che esce dall'agente. Il video tra il computer del cliente e
//! l'agente resta quello di IS Assist, a schermo intero, e l'elenco delle finestre e dei
//! campi password lo deve portare chi chiede la schermata: senza, si rifiuta.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// La variabile che accende i limiti (solo il valore `1`).
const VARIABILE: &str = "IS_ASSIST_LIMITI";

// Gli stessi numeri di P10-07.
pub(crate) const LARGHEZZA_MAX: i64 = 1920;
pub(crate) const ALTEZZA_MAX: i64 = 1200;
pub(crate) const INTERVALLO_MINIMO: Duration = Duration::from_millis(2000);
pub(crate) const MASSIMO_AL_MINUTO: usize = 12;

/// Il computer del cliente manda un segnale circa ogni secondo: dopo tanto silenzio si chiude.
const BATTITO_MAX: Duration = Duration::from_secs(20);
/// Un'azione parte solo se l'ultimo segnale e' piu' recente di cosi'.
const SEGNALE_RECENTE: Duration = Duration::from_secs(5);
/// Quanto si aspetta un segnale dopo l'azione prima di dirla incerta.
const ATTESA_CONFERMA: Duration = Duration::from_secs(5);
/// Le chiavi non si dimenticano (si potrebbe ripetere): arrivati qui non parte piu' niente.
const CHIAVI_MAX: usize = 10_000;

pub(crate) const INCERTO: &str = "Esito incerto: la rete si e' fermata durante l'azione, che puo' essere arrivata oppure no. Non ripeterla: prima guarda lo schermo o chiedi al cliente.";
pub(crate) const RETE_FERMA: &str = "Il computer del cliente non da' segnali: comando NON inviato.";

/// Pixel dello schermo. `x` e `y` possono essere negativi (secondo monitor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rettangolo {
    pub x: i64,
    pub y: i64,
    pub l: i64,
    pub a: i64,
}

impl Rettangolo {
    fn da(v: &Value) -> Option<Rettangolo> {
        // Interi veri e piccoli: le somme qui sotto non possono traboccare.
        let n = |k: &str| v.get(k).and_then(Value::as_i64).filter(|n| n.abs() <= 1_000_000);
        let r = Rettangolo { x: n("x")?, y: n("y")?, l: n("larghezza")?, a: n("altezza")? };
        (r.l > 0 && r.a > 0).then_some(r)
    }

    pub fn contiene(&self, d: &Rettangolo) -> bool {
        d.x >= self.x && d.y >= self.y && d.x + d.l <= self.x + self.l && d.y + d.a <= self.y + self.a
    }

    fn contiene_punto(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64 && y >= self.y as f64 && x < (self.x + self.l) as f64 && y < (self.y + self.a) as f64
    }

    /// La parte dentro `regione`, in coordinate dell'immagine.
    fn ritaglia(&self, regione: &Rettangolo) -> Option<Rettangolo> {
        let (x, y) = (self.x.max(regione.x), self.y.max(regione.y));
        let l = (self.x + self.l).min(regione.x + regione.l) - x;
        let a = (self.y + self.a).min(regione.y + regione.a) - y;
        (l > 0 && a > 0).then_some(Rettangolo { x: x - regione.x, y: y - regione.y, l, a })
    }
}

/// Una schermata concessa: cosa si taglia e cosa si copre (in coordinate dell'immagine).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Istruzione {
    pub regione: Rettangolo,
    pub oscura: Vec<Rettangolo>,
}

/// Come e' finito un comando con la sua chiave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Esito {
    Riuscito,
    Fallito,
    Incerto,
}

/// L'ultima immagine consegnata: solo li' dentro si clicca.
#[derive(Clone)]
struct Vista {
    schermo: usize,
    /// La regione rispetto all'angolo di quello schermo.
    regione: Rettangolo,
    oscura: Vec<Rettangolo>,
}

#[derive(Default)]
pub(super) struct Memoria {
    chiavi: HashMap<String, ([u8; 32], Esito)>,
    concesse: Vec<Instant>,
    finestra: Option<String>,
    vista: Option<Vista>,
}

pub(crate) struct Limiti {
    pub battito_max: Duration,
    pub segnale_recente: Duration,
    pub attesa_conferma: Duration,
    /// Visibile al modulo sopra solo per le prove (`..Default::default()`).
    pub(super) m: Mutex<Memoria>,
}

impl Default for Limiti {
    fn default() -> Self {
        Limiti {
            battito_max: BATTITO_MAX,
            segnale_recente: SEGNALE_RECENTE,
            attesa_conferma: ATTESA_CONFERMA,
            m: Mutex::new(Memoria::default()),
        }
    }
}

/// Come in IS Hub (`RE_CHIAVE_IDEMPOTENZA`): 16-128 caratteri `[A-Za-z0-9_.:-]`.
fn chiave_valida(k: &str) -> bool {
    (16..=128).contains(&k.len())
        && k.as_bytes()[0].is_ascii_alphanumeric()
        && k.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// `stato` legge e basta, `termina` deve funzionare sempre: gli altri vogliono la chiave.
pub(crate) fn serve_chiave(comando: &str) -> bool {
    !matches!(comando, "stato" | "termina")
}

/// I comandi che toccano il computer del cliente: ripeterli per sbaglio fa danni.
pub(crate) fn agisce(comando: &str) -> bool {
    matches!(comando, "clic" | "scorri" | "scrivi" | "tasti")
}

impl Limiti {
    pub fn da_ambiente() -> Option<Limiti> {
        (std::env::var(VARIABILE).ok()?.trim() == "1").then(Limiti::default)
    }

    fn blocca(&self) -> MutexGuard<'_, Memoria> {
        self.m.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Prende la chiave del comando. Una chiave gia' vista non fa partire niente, comunque sia finita.
    /// Finche' non si chiama `concludi` il comando risulta incerto: anche se il programma si pianta li'.
    pub fn prenota(&self, v: &Value) -> Result<String, String> {
        let k = v.get("chiave").and_then(Value::as_str).filter(|k| chiave_valida(k)).ok_or("Manca la chiave del comando (16-128 caratteri, una diversa per ogni comando).")?;
        let impronta: [u8; 32] = Sha256::digest(v.to_string().as_bytes()).into();
        let mut m = self.blocca();
        if let Some((vista, esito)) = m.chiavi.get(k) {
            return Err(if *vista != impronta {
                "Chiave gia' usata per un comando diverso: non eseguito.".to_owned()
            } else {
                match esito {
                    Esito::Riuscito => "Comando gia' eseguito con questa chiave: non ripetuto.".to_owned(),
                    Esito::Fallito => "Comando gia' fallito con questa chiave: non ripetuto. Per riprovare serve una chiave nuova.".to_owned(),
                    Esito::Incerto => format!("Non ripetuto. {INCERTO}"),
                }
            });
        }
        if m.chiavi.len() >= CHIAVI_MAX {
            return Err("Troppi comandi in questa sessione: riavvia is-assist-agente.".to_owned());
        }
        m.chiavi.insert(k.to_owned(), (impronta, Esito::Incerto));
        Ok(k.to_owned())
    }

    pub fn concludi(&self, chiave: &str, esito: Esito) {
        if let Some(c) = self.blocca().chiavi.get_mut(chiave) {
            c.1 = esito;
        }
    }

    /// Collegamento nuovo: vale la finestra autorizzata adesso, l'immagine di prima no.
    /// Chiavi e frequenza restano: ricollegarsi non le azzera.
    pub fn nuovo_collegamento(&self, finestra: Option<&str>) {
        let mut m = self.blocca();
        m.finestra = finestra.filter(|f| !f.is_empty()).map(str::to_owned);
        m.vista = None;
    }

    /// `valutaSchermata` di P10-07, rifatta nel motore. Se concessa, conta per la frequenza.
    pub fn valuta_schermata(&self, v: &Value, adesso: Instant) -> Result<Istruzione, String> {
        const CAMPI: [&str; 9] = ["versione", "comando", "chiave", "schermo", "regione", "fornitore", "finestraAutorizzata", "finestre", "campiPassword"];
        let mut m = self.blocca();
        let mut no: Vec<&str> = Vec::new();
        // Anche `larghezza` e `conserva`: qui non si ridimensiona e non si conserva.
        if v.as_object().map_or(true, |o| o.keys().any(|k| !CAMPI.contains(&k.as_str()))) {
            no.push("campi non previsti");
        }
        let da = |t: &Instant| adesso.saturating_duration_since(*t);
        m.concesse.retain(|t| da(t) < Duration::from_secs(60));
        if m.concesse.iter().any(|t| da(t) < INTERVALLO_MINIMO) {
            no.push("schermate troppo ravvicinate");
        }
        if m.concesse.len() >= MASSIMO_AL_MINUTO {
            no.push("troppe schermate in un minuto");
        }
        if v.get("fornitore").map_or(false, |f| f != "locale") {
            no.push("una schermata non va mai a un modello cloud");
        }
        let id = |f: &Value| f.get("id").and_then(Value::as_str).filter(|i| !i.is_empty()).map(str::to_owned);
        let autorizzata = v.get("finestraAutorizzata").and_then(|f| Some((id(f)?, Rettangolo::da(f)?))).filter(|(i, _)| m.finestra.as_ref() == Some(i));
        if autorizzata.is_none() {
            no.push("nessuna finestra autorizzata");
        }
        let regione = v.get("regione").and_then(Rettangolo::da);
        match (&regione, &autorizzata) {
            (None, _) => no.push("regione non valida"),
            (Some(r), f) => {
                if r.l > LARGHEZZA_MAX || r.a > ALTEZZA_MAX {
                    no.push("schermata troppo grande");
                }
                if f.as_ref().map_or(false, |(_, f)| !f.contiene(r)) {
                    no.push("regione fuori dalla finestra autorizzata");
                }
            }
        }
        // Tutte le finestre visibili, tranne quella autorizzata e quelle che le stanno dietro.
        let finestre: Option<Vec<Option<Rettangolo>>> = v.get("finestre").and_then(Value::as_array).and_then(|e| {
            e.iter()
                .map(|f| {
                    let (i, r) = (id(f)?, Rettangolo::da(f)?);
                    let sua = autorizzata.as_ref().map_or(false, |(a, _)| *a == i);
                    Some((!sua && f.get("dietro") != Some(&Value::Bool(true))).then_some(r))
                })
                .collect()
        });
        if finestre.is_none() {
            no.push("elenco delle finestre mancante o non valido");
        }
        let password: Option<Vec<Rettangolo>> = v.get("campiPassword").and_then(Value::as_array).and_then(|e| e.iter().map(Rettangolo::da).collect());
        if password.is_none() {
            no.push("elenco dei campi password mancante o non valido");
        }
        match (regione, finestre, password) {
            (Some(regione), Some(finestre), Some(password)) if no.is_empty() => {
                m.concesse.push(adesso);
                let oscura = password.iter().chain(finestre.iter().flatten()).filter_map(|r| r.ritaglia(&regione)).collect();
                Ok(Istruzione { regione, oscura })
            }
            _ => Err(format!("Schermata rifiutata: {}.", no.join("; "))),
        }
    }

    /// L'immagine consegnata: da adesso le coordinate di clic e scorri sono le sue.
    pub fn consegnata(&self, schermo: usize, regione: Rettangolo, oscura: Vec<Rettangolo>) {
        self.blocca().vista = Some(Vista { schermo, regione, oscura });
    }

    /// Da coordinate dell'ultima immagine a coordinate dello schermo `corrente`.
    pub fn punto(&self, corrente: usize, x: Option<f64>, y: Option<f64>) -> Result<(f64, f64), String> {
        let (Some(x), Some(y)) = (x, y) else { return Err("Mancano x e y: servono sempre, dentro l'ultima schermata.".to_owned()) };
        let m = self.blocca();
        let v = m.vista.as_ref().filter(|v| v.schermo == corrente).ok_or("Prima serve una schermata di questo schermo.")?;
        let immagine = Rettangolo { x: 0, y: 0, ..v.regione };
        if !immagine.contiene_punto(x, y) || v.oscura.iter().any(|r| r.contiene_punto(x, y)) {
            return Err("Punto fuori dalla finestra autorizzata: comando NON inviato.".to_owned());
        }
        Ok((x + v.regione.x as f64, y + v.regione.y as f64))
    }
}

/// Taglia la regione (rispetto all'immagine intera `w`x`h`, RGBA) e copre di nero le aree da oscurare.
pub(crate) fn taglia_e_copri(rgba: &[u8], w: usize, h: usize, regione: &Rettangolo, oscura: &[Rettangolo]) -> Result<Vec<u8>, String> {
    let intera = Rettangolo { x: 0, y: 0, l: w as i64, a: h as i64 };
    if rgba.len() != w * h * 4 || !intera.contiene(regione) {
        return Err("Schermata rifiutata: la regione non sta nello schermo.".to_owned());
    }
    let (x, y, l, a) = (regione.x as usize, regione.y as usize, regione.l as usize, regione.a as usize);
    let mut fuori = Vec::with_capacity(l * a * 4);
    for riga in y..y + a {
        let da = (riga * w + x) * 4;
        fuori.extend_from_slice(&rgba[da..da + l * 4]);
    }
    for r in oscura {
        let (x0, x1) = (r.x.clamp(0, l as i64) as usize, (r.x + r.l).clamp(0, l as i64) as usize);
        for riga in r.y.clamp(0, a as i64) as usize..(r.y + r.a).clamp(0, a as i64) as usize {
            for p in fuori[(riga * l + x0) * 4..(riga * l + x1) * 4].chunks_exact_mut(4) {
                p.copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    Ok(fuori)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn richiesta() -> Value {
        json!({
            "comando": "schermata",
            "regione": { "x": 100, "y": 100, "larghezza": 400, "altezza": 300 },
            "finestraAutorizzata": { "id": "w1", "x": 100, "y": 100, "larghezza": 800, "altezza": 600 },
            "finestre": [
                { "id": "w1", "x": 100, "y": 100, "larghezza": 800, "altezza": 600 },
                { "id": "w2", "x": 450, "y": 350, "larghezza": 500, "altezza": 500 },
                { "id": "w3", "x": 0, "y": 0, "larghezza": 2000, "altezza": 1000, "dietro": true }
            ],
            "campiPassword": [{ "x": 120, "y": 130, "larghezza": 50, "altezza": 20 }]
        })
    }
    fn con(k: &str, x: Value) -> Value {
        let mut v = richiesta();
        v[k] = x;
        v
    }
    fn limiti() -> Limiti {
        let l = Limiti::default();
        l.nuovo_collegamento(Some("w1"));
        l
    }

    #[test]
    fn schermata_nei_limiti_con_le_aree_da_coprire() {
        let i = limiti().valuta_schermata(&richiesta(), Instant::now()).unwrap();
        assert_eq!(i.regione, Rettangolo { x: 100, y: 100, l: 400, a: 300 });
        assert_eq!(i.oscura, vec![Rettangolo { x: 20, y: 30, l: 50, a: 20 }, Rettangolo { x: 350, y: 250, l: 50, a: 50 }]);
    }

    #[test]
    fn schermata_fuori_dai_limiti_rifiutata() {
        let rett = |x: i64, y: i64, l: i64, a: i64| json!({ "x": x, "y": y, "larghezza": l, "altezza": a });
        let mut senza_finestre = richiesta();
        senza_finestre.as_object_mut().unwrap().remove("finestre");
        let mut senza_password = richiesta();
        senza_password.as_object_mut().unwrap().remove("campiPassword");
        for (v, motivo) in [
            (con("regione", rett(99, 100, 10, 10)), "fuori dalla finestra"),
            (con("regione", rett(600, 100, 400, 300)), "fuori dalla finestra"),
            (con("regione", rett(100, 100, 1921, 300)), "troppo grande"),
            (con("regione", rett(100, 100, 400, 1201)), "troppo grande"),
            (con("regione", rett(100, 100, 0, 300)), "regione non valida"),
            (con("regione", json!({ "x": 100.5, "y": 100, "larghezza": 4, "altezza": 3 })), "regione non valida"),
            (con("regione", rett(100, 100, i64::MAX, 300)), "regione non valida"),
            (con("finestraAutorizzata", json!({ "id": "w2", "x": 0, "y": 0, "larghezza": 1900, "altezza": 1000 })), "nessuna finestra"),
            (senza_finestre, "elenco delle finestre"),
            (con("finestre", json!([{ "x": 0, "y": 0, "larghezza": 10, "altezza": 10 }])), "elenco delle finestre"),
            (senza_password, "campi password"),
            (con("campiPassword", json!([{ "x": 1 }])), "campi password"),
            (con("fornitore", json!("anthropic")), "modello cloud"),
            (con("fornitore", Value::Null), "modello cloud"),
            (con("conserva", json!({ "motivo": "verifica-esito" })), "campi non previsti"),
            (con("larghezza", json!(3840)), "campi non previsti"),
        ] {
            let e = limiti().valuta_schermata(&v, Instant::now()).unwrap_err();
            assert!(e.contains(motivo), "{v}: {e}");
        }
        assert!(limiti().valuta_schermata(&con("fornitore", json!("locale")), Instant::now()).is_ok());
        // Senza finestra autorizzata al collegamento non si vede niente.
        assert!(Limiti::default().valuta_schermata(&richiesta(), Instant::now()).unwrap_err().contains("nessuna finestra"));
    }

    #[test]
    fn frequenza_massima_anche_ricollegandosi() {
        let (l, t) = (limiti(), Instant::now());
        let dopo = |ms: u64| t + Duration::from_millis(ms);
        assert!(l.valuta_schermata(&richiesta(), t).is_ok());
        l.nuovo_collegamento(Some("w1"));
        assert!(l.valuta_schermata(&richiesta(), dopo(1999)).unwrap_err().contains("ravvicinate"));
        for i in 1..12 {
            assert!(l.valuta_schermata(&richiesta(), dopo(i * 2000)).is_ok(), "{i}");
        }
        assert!(l.valuta_schermata(&richiesta(), dopo(30_000)).unwrap_err().contains("in un minuto"));
        assert!(l.valuta_schermata(&richiesta(), dopo(60_000)).is_ok());
    }

    #[test]
    fn taglio_e_copertura() {
        // 4x3, il rosso di ogni pixel e' il suo numero.
        let rgba: Vec<u8> = (0..12u8).flat_map(|i| [i, 9, 9, 255]).collect();
        let r = Rettangolo { x: 1, y: 1, l: 3, a: 2 };
        let t = taglia_e_copri(&rgba, 4, 3, &r, &[Rettangolo { x: 2, y: 0, l: 9, a: 1 }]).unwrap();
        assert_eq!(t.chunks(4).map(|p| p[0]).collect::<Vec<_>>(), vec![5, 6, 0, 9, 10, 11]);
        assert_eq!(&t[8..12], &[0, 0, 0, 255]);
        assert!(taglia_e_copri(&rgba, 4, 3, &Rettangolo { x: 2, ..r }, &[]).is_err());
        assert!(taglia_e_copri(&rgba[4..], 4, 3, &r, &[]).is_err());
    }

    #[test]
    fn si_clicca_solo_dentro_l_ultima_immagine() {
        let l = limiti();
        assert!(l.punto(0, Some(1.0), Some(1.0)).is_err());
        l.consegnata(0, Rettangolo { x: 100, y: 50, l: 400, a: 300 }, vec![Rettangolo { x: 20, y: 30, l: 50, a: 20 }]);
        assert_eq!(l.punto(0, Some(10.0), Some(5.0)), Ok((110.0, 55.0)));
        for (x, y) in [(400.0, 5.0), (5.0, 300.0), (-1.0, 5.0), (25.0, 35.0), (f64::NAN, 5.0)] {
            assert!(l.punto(0, Some(x), Some(y)).is_err(), "{x} {y}");
        }
        assert!(l.punto(0, None, None).is_err() && l.punto(1, Some(10.0), Some(5.0)).is_err());
        l.nuovo_collegamento(Some("w1"));
        assert!(l.punto(0, Some(10.0), Some(5.0)).is_err());
    }

    #[test]
    fn una_chiave_vale_una_volta() {
        let l = Limiti::default();
        let v = json!({ "comando": "clic", "chiave": "prova-0000000001", "x": 1 });
        for k in [json!(null), json!("corta"), json!("-comincia-male-0001"), json!("con spazio 00000001"), json!("x".repeat(129))] {
            assert!(l.prenota(&json!({ "comando": "clic", "chiave": k })).is_err());
        }
        let k = l.prenota(&v).unwrap();
        // Non ancora conclusa: incerta.
        assert!(l.prenota(&v).unwrap_err().contains("incerto"));
        l.concludi(&k, Esito::Riuscito);
        assert!(l.prenota(&v).unwrap_err().contains("gia' eseguito"));
        assert!(l.prenota(&json!({ "comando": "clic", "chiave": k, "x": 2 })).unwrap_err().contains("diverso"));
    }
}
