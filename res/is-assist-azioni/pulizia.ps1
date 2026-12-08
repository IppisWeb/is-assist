# IS Assist (IppisWeb): pulizia del computer, per Windows.
# Incorporato nel programma e lanciato da IS Assist (src/is_assist_azioni.rs) solo
# mentre il tecnico e' collegato e il cliente ha accettato.
#   pulizia_anteprima: SOLA LETTURA, misura cosa si puo' togliere.
#   pulizia: toglie SOLO le voci di un elenco chiuso, e solo se il programma ha
#            ricevuto la conferma del tecnico (conferma = true). Mai file
#            personali dell'utente (le sue cartelle di lavoro).
# Si toccano solo i percorsi fissi qui sotto. Non si segue nessun collegamento
# (giunzioni e link simbolici si saltano). Parametri: IS_ASSIST_PARAMS (JSON
# {"tipo": ..., "voci": [...], "conferma": true}); risultato in IS_ASSIST_OUT.
$ErrorActionPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'

$p = $null
try { $p = $env:IS_ASSIST_PARAMS | ConvertFrom-Json } catch {}
$esci = $env:IS_ASSIST_OUT
if (-not $p -or -not $esci) { exit 2 }
$tipo = [string]$p.tipo

$MINUTI_MAX = if ($env:IS_ASSIST_MINUTI) { [double]$env:IS_ASSIST_MINUTI } else { 18 }
$orologio = [Diagnostics.Stopwatch]::StartNew()
$TUTTE = @('temp_utente', 'temp_sistema', 'aggiornamenti_scaricati', 'cache_browser', 'miniature', 'report_errori', 'cestino')
$NOMI = @{
  temp_utente = "File temporanei dell'utente"
  temp_sistema = 'File temporanei del sistema'
  aggiornamenti_scaricati = 'Aggiornamenti di Windows gia scaricati'
  cache_browser = 'Cache dei browser'
  miniature = 'Miniature delle immagini'
  report_errori = 'Report degli errori dei programmi'
  cestino = 'Cestino'
}
# Solo per la prova automatica (workflow is-assist-prova-script): una cartella al
# posto dei percorsi veri, una sottocartella per voce. Il programma non la imposta mai.
$PROVA = $env:IS_ASSIST_PROVA_RADICE

function Scrivi-Risultato($oggetto) {
  $json = $oggetto | ConvertTo-Json -Depth 8 -Compress
  [IO.File]::WriteAllText($esci, $json, (New-Object Text.UTF8Encoding($false)))
}

function E-Amministratore {
  try { return ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) } catch { return $false }
}

# Le regole di ogni voce: cartelle fisse, filtro sul nome (carattere jolly) e giorni (0 = tutto).
function Regole-Voce([string]$id) {
  if ($PROVA) { return @(@{ radice = (Join-Path $PROVA $id); filtro = '*'; giorni = 0; cestino = ($id -eq 'cestino') }) }
  $loc = $env:LOCALAPPDATA
  $win = $env:SystemRoot
  $dati = $env:ProgramData
  switch ($id) {
    'temp_utente' { return @(@{ radice = $env:TEMP; filtro = '*'; giorni = 1 }) }
    'temp_sistema' { return @(@{ radice = (Join-Path $win 'Temp'); filtro = '*'; giorni = 1 }) }
    'aggiornamenti_scaricati' { return @(@{ radice = (Join-Path $win 'SoftwareDistribution\Download'); filtro = '*'; giorni = 0 }) }
    'miniature' { return @(@{ radice = (Join-Path $loc 'Microsoft\Windows\Explorer'); filtro = '*cache_*.db'; giorni = 0; soloLivello = $true }) }
    'report_errori' { return @(
        @{ radice = (Join-Path $loc 'Microsoft\Windows\WER\ReportArchive'); filtro = '*'; giorni = 0 },
        @{ radice = (Join-Path $loc 'Microsoft\Windows\WER\ReportQueue'); filtro = '*'; giorni = 0 },
        @{ radice = (Join-Path $dati 'Microsoft\Windows\WER\ReportArchive'); filtro = '*'; giorni = 0 },
        @{ radice = (Join-Path $dati 'Microsoft\Windows\WER\ReportQueue'); filtro = '*'; giorni = 0 }) }
    'cache_browser' {
      $r = @()
      # Solo le cartelle della cache di ogni profilo: mai Cookies, password, cronologia.
      foreach ($b in @('Google\Chrome\User Data', 'Microsoft\Edge\User Data', 'BraveSoftware\Brave-Browser\User Data')) {
        $base = Join-Path $loc $b
        if (-not (Test-Path -LiteralPath $base)) { continue }
        foreach ($prof in (Get-ChildItem -LiteralPath $base -Directory -Force)) {
          if ($prof.Name -ne 'Default' -and $prof.Name -notlike 'Profile *') { continue }
          foreach ($c in @('Cache', 'Code Cache', 'GPUCache', 'Service Worker\CacheStorage')) { $r += @{ radice = (Join-Path $prof.FullName $c); filtro = '*'; giorni = 0 } }
        }
      }
      $ff = Join-Path $loc 'Mozilla\Firefox\Profiles'
      if (Test-Path -LiteralPath $ff) { foreach ($prof in (Get-ChildItem -LiteralPath $ff -Directory -Force)) { $r += @{ radice = (Join-Path $prof.FullName 'cache2'); filtro = '*'; giorni = 0 } } }
      return $r
    }
    default { return @() }
  }
}

