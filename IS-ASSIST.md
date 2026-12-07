# IS Assist

IS Assist è il client di assistenza remota di [IppisWeb](https://ippisweb.com), usato dentro IS Hub.

È **basato su [RustDesk](https://github.com/rustdesk/rustdesk) 1.5.3** e, come RustDesk, è distribuito con licenza **GNU AGPLv3** (vedi `LICENSE`). Questo repository contiene il sorgente completo della versione che distribuiamo.

## Cosa cambia rispetto a RustDesk

- Nome `IS Assist` (nome interno `IS-Assist`, bundle macOS `com.ippisweb.isassist`) e icona di IS Hub.
- Server `assist.ippisweb.com` e relativa chiave pubblica già dentro (`src/is_assist.rs`), non modificabili dalle impostazioni.
- Di serie ogni sessione si accetta con un clic (`approve-mode = click`); si può passare alla password permanente da Impostazioni › Sicurezza.
- Niente aggiornamenti automatici dalle release di RustDesk (comportamento standard dei client personalizzati).
- Informazioni dell'app: «Basato su RustDesk (AGPLv3)», con il link a questo repository.
- Build: `.github/workflows/is-assist-build.yml`, solo a mano (Mac arm64 e Intel, Windows x64). Gli altri workflow di RustDesk sono stati tolti da questo branch.

Il branch di lavoro è `is-assist`, partito dal tag `1.5.3`.
