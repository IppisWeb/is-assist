// IS Assist (IppisWeb): la schermata del cliente (modalità «solo in entrata").
// Based on RustDesk (AGPLv3): https://github.com/IppisWeb/is-assist
//
// Al posto di «Questo desktop», ID e password vuota: il marchio, i due permessi
// del Mac con un pulsante ciascuno (si spuntano da soli), poi il codice grande
// e una riga sola su cosa fare. Niente servizio all'avvio per i clienti.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show FontFeature;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/models/state_model.dart';
import 'package:url_launcher/url_launcher.dart';

import 'desktop_tab_page.dart';

const _kAzzurro = Color(0xFF2FA7F4);
const _kBlu = Color(0xFF1A7FC8);
const _kVerde = Color(0xFF2DB784);

/// Quello che dice l'indicatore. `fermabile` = il motore ascolta lo stop locale.
class _Azione {
  final String testo;
  final bool solaLettura;
  final bool fermabile;
  const _Azione(this.testo,
      {this.solaLettura = false, this.fermabile = false});
  static const nessuna = _Azione('');

  @override
  bool operator ==(Object other) =>
      other is _Azione &&
      other.testo == testo &&
      other.solaLettura == solaLettura &&
      other.fermabile == fermabile;

  @override
  int get hashCode => Object.hash(testo, solaLettura, fermabile);
}

class IsAssistClienteHome extends StatefulWidget {
  /// Chiamata dopo ogni cambio di altezza: la finestra si adatta.
  final VoidCallback onResize;
  const IsAssistClienteHome({Key? key, required this.onResize})
      : super(key: key);

  @override
  State<IsAssistClienteHome> createState() => _IsAssistClienteHomeState();
}

class _IsAssistClienteHomeState extends State<IsAssistClienteHome> {
  Timer? _timer;
  bool _schermo = true;
  bool _accessibilita = true;
  bool _fermo = false;
  SvcStatus _stato = SvcStatus.connecting;
  String _id = '';
  // Cosa sta facendo il tecnico su questo computer (vuoto = niente).
  _Azione _azione = _Azione.nessuna;
  bool _stopChiesto = false;

  bool get _permessiOk => _schermo && _accessibilita;

