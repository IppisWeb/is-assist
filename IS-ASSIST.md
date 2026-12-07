# IS Assist

IS Assist è il client di assistenza remota di [IppisWeb](https://ippisweb.com), usato dentro IS Hub.

È **basato su [RustDesk](https://github.com/rustdesk/rustdesk) 1.5.3** e, come RustDesk, è distribuito con licenza **GNU AGPLv3** (vedi `LICENSE`). Questo repository contiene il sorgente completo della versione che distribuiamo.

## Cosa cambia rispetto a RustDesk

- Nome `IS Assist` senza trattino ovunque si vede (nome interno `IS-Assist` per cartelle, IPC e servizi; bundle macOS `com.ippisweb.isassist`). Su Mac il bundle resta `IS-Assist.app`, ma Finder, Dock e i pannelli dei permessi mostrano «IS Assist» grazie al nome localizzato (`LSHasLocalizedDisplayName` + `InfoPlist.strings`, nel passo «Rebrand the app bundle» del workflow).
- Icona azzurra (marchio IS e archi bianchi su azzurro IppisWeb `#2fa7f4`), diversa dall'icona scura di IS Hub: chi ha già IS Hub le distingue a colpo d'occhio. Colori dell'interfaccia sulla palette IppisWeb.
- Server `assist.ippisweb.com` e relativa chiave pubblica già dentro (`src/is_assist.rs`), non modificabili dalle impostazioni.
- Di serie ogni sessione si accetta con un clic (`approve-mode = click`); si può passare alla password permanente da Impostazioni › Sicurezza.
- IS Hub fa da server API (`https://ippisweb.com/api/assist`): heartbeat ogni 60 s (15 s con una sessione aperta), sysinfo essenziale, inizio e fine delle sessioni, accesso del tecnico con l'account IS Hub, rubrica dei dispositivi dei clienti.
- `is-assist://abbina/<codice>` (dall'area clienti di IS Hub) collega il computer al cliente senza dettare l'ID.
- Il cliente vede una schermata sua (`flutter/lib/desktop/pages/is_assist_home.dart`): marchio, su Mac i due permessi indispensabili (Registrazione schermo, Accessibilità) con un pulsante «Apri» ciascuno che si spunta da solo, poi il codice grande e «quando il tecnico di IppisWeb si collega, premi Accetta». Niente password vuota, niente Monitoraggio input e niente servizio all'avvio (quindi niente password di amministratore): li chiede solo la modalità tecnico.
- Il cliente vede solo il suo codice e la sessione in arrivo (modalità «solo in entrata»); sui computer del team `is-assist://tecnico` apre l'app completa (`is-assist://cliente` torna indietro), dal prossimo avvio.
- Italiano di serie (si cambia da Impostazioni).
- Windows, «Assistenza al volo»: il download da IS Hub si chiama `IS-Assist-<codice>.exe` (vanno bene anche `IS Assist-<codice>.exe` e `IS Assist <codice>.exe`) (lo serve `assist.ippisweb.com/scarica/aiuto/<codice>/IS-Assist.exe`); all'avvio della finestra principale il client manda il codice con il suo ID a IS Hub e si abbina da solo, una volta per codice (`pair_from_exe_name` in `src/is_assist.rs`).
- I file da scaricare stanno sul nostro server, `https://assist.ippisweb.com/scarica/IS-Assist-{windows.exe,mac-arm64.dmg,mac-intel.dmg}`; le release di GitHub restano per il sorgente.
- Niente aggiornamenti automatici dalle release di RustDesk (comportamento standard dei client personalizzati).
- Informazioni dell'app: «Basato su RustDesk (AGPLv3)», con il link a questo repository.
- Build: `.github/workflows/is-assist-build.yml`, solo a mano (Mac arm64 e Intel firmati e notarizzati, Windows x64). Col campo `rilascio` (es. `v1.5.3-is.2`) pubblica la release con nomi fissi: `releases/latest/download/IS-Assist-mac-arm64.dmg`, `IS-Assist-mac-intel.dmg`, `IS-Assist-windows.exe`. Gli altri workflow di RustDesk sono stati tolti da questo branch.

Il branch di lavoro è `is-assist`, partito dal tag `1.5.3`.
