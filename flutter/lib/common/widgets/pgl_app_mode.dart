import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/models/platform_model.dart';

/// Image quality and codec preference of each session before application mode
/// switched it to fast settings, restored on "Whole desktop".
final Map<String, List<String>> _savedSettings = {};

/// Application mode is for interactive work, so it trades image quality for
/// latency: "optimize reaction time" and VP8, the lightest codec to encode.
Future<void> _applyFastSettings(SessionID sessionId) async {
  final key = sessionId.toString();
  if (!_savedSettings.containsKey(key)) {
    final quality =
        await bind.sessionGetImageQuality(sessionId: sessionId) ?? '';
    final codec = await bind.sessionGetOption(
            sessionId: sessionId, arg: kOptionCodecPreference) ??
        '';
    _savedSettings[key] = [quality, codec];
  }
  await bind.sessionSetImageQuality(
      sessionId: sessionId, value: kRemoteImageQualityLow);
  var vp8 = false;
  try {
    final codecs =
        jsonDecode(await bind.sessionAlternativeCodecs(sessionId: sessionId));
    vp8 = codecs['vp8'] == true;
  } catch (e) {
    debugPrint('Failed to read alternative codecs: $e');
  }
  if (vp8) {
    await bind.sessionPeerOption(
        sessionId: sessionId, name: kOptionCodecPreference, value: 'vp8');
    bind.sessionChangePreferCodec(sessionId: sessionId);
  }
}

Future<void> _restoreSettings(SessionID sessionId) async {
  final saved = _savedSettings.remove(sessionId.toString());
  if (saved == null) return;
  if (saved[0].isNotEmpty) {
    await bind.sessionSetImageQuality(sessionId: sessionId, value: saved[0]);
  }
  await bind.sessionPeerOption(
      sessionId: sessionId, name: kOptionCodecPreference, value: saved[1]);
  bind.sessionChangePreferCodec(sessionId: sessionId);
}

/// PGL-RUDesk application mode: pick one window of the remote computer to view
/// instead of the whole desktop.
void showAppWindowsDialog(Map<String, dynamic> evt, SessionID sessionId,
    OverlayDialogManager dialogManager) {
  final supported = evt['supported'] == 'true';
  final selected = evt['selected'] ?? '0';
  List<dynamic> windows = [];
  try {
    windows = jsonDecode(evt['windows'] ?? '[]');
  } catch (e) {
    debugPrint('Failed to parse app windows: $e');
  }

  dialogManager.show(tag: '$sessionId-app-windows', (setState, close, context) {
    void choose(String id) {
      final value = int.tryParse(id);
      if (value != null) {
        bind.sessionSelectAppWindow(sessionId: sessionId, id: value);
        if (value != 0) {
          _applyFastSettings(sessionId);
        } else {
          _restoreSettings(sessionId);
        }
      }
      close();
    }

    Widget item(String id, String title) => ListTile(
          dense: true,
          leading: Icon(
              id == selected
                  ? Icons.radio_button_checked
                  : Icons.radio_button_unchecked,
              size: 18),
          title: Text(title, maxLines: 1, overflow: TextOverflow.ellipsis),
          onTap: () => choose(id),
        );

    final Widget content = supported
        ? SizedBox(
            width: 420,
            height: 360,
            child: ListView(children: [
              item('0', translate('Whole desktop')),
              const Divider(height: 1),
              ...windows
                  .map((w) => item('${w['id']}', '${w['title']}'))
                  .toList(),
            ]),
          )
        : Text(translate('app-mode-unsupported-tip'));

    return CustomAlertDialog(
      title: Text(translate('Application mode')),
      content: content,
      actions: [
        dialogButton('Close', onPressed: close, isOutline: true),
      ],
      onCancel: close,
    );
  });
}
