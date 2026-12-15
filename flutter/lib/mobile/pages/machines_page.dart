// SuperRemote: the account's machines on a phone — the first page of the app
// (docs/DESIGN.md §3.3).

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/widgets/lan_machines_strip.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/superroute.dart';
import 'package:flutter_hbb/common/sr_style.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:get/get.dart';

import 'home_page.dart';

class MachinesPage extends StatefulWidget implements PageShape {
  MachinesPage({Key? key}) : super(key: key);

  @override
  final icon = const Icon(Icons.devices_other_rounded);

  @override
  final title = translate('Machines');

  @override
  final List<Widget> appBarActions = [];

  @override
  State<MachinesPage> createState() => _MachinesPageState();
}

class _MachinesPageState extends State<MachinesPage> {
  final _account = SuperrouteAccount.instance;
  final _email = TextEditingController();
  final _password = TextEditingController();
  final _code = TextEditingController();
  String _message = '';
  bool _busy = false;
  bool _remember = true;
  Timer? _drives;

  @override
  void initState() {
    super.initState();
    _account.restore();
    _email.text = _account.email.value;
    if (_account.signedIn.value) _run(_account.loadDevices);
    // A place in the Files app, and an offered folder, go away by themselves when their
    // session ends.
    if (isAndroid) {
      _account.loadDrives();
      _drives = Timer.periodic(
          const Duration(seconds: 4), (_) => _account.loadDrives());
    }
  }

  @override
  void dispose() {
    _drives?.cancel();
    _email.dispose();
    _password.dispose();
    _code.dispose();
    super.dispose();
  }

  Future<void> _run(Future<String?> Function() action) async {
    setState(() {
      _busy = true;
      _message = '';
    });
    final error = await action();
    if (!mounted) return;
    setState(() {
      _busy = false;
      _message = error ?? '';
    });
  }

  Color get _muted => srMuted(context);

  BoxDecoration get _card => srCardDecoration(context);

  IconData _platformIcon(String platform) {
    final p = platform.toLowerCase();
    if (p.contains('android')) return Icons.phone_android_rounded;
    if (p.contains('mac') || p.contains('darwin')) {
      return Icons.laptop_mac_rounded;
    }
    if (p.contains('linux')) return Icons.dns_rounded;
    return Icons.desktop_windows_rounded;
  }

