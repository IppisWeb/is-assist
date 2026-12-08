# IS Assist (IppisWeb): controlli del tecnico in SOLA LETTURA, per Windows.
# Incorporato nel programma e lanciato da IS Assist (src/is_assist_azioni.rs) solo
# mentre il tecnico e' collegato e il cliente ha accettato. Niente viene scritto,
# spostato o cancellato sul computer, tranne il file del risultato indicato da
# IS_ASSIST_OUT. Parametri: IS_ASSIST_PARAMS (JSON {"tipo": ..., "parole": [...]}).
# Il file del risultato e' un JSON UTF-8: il programma lo rimanda a IS Hub.
$ErrorActionPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.IO.Compression.FileSystem

$p = $null
try { $p = $env:IS_ASSIST_PARAMS | ConvertFrom-Json } catch {}
$esci = $env:IS_ASSIST_OUT
if (-not $p -or -not $esci) { exit 2 }
$tipo = [string]$p.tipo

$MAX_TROVATI = 300
$MAX_RIGHE = 40
$note = New-Object System.Collections.ArrayList
$orologio = [Diagnostics.Stopwatch]::StartNew()
$MINUTI_MAX = if ($env:IS_ASSIST_MINUTI) { [double]$env:IS_ASSIST_MINUTI } else { 18 }
$fermata = $false

function Scrivi-Risultato($oggetto) {
  $json = $oggetto | ConvertTo-Json -Depth 8 -Compress
  [IO.File]::WriteAllText($esci, $json, (New-Object Text.UTF8Encoding($false)))
}

function Iso($d) { if ($d) { ([DateTime]$d).ToString('o') } else { $null } }

# ---- Il Cestino: i file $I (versione 1 e 2) ---------------------------------
# 0: versione (8 byte) - 8: dimensione (8) - 16: data di eliminazione FILETIME (8)
# versione 2: 24 lunghezza in caratteri (4), dal 28 il percorso UTF-16
# versione 1: dal 24 il percorso, 520 byte fissi
function Leggi-FileI([string]$file) {
  $b = [IO.File]::ReadAllBytes($file)
  if ($b.Length -lt 28) { return $null }
  $v = [BitConverter]::ToInt64($b, 0)
  if ($v -ne 1 -and $v -ne 2) { return $null }
  $dim = [BitConverter]::ToInt64($b, 8)
  $ft = [BitConverter]::ToInt64($b, 16)
  if ($v -eq 2) {
    $n = [BitConverter]::ToInt32($b, 24); $off = 28
    if ($n -lt 1 -or $n -gt 32768 -or ($off + 2 * $n) -gt $b.Length) { return $null }
    $len = 2 * $n
  } else {
    $off = 24; $len = [Math]::Min(520, $b.Length - 24)
  }
  $s = [Text.Encoding]::Unicode.GetString($b, $off, $len)
  $z = $s.IndexOf([char]0)
  if ($z -ge 0) { $s = $s.Substring(0, $z) }
  if (-not $s) { return $null }
  $d = $null
  if ($ft -gt 0) { try { $d = [DateTime]::FromFileTimeUtc($ft).ToString('o') } catch {} }
  return [pscustomobject]@{ percorso = $s; dimensione = $dim; eliminato = $d }
}

# ---- Le parole: ogni parola diventa un'espressione che tollera punti e spazi diversi ----
function Espressione-Parole($parole) {
  $pezzi = @()
  foreach ($w in @($parole)) {
    $w = ([string]$w).Trim()
    if ($w.Length -lt 2) { continue }
    $e = [regex]::Escape($w)
    $e = $e -replace '\\\.', '\.?'
    $e = $e -replace '\\ ', '[\s._-]*'
    $pezzi += $e
  }
  if (-not $pezzi.Count) { return $null }
  return ($pezzi -join '|')
}

function Unita-Locali() { @(Get-CimInstance Win32_LogicalDisk | Where-Object { $_.DriveType -eq 3 } | ForEach-Object { $_.DeviceID }) }

