#!/bin/sh
# IS Assist (IppisWeb): pulizia del computer, per Mac.
# Incorporato nel programma e lanciato da IS Assist (src/is_assist_azioni.rs) solo
# mentre il tecnico e' collegato e il cliente ha accettato.
#   pulizia_anteprima: SOLA LETTURA, misura cosa si puo' togliere.
#   pulizia: toglie SOLO le voci di IS_ASSIST_VOCI (elenco chiuso, una per riga), e solo
#            se IS_ASSIST_CONFERMA=si (il programma lo imposta quando il tecnico ha
#            confermato). Mai file personali dell'utente (le sue cartelle di lavoro).
# Si toccano solo i percorsi fissi qui sotto, mai un percorso da fuori. Si cancella
# con `find -P` (non segue i collegamenti simbolici) e solo dentro quei percorsi.
# Scrive il risultato in IS_ASSIST_OUT.
export LC_ALL=en_US.UTF-8
TIPO="$IS_ASSIST_TIPO"
OUT="$IS_ASSIST_OUT"
VOCI="$IS_ASSIST_VOCI"
[ -n "$TIPO" ] && [ -n "$OUT" ] || exit 2
HOME_DIR="${HOME:-/Users/$(id -un)}"
# Solo per la prova automatica: una cartella di prova al posto di HOME (il programma non la imposta mai).
[ -n "$IS_ASSIST_PROVA_HOME" ] && HOME_DIR="$IS_ASSIST_PROVA_HOME"
TEMP_DIR="${IS_ASSIST_PROVA_TMP:-${TMPDIR:-/private/tmp}}"
TEMP_DIR="${TEMP_DIR%/}"

j() { printf '%s' "$1" | iconv -c -f UTF-8 -t UTF-8 2>/dev/null | LC_ALL=C tr -d '\000-\010\013\014\016-\037' | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' | tr '\n\r\t' '   '; }

NOMI_voce() {
  case "$1" in
    temp_utente) echo "File temporanei dell'utente" ;;
    cache_browser) echo "Cache dei browser" ;;
    report_errori) echo "Report degli errori dei programmi" ;;
    cache_programmi) echo "Cache dei programmi" ;;
    cestino) echo "Cestino" ;;
  esac
}

# Le cartelle di una voce, una per riga: "giorni<TAB>cartella". Giorni 0 = tutto il contenuto.
CARTELLE_voce() {
  case "$1" in
    temp_utente) printf '2\t%s\n' "$TEMP_DIR" ;;
    cache_browser)
      for c in "Google/Chrome" "Microsoft Edge" "BraveSoftware/Brave-Browser" "Firefox" "com.apple.Safari" "Chromium" "com.operasoftware.Opera"; do
        printf '0\t%s/Library/Caches/%s\n' "$HOME_DIR" "$c"
      done ;;
    report_errori)
      printf '0\t%s/Library/Logs/DiagnosticReports\n' "$HOME_DIR"
      printf '0\t%s/Library/Logs/CrashReporter\n' "$HOME_DIR" ;;
    cache_programmi) printf '14\t%s/Library/Caches\n' "$HOME_DIR" ;;
    cestino) printf '0\t%s/.Trash\n' "$HOME_DIR" ;;
  esac
}

# cache_programmi non tocca le cache dei browser: hanno la loro voce.

# Byte occupati da una voce (somma delle sue cartelle, solo i file che la pulizia toglierebbe).
misura_voce() {
  tot=0
  CARTELLE_voce "$1" | while IFS="$(printf '\t')" read -r giorni dir; do
    [ -d "$dir" ] || continue
    if [ "$giorni" -gt 0 ] 2>/dev/null; then
      find -P "$dir" -xdev -type f -mtime +"$giorni" -exec stat -f '%z' {} + 2>/dev/null
    else
      find -P "$dir" -xdev -type f -exec stat -f '%z' {} + 2>/dev/null
    fi
  done | awk '{s+=$1} END{printf "%d", s}'
}

