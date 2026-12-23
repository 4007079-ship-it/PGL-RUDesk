import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:get/get.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../common.dart';
import '../../models/platform_model.dart';

/// "Check for updates": asks the release which build is the latest. On Windows and Linux
/// (.deb) the background updater installs it; elsewhere the download is opened.
Future<String> pglCheckUpdate() async {
  try {
    final r = jsonDecode(await bind.mainPglCheckUpdate()) as Map<String, dynamic>;
    if (r['ok'] != true) return translate('pgl-update-failed');
    if (r['available'] != true) return translate('pgl-update-latest');
    if (r['silent'] == true) {
      await bind.mainSetOption(
          key: 'pgl-update-now',
          value: DateTime.now().millisecondsSinceEpoch.toString());
      return translate('pgl-update-installing');
    }
    await launchUrl(Uri.parse(r['url'] as String),
        mode: LaunchMode.externalApplication);
    return translate('pgl-update-downloading');
  } catch (e) {
    debugPrint('pgl update check: $e');
    return translate('pgl-update-failed');
  }
}

class PglUpdateButton extends StatefulWidget {
  const PglUpdateButton({Key? key}) : super(key: key);

  @override
  State<PglUpdateButton> createState() => _PglUpdateButtonState();
}

class _PglUpdateButtonState extends State<PglUpdateButton> {
  bool _busy = false;
  String _message = '';

  Future<void> _check() async {
    setState(() {
      _busy = true;
      _message = translate('pgl-update-checking');
    });
    final message = await pglCheckUpdate();
    if (!mounted) return;
    setState(() {
      _busy = false;
      _message = message;
    });
  }

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ElevatedButton(
          onPressed: _busy ? null : _check,
          child: Text(translate('Check for updates')),
        ),
        if (_message.isNotEmpty)
          Text(_message).marginOnly(top: 6.0),
      ],
    ).marginSymmetric(vertical: 8.0);
  }
}
