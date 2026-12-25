import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../common.dart';
import '../../models/platform_model.dart';

const _kRdpServersOption = 'pgl-rdp-servers';
final _validAddress = RegExp(r'^[A-Za-z0-9.\-_:\[\]]{1,255}$');

List<String> _loadServers() {
  try {
    final v = jsonDecode(bind.mainGetLocalOption(key: _kRdpServersOption));
    return (v as List).whereType<String>().toList();
  } catch (_) {
    return [];
  }
}

Future<void> _saveServers(List<String> servers) => bind.mainSetLocalOption(
    key: _kRdpServersOption, value: jsonEncode(servers));

/// Opens an RDP address with the system client: mstsc on Windows, otherwise the rdp: URI
/// (Windows App on macOS and Android, Remmina on Linux).
Future<bool> pglOpenRdp(String address) async {
  if (bind.mainPglOpenRdp(address: address)) return true;
  try {
    return await launchUrl(Uri.parse('rdp://full%20address=s:$address'),
        mode: LaunchMode.externalApplication);
  } catch (_) {
    return false;
  }
}

/// "RDP by address": connect to any RDP server, the addresses are remembered.
void showPglRdpDialog() {
  final ctrl = TextEditingController();
  var servers = _loadServers();
  String? error;

  gFFI.dialogManager.show((setState, close, context) {
    Future<void> connect(String address) async {
      address = address.trim();
      if (!_validAddress.hasMatch(address)) {
        setState(() => error = translate('pgl-rdp-bad-address'));
        return;
      }
      if (!await pglOpenRdp(address)) {
        setState(() => error = translate('pgl-rdp-no-client'));
        return;
      }
      servers = [address, ...servers.where((s) => s != address)].take(20).toList();
      await _saveServers(servers);
      close();
    }

    return CustomAlertDialog(
      title: Text(translate('pgl-rdp-by-address')),
      content: ConstrainedBox(
        constraints: const BoxConstraints(minWidth: 320, maxWidth: 460),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            TextField(
              controller: ctrl,
              autofocus: true,
              decoration: InputDecoration(
                hintText: '192.168.1.10  /  office-pc:3390',
                errorText: error,
              ),
              onSubmitted: connect,
            ),
            const SizedBox(height: 6),
            Text(translate('pgl-rdp-tip'),
                style: Theme.of(context).textTheme.bodySmall),
            if (servers.isNotEmpty) ...[
              const SizedBox(height: 12),
              ...servers.map((s) => ListTile(
                    dense: true,
                    contentPadding: EdgeInsets.zero,
                    leading: const Icon(Icons.desktop_windows_outlined),
                    title: Text(s),
                    onTap: () => connect(s),
                    trailing: IconButton(
                      icon: const Icon(Icons.close, size: 18),
                      tooltip: translate('Delete'),
                      onPressed: () async {
                        servers = servers.where((x) => x != s).toList();
                        await _saveServers(servers);
                        setState(() {});
                      },
                    ),
                  )),
            ],
          ],
        ),
      ),
      actions: [
        dialogButton('Cancel', onPressed: () => close(), isOutline: true),
        dialogButton('Connect', onPressed: () => connect(ctrl.text)),
      ],
      onSubmit: () => connect(ctrl.text),
      onCancel: () => close(),
    );
  });
}
