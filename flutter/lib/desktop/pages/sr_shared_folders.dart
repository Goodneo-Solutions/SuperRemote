// SuperRemote (SRM41): the folders this computer shares with the account it is registered with.
// The service keeps them (src/shares.rs); here they are listed, added and stopped.

import 'dart:async';
import 'dart:convert';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/sr_style.dart';
import 'package:flutter_hbb/models/platform_model.dart';

class SrSharedFolder {
  final String code;
  final String name;
  final String path;

  const SrSharedFolder(this.code, this.name, this.path);
}

/// What the service answers about the shared folders.
class SrSharedFolders {
  final bool offered;
  final List<SrSharedFolder> shares;
  final String? error;

  const SrSharedFolders(
      {this.offered = false, this.shares = const [], this.error});

  factory SrSharedFolders.parse(String answer) {
    try {
      final v = jsonDecode(answer) as Map<String, dynamic>;
      return SrSharedFolders(
        offered: v['offered'] == true,
        shares: [
          for (final s in (v['shares'] as List? ?? const []))
            SrSharedFolder(
                '${s['code']}', '${s['name'] ?? ''}', '${s['path'] ?? ''}')
        ],
        error: v['error'] as String?,
      );
    } catch (_) {
      return const SrSharedFolders(error: 'share-provider-failed-tip');
    }
  }
}

/// The last part of a path: the name first proposed for a share.
String sharedFolderName(String path) =>
    path.split(RegExp(r'[/\\]')).lastWhere((s) => s.isNotEmpty, orElse: () => '');

class SrSharedFoldersCard extends StatefulWidget {
  /// Asks the service; another one in tests.
  final Future<String> Function(String request)? ask;

  const SrSharedFoldersCard({Key? key, this.ask}) : super(key: key);

  @override
  State<SrSharedFoldersCard> createState() => _SrSharedFoldersCardState();
}

class _SrSharedFoldersCardState extends State<SrSharedFoldersCard> {
  Timer? _timer;
  SrSharedFolders _known = const SrSharedFolders();
  bool _asking = false;

  @override
  void initState() {
    super.initState();
    _list();
    _timer = Timer.periodic(const Duration(seconds: 10), (_) => _list());
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<SrSharedFolders> _ask(Map<String, String> request) async {
    final text = jsonEncode(request);
    final ask = widget.ask;
    return SrSharedFolders.parse(
        ask != null ? await ask(text) : await bind.mainShares(request: text));
  }

  Future<void> _list() async {
    if (_asking) return;
    _asking = true;
    try {
      final known = await _ask({'do': 'list'});
      // Without an answer what was known stays.
      if (mounted && known.error == null) setState(() => _known = known);
    } finally {
      _asking = false;
    }
  }

  /// The error to show, or null.
  Future<String?> _change(Map<String, String> request) async {
    final told = await _ask(request);
    if (told.error == null && mounted) setState(() => _known = told);
    return told.error;
  }

  Future<void> _share() async {
    final folder = await FilePicker.platform.getDirectoryPath();
    if (folder == null || folder.isEmpty) return;
    final name = TextEditingController(text: sharedFolderName(folder));
    _dialog(
      title: 'Share a folder',
      confirm: 'Share a folder',
      content: [
        Text(folder, style: const TextStyle(fontWeight: FontWeight.w600)),
        const SizedBox(height: 14),
        TextField(
          controller: name,
          maxLength: 191,
          autofocus: true,
          decoration: InputDecoration(
              labelText: translate('Name of the share'), counterText: ''),
        ).workaroundFreezeLinuxMint(),
        const SizedBox(height: 14),
        Text(translate('share-folder-notice-tip'),
            style: const TextStyle(fontSize: 13)),
      ],
      run: () => _change({'do': 'share', 'name': name.text, 'path': folder}),
    );
  }

  void _stop(SrSharedFolder share) {
    _dialog(
      title: 'Stop sharing',
      confirm: 'Stop sharing',
      content: [
        Text(share.name, style: const TextStyle(fontWeight: FontWeight.w600)),
        const SizedBox(height: 10),
        Text(translate('share-stop-tip')),
      ],
      run: () => _change({'do': 'stop', 'code': share.code}),
    );
  }

  void _dialog({
    required String title,
    required String confirm,
    required List<Widget> content,
    required Future<String?> Function() run,
  }) {
    String error = '';
    bool busy = false;
    gFFI.dialogManager.show((setState, close, context) {
      Future<void> submit() async {
        setState(() {
          busy = true;
          error = '';
        });
        final told = await run();
        if (told == null) return close();
        setState(() {
          busy = false;
          error = translate(told);
        });
      }

      return CustomAlertDialog(
        title: Text(translate(title)),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            ...content,
            if (error.isNotEmpty) ...[
              const SizedBox(height: 10),
              Text(error, style: const TextStyle(color: SrColors.orange)),
            ],
            if (busy) ...[
              const SizedBox(height: 10),
              const LinearProgressIndicator(),
            ],
          ],
        ),
        actions: [
          dialogButton(confirm, onPressed: busy ? null : submit),
          dialogButton('Cancel', isOutline: true, onPressed: busy ? null : close),
        ],
        onSubmit: busy ? null : submit,
        onCancel: busy ? null : close,
      );
    });
  }

  @override
  Widget build(BuildContext context) {
    // Shares made before the account stopped taking them can still be stopped.
    if (!_known.offered && _known.shares.isEmpty) {
      return const SizedBox.shrink();
    }
    final muted = srMuted(context);
    return Container(
      margin: const EdgeInsets.only(top: 10),
      padding: const EdgeInsets.fromLTRB(16, 12, 8, 12),
      decoration: srCardDecoration(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          Row(children: [
            Icon(Icons.folder_shared_rounded, size: 18, color: muted),
            const SizedBox(width: 12),
            Expanded(
              child: Text(translate('Shared folders'),
                  style: const TextStyle(
                      fontSize: 13, fontWeight: FontWeight.w600)),
            ),
            if (_known.offered)
              TextButton(
                  onPressed: _share, child: Text(translate('Share a folder'))),
          ]),
          Padding(
            padding: const EdgeInsets.only(left: 30, right: 8),
            child: Text(translate('share-folder-tip'),
                style: TextStyle(fontSize: 12, color: muted)),
          ),
          for (final share in _known.shares)
            Padding(
              padding: const EdgeInsets.only(left: 30, top: 6),
              child: Row(children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(share.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontSize: 13)),
                      Text(share.path,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(fontSize: 12, color: muted)),
                    ],
                  ),
                ),
                TextButton(
                    onPressed: () => _stop(share),
                    child: Text(translate('Stop sharing'))),
              ]),
            ),
        ],
      ),
    );
  }
}
