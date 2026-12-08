#!/bin/sh
# IS Assist (IppisWeb): controlli del tecnico in SOLA LETTURA, per Mac.
# Incorporato nel programma e lanciato da IS Assist (src/is_assist_azioni.rs) solo
# mentre il tecnico e' collegato e il cliente ha accettato. Non sposta e non
# cancella niente del cliente: scrive solo il file del risultato indicato da
# IS_ASSIST_OUT (e un elenco di lavoro accanto, che toglie a fine ricerca).
# Parametri: IS_ASSIST_TIPO e IS_ASSIST_PAROLE (una parola per riga).
export LC_ALL=en_US.UTF-8
TIPO="$IS_ASSIST_TIPO"
OUT="$IS_ASSIST_OUT"
[ -n "$TIPO" ] && [ -n "$OUT" ] || exit 2
PAROLE="$IS_ASSIST_PAROLE"
INIZIO=$(date +%s)
MAX_S=$(( ${IS_ASSIST_MINUTI:-18} * 60 ))
MAX_TROVATI=300
PARZIALE=false
HOME_DIR="${HOME:-/Users/$(id -un)}"

# Una stringa come testo JSON (senza virgolette attorno).
j() { printf '%s' "$1" | iconv -c -f UTF-8 -t UTF-8 2>/dev/null | LC_ALL=C tr -d '\000-\010\013\014\016-\037' | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' | tr '\n\r\t' '   '; }

# "byte<TAB>percorso" in ingresso -> [{"percorso":..,"byte":..}]
lista_bp() {
  iconv -c -f UTF-8 -t UTF-8 2>/dev/null | awk -F'\t' 'BEGIN{printf "["; n=0}
    NF>=2 { p=$2; gsub(/\\/,"\\\\",p); gsub(/"/,"\\\"",p); gsub(/[[:cntrl:]]/," ",p); if(n++) printf ","; printf "{\"percorso\":\"%s\",\"byte\":%s}", p, $1+0 }
    END{printf "]"}'
}

kb() { du -sk "$1" 2>/dev/null | awk '{print $1*1024}'; }
data_iso() { date -u +%Y-%m-%dT%H:%M:%SZ; }

mappa_disco() {
  SIS="$(sw_vers -productName 2>/dev/null) $(sw_vers -productVersion 2>/dev/null)"
  RAM=$(sysctl -n hw.memsize 2>/dev/null)
  MOD=$(sysctl -n hw.model 2>/dev/null)
  AVVIO=$(sysctl -n kern.boottime 2>/dev/null | sed -e 's/.*sec = \([0-9]*\).*/\1/')
  AVVIO_JSON=null
  [ -n "$AVVIO" ] && AVVIO_JSON="\"$(date -u -r "$AVVIO" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null)\""
  UNITA=$(df -kP 2>/dev/null | awk 'NR>1 && $1 ~ /^\/dev\// && !seen[$1]++ {m=$6; for(i=7;i<=NF;i++) m=m" "$i; gsub(/\\/,"\\\\",m); gsub(/"/,"\\\"",m); if(n++) printf ","; printf "{\"lettera\":\"%s\",\"tipo\":3,\"etichetta\":\"\",\"totale\":%s,\"libero\":%s,\"rete\":\"\"}", m, $2*1024, $4*1024}')
  FISICI=""
  for d in $(diskutil list physical 2>/dev/null | awk '/^\/dev\/disk/ {print $1}'); do
    info=$(diskutil info "$d" 2>/dev/null)
    nome=$(printf '%s\n' "$info" | awk -F': *' '/Device \/ Media Name/ {print $2; exit}')
    size=$(printf '%s\n' "$info" | awk -F'[(]' '/Disk Size/ {split($2,a," "); print a[1]; exit}')
    ssd=$(printf '%s\n' "$info" | awk -F': *' '/Solid State/ {print $2; exit}')
    smart=$(printf '%s\n' "$info" | awk -F': *' '/SMART Status/ {print $2; exit}')
    tipo=HDD
    [ "$ssd" = "Yes" ] && tipo=SSD
    [ -n "$FISICI" ] && FISICI="$FISICI,"
    FISICI="$FISICI{\"nome\":\"$(j "$nome")\",\"tipo\":\"$tipo\",\"byte\":${size:-0},\"salute\":\"$(j "${smart:-sconosciuta}")\",\"stato\":\"\"}"
  done
  PRINC=$(du -xk -d 1 "$HOME_DIR" 2>/dev/null | sort -rn | sed -n '2,13p' | awk -F'\t' '{printf "%s\t%s\n", $1*1024, $2}' | lista_bp)
  LIB=$(du -xk -d 2 "$HOME_DIR/Library" 2>/dev/null | sort -rn | sed -n '2,13p' | awk -F'\t' '{printf "%s\t%s\n", $1*1024, $2}' | lista_bp)
  APPS=$(du -xk -d 1 /Applications 2>/dev/null | sort -rn | sed -n '2,13p' | awk -F'\t' '{printf "%s\t%s\n", $1*1024, $2}' | lista_bp)
  GRANDI=$(find "$HOME_DIR" -xdev -type f -size +1000000 -exec stat -f '%z%t%N' {} + 2>/dev/null | sort -rn | head -15 | lista_bp)
  LIBERABILE=""
  for voce in "File temporanei di sistema|${TMPDIR:-/private/tmp}" "Cestino|$HOME_DIR/.Trash" "Cartella Download|$HOME_DIR/Downloads" "Cache dell'utente|$HOME_DIR/Library/Caches" "Registri dell'utente|$HOME_DIR/Library/Logs" "Copie di backup di iPhone e iPad|$HOME_DIR/Library/Application Support/MobileSync/Backup" "File di Xcode (DerivedData)|$HOME_DIR/Library/Developer/Xcode/DerivedData"; do
    nome=${voce%%|*}
    perc=${voce#*|}
    [ -e "$perc" ] || continue
    b=$(kb "$perc")
    [ "${b:-0}" -gt 0 ] || continue
    [ -n "$LIBERABILE" ] && LIBERABILE="$LIBERABILE,"
    LIBERABILE="$LIBERABILE{\"nome\":\"$(j "$nome")\",\"percorso\":\"$(j "$perc")\",\"byte\":$b}"
  done
  printf '{"versione":1,"tipo":"mappa_disco","computer":"%s","quando":"%s","amministratore":false,"sistema":{"nome":"%s","versione":"","ram":%s,"modello":"%s","acceso_dal":%s},"dischi_fisici":[%s],"unita":[%s],"cartelle":{"principali":%s,"un_livello_sotto":%s,"utenti":%s,"appdata":[]},"file_grandi":%s,"onedrive_senza_disco":0,"liberabile":[%s],"office_recenti":[],"file_letti":0,"parziale":%s,"note":["Su Mac si leggono la cartella dell utente, Library e Applicazioni."]}' \
    "$(j "$(scutil --get ComputerName 2>/dev/null)")" "$(data_iso)" "$(j "$SIS")" "${RAM:-0}" "$(j "$MOD")" "$AVVIO_JSON" \
    "$FISICI" "$UNITA" "$PRINC" "$LIB" "$APPS" "$GRANDI" "$LIBERABILE" "$PARZIALE" > "$OUT"
}

cerca_file() {
  RX=""
  while IFS= read -r w; do
    [ ${#w} -ge 2 ] || continue
    e=$(printf '%s' "$w" | sed -e 's/[][\.*^$+?(){}|\\/]/\\&/g' -e 's/\\\./\\.?/g' -e 's/ /[[:space:]._-]*/g')
    RX="${RX:+$RX|}$e"
  done <<EOP
$PAROLE
EOP
  if [ -z "$RX" ]; then
    printf '{"versione":1,"tipo":"cerca_file","errore":"Nessuna parola valida."}' > "$OUT"
    return
  fi
  TMP="${OUT}.lista"
  : > "$TMP"
  # Nomi e contenuto: la cartella dell'utente e la cartella condivisa; Library esclusa.
  find "$HOME_DIR" /Users/Shared -xdev \( -path "$HOME_DIR/Library" -o -name node_modules \) -prune -o -type f -print 2>/dev/null | {
    c=0
    while IFS= read -r f; do
      if [ $(( $(date +%s) - INIZIO )) -gt "$MAX_S" ]; then : > "$TMP.stop"; break; fi
      [ "$c" -ge "$MAX_TROVATI" ] && break
      nome=${f##*/}
      if printf '%s' "$nome" | grep -qiE "$RX"; then printf 'nome\t%s\n' "$f" >> "$TMP"; c=$((c + 1)); continue; fi
      case "$nome" in
        *.xlsx|*.xlsm|*.docx|*.XLSX|*.XLSM|*.DOCX|*.xls|*.doc|*.csv|*.XLS|*.DOC|*.CSV) ;;
        *) continue ;;
      esac
      # Mai leggere i file solo nel cloud: leggerli li scaricherebbe.
      case "$(stat -f %Sf "$f" 2>/dev/null)" in *dataless*) continue ;; esac
      dim=$(stat -f %z "$f" 2>/dev/null)
      [ "${dim:-0}" -le 52428800 ] || continue
      case "$nome" in
        *.xlsx|*.xlsm|*.docx|*.XLSX|*.XLSM|*.DOCX)
          if unzip -p "$f" 'xl/sharedStrings.xml' 'xl/worksheets/*.xml' 'word/document.xml' 2>/dev/null | sed -e 's/<[^>]*>/ /g' | grep -qiE "$RX"; then printf 'dentro\t%s\n' "$f" >> "$TMP"; c=$((c + 1)); fi ;;
        *)
          if grep -qaiE "$RX" "$f" 2>/dev/null || iconv -f UTF-16LE -t UTF-8 "$f" 2>/dev/null | grep -qaiE "$RX"; then printf 'dentro\t%s\n' "$f" >> "$TMP"; c=$((c + 1)); fi ;;
      esac
    done
  }
  [ -e "$TMP.stop" ] && PARZIALE=true
  TROVATI=$(awk -F'\t' 'BEGIN{n=0} NF>=2 { p=$2; gsub(/\\/,"\\\\",p); gsub(/"/,"\\\"",p); gsub(/[[:cntrl:]]/," ",p); if(n++) printf ","; printf "{\"come\":\"%s\",\"percorso\":\"%s\",\"modificato\":null,\"byte\":null}", $1, p }' "$TMP" | iconv -c -f UTF-8 -t UTF-8 2>/dev/null)
  PJ=$(printf '%s\n' "$PAROLE" | awk 'NF{gsub(/\\/,"\\\\"); gsub(/"/,"\\\""); if(n++) printf ","; printf "\"%s\"", $0}')
  printf '{"versione":1,"tipo":"cerca_file","parole":[%s],"trovati":[%s],"file_letti":0,"parziale":%s,"note":["Su Mac si cerca nella cartella dell utente e in quella condivisa."]}' "$PJ" "$TROVATI" "$PARZIALE" > "$OUT"
  rm -f "$TMP" "$TMP.stop"
}