# Tutti i file di una cartella, senza seguire collegamenti (giunzioni, link simbolici).
function Elenca-File([string]$radice, [string]$filtro, [int]$giorni, [bool]$soloLivello) {
  if (-not $radice -or -not (Test-Path -LiteralPath $radice)) { return }
  $limite = (Get-Date).AddDays(-$giorni)
  $pila = New-Object System.Collections.Stack
  $pila.Push($radice)
  while ($pila.Count -gt 0) {
    $d = $pila.Pop()
    $voci = $null
    try { $voci = Get-ChildItem -LiteralPath $d -Force -ErrorAction Stop } catch { continue }
    foreach ($v in $voci) {
      if ($v.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
      if ($v.PSIsContainer) { if (-not $soloLivello) { $pila.Push($v.FullName) }; continue }
      if ($filtro -ne '*' -and ($v.Name -notlike $filtro)) { continue }
      if ($giorni -gt 0 -and $v.LastWriteTime -gt $limite) { continue }
      $v
    }
  }
}

# Le cartelle sotto una radice (mai la radice), senza seguire collegamenti.
function Elenca-Cartelle([string]$radice) {
  $pila = New-Object System.Collections.Stack
  $pila.Push($radice)
  while ($pila.Count -gt 0) {
    $d = $pila.Pop()
    $voci = $null
    try { $voci = Get-ChildItem -LiteralPath $d -Force -Directory -ErrorAction Stop } catch { continue }
    foreach ($v in $voci) {
      if ($v.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
      $pila.Push($v.FullName)
      $v.FullName
    }
  }
}

function Misura-Cestino {
  $tot = [int64]0
  try {
    $sh = New-Object -ComObject Shell.Application
    foreach ($i in $sh.Namespace(0xA).Items()) { $tot += [int64]$i.Size }
  } catch {}
  return $tot
}

function Misura-Voce([string]$id) {
  if ($id -eq 'cestino' -and -not $PROVA) { return (Misura-Cestino) }
  $tot = [int64]0
  foreach ($r in (Regole-Voce $id)) {
    foreach ($f in (Elenca-File $r.radice $r.filtro $r.giorni ([bool]$r.soloLivello))) { $tot += [int64]$f.Length }
  }
  return $tot
}

function Togli-Voce([string]$id) {
  $saltati = 0
  if ($id -eq 'cestino' -and -not $PROVA) {
    try { Clear-RecycleBin -Force -ErrorAction Stop } catch { $saltati++ }
    return $saltati
  }
  foreach ($r in (Regole-Voce $id)) {
    foreach ($f in @(Elenca-File $r.radice $r.filtro $r.giorni ([bool]$r.soloLivello))) {
      if ($orologio.Elapsed.TotalMinutes -gt $MINUTI_MAX) { return $saltati }
      try { [IO.File]::Delete($f.FullName) } catch {}
      if (Test-Path -LiteralPath $f.FullName) { $saltati++ }
    }
    # Le cartelle rimaste vuote (mai la radice, mai i collegamenti).
    if ($r.giorni -eq 0 -and $r.filtro -eq '*' -and -not $r.soloLivello -and (Test-Path -LiteralPath $r.radice)) {
      $cartelle = @(Elenca-Cartelle $r.radice | Sort-Object { $_.Length } -Descending)
      foreach ($c in $cartelle) {
        if (-not (Get-ChildItem -LiteralPath $c -Force -ErrorAction SilentlyContinue)) { try { [IO.Directory]::Delete($c) } catch {} }
      }
    }
  }
  return $saltati
}

$disco = $env:SystemDrive
function Libero-Disco { try { return [int64](Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='$disco'").FreeSpace } catch { return [int64]0 } }

$admin = E-Amministratore
$note = New-Object System.Collections.ArrayList
if (-not $admin) { [void]$note.Add('IS Assist non gira come amministratore: i file temporanei del sistema e gli aggiornamenti scaricati non si leggono ne si tolgono.') }

if ($tipo -eq 'pulizia_anteprima') {
  $voci = @()
  foreach ($id in $TUTTE) {
    $b = Misura-Voce $id
    if ($b -gt 0) { $voci += [pscustomobject]@{ id = $id; nome = $NOMI[$id]; byte = $b } }
  }
  Scrivi-Risultato ([pscustomobject]@{ versione = 1; tipo = 'pulizia_anteprima'; computer = $env:COMPUTERNAME; quando = (Get-Date).ToUniversalTime().ToString('o'); amministratore = $admin; voci = $voci; note = @($note) })
  exit 0
}

if ($tipo -eq 'pulizia') {
  if ($p.conferma -ne $true) { Scrivi-Risultato ([pscustomobject]@{ versione = 1; tipo = 'pulizia'; errore = 'Manca la conferma del tecnico.' }); exit 0 }
  $prima = Libero-Disco
  $righe = @()
  $totale = [int64]0
  foreach ($id in @($p.voci)) {
    $id = [string]$id
    # Solo le voci dell'elenco chiuso.
    if ($TUTTE -notcontains $id) { continue }
    $pre = Misura-Voce $id
    $salt = Togli-Voce $id
    $dopo = Misura-Voce $id
    $lib = [Math]::Max([int64]0, $pre - $dopo)
    $totale += $lib
    $righe += [pscustomobject]@{ id = $id; nome = $NOMI[$id]; prima = $pre; dopo = $dopo; liberati = $lib; saltati = $salt }
  }
  Scrivi-Risultato ([pscustomobject]@{ versione = 1; tipo = 'pulizia'; computer = $env:COMPUTERNAME; quando = (Get-Date).ToUniversalTime().ToString('o'); liberati = $totale; voci = $righe; libero_prima = $prima; libero_dopo = (Libero-Disco); note = @($note) })
  exit 0
}
exit 3
