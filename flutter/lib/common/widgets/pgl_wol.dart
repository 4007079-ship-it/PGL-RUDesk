import 'dart:convert';

import 'package:flutter/material.dart';

import '../../common.dart';
import '../../models/peer_model.dart';
import '../../models/platform_model.dart';

String _peerName(Peer p) {
  if (p.alias.isNotEmpty) return p.alias;
  if (p.hostname.isNotEmpty) return p.hostname;
  return p.id;
}

/// Known peers that could send the wake packet: online ones first.
List<Peer> _helpers(String target) {
  final seen = <String>{};
  final out = <Peer>[];
  for (final p in [
    ...gFFI.recentPeersModel.peers,
    ...gFFI.favoritePeersModel.peers,
    ...gFFI.abModel.currentAbPeers,
  ]) {
    if (p.id == target || !seen.add(p.id)) continue;
    out.add(p);
  }
  out.sort((a, b) => (b.online ? 1 : 0) - (a.online ? 1 : 0));
  return out;
}

String _errorText(String err) {
  switch (err) {
    case 'pgl-wol-unknown-mac':
    case 'pgl-wol-old-helper':
    case 'pgl-wol-timeout':
      return translate(err);
    default:
      return '${translate('pgl-wol-failed')}: ${translate(err)}';
  }
}

/// "Wake up": asks another computer in the same network to send Wake-on-LAN.
void showPglWakeDialog(String id) {
  Map<String, dynamic> info = {};
  try {
    info = jsonDecode(bind.mainPglWolInfo(id: id));
  } catch (_) {}
  final known = info['known'] == true;
  final helpers = _helpers(id);
  String helper = info['helper'] as String? ?? '';
  if (!helpers.any((p) => p.id == helper)) {
    helper = helpers.isNotEmpty ? helpers.first.id : '';
  }
  bool busy = false;

  gFFI.dialogManager.show((setState, close, context) {
    Future<void> submit() async {
      if (helper.isEmpty) return;
      setState(() => busy = true);
      final err = await bind.mainPglWake(id: id, helper: helper);
      if (err.isEmpty) {
        close();
        showToast(translate('pgl-wol-sent'));
      } else {
        setState(() => busy = false);
        showToast(_errorText(err));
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
            if (!known)
              Text(translate('pgl-wol-unknown-mac'))
            else if (helpers.isEmpty)
              Text(translate('pgl-wol-no-helper'))
            else ...[
              Text(translate('pgl-wol-via')),
              const SizedBox(height: 8),
              DropdownButton<String>(
                isExpanded: true,
                value: helper,
                items: helpers
                    .map((p) => DropdownMenuItem<String>(
                          value: p.id,
                          child: Row(children: [
                            Icon(Icons.circle,
                                size: 10,
                                color: p.online ? Colors.green : Colors.grey),
                            const SizedBox(width: 8),
                            Expanded(
                                child: Text('${_peerName(p)}  (${p.id})',
                                    overflow: TextOverflow.ellipsis)),
                          ]),
                        ))
                    .toList(),
                onChanged: busy ? null : (v) => setState(() => helper = v ?? helper),
              ),
              const SizedBox(height: 8),
              Text(translate('pgl-wol-tip'),
                  style: Theme.of(context).textTheme.bodySmall),
            ],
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
        if (known && helpers.isNotEmpty)
          dialogButton('Wake up', onPressed: busy ? null : submit),
      ],
      onCancel: () => close(),
    );
  });
}