inventario() {
  SIS=$(sw_vers -productName 2>/dev/null)
  VER=$(sw_vers -productVersion 2>/dev/null)
  RAM=$(sysctl -n hw.memsize 2>/dev/null)
  MOD=$(sysctl -n hw.model 2>/dev/null)
  CPU=$(sysctl -n machdep.cpu.brand_string 2>/dev/null)
  CORE=$(sysctl -n hw.physicalcpu 2>/dev/null)
  SER=$(system_profiler SPHardwareDataType 2>/dev/null | awk -F': ' '/Serial Number/ {print $2; exit}')
  PROG=""
  for a in /Applications/*.app /Applications/Utilities/*.app; do
    [ -d "$a" ] || continue
    v=$(defaults read "$a/Contents/Info" CFBundleShortVersionString 2>/dev/null)
    n=${a##*/}
    n=${n%.app}
    [ -n "$PROG" ] && PROG="$PROG,"
    PROG="$PROG{\"nome\":\"$(j "$n")\",\"versione\":\"$(j "$v")\",\"editore\":\"\"}"
  done
  printf '{"versione":1,"tipo":"inventario","computer":"%s","quando":"%s","sistema":{"nome":"%s","versione":"%s","architettura":"%s","acceso_dal":null},"macchina":{"produttore":"Apple","modello":"%s","seriale":"%s","ram":%s,"processore":"%s","core":%s},"programmi":[%s],"note":[]}' \
    "$(j "$(scutil --get ComputerName 2>/dev/null)")" "$(data_iso)" "$(j "$SIS")" "$(j "$VER")" "$(uname -m)" "$(j "$MOD")" "$(j "$SER")" "${RAM:-0}" "$(j "$CPU")" "${CORE:-0}" "$PROG" > "$OUT"
}

case "$TIPO" in
  mappa_disco) mappa_disco ;;
  cerca_file) cerca_file ;;
  inventario) inventario ;;
  *) exit 3 ;;
esac
exit 0
