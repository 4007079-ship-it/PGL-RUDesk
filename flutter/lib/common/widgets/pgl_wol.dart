import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:get/get.dart';

import '../../common.dart';
import '../../models/platform_model.dart';

String pglWakeErrorText(String err) {
  switch (err) {
    case 'pgl-wol-unknown-mac':
    case 'pgl-wol-no-neighbors':
    case 'pgl-wol-no-helper-online':
      return translate(err);
    default:
      return '${translate('pgl-wol-failed')}: ${translate(err)}';
  }
}

/// "Wake up": a PGL-RUDesk computer in the sleeper's network sends Wake-on-LAN,
/// found and asked automatically, like AnyDesk does it.
void showPglWakeDialog(String id) {
  Map<String, dynamic> info = {};
  try {
    info = jsonDecode(bind.mainPglWolInfo(id: id));
  } catch (_) {}
  final known = info['known'] == true;
  final neighbors = (info['neighbors'] as int?) ?? 0;
  final ready = known && neighbors > 0;
  bool busy = false;
  String? error;

  gFFI.dialogManager.show((setState, close, context) {
    Future<void> submit() async {
      setState(() {
        busy = true;
        error = null;
      });
      final err = await bind.mainPglWake(id: id);
      if (err.isEmpty) {
        close();
        showToast(translate('pgl-wol-sent'));
      } else {
        setState(() {
          busy = false;
          error = pglWakeErrorText(err);
        });
      }
    }

    return CustomAlertDialog(
      title: Text(translate('Wake up')),
      content: ConstrainedBox(
        constraints: const BoxConstraints(minWidth: 320, maxWidth: 460),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(!known
                ? translate('pgl-wol-unknown-mac')
                : neighbors == 0
                    ? translate('pgl-wol-no-neighbors')
                    : translate('pgl-wol-ready')),
            const SizedBox(height: 8),
            Text(translate('pgl-wol-tip'),
                style: Theme.of(context).textTheme.bodySmall),
            if (error != null)
              Padding(
                padding: const EdgeInsets.only(top: 10),
                child: Text(error!,
                    style: TextStyle(color: Theme.of(context).colorScheme.error)),
              ),
            if (busy)
              const Padding(
                padding: EdgeInsets.only(top: 12),
                child: LinearProgressIndicator(),
              ),
          ],
        ),
      ),
      actions: [
        dialogButton('Cancel', onPressed: () => close(), isOutline: true),
        if (ready) dialogButton('Wake up', onPressed: busy ? null : submit),
      ],
      onCancel: () => close(),
    );
  });
}

/// "Wake up" button for the "Remote desktop is offline" message, like AnyDesk's "Power on".
Widget pglWakeButton(String id) {
  final busy = false.obs;
  return Obx(() => dialogButton(
        'Wake up',
        isOutline: true,
        onPressed: busy.value
            ? null
            : () async {
                busy.value = true;
                final err = await bind.mainPglWake(id: id);
                busy.value = false;
                showToast(err.isEmpty
                    ? translate('pgl-wol-sent')
                    : pglWakeErrorText(err));
              },
      ));
}
