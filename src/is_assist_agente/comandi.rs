//! IS Assist per Claude: la parte PURA dei comandi (nessuna rete, nessuno schermo),
//! cosi' si prova con `cargo test`: lettura di tasti e combinazioni, coordinate,
//! scorrimento, percorsi e limiti.

/// Una combinazione di tasti pronta per `Session::input_key`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Combinazione {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    /// Win su Windows, Cmd su Mac.
    pub comando: bool,
    /// Nome per `input_key`: un carattere solo, oppure un nome di `KEY_MAP` (VK_RETURN, Meta...).
    pub tasto: String,
}

fn nome_tasto(t: &str) -> Option<&'static str> {
    Some(match t {
        "invio" | "enter" | "return" => "VK_RETURN",
        "tab" => "VK_TAB",
        "esc" | "escape" => "VK_ESCAPE",
        "backspace" | "indietro" | "cancella" => "VK_BACK",
        "canc" | "del" | "delete" => "VK_DELETE",
        "spazio" | "space" => "VK_SPACE",
        "su" | "up" => "VK_UP",
        "giu" | "giù" | "down" => "VK_DOWN",
        "sinistra" | "left" => "VK_LEFT",
        "destra" | "right" => "VK_RIGHT",
        "home" => "VK_HOME",
        "fine" | "end" => "VK_END",
        "pagsu" | "pageup" => "VK_PRIOR",
        "paggiu" | "paggiù" | "pagedown" => "VK_NEXT",
        "ins" | "insert" => "VK_INSERT",
        "stamp" | "printscreen" => "VK_SNAPSHOT",
        "f1" => "VK_F1",
        "f2" => "VK_F2",
        "f3" => "VK_F3",
        "f4" => "VK_F4",
        "f5" => "VK_F5",
        "f6" => "VK_F6",
        "f7" => "VK_F7",
        "f8" => "VK_F8",
        "f9" => "VK_F9",
        "f10" => "VK_F10",
        "f11" => "VK_F11",
        "f12" => "VK_F12",
        _ => return None,
    })
}

/// «ctrl+v», «win+r», «alt+f4», «invio», «ctrl+shift+esc».
pub(crate) fn leggi_combinazione(testo: &str) -> Result<Combinazione, String> {
    let t = testo.trim().to_lowercase();
    if t.is_empty() || t.chars().count() > 40 {
        return Err("Indica una combinazione, per esempio ctrl+v oppure win+r.".to_owned());
    }
    let mut c = Combinazione {
        alt: false,
        ctrl: false,
        shift: false,
        comando: false,
        tasto: String::new(),
    };
    // Il segno «+» da solo e' un tasto: «ctrl++» vale ctrl e «+».
    let pezzi: Vec<String> = if t == "+" {
        vec!["+".to_owned()]
    } else if let Some(prima) = t.strip_suffix("++") {
        let mut v: Vec<String> = prima.split('+').map(|p| p.trim().to_owned()).collect();
        v.push("+".to_owned());
        v
    } else {
        t.split('+').map(|p| p.trim().to_owned()).collect()
    };
    let n = pezzi.len();
    for (i, p) in pezzi.iter().enumerate() {
        if p.is_empty() {
            return Err("Combinazione non valida.".to_owned());
        }
        let ultimo = i + 1 == n;
        match p.as_str() {
            "ctrl" | "control" | "ctl" if !ultimo || n > 1 => c.ctrl = true,
            "alt" | "opzione" | "option" if !ultimo || n > 1 => c.alt = true,
            "shift" | "maiusc" if !ultimo || n > 1 => c.shift = true,
            "win" | "windows" | "cmd" | "command" | "meta" | "super" if !ultimo || n > 1 => c.comando = true,
            altro => {
                if !ultimo {
                    return Err(format!("«{altro}» non e' un modificatore (ctrl, alt, shift, win/cmd)."));
                }
                if let Some(nome) = nome_tasto(altro) {
                    c.tasto = nome.to_owned();
                } else if matches!(altro, "win" | "windows" | "cmd" | "command" | "meta" | "super") {
                    c.tasto = "Meta".to_owned();
                } else if matches!(altro, "ctrl" | "control" | "alt" | "shift") {
                    return Err("Un modificatore da solo non si preme: aggiungi un tasto (per esempio ctrl+v).".to_owned());
                } else if altro.chars().count() == 1 {
                    c.tasto = altro.to_owned();
                } else {
                    return Err(format!("Tasto «{altro}» non previsto."));
                }
            }
        }
    }
    if c.tasto.is_empty() {
        return Err("Manca il tasto.".to_owned());
    }
    Ok(c)
}