  @override
  Widget build(BuildContext context) {
    return Obx(() {
      final signedIn = _account.signedIn.value;
      return Column(
        children: [
          if (_busy) const LinearProgressIndicator(minHeight: 2),
          if (_message.isNotEmpty)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 10, 16, 0),
              child: Text(_message,
                  style: const TextStyle(color: SrColors.orange)),
            ),
          const LanMachinesStrip(inset: 16),
          Expanded(child: signedIn ? _machines() : _signIn()),
        ],
      );
    });
  }

  Widget _signIn() {
    return SingleChildScrollView(
      padding: const EdgeInsets.all(16),
      child: Container(
        padding: const EdgeInsets.all(20),
        decoration: _card,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const Align(
                alignment: Alignment.centerLeft,
                child: SrIconBadge(Icons.account_circle_rounded, size: 38)),
            const SizedBox(height: 12),
            Text(translate('Sign in with Superroute'),
                style:
                    const TextStyle(fontSize: 17, fontWeight: FontWeight.w700)),
            const SizedBox(height: 6),
            Text(translate('sign_in_superroute_tip'),
                style: TextStyle(fontSize: 13, color: _muted)),
            const SizedBox(height: 14),
            TextField(
              controller: _email,
              keyboardType: TextInputType.emailAddress,
              decoration: InputDecoration(labelText: translate('Email')),
            ),
            const SizedBox(height: 8),
            TextField(
              controller: _password,
              obscureText: true,
              decoration: InputDecoration(labelText: translate('Password')),
            ),
            const SizedBox(height: 8),
            SuperrouteRememberBox(
                value: _remember,
                onChanged: (v) => setState(() => _remember = v)),
            const SizedBox(height: 12),
            FilledButton(
              style: srPrimaryButtonStyle(),
              onPressed: _busy
                  ? null
                  : () => _run(() async {
                        final error =
                            await _account.signIn(_email.text, _password.text,
                                remember: _remember);
                        if (error != null) return error;
                        _password.clear();
                        return _account.loadDevices();
                      }),
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: 2),
                child: Text(translate('Sign in')),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _machines() {
    final devices = _account.devices;
    return RefreshIndicator(
      onRefresh: () => _run(_account.loadDevices),
      child: ListView(
        padding: const EdgeInsets.fromLTRB(14, 12, 14, 20),
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(4, 4, 4, 12),
            child: Text(translate('My machines'), style: srTitleStyle),
          ),
          if (devices.isEmpty && !_busy)
            SrEmptyState(
                icon: Icons.devices_other_rounded,
                text: translate('No machines')),
          ...devices.map(_machine),
          const SizedBox(height: 8),
          Container(
            padding: const EdgeInsets.fromLTRB(14, 6, 6, 6),
            decoration: _card,
            child: Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _code,
                    textCapitalization: TextCapitalization.characters,
                    decoration: InputDecoration(
                      border: InputBorder.none,
                      filled: false,
                      icon: Icon(Icons.add_link_rounded, color: _muted),
                      hintText: translate('Pairing code'),
                    ),
                  ),
                ),
                TextButton(
                  style: TextButton.styleFrom(
                      foregroundColor: srAccent(context)),
                  onPressed: _busy
                      ? null
                      : () => _run(() async {
                            final error = await _account.claim(_code.text);
                            if (error == null) _code.clear();
                            return error;
                          }),
                  child: Text(translate('Register')),
                ),
              ],
            ),
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              Icon(Icons.account_circle_rounded, size: 18, color: _muted),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  [_account.name.value, _account.email.value]
                      .where((s) => s.isNotEmpty)
                      .join(' · '),
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(fontSize: 12.5, color: _muted),
                ),
              ),
              TextButton(
                onPressed: _busy ? null : () => _account.signOut(),
                child: Text(translate('Sign out')),
              ),
            ],
          ),
        ],
      ),
    );
  }

  /// The machine's files in this phone's Files app, and this phone's shared folder as a drive
  /// of the machine.
  Widget _files(SuperrouteDevice device, bool enabled) {
    return AnimatedBuilder(
      animation: Listenable.merge([_account.drives, _account.offers]),
      builder: (context, _) {
        final place = _account.drives.value[device.remoteId];
        final offered = _account.offers.value[device.remoteId];
        final active = place != null || offered != null;
        final color = enabled || active
            ? srAccent(context)
            : Theme.of(context).disabledColor;
        item(int value, IconData icon, String text) => PopupMenuItem<int>(
            value: value,
            child: Row(children: [
              Icon(icon, size: 17),
              const SizedBox(width: 8),
              Flexible(child: Text(text, overflow: TextOverflow.ellipsis)),
            ]));
        return PopupMenuButton<int>(
          enabled: enabled || active,
          itemBuilder: (_) => [
            if (place == null)
              item(0, Icons.storage_rounded, translate('Map drive')),
            if (place != null) ...[
              item(1, Icons.folder_open_rounded, translate('Show drive')),
              item(2, Icons.eject_rounded, translate('Disconnect drive')),
            ],
            if (offered == null) ...[
              item(3, Icons.drive_folder_upload_rounded,
                  translate('Share a folder')),
              item(4, Icons.lock_outline_rounded,
                  translate('Share a folder, read only')),
            ],
            if (offered != null)
              item(5, Icons.eject_rounded, translate('Stop sharing')),
          ],
          onSelected: (chosen) async {
            switch (chosen) {
              case 0:
                _run(() => _account.mapDrive(device));
                break;
              case 1:
                _account.showDrive(device, place ?? '');
                break;
              case 2:
                _run(() => _account.unmapDrive(device));
                break;
              case 3:
              case 4:
                // The folder this phone shares for file transfer.
                final folder = await bind.mainGetHomeDir();
                _run(() =>
                    _account.offerFolder(device, folder, chosen == 4));
                break;
              case 5:
                _run(() => _account.withdrawFolder(device));
                break;
            }
          },
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
            decoration: BoxDecoration(
              color: active ? srAccent(context) : null,
              borderRadius: BorderRadius.circular(9),
              border: Border.all(color: color),
            ),
            child: Icon(Icons.storage_rounded,
                size: 18, color: active ? Colors.white : color),
          ),
        );
      },
    );
  }

  Widget _machine(SuperrouteDevice device) {
    final online = device.status == 'online';
    final enabled = device.reachable && !_busy;
    void open({TerminalShortcut? shortcut, bool terminal = false}) =>
        _run(() => _account.open(context, device,
            shortcut: shortcut, terminal: terminal));
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.fromLTRB(14, 12, 8, 10),
      decoration: _card,
      child: Column(
        children: [
          Row(
            children: [
              SrIconBadge(_platformIcon(device.platform), size: 38),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(device.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                            fontSize: 15.5, fontWeight: FontWeight.w600)),
                    Text(
                      device.reachable
                          ? srGroupId(device.remoteId)
                          : translate('Not announced yet'),
                      style: TextStyle(fontSize: 12.5, color: _muted),
                    ),
                  ],
                ),
              ),
              if (device.status != null)
                Padding(
                  padding: const EdgeInsets.only(right: 8),
                  child: SrStatusDot(online ? SrColors.online : Colors.grey,
                      size: 9),
                ),
            ],
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              Expanded(
                child: FilledButton(
                  style: srPrimaryButtonStyle(
                      padding: const EdgeInsets.symmetric(vertical: 11)),
                  onPressed: enabled ? () => open() : null,
                  child: Text(translate('Desktop')),
                ),
              ),
              const SizedBox(width: 8),
              PopupMenuButton<TerminalShortcut?>(
                enabled: enabled,
                child: Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
                  decoration: BoxDecoration(
                    borderRadius: BorderRadius.circular(9),
                    border: Border.all(
                        color: enabled
                            ? srAccent(context)
                            : Theme.of(context).disabledColor),
                  ),
                  child: Row(mainAxisSize: MainAxisSize.min, children: [
                    Icon(Icons.terminal_rounded,
                        size: 18,
                        color: enabled
                            ? srAccent(context)
                            : Theme.of(context).disabledColor),
                    Icon(Icons.arrow_drop_down_rounded,
                        size: 18,
                        color: enabled
                            ? srAccent(context)
                            : Theme.of(context).disabledColor),
                  ]),
                ),
                itemBuilder: (_) => [
                  PopupMenuItem<TerminalShortcut?>(
                      value: null,
                      child: Row(children: [
                        const Icon(Icons.terminal_rounded, size: 17),
                        const SizedBox(width: 8),
                        Text(translate('Terminal')),
                      ])),
                  ...TerminalShortcut.load().map((s) =>
                      PopupMenuItem<TerminalShortcut?>(
                          value: s,
                          child: Row(children: [
                            const Icon(Icons.bolt_rounded,
                                size: 17, color: SrColors.orange),
                            const SizedBox(width: 8),
                            Text(s.name),
                          ]))),
                ],
                onSelected: (shortcut) =>
                    open(shortcut: shortcut, terminal: true),
              ),
              if (isAndroid) ...[
                const SizedBox(width: 8),
                _files(device, enabled),
              ],
            ],
          ),
        ],
      ),
    );
  }
}