  @override
  void initState() {
    super.initState();
    _timer = periodic_immediate(const Duration(seconds: 1), _aggiorna);
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _aggiorna() async {
    final schermo = !isMacOS || bind.mainIsCanScreenRecording(prompt: false);
    final accessibilita = !isMacOS || bind.mainIsProcessTrusted(prompt: false);
    final fermo = await mainGetBoolOption(kOptionStopService);
    var stato = SvcStatus.notReady;
    try {
      final s = jsonDecode(await bind.mainGetConnectStatus())
          as Map<String, dynamic>;
      final n = s['status_num'] as int;
      stato = n == 1
          ? SvcStatus.ready
          : (n == 0 ? SvcStatus.connecting : SvcStatus.notReady);
    } catch (_) {}
    stateGlobal.svcStatus.value = stato;
    final id = gFFI.serverModel.serverId.text;
    final azione = _leggiAzione();
    if (!mounted) return;
    if (azione != _azione ||
        schermo != _schermo ||
        accessibilita != _accessibilita ||
        fermo != _fermo ||
        stato != _stato ||
        id != _id) {
      setState(() {
        _schermo = schermo;
        _accessibilita = accessibilita;
        _fermo = fermo;
        _stato = stato;
        _id = id;
        _azione = azione;
        if (azione.testo.isEmpty) _stopChiesto = false;
      });
      WidgetsBinding.instance.addPostFrameCallback((_) => widget.onResize());
    }
  }

  static File _fileTemporaneo(String nome) =>
      File('${Directory.systemTemp.path}${Platform.pathSeparator}$nome');

  /// `is-assist-azione.json` nella cartella temporanea: lo scrive IS Assist
  /// (src/is_assist_stop.rs) finché un controllo del tecnico gira e, con lo stop
  /// locale acceso, per tutto il collegamento. Rimasto per un arresto brusco =
  /// si ignora: dopo 2 minuti senza `vivo`, o 30 minuti dall'inizio se `vivo` non c'è.
  static _Azione _leggiAzione() {
    try {
      final f = _fileTemporaneo('is-assist-azione.json');
      if (!f.existsSync()) return _Azione.nessuna;
      final m = jsonDecode(f.readAsStringSync()) as Map<String, dynamic>;
      final dal = (m['dal'] as num?)?.toInt() ?? 0;
      final vivo = (m['vivo'] as num?)?.toInt();
      final adesso = DateTime.now().millisecondsSinceEpoch ~/ 1000;
      if (dal == 0) return _Azione.nessuna;
      if (vivo != null ? adesso - vivo > 2 * 60 : adesso - dal > 30 * 60) {
        return _Azione.nessuna;
      }
      return _Azione((m['azione'] as String?) ?? '',
          solaLettura: m['sola_lettura'] == true,
          fermabile: m['fermabile'] == true);
    } catch (_) {
      return _Azione.nessuna;
    }
  }

  /// Lo stop locale: il motore guarda questo file dieci volte al secondo, chiude
  /// i collegamenti e interrompe il controllo in corso. Non serve la rete.
  void _ferma() {
    try {
      _fileTemporaneo('is-assist-stop.json')
          .writeAsStringSync('{}', flush: true);
      setState(() => _stopChiesto = true);
    } catch (e) {
      debugPrint('IS Assist stop: $e');
      showToast('Non riesco a fermare da qui: premi «Esci».');
    }
  }

  Widget _avvisoAzione(Color testo) {
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: kColorWarn.withOpacity(0.14),
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: kColorWarn.withOpacity(0.6)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const SizedBox(
                  width: 16,
                  height: 16,
                  child: CircularProgressIndicator(strokeWidth: 2)),
              const SizedBox(width: 10),
              Expanded(
                child: Text.rich(
                  TextSpan(children: [
                    const TextSpan(text: 'Il tecnico sta facendo: '),
                    TextSpan(
                        text: _azione.testo,
                        style: const TextStyle(fontWeight: FontWeight.w700)),
                    TextSpan(
                        text: _azione.solaLettura
                            ? '. Solo lettura: non cambia né cancella nulla.'
                            : '.'),
                  ]),
                  style: TextStyle(fontSize: 12.5, height: 1.4, color: testo),
                ),
              ),
            ],
          ),
          if (_azione.fermabile) ...[
            const SizedBox(height: 10),
            SizedBox(
              width: double.infinity,
              height: 36,
              child: ElevatedButton(
                onPressed: _stopChiesto ? null : _ferma,
                style: ElevatedButton.styleFrom(
                  backgroundColor: const Color(0xFFC93A4A),
                  foregroundColor: Colors.white,
                  elevation: 0,
                  shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(18)),
                ),
                child: Text(_stopChiesto ? 'Sto fermando…' : 'Ferma subito',
                    style: const TextStyle(fontSize: 13)),
              ),
            ),
            // Su Linux la scorciatoia non c'è: restano il pulsante e l'icona in barra.
            if (isMacOS || isWindows) ...[
              const SizedBox(height: 6),
              Text(
                  isMacOS
                      ? 'Oppure premi Control + Opzione + Maiusc + S, da qualunque programma.'
                      : 'Oppure premi Ctrl + Alt + Maiusc + S, da qualunque programma.',
                  style: TextStyle(
                      fontSize: 11.5, color: testo.withOpacity(0.7))),
            ],
          ],
        ],
      ),
    );
  }

  void _apriSchermo() {
    bind.mainIsCanScreenRecording(prompt: true);
    // macOS mostra la richiesta una volta sola: dopo serve il pannello.
    launchUrl(Uri.parse(
        'x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture'));
  }

  void _apriAccessibilita() {
    bind.mainIsProcessTrusted(prompt: true);
    launchUrl(Uri.parse(
        'x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility'));
  }

  static String _idLeggibile(String id) {
    final cifre = id.replaceAll(' ', '');
    if (cifre.length < 7 || int.tryParse(cifre) == null) return id;
    final b = StringBuffer();
    for (var i = 0; i < cifre.length; i++) {
      if (i > 0 && (cifre.length - i) % 3 == 0) b.write(' ');
      b.write(cifre[i]);
    }
    return b.toString();
  }

  @override
  Widget build(BuildContext context) {
    final testo = Theme.of(context).textTheme.titleLarge?.color ?? Colors.black;
    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 18, 20, 14),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _intestazione(testo),
          const SizedBox(height: 18),
          if (_azione.testo.isNotEmpty) ...[
            _avvisoAzione(testo),
            const SizedBox(height: 14),
          ],
          if (_permessiOk) _pronto(testo) else _permessi(testo),
          const SizedBox(height: 14),
          _piede(testo),
        ],
      ),
    );
  }

  Widget _intestazione(Color testo) {
    return Row(
      children: [
        ClipRRect(
          borderRadius: BorderRadius.circular(10),
          child: loadIcon(42),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('IS Assist',
                  style: TextStyle(
                      fontSize: 19,
                      fontWeight: FontWeight.w700,
                      color: testo,
                      letterSpacing: -0.2)),
              Text('Assistenza remota di IppisWeb',
                  style:
                      TextStyle(fontSize: 12.5, color: testo.withOpacity(0.6))),
            ],
          ),
        ),
        // Lingua, tema e informazioni: le sole impostazioni del cliente.
        Tooltip(
          message: translate('Settings'),
          child: InkWell(
            borderRadius: BorderRadius.circular(999),
            onTap: () => DesktopTabPage.onAddSetting(),
            child: Padding(
              padding: const EdgeInsets.all(6),
              child: Icon(Icons.settings_outlined,
                  size: 20, color: testo.withOpacity(0.55)),
            ),
          ),
        ),
      ],
    );
  }

  Widget _scheda({required Widget child}) {
    final scuro = Theme.of(context).brightness == Brightness.dark;
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: scuro ? MyTheme.isCard : const Color(0xFFF2F7FC),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(
            color: scuro ? MyTheme.isLine : const Color(0xFFDCE8F5)),
      ),
      child: child,
    );
  }

  Widget _permessi(Color testo) {
    return _scheda(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('Ancora un passo',
              style: TextStyle(
                  fontSize: 15, fontWeight: FontWeight.w700, color: testo)),
          const SizedBox(height: 4),
          Text(
              'Il Mac chiede due permessi, una volta sola. Premi «Apri», accendi IS Assist nell\'elenco e torna qui.',
              style: TextStyle(
                  fontSize: 12.5, height: 1.4, color: testo.withOpacity(0.7))),
          const SizedBox(height: 12),
          _rigaPermesso(testo, 1, 'Registrazione schermo',
              'Per far vedere lo schermo al tecnico', _schermo, _apriSchermo),
          const SizedBox(height: 10),
          _rigaPermesso(testo, 2, 'Accessibilità',
              'Per usare mouse e tastiera', _accessibilita, _apriAccessibilita),
          if (!_schermo) ...[
            const SizedBox(height: 10),
            Text(
                'Se il Mac chiede di riaprire IS Assist, premi «Esci e riapri».',
                style: TextStyle(fontSize: 11.5, color: testo.withOpacity(0.55))),
          ],
        ],
      ),
    );
  }

  Widget _rigaPermesso(Color testo, int numero, String titolo, String sotto,
      bool fatto, VoidCallback apri) {
    return Row(
      children: [
        Container(
          width: 26,
          height: 26,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            color: fatto ? _kVerde : _kAzzurro.withOpacity(0.14),
          ),
          child: fatto
              ? const Icon(Icons.check_rounded, size: 17, color: Colors.white)
              : Text('$numero',
                  style: const TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.w700,
                      color: _kBlu)),
        ),
        const SizedBox(width: 10),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(titolo,
                  style: TextStyle(
                      fontSize: 13.5,
                      fontWeight: FontWeight.w600,
                      color: testo)),
              Text(sotto,
                  style: TextStyle(fontSize: 11.5, color: testo.withOpacity(0.6))),
            ],
          ),
        ),
        if (!fatto)
          SizedBox(
            height: 30,
            child: ElevatedButton(
              onPressed: apri,
              style: ElevatedButton.styleFrom(
                backgroundColor: _kBlu,
                foregroundColor: Colors.white,
                elevation: 0,
                padding: const EdgeInsets.symmetric(horizontal: 14),
                shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(15)),
              ),
              child: const Text('Apri', style: TextStyle(fontSize: 13)),
            ),
          ),
      ],
    );
  }

  Widget _pronto(Color testo) {
    final (colore, frase) = _fermo
        ? (kColorWarn, 'In pausa')
        : switch (_stato) {
            SvcStatus.ready => (_kVerde, 'Pronto per l\'assistenza'),
            SvcStatus.connecting => (kColorWarn, 'Mi collego…'),
            SvcStatus.notReady =>
              (const Color(0xFFE04F5F), 'Senza connessione: controlla Internet'),
          };
    return _scheda(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                width: 9,
                height: 9,
                decoration:
                    BoxDecoration(shape: BoxShape.circle, color: colore),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(frase,
                    style: TextStyle(
                        fontSize: 13,
                        fontWeight: FontWeight.w600,
                        color: testo)),
              ),
              if (_fermo)
                TextButton(
                  onPressed: () => start_service(true),
                  child: const Text('Riprendi'),
                ),
            ],
          ),
          const SizedBox(height: 12),
          Text('Il tuo codice',
              style: TextStyle(fontSize: 12, color: testo.withOpacity(0.6))),
          const SizedBox(height: 2),
          Tooltip(
            message: 'Clicca per copiare',
            child: InkWell(
              borderRadius: BorderRadius.circular(6),
              onTap: _id.isEmpty
                  ? null
                  : () {
                      Clipboard.setData(ClipboardData(text: _id));
                      showToast(translate('Copied'));
                    },
              child: Text(_id.isEmpty ? '…' : _idLeggibile(_id),
                  style: TextStyle(
                      fontSize: 30,
                      fontWeight: FontWeight.w700,
                      letterSpacing: 1.2,
                      color: testo,
                      fontFeatures: const [FontFeature.tabularFigures()])),
            ),
          ),
          const SizedBox(height: 12),
          Container(
            padding: const EdgeInsets.all(10),
            decoration: BoxDecoration(
              color: _kAzzurro.withOpacity(0.12),
              borderRadius: BorderRadius.circular(10),
            ),
            child: Text(
                'Quando il tecnico di IppisWeb si collega, compare una richiesta: premi «Accetta». Tieni aperta questa finestra fino alla fine.',
                style: TextStyle(fontSize: 12.5, height: 1.4, color: testo)),
          ),
        ],
      ),
    );
  }

  Widget _piede(Color testo) {
    return Row(
      children: [
        Expanded(
          child: InkWell(
            onTap: () =>
                launchUrl(Uri.parse('https://github.com/IppisWeb/is-assist')),
            child: Text('Basato su RustDesk (AGPLv3)',
                style: TextStyle(fontSize: 10.5, color: testo.withOpacity(0.45))),
          ),
        ),
        TextButton(
          onPressed: () {
            SystemNavigator.pop();
            // https://github.com/flutter/flutter/issues/66631
            if (isWindows) exit(0);
          },
          child: Text(translate('Quit')),
        ),
      ],
    );
  }
}