conta_voce() {
  if [ "$1" = cache_programmi ]; then
    find -P "$HOME_DIR/Library/Caches" -xdev -type f -mtime +14 \
      ! -path "*/Google/*" ! -path "*/Microsoft Edge/*" ! -path "*/BraveSoftware/*" ! -path "*/Firefox/*" ! -path "*/com.apple.Safari/*" ! -path "*/Chromium/*" ! -path "*/com.operasoftware.Opera/*" \
      -exec stat -f '%z' {} + 2>/dev/null | awk '{s+=$1} END{printf "%d", s}'
  else
    misura_voce "$1"
  fi
}

# Toglie la voce: solo file (e le cartelle rimaste vuote), dentro le sue cartelle.
togli_voce() {
  if [ "$1" = cache_programmi ]; then
    find -P "$HOME_DIR/Library/Caches" -xdev -type f -mtime +14 \
      ! -path "*/Google/*" ! -path "*/Microsoft Edge/*" ! -path "*/BraveSoftware/*" ! -path "*/Firefox/*" ! -path "*/com.apple.Safari/*" ! -path "*/Chromium/*" ! -path "*/com.operasoftware.Opera/*" \
      -delete 2>/dev/null
    return
  fi
  CARTELLE_voce "$1" | while IFS="$(printf '\t')" read -r giorni dir; do
    [ -d "$dir" ] || continue
    if [ "$giorni" -gt 0 ] 2>/dev/null; then
      find -P "$dir" -xdev -type f -mtime +"$giorni" -delete 2>/dev/null
    else
      find -P "$dir" -xdev -mindepth 1 -delete 2>/dev/null
    fi
  done
}

libero_disco() { df -k "$HOME_DIR" 2>/dev/null | awk 'NR==2 {printf "%d", $4*1024}'; }
data_iso() { date -u +%Y-%m-%dT%H:%M:%SZ; }
TUTTE="temp_utente cache_browser report_errori cache_programmi cestino"

case "$TIPO" in
  pulizia_anteprima)
    ELENCO=""
    for v in $TUTTE; do
      b=$(conta_voce "$v")
      [ "${b:-0}" -gt 0 ] || continue
      [ -n "$ELENCO" ] && ELENCO="$ELENCO,"
      ELENCO="$ELENCO{\"id\":\"$v\",\"nome\":\"$(j "$(NOMI_voce "$v")")\",\"byte\":$b}"
    done
    printf '{"versione":1,"tipo":"pulizia_anteprima","computer":"%s","quando":"%s","amministratore":false,"voci":[%s],"note":["Su Mac si leggono solo le cartelle dell utente. Il Cestino puo risultare vuoto se IS Assist non ha l accesso completo al disco."]}' \
      "$(j "$(scutil --get ComputerName 2>/dev/null)")" "$(data_iso)" "$ELENCO" > "$OUT"
    ;;
  pulizia)
    [ "$IS_ASSIST_CONFERMA" = "si" ] || { printf '{"versione":1,"tipo":"pulizia","errore":"Manca la conferma del tecnico."}' > "$OUT"; exit 0; }
    LIB_PRIMA=$(libero_disco)
    TOTALE=0
    RIGHE=""
    for v in $VOCI; do
      # Solo le voci dell'elenco chiuso.
      case " $TUTTE " in *" $v "*) ;; *) continue ;; esac
      prima=$(conta_voce "$v")
      togli_voce "$v"
      dopo=$(conta_voce "$v")
      lib=$(( ${prima:-0} - ${dopo:-0} ))
      [ "$lib" -ge 0 ] || lib=0
      TOTALE=$(( TOTALE + lib ))
      [ -n "$RIGHE" ] && RIGHE="$RIGHE,"
      RIGHE="$RIGHE{\"id\":\"$v\",\"nome\":\"$(j "$(NOMI_voce "$v")")\",\"prima\":${prima:-0},\"dopo\":${dopo:-0},\"liberati\":$lib}"
    done
    printf '{"versione":1,"tipo":"pulizia","computer":"%s","quando":"%s","liberati":%s,"voci":[%s],"libero_prima":%s,"libero_dopo":%s,"note":[]}' \
      "$(j "$(scutil --get ComputerName 2>/dev/null)")" "$(data_iso)" "$TOTALE" "$RIGHE" "${LIB_PRIMA:-0}" "$(libero_disco)" > "$OUT"
    ;;
  *) exit 3 ;;
esac
exit 0