# Solo per la prova automatica (workflow is-assist-prova-script): una cartella di
# prova al posto dei dischi e un finto Cestino. Il programma non le imposta mai.
$PROVA_RADICE = $env:IS_ASSIST_PROVA_RADICE
$PROVA_CESTINO = $env:IS_ASSIST_PROVA_CESTINO

# ======================================================================
#  Analisi del disco
# ======================================================================
function Mappa-Disco {
  $cartelle = @{}
  $grandi = New-Object System.Collections.ArrayList
  $stat = @{ file = 0; nube = 0 }
  $os = Get-CimInstance Win32_OperatingSystem
  $cs = Get-CimInstance Win32_ComputerSystem
  $adm = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)

  $fisici = @(Get-PhysicalDisk | ForEach-Object { [ordered]@{ nome = [string]$_.FriendlyName; tipo = [string]$_.MediaType; byte = [double]$_.Size; salute = [string]$_.HealthStatus; stato = [string]$_.OperationalStatus } })
  $unitaTutte = @(Get-CimInstance Win32_LogicalDisk)
  $unita = @($unitaTutte | Where-Object { $_.Size } | ForEach-Object {
    [ordered]@{ lettera = [string]$_.DeviceID; tipo = [int]$_.DriveType; etichetta = [string]$_.VolumeName; totale = [double]$_.Size; libero = [double]$_.FreeSpace; rete = [string]$_.ProviderName }
  })

  # Ultimi file aperti con Office (elenco dei recenti nel registro)
  $rec = New-Object System.Collections.ArrayList
  Get-ChildItem 'HKCU:\Software\Microsoft\Office' -Recurse | Where-Object { $_.PSChildName -eq 'File MRU' } | ForEach-Object {
    $k = $_
    foreach ($n in $k.GetValueNames()) {
      if ($n -match '^Item \d+$') { $v = [string]$k.GetValue($n); $i = $v.IndexOf('*'); if ($i -ge 0) { [void]$rec.Add($v.Substring($i + 1)) } }
    }
  }
  $recenti = @($rec | Select-Object -Unique | Select-Object -First 25)

  $locali = Unita-Locali
  foreach ($dr in $locali) {
    $pila = New-Object System.Collections.Stack
    $pila.Push((New-Object IO.DirectoryInfo ($dr + '\')))
    while ($pila.Count -gt 0) {
      if ($orologio.Elapsed.TotalMinutes -gt $MINUTI_MAX) { $script:fermata = $true; break }
      $d = $pila.Pop()
      $voci = $null
      try { $voci = $d.GetFileSystemInfos() } catch { continue }
      foreach ($i in $voci) {
        if ($i -is [IO.DirectoryInfo]) {
          if ((([int]$i.Attributes) -band 0x400) -eq 0 -or -not $i.LinkType) { $pila.Push($i) }
          continue
        }
        $stat.file++
        $len = [double]$i.Length
        if ((([int]$i.Attributes) -band 0x441000) -ne 0) { $stat.nube += $len; continue }
        $parti = $i.FullName.Split('\')
        $cartelle[$parti[0] + '\' + $parti[1]] += $len
        if ($parti.Count -gt 3) { $cartelle[[string]::Join('\', $parti, 0, 3)] += $len }
        if ($parti.Count -gt 4 -and $parti[1] -eq 'Users') { $cartelle[[string]::Join('\', $parti, 0, 4)] += $len }
        if ($parti.Count -gt 6 -and $parti[3] -eq 'AppData') { $cartelle[[string]::Join('\', $parti, 0, 6)] += $len }
        if ($len -gt 500MB) { [void]$grandi.Add([pscustomobject]@{ byte = $len; percorso = $i.FullName }) }
      }
    }
    if ($fermata) { break }
  }
  if ($fermata) { [void]$note.Add("Lettura fermata dopo $MINUTI_MAX minuti: i numeri sono parziali.") }

  function Elenco($filtro, [int]$quanti) {
    @($cartelle.GetEnumerator() | Where-Object $filtro | Sort-Object Value -Descending | Select-Object -First $quanti | ForEach-Object { [ordered]@{ percorso = [string]$_.Key; byte = [double]$_.Value } })
  }
  $principali = @()
  foreach ($dr in $locali) { $principali += Elenco { $_.Key -like "$dr\*" -and $_.Key.Split('\').Count -eq 2 } 12 }
  $unLivello = Elenco { $_.Key.Split('\').Count -eq 3 } 15
  $utenti = Elenco { $_.Key.Split('\').Count -eq 4 -and $_.Key -match '^[A-Za-z]:\\Users\\' } 15
  $appdata = Elenco { $_.Key.Split('\').Count -eq 6 } 12

  $prof = $env:USERPROFILE
  $pulizia = [ordered]@{
    'File temporanei dell''utente' = "$prof\AppData\Local\Temp"
    'File temporanei di Windows' = 'C:\Windows\Temp'
    'Aggiornamenti di Windows scaricati' = 'C:\Windows\SoftwareDistribution'
    'Cestino' = 'C:\$Recycle.Bin'
    'Vecchia installazione di Windows (Windows.old)' = 'C:\Windows.old'
    'Cartella Download' = "$prof\Downloads"
    'File di ibernazione (hiberfil.sys)' = 'C:\hiberfil.sys'
    'Memoria virtuale (pagefile.sys)' = 'C:\pagefile.sys'
  }
  $liberabile = @()
  foreach ($n in $pulizia.Keys) { $v = $cartelle[$pulizia[$n]]; if ($v) { $liberabile += [ordered]@{ nome = $n; percorso = [string]$pulizia[$n]; byte = [double]$v } } }

  Scrivi-Risultato ([ordered]@{
    versione = 1; tipo = 'mappa_disco'; computer = [string]$env:COMPUTERNAME; quando = (Iso (Get-Date)); amministratore = [bool]$adm
    sistema = [ordered]@{ nome = [string]$os.Caption; versione = [string]$os.Version; ram = [double]$cs.TotalPhysicalMemory; modello = ("{0} {1}" -f $cs.Manufacturer, $cs.Model).Trim(); acceso_dal = (Iso $os.LastBootUpTime) }
    dischi_fisici = $fisici
    unita = $unita
    cartelle = [ordered]@{ principali = $principali; un_livello_sotto = $unLivello; utenti = $utenti; appdata = $appdata }
    file_grandi = @($grandi | Sort-Object byte -Descending | Select-Object -First 15 | ForEach-Object { [ordered]@{ percorso = [string]$_.percorso; byte = [double]$_.byte } })
    onedrive_senza_disco = [double]$stat.nube
    liberabile = $liberabile
    office_recenti = $recenti
    file_letti = [int]$stat.file
    parziale = [bool]$fermata
    note = @($note)
  })
}

# ======================================================================
#  Ricerca di un file
# ======================================================================
function Cerca-File {
  $parole = @($p.parole)
  $rx = Espressione-Parole $parole
  if (-not $rx) { Scrivi-Risultato ([ordered]@{ versione = 1; tipo = 'cerca_file'; errore = 'Nessuna parola valida.' }); return }
  $trovati = New-Object System.Collections.ArrayList
  $visti = @{}
  $stat = @{ file = 0 }
  $sistema = '^[A-Za-z]:\\(Windows|Program Files|Program Files \(x86\)|ProgramData)\\'
  $estUff = @{ '.xlsx' = 1; '.xlsm' = 1; '.docx' = 1; '.xls' = 1; '.doc' = 1; '.csv' = 1 }
  $sh = $null
  try { $sh = New-Object -ComObject WScript.Shell } catch {}

  function Aggiungi([string]$come, [string]$percorso, $modificato, $dimensione, $extra) {
    $k = $come + '|' + $percorso.ToLower()
    if ($visti.ContainsKey($k) -or $trovati.Count -ge $MAX_TROVATI) { return }
    $visti[$k] = 1
    $o = [ordered]@{ come = $come; percorso = $percorso; modificato = (Iso $modificato); byte = $dimensione }
    if ($extra) { foreach ($c in $extra.Keys) { $o[$c] = $extra[$c] } }
    [void]$trovati.Add($o)
  }

  function Contenuto-Corrisponde($i) {
    $e = $i.Extension.ToLower()
    $testo = ''
    try {
      if ($e -eq '.xlsx' -or $e -eq '.xlsm' -or $e -eq '.docx') {
        $z = [IO.Compression.ZipFile]::OpenRead($i.FullName)
        foreach ($v in $z.Entries) {
          if ($v.FullName -match '^(xl/sharedStrings|xl/worksheets/[^/]+|word/document)\.xml$') {
            $r = New-Object IO.StreamReader($v.Open()); $x = $r.ReadToEnd(); $r.Close()
            if ($e -eq '.docx') { $testo += ($x -replace '<[^>]+>', '') } else { $testo += ($x -replace '<[^>]+>', ' ') }
          }
        }
        $z.Dispose()
      } else {
        if ($i.Length -gt 20MB) { return $false }
        $b = [IO.File]::ReadAllBytes($i.FullName)
        $testo = [Text.Encoding]::GetEncoding(1252).GetString($b) + "`n" + [Text.Encoding]::Unicode.GetString($b)
      }
    } catch { return $false }
    return [bool]($testo -match $rx)
  }

  # 1. Gli elenchi dei recenti: Office e collegamenti
  foreach ($x in @(Get-ChildItem 'HKCU:\Software\Microsoft\Office' -Recurse | Where-Object { $_.PSChildName -eq 'File MRU' } | ForEach-Object {
      $k = $_; foreach ($n in $k.GetValueNames()) { if ($n -match '^Item \d+$') { $v = [string]$k.GetValue($n); $q = $v.IndexOf('*'); if ($q -ge 0) { $v.Substring($q + 1) } } } })) {
    if ($x -match $rx) { Aggiungi 'recente' $x $null $null @{ origine = 'elenco dei recenti di Office' } }
  }
  if ($sh) {
    foreach ($cart in @("$env:APPDATA\Microsoft\Windows\Recent", "$env:APPDATA\Microsoft\Office\Recent")) {
      foreach ($l in @(Get-ChildItem $cart -Filter *.lnk)) {
        $t = ''
        try { $t = $sh.CreateShortcut($l.FullName).TargetPath } catch {}
        if ($t -and ($t -match $rx -or $l.Name -match $rx)) { Aggiungi 'recente' $t $l.LastWriteTime $null @{ origine = 'scorciatoia ' + $l.Name } }
      }
    }
  }

  # 2. Il Cestino: nome e cartella ORIGINALI dai file $I (nessun file viene ripristinato)
  $radiciCestino = @()
  if ($PROVA_CESTINO) { $radiciCestino = @($PROVA_CESTINO) } else { foreach ($dr in (Unita-Locali)) { $radiciCestino += "$dr\`$Recycle.Bin" } }
  foreach ($cest in $radiciCestino) {
    foreach ($sid in @(Get-ChildItem -LiteralPath $cest -Force -Directory)) {
      foreach ($fi in @(Get-ChildItem -LiteralPath $sid.FullName -Force -Filter '$I*' -File)) {
        $v = Leggi-FileI $fi.FullName
        if ($v -and $v.percorso -match $rx) {
          $r = Join-Path $sid.FullName ('$R' + $fi.Name.Substring(2))
          Aggiungi 'cestino' $v.percorso $null $v.dimensione @{ eliminato = $v.eliminato; ancora_nel_cestino = [bool](Test-Path -LiteralPath $r -ErrorAction SilentlyContinue) }
        }
      }
    }
  }

  # 3. I dischi del computer: nome e contenuto; le unita' di rete solo per nome, al massimo 5 minuti
  function Passa([string]$radice, [bool]$contenuto, [double]$minuti) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $pila = New-Object System.Collections.Stack
    $pila.Push((New-Object IO.DirectoryInfo $radice))
    while ($pila.Count -gt 0) {
      if ($orologio.Elapsed.TotalMinutes -gt $MINUTI_MAX -or ($minuti -gt 0 -and $sw.Elapsed.TotalMinutes -gt $minuti)) { $script:fermata = $true; break }
      if ($trovati.Count -ge $MAX_TROVATI) { break }
      $d = $pila.Pop()
      $voci = $null
      try { $voci = $d.GetFileSystemInfos() } catch { continue }
      foreach ($i in $voci) {
        if ($i -is [IO.DirectoryInfo]) {
          if ((([int]$i.Attributes) -band 0x400) -eq 0 -or -not $i.LinkType) { $pila.Push($i) }
          continue
        }
        $stat.file++
        if ($i.Name -match $rx) { Aggiungi 'nome' $i.FullName $i.LastWriteTime ([double]$i.Length) $null; continue }
        if (-not $contenuto) { continue }
        # I file solo su OneDrive (attributi 0x441000) NON si toccano: leggerli li scaricherebbe.
        if ((([int]$i.Attributes) -band 0x441000) -ne 0) { continue }
        if ($i.FullName -match $sistema) { continue }
        if (-not $estUff.ContainsKey($i.Extension.ToLower()) -or $i.Length -gt 50MB) { continue }
        if (Contenuto-Corrisponde $i) { Aggiungi 'dentro' $i.FullName $i.LastWriteTime ([double]$i.Length) $null }
      }
    }
  }
  if ($PROVA_RADICE) { Passa $PROVA_RADICE $true 0 } else {
    foreach ($dr in (Unita-Locali)) { Passa ($dr + '\') $true 0 }
    $rete = @(Get-CimInstance Win32_LogicalDisk | Where-Object { $_.DriveType -eq 4 } | ForEach-Object { $_.DeviceID })
    foreach ($dr in $rete) { Passa ($dr + '\') $false 5 }
  }
  if ($fermata) { [void]$note.Add("Ricerca fermata dopo $MINUTI_MAX minuti: potrebbe non aver letto tutto.") }
  if ($trovati.Count -ge $MAX_TROVATI) { [void]$note.Add("Fermata a $MAX_TROVATI risultati: restringi le parole.") }
  Scrivi-Risultato ([ordered]@{ versione = 1; tipo = 'cerca_file'; parole = @($parole); trovati = @($trovati); file_letti = [int]$stat.file; parziale = [bool]$fermata; note = @($note) })
}

# ======================================================================
#  Inventario
# ======================================================================
function Inventario {
  $os = Get-CimInstance Win32_OperatingSystem
  $cs = Get-CimInstance Win32_ComputerSystem
  $bios = Get-CimInstance Win32_BIOS
  $cpu = @(Get-CimInstance Win32_Processor | Select-Object -First 1)[0]
  $chiavi = @('HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*')
  $programmi = @(Get-ItemProperty $chiavi | Where-Object { $_.DisplayName -and -not $_.SystemComponent } | Sort-Object DisplayName -Unique | Select-Object -First 500 | ForEach-Object {
    [ordered]@{ nome = [string]$_.DisplayName; versione = [string]$_.DisplayVersion; editore = [string]$_.Publisher }
  })
  Scrivi-Risultato ([ordered]@{
    versione = 1; tipo = 'inventario'; computer = [string]$env:COMPUTERNAME; quando = (Iso (Get-Date))
    sistema = [ordered]@{ nome = [string]$os.Caption; versione = [string]$os.Version; architettura = [string]$os.OSArchitecture; acceso_dal = (Iso $os.LastBootUpTime) }
    macchina = [ordered]@{ produttore = [string]$cs.Manufacturer; modello = [string]$cs.Model; seriale = [string]$bios.SerialNumber; ram = [double]$cs.TotalPhysicalMemory; processore = [string]$cpu.Name; core = [int]$cpu.NumberOfCores }
    programmi = $programmi
    note = @($note)
  })
}

switch ($tipo) {
  'mappa_disco' { Mappa-Disco }
  'cerca_file' { Cerca-File }
  'inventario' { Inventario }
  default { exit 3 }
}
exit 0
