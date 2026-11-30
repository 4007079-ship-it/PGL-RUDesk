import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/models/platform_model.dart';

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
