// IS Assist (IppisWeb): abbinamento del computer a IS Hub senza dettare l'ID.
// Based on RustDesk (AGPLv3): https://github.com/IppisWeb/is-assist
//
// Dall'area clienti di IS Hub il pulsante «Collega questo computer» apre
// `is-assist://abbina/<codice>`. Qui il client manda a IS Hub il codice
// monouso con il suo ID e uuid; IS Hub registra il computer sul cliente e la
// sessione di assistenza nasce già con l'ID.

import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/desktop/pages/desktop_setting_page.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/utils/http_service.dart' as http;

const kIsAssistAbbina = 'abbina';
const kIsAssistTecnico = 'tecnico';
const kIsAssistCliente = 'cliente';
const kIsAssistImpostazioni = 'impostazioni';
const kOptionIsAssistTecnico = 'is-assist-tecnico';

/// `is-assist://tecnico` (dall'admin di IS Hub) apre l'app completa su un
/// computer del team; `is-assist://cliente` torna alla schermata ridotta.
/// Vale dal prossimo avvio. Solo interfaccia: chi riceve resta uguale.
/// `is-assist://impostazioni` apre le Impostazioni (per il cliente: tema,
/// lingua e informazioni), `is-assist://impostazioni/info` direttamente
/// «Info programma». Lo usano la guida di IS Hub e le prove.
bool apriImpostazioni(Uri uri) {
  if (uri.authority != kIsAssistImpostazioni) return false;
  final pagina = uri.path.contains('info')
      ? SettingsTabKey.about
      : SettingsTabKey.general;
  Future.delayed(const Duration(milliseconds: 500), () {
    windowOnTop(null);
    DesktopSettingPage.switch2page(pagina);
  });
  return true;
}

bool gestisciModalita(Uri uri) {
  if (uri.authority != kIsAssistTecnico && uri.authority != kIsAssistCliente) {
    return false;
  }
  final tecnico = uri.authority == kIsAssistTecnico;
  Future.delayed(Duration.zero, () async {
    await bind.mainSetLocalOption(
        key: kOptionIsAssistTecnico, value: tecnico ? 'Y' : '');
    windowOnTop(null);
    gFFI.dialogManager.show((setState, close, context) {
      return CustomAlertDialog(
        title: Text(tecnico ? 'Modalità tecnico' : 'Modalità cliente'),
        content: Text(tecnico
            ? 'Fatto. Chiudi e riapri IS Assist: vedrai anche «Collegati a un altro computer».'
            : 'Fatto. Chiudi e riapri IS Assist: vedrai solo il tuo codice.'),
        actions: [dialogButton('OK', onPressed: close)],
        onSubmit: close,
        onCancel: close,
      );
    });
  });
  return true;
}

bool _abbinamentoInCorso = false;

/// Il codice è base64url (lettere, cifre, `-` e `_`), 16-128 caratteri.
String? codiceAbbinamento(Uri uri) {
  if (uri.authority != kIsAssistAbbina) return null;
  final codice = uri.path.replaceAll('/', '');
  if (!RegExp(r'^[A-Za-z0-9_-]{16,128}$').hasMatch(codice)) return null;
  return codice;
}

Future<void> abbinaAIsHub(String codice) async {
  if (_abbinamentoInCorso) return;
  _abbinamentoInCorso = true;
  String testo;
  var riuscito = false;
  try {
    final api = await bind.mainGetApiServer();
    final id = await bind.mainGetMyId();
    final uuid = await bind.mainGetUuid();
    Map<String, dynamic> info = {};
    try {
      info = jsonDecode(bind.mainGetLoginDeviceInfo());
    } catch (_) {}
    if (api.isEmpty || id.isEmpty) {
      testo = 'IS Assist non è ancora pronto: aspetta qualche secondo e riprova dalla pagina di IppisWeb.';
    } else {
      final resp = await http.post(Uri.parse('$api/api/abbina'),
          headers: {'Content-Type': 'application/json'},
          body: jsonEncode({
            'codice': codice,
            'id': id,
            'uuid': uuid,
            'hostname': info['name'] ?? '',
            'os': info['os'] ?? '',
          }));
      final body = jsonDecode(decode_http_response(resp));
      if (body is Map && body['ok'] == true) {
        riuscito = true;
        final nome = body['nome'];
        final chi = nome is String && nome.isNotEmpty && nome != 'IS Hub'
            ? ' ($nome)'
            : '';
        testo =
            'Il tecnico di IppisWeb ora vede questo computer$chi: non devi dettare nessun codice.\n\n'
            'Quando il tecnico si collega, qui compare una richiesta: premi «Accetta». '
            'Puoi tornare alla pagina nel browser.';
      } else if (body is Map && body['error'] is String) {
        testo = body['error'];
      } else {
        testo = 'Collegamento non riuscito: riprova dalla pagina di IppisWeb.';
      }
    }
  } catch (e) {
    debugPrint('IS Assist abbina: $e');
    testo = 'Collegamento non riuscito: controlla la connessione e riprova dalla pagina di IppisWeb.';
  } finally {
    _abbinamentoInCorso = false;
  }
  windowOnTop(null);
  gFFI.dialogManager.show((setState, close, context) {
    return CustomAlertDialog(
      title: Text(riuscito ? 'Fatto, sei collegato a IS Hub' : 'IS Assist'),
      content: Text(testo),
      actions: [dialogButton('OK', onPressed: close)],
      onSubmit: close,
      onCancel: close,
    );
  });
}