/// La scala tra l'immagine che Claude ha visto e lo schermo vero.
pub(crate) fn verso_schermo(x: f64, y: f64, scala: f64) -> (i32, i32) {
    let s = if scala.is_finite() && scala > 0.0 { scala } else { 1.0 };
    ((x * s).round() as i32, (y * s).round() as i32)
}

/// Le dimensioni dell'immagine consegnata: larghezza richiesta (200-3840), mai piu' grande dell'originale.
pub(crate) fn dimensioni_uscita(w: usize, h: usize, larghezza: Option<u32>) -> (u32, u32, f64) {
    let voluta = larghezza.unwrap_or(1280).clamp(200, 3840) as usize;
    let nuova_w = voluta.min(w.max(1));
    let nuova_h = ((h.max(1) as f64) * (nuova_w as f64) / (w.max(1) as f64)).round().max(1.0) as usize;
    let scala = w.max(1) as f64 / nuova_w as f64;
    (nuova_w as u32, nuova_h as u32, scala)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direzione {
    Su,
    Giu,
    Sinistra,
    Destra,
}

pub(crate) fn leggi_direzione(t: &str) -> Result<Direzione, String> {
    match t.trim().to_lowercase().as_str() {
        "su" | "up" => Ok(Direzione::Su),
        "giu" | "giù" | "down" => Ok(Direzione::Giu),
        "sinistra" | "left" => Ok(Direzione::Sinistra),
        "destra" | "right" => Ok(Direzione::Destra),
        _ => Err("Direzione: su, giu, sinistra o destra.".to_owned()),
    }
}

/// (x, y) di un evento «rotella»: la stessa convenzione del client (giu = y negativo).
pub(crate) fn passi_rotella(d: Direzione, quantita: i32) -> (i32, i32) {
    let q = quantita.clamp(1, 30);
    match d {
        Direzione::Su => (0, q),
        Direzione::Giu => (0, -q),
        Direzione::Sinistra => (q, 0),
        Direzione::Destra => (-q, 0),
    }
}

pub(crate) const SCRIVI_MAX: usize = 2000;

/// Il testo da scrivere: niente caratteri di controllo (tranne a capo e tab), al massimo 2000 caratteri.
pub(crate) fn testo_da_scrivere(t: &str) -> Result<String, String> {
    let pulito: String = t.chars().filter(|c| !c.is_control() || *c == '\n' || *c == '\t').collect();
    if pulito.is_empty() {
        return Err("Niente da scrivere.".to_owned());
    }
    if pulito.chars().count() > SCRIVI_MAX {
        return Err(format!("Testo troppo lungo (al massimo {SCRIVI_MAX} caratteri alla volta)."));
    }
    Ok(pulito)
}

/// Un percorso del computer del cliente: non vuoto, senza caratteri di controllo, lungo al massimo 1024.
pub(crate) fn percorso_remoto(p: &str) -> Result<String, String> {
    let p = p.trim();
    if p.is_empty() || p.chars().count() > 1024 || p.chars().any(|c| c.is_control()) {
        return Err("Percorso non valido.".to_owned());
    }
    Ok(p.to_owned())
}

/// Il nome del file locale per un file scaricato: solo l'ultimo pezzo del percorso del cliente, ripulito.
pub(crate) fn nome_locale(percorso_remoto: &str) -> String {
    let base = percorso_remoto.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("file");
    let pulito: String = base
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let pulito = pulito.trim_matches('.').trim().to_owned();
    if pulito.is_empty() {
        "file".to_owned()
    } else {
        pulito.chars().take(120).collect()
    }
}

/// L'ID del cliente: da 6 a 12 cifre (anche con spazi); l'ID con «@server» non e' ammesso (il server e' fisso).
pub(crate) fn leggi_id(t: &str) -> Result<String, String> {
    let s: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    if s.len() >= 6 && s.len() <= 12 && s.chars().all(|c| c.is_ascii_digit()) {
        Ok(s)
    } else {
        Err("L'ID del cliente sono da 6 a 12 cifre (quello che il cliente legge in IS Assist).".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinazioni() {
        let c = leggi_combinazione("Ctrl+V").unwrap();
        assert!(c.ctrl && !c.alt && !c.shift && !c.comando);
        assert_eq!(c.tasto, "v");
        let c = leggi_combinazione("win+r").unwrap();
        assert!(c.comando);
        assert_eq!(c.tasto, "r");
        let c = leggi_combinazione("ctrl+shift+esc").unwrap();
        assert!(c.ctrl && c.shift);
        assert_eq!(c.tasto, "VK_ESCAPE");
        assert_eq!(leggi_combinazione("invio").unwrap().tasto, "VK_RETURN");
        assert_eq!(leggi_combinazione("alt+f4").unwrap().tasto, "VK_F4");
        assert_eq!(leggi_combinazione("win").unwrap().tasto, "Meta");
        let c = leggi_combinazione("ctrl++").unwrap();
        assert!(c.ctrl);
        assert_eq!(c.tasto, "+");
    }

    #[test]
    fn combinazioni_non_valide() {
        for t in ["", "ctrl+", "+v+", "ctrl+alt", "ctrl+inesistente", "v+ctrl", &"a".repeat(80)] {
            assert!(leggi_combinazione(t).is_err(), "{t}");
        }
    }

    #[test]
    fn coordinate_e_scala() {
        assert_eq!(verso_schermo(100.0, 50.0, 2.0), (200, 100));
        assert_eq!(verso_schermo(100.0, 50.0, 0.0), (100, 50));
        assert_eq!(verso_schermo(100.4, 50.5, f64::NAN), (100, 51));
        let (w, h, s) = dimensioni_uscita(2560, 1440, None);
        assert_eq!((w, h), (1280, 720));
        assert!((s - 2.0).abs() < 1e-9);
        let (w, h, s) = dimensioni_uscita(800, 600, Some(1920));
        assert_eq!((w, h, s), (800, 600, 1.0));
        assert_eq!(dimensioni_uscita(5120, 2880, Some(50)).0, 200);
    }

    #[test]
    fn rotella() {
        assert_eq!(passi_rotella(Direzione::Giu, 3), (0, -3));
        assert_eq!(passi_rotella(Direzione::Su, 100), (0, 30));
        assert_eq!(leggi_direzione("Giù").unwrap(), Direzione::Giu);
        assert!(leggi_direzione("diagonale").is_err());
    }

    #[test]
    fn testo_e_percorsi() {
        assert_eq!(testo_da_scrivere("ciao\u{0}\u{7} mondo\n").unwrap(), "ciao mondo\n");
        assert!(testo_da_scrivere("\u{0}").is_err());
        assert!(testo_da_scrivere(&"x".repeat(SCRIVI_MAX + 1)).is_err());
        assert!(percorso_remoto("C:\\Users\\Mario").is_ok());
        assert!(percorso_remoto("a\nb").is_err());
        assert!(percorso_remoto("  ").is_err());
        assert_eq!(nome_locale("C:\\Users\\Mario\\Documenti\\registro: 2025?.xlsx"), "registro_ 2025_.xlsx");
        assert_eq!(nome_locale("/Users/m/../../etc/passwd"), "passwd");
        assert_eq!(nome_locale("C:\\"), "C_");
        assert_eq!(nome_locale("..."), "file");
    }

    #[test]
    fn id_cliente() {
        assert_eq!(leggi_id("487 472 421").unwrap(), "487472421");
        assert!(leggi_id("487472421@server").is_err());
        assert!(leggi_id("12345").is_err());
        assert!(leggi_id("abcdefg").is_err());
    }
}
