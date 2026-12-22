import 'dart:ui' show FontFeature;
import 'dart:io';
import 'package:flutter_hbb/models/state_model.dart';
// SuperRemote: the desktop home (docs/DESIGN.md §3.3). Machines first: the account's machines
// are what opens, a rail on the left changes between them, connecting by ID and this machine.
// What was RustDesk's home — the ID and password on the left, the ID field on the right — is
// one of the rail's pages here, not the window.

import 'dart:async';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/superroute.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/common/superremote_help.dart';
import 'package:flutter_hbb/common/sr_style.dart';
import 'package:flutter_hbb/common/widgets/lan_machines_strip.dart';
import 'package:flutter_hbb/desktop/pages/sr_shared_folders.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/models/server_model.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';

enum SrSection { machines, connect, device, help }

class SrShell extends StatefulWidget {
  /// Connecting by ID: the ID field and the lists of peers.
  final Widget connectPage;

  /// What this machine still needs before it can be controlled (permissions, the service).
  final Widget deviceNotices;
  final VoidCallback onSettings;

  /// Without the part that lets this machine be controlled, "This machine" is not offered.
  final bool controllable;

  const SrShell({
    Key? key,
    required this.connectPage,
    required this.deviceNotices,
    required this.onSettings,
    this.controllable = true,
  }) : super(key: key);

  @override
  State<SrShell> createState() => _SrShellState();
}

class _SrShellState extends State<SrShell> {
  SrSection _section = SrSection.machines;

  @override
  Widget build(BuildContext context) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Rail(
          section: _section,
          controllable: widget.controllable,
          onSelect: (s) => setState(() => _section = s),
          onSettings: widget.onSettings,
        ),
        Expanded(
          child: Container(
            color: Theme.of(context).scaffoldBackgroundColor,
            // Every page stays alive: a list being typed into or loaded is not lost by
            // looking at another page.
            child: IndexedStack(
              index: _section.index,
              children: [
                const _MachinesPage(),
                widget.connectPage,
                _DevicePage(notices: widget.deviceNotices),
                const _HelpPage(),
              ],
            ),
          ),
        ),
      ],
    );
  }
}

class _Rail extends StatelessWidget {
  final SrSection section;
  final bool controllable;
  final ValueChanged<SrSection> onSelect;
  final VoidCallback onSettings;

  const _Rail({
    required this.section,
    required this.controllable,
    required this.onSelect,
    required this.onSettings,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      width: 76,
      decoration: const BoxDecoration(gradient: SrColors.brand),
      child: Column(
        children: [
          const SizedBox(height: 14),
          ClipRRect(
            borderRadius: BorderRadius.circular(10),
            child: loadIcon(40),
          ),
          const SizedBox(height: 18),
          _RailItem(
            icon: Icons.devices_other_rounded,
            label: translate('Machines'),
            selected: section == SrSection.machines,
            onTap: () => onSelect(SrSection.machines),
          ),
          _RailItem(
            icon: Icons.dialpad_rounded,
            label: 'ID',
            selected: section == SrSection.connect,
            onTap: () => onSelect(SrSection.connect),
          ),
          if (controllable)
            _RailItem(
              icon: Icons.computer_rounded,
              label: translate('Device'),
              selected: section == SrSection.device,
              onTap: () => onSelect(SrSection.device),
            ),
          // SuperRemote (SRM35): only while the provider answers the help list for this person.
          Obx(() {
            final account = SuperrouteAccount.instance;
            if (!account.signedIn.value || !account.helpOffered.value) {
              return const SizedBox.shrink();
            }
            return _RailItem(
              icon: Icons.support_agent_rounded,
              label: translate('Remote help'),
              selected: section == SrSection.help,
              onTap: () => onSelect(SrSection.help),
            );
          }),
          const Spacer(),
          if (!bind.isDisableSettings())
            _RailItem(
              icon: Icons.settings_rounded,
              label: translate('Settings'),
              selected: false,
              onTap: onSettings,
            ),
          const SizedBox(height: 10),
        ],
      ),
    );
  }
}

class _RailItem extends StatefulWidget {
  final IconData icon;
  final String label;
  final bool selected;
  final VoidCallback onTap;

  const _RailItem({
    required this.icon,
    required this.label,
    required this.selected,
    required this.onTap,
  });

  @override
  State<_RailItem> createState() => _RailItemState();
}

class _RailItemState extends State<_RailItem> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    final selected = widget.selected;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
      child: InkWell(
        borderRadius: BorderRadius.circular(12),
        onTap: widget.onTap,
        onHover: (h) => setState(() => _hover = h),
        child: Container(
          width: double.infinity,
          padding: const EdgeInsets.symmetric(vertical: 8),
          decoration: BoxDecoration(
            color: selected
                ? Colors.white
                : (_hover ? Colors.white.withOpacity(0.14) : null),
            borderRadius: BorderRadius.circular(12),
          ),
          child: Column(
            children: [
              Icon(widget.icon,
                  size: 22, color: selected ? SrColors.primary : Colors.white),
              const SizedBox(height: 3),
              Text(
                widget.label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: 11,
                  fontWeight: selected ? FontWeight.w600 : FontWeight.w400,
                  color: selected ? SrColors.primary : Colors.white,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

Widget _pageTitle(BuildContext context, String title, {List<Widget>? actions}) =>
    SrPageTitle(title, actions: actions);

BoxDecoration _cardDecoration(BuildContext context, {bool hover = false}) =>
    srCardDecoration(context, hover: hover);

Color _muted(BuildContext context) => srMuted(context);

// --- Help requests (SRM35) ---

class _HelpPage extends StatelessWidget {
  const _HelpPage();

  @override
  Widget build(BuildContext context) {
    return Obx(() {
      final account = SuperrouteAccount.instance;
      if (!account.signedIn.value || !account.helpOffered.value) {
        return const SizedBox.shrink();
      }
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _pageTitle(context, translate('Help requests'), actions: [
            IconButton(
              tooltip: translate('Refresh'),
              onPressed: () => account.loadHelpRequests(),
              icon: const Icon(Icons.refresh_rounded),
            ),
          ]),
          const Expanded(
            child: Padding(
              padding: EdgeInsets.fromLTRB(28, 8, 28, 16),
              child: HelpRequestsView(),
            ),
          ),
        ],
      );
    });
  }
}

// --- Machines ---

class _MachinesPage extends StatefulWidget {
  const _MachinesPage();

  @override
  State<_MachinesPage> createState() => _MachinesPageState();
}

class _MachinesPageState extends State<_MachinesPage> {
  final _account = SuperrouteAccount.instance;
  final _search = TextEditingController();
  final _email = TextEditingController();
  final _password = TextEditingController();
  String _message = '';
  bool _busy = false;
  bool _remember = true;
  Timer? _drives;

  @override
  void initState() {
    super.initState();
    // A drive goes away by itself when its session ends.
    _account.loadDrives();
    _drives = Timer.periodic(
        const Duration(seconds: 4), (_) => _account.loadDrives());
    _account.restore();
    _email.text = _account.email.value;
    if (_account.signedIn.value) {
      _run(_account.loadDevices);
    }
  }

  @override
  void dispose() {
    _drives?.cancel();
    _search.dispose();
    _email.dispose();
    _password.dispose();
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

  void _signIn() => _run(() async {
        final error = await _account.signIn(_email.text, _password.text,
            remember: _remember);
        if (error != null) return error;
        _password.clear();
        return _account.loadDevices();
      });

  void _register() {
    final code = TextEditingController();
    String message = '';
    gFFI.dialogManager.show((setState, close, context) {
      submit() async {
        final error = await _account.claim(code.text);
        if (error == null) {
          close();
        } else {
          setState(() => message = error);
        }
      }

      return CustomAlertDialog(
        title: Text(translate('Register a machine')),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(translate('register_machine_tip'),
                style: TextStyle(fontSize: 13, color: _muted(context))),
            const SizedBox(height: 10),
            TextField(
              controller: code,
              autofocus: true,
              textCapitalization: TextCapitalization.characters,
              decoration: InputDecoration(labelText: translate('Pairing code')),
              onSubmitted: (_) => submit(),
            ),
            if (message.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(message,
                    style: const TextStyle(color: SrColors.orange)),
              ),
          ],
        ),
        actions: [
          dialogButton('Register', onPressed: submit),
          dialogButton('Cancel', isOutline: true, onPressed: close),
        ],
        onSubmit: submit,
        onCancel: close,
      );
    });
  }

  @override
  Widget build(BuildContext context) {
    return Obx(() {
      final signedIn = _account.signedIn.value;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _pageTitle(context, translate('My machines'), actions: [
            if (signedIn) ...[
              SizedBox(
                width: 220,
                height: 36,
                child: TextField(
                  controller: _search,
                  onChanged: (_) => setState(() {}),
                  decoration: InputDecoration(
                    isDense: true,
                    prefixIcon: const Icon(Icons.search, size: 18),
                    hintText: translate('Search'),
                    contentPadding: const EdgeInsets.symmetric(vertical: 8),
                    border: OutlineInputBorder(
                        borderRadius: BorderRadius.circular(10)),
                  ),
                ),
              ),
              const SizedBox(width: 8),
              IconButton(
                tooltip: translate('Refresh'),
                onPressed: _busy ? null : () => _run(_account.loadDevices),
                icon: const Icon(Icons.refresh_rounded),
              ),
              const SizedBox(width: 4),
              FilledButton.icon(
                style: FilledButton.styleFrom(
                    backgroundColor: SrColors.primary,
                    foregroundColor: Colors.white),
                onPressed: _register,
                icon: const Icon(Icons.add_rounded, size: 18),
                label: Text(translate('Register a machine')),
              ),
            ],
          ]),
          if (_busy) const LinearProgressIndicator(minHeight: 2),
          if (_message.isNotEmpty)
            Padding(
              padding: const EdgeInsets.fromLTRB(28, 6, 28, 0),
              child: Text(_message,
                  style: const TextStyle(color: SrColors.orange)),
            ),
          // The machines on this network, signed in or not (docs/DESIGN.md 3.9).
          const LanMachinesStrip(),
          Expanded(child: signedIn ? _machines(context) : _signInCard(context)),
          if (signedIn) _accountBar(context),
        ],
      );
    });
  }

  Widget _signInCard(BuildContext context) {
    return Center(
      child: SingleChildScrollView(
        child: Container(
          width: 360,
          padding: const EdgeInsets.all(26),
          decoration: _cardDecoration(context),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(translate('Sign in with Superroute'),
                  style: const TextStyle(
                      fontSize: 17, fontWeight: FontWeight.w700)),
              const SizedBox(height: 6),
              Text(translate('sign_in_superroute_tip'),
                  style: TextStyle(fontSize: 13, color: _muted(context))),
              const SizedBox(height: 16),
              TextField(
                controller: _email,
                keyboardType: TextInputType.emailAddress,
                decoration: InputDecoration(labelText: translate('Email')),
              ),
              const SizedBox(height: 10),
              TextField(
                controller: _password,
                obscureText: true,
                decoration: InputDecoration(labelText: translate('Password')),
                onSubmitted: (_) => _signIn(),
              ),
              const SizedBox(height: 10),
              SuperrouteRememberBox(
                  value: _remember,
                  onChanged: (v) => setState(() => _remember = v)),
              const SizedBox(height: 12),
              FilledButton(
                style: FilledButton.styleFrom(
                    backgroundColor: SrColors.primary,
                    foregroundColor: Colors.white,
                    padding: const EdgeInsets.symmetric(vertical: 14)),
                onPressed: _busy ? null : _signIn,
                child: Text(translate('Sign in')),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _machines(BuildContext context) {
    final query = _search.text.trim().toLowerCase();
    final devices = _account.devices
        .where((d) =>
            query.isEmpty ||
            d.name.toLowerCase().contains(query) ||
            d.remoteId.contains(query) ||
            d.platform.toLowerCase().contains(query))
        .toList();
    if (devices.isEmpty) {
      return Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.devices_other_rounded, size: 46, color: _muted(context)),
            const SizedBox(height: 10),
            Text(
                translate(_account.devices.isEmpty
                    ? 'No machines'
                    : 'No machines found'),
                style: TextStyle(color: _muted(context))),
          ],
        ),
      );
    }
    return GridView.builder(
      padding: const EdgeInsets.fromLTRB(28, 6, 28, 20),
      gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
        maxCrossAxisExtent: 300,
        mainAxisExtent: 132,
        crossAxisSpacing: 14,
        mainAxisSpacing: 14,
      ),
      itemCount: devices.length,
      itemBuilder: (context, i) => _MachineCard(
        device: devices[i],
        busy: _busy,
        onOpen: ({TerminalShortcut? shortcut, bool terminal = false}) => _run(
            () => _account.open(context, devices[i],
                shortcut: shortcut, terminal: terminal)),
        onMapDrive: () => _run(() => _account.mapDrive(devices[i])),
        onUnmapDrive: () => _run(() => _account.unmapDrive(devices[i])),
        onOfferFolder: (readOnly) async {
          final folder = await FilePicker.platform.getDirectoryPath();
          if (folder == null || folder.isEmpty) return;
          _run(() => _account.offerFolder(devices[i], folder, readOnly));
        },
        onWithdrawFolder: () =>
            _run(() => _account.withdrawFolder(devices[i])),
      ),
    );
  }

  Widget _accountBar(BuildContext context) {
    return Container(
      padding: const EdgeInsets.fromLTRB(28, 8, 16, 10),
      decoration: BoxDecoration(
          border:
              Border(top: BorderSide(color: Theme.of(context).dividerColor))),
      child: Row(
        children: [
          Icon(Icons.account_circle_rounded, size: 20, color: _muted(context)),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              [_account.name.value, _account.email.value]
                  .where((s) => s.isNotEmpty)
                  .join(' · '),
              overflow: TextOverflow.ellipsis,
              style: TextStyle(fontSize: 13, color: _muted(context)),
            ),
          ),
          TextButton(
            onPressed: _busy ? null : () => _account.signOut(),
            child: Text(translate('Sign out')),
          ),
        ],
      ),
    );
  }
}

String _groupId(String id) => srGroupId(id);

typedef _OpenMachine = void Function(
    {TerminalShortcut? shortcut, bool terminal});

class _MachineCard extends StatefulWidget {
  final SuperrouteDevice device;
  final bool busy;
  final _OpenMachine onOpen;
  final VoidCallback onMapDrive;
  final VoidCallback onUnmapDrive;
  final void Function(bool readOnly) onOfferFolder;
  final VoidCallback onWithdrawFolder;

  const _MachineCard(
      {required this.device,
      required this.busy,
      required this.onOpen,
      required this.onMapDrive,
      required this.onUnmapDrive,
      required this.onOfferFolder,
      required this.onWithdrawFolder});

  @override
  State<_MachineCard> createState() => _MachineCardState();
}

class _MachineCardState extends State<_MachineCard> {
  bool _hover = false;

  IconData get _platformIcon {
    final p = widget.device.platform.toLowerCase();
    if (p.contains('android')) return Icons.phone_android_rounded;
    if (p.contains('mac') || p.contains('darwin')) {
      return Icons.laptop_mac_rounded;
    }
    if (p.contains('linux')) return Icons.dns_rounded;
    return Icons.desktop_windows_rounded;
  }

  /// The machine's files as a drive of this one: mounts it, and once it is mounted shows it
  /// or takes it away.
  Widget _drive(BuildContext context, bool enabled) {
    return ValueListenableBuilder<Map<String, String>>(
      valueListenable: SuperrouteAccount.instance.drives,
      builder: (context, drives, _) {
        final place = drives[widget.device.remoteId];
        final color =
            enabled ? SrColors.primary : Theme.of(context).disabledColor;
        final face = Container(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
          decoration: BoxDecoration(
            color: place != null ? SrColors.primary : null,
            borderRadius: BorderRadius.circular(9),
            border: Border.all(color: place != null ? SrColors.primary : color),
          ),
          child: Icon(Icons.storage_rounded,
              size: 17, color: place != null ? Colors.white : color),
        );
        if (place == null) {
          return Tooltip(
            message: translate('Map drive'),
            child: InkWell(
              borderRadius: BorderRadius.circular(9),
              onTap: enabled ? widget.onMapDrive : null,
              child: face,
            ),
          );
        }
        return PopupMenuButton<bool>(
          tooltip: translate('Mapped drive'),
          position: PopupMenuPosition.under,
          itemBuilder: (_) => [
            PopupMenuItem<bool>(
                value: true,
                child: Row(children: [
                  const Icon(Icons.folder_open_rounded, size: 17),
                  const SizedBox(width: 8),
                  Text(translate('Show drive')),
                ])),
            PopupMenuItem<bool>(
                value: false,
                child: Row(children: [
                  const Icon(Icons.eject_rounded, size: 17),
                  const SizedBox(width: 8),
                  Text(translate('Disconnect drive')),
                ])),
          ],
          onSelected: (show) => show
              ? bind.mainDriveShow(place: place)
              : widget.onUnmapDrive(),
          child: face,
        );
      },
    );
  }

  /// A folder of this machine as a drive of that one: chosen here and offered, and once it is
  /// offered taken back.
  Widget _folder(BuildContext context, bool enabled) {
    return ValueListenableBuilder<Map<String, String>>(
      valueListenable: SuperrouteAccount.instance.offers,
      builder: (context, offers, _) {
        final folder = offers[widget.device.remoteId];
        final color =
            enabled ? SrColors.primary : Theme.of(context).disabledColor;
        final face = Container(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
          decoration: BoxDecoration(
            color: folder != null ? SrColors.primary : null,
            borderRadius: BorderRadius.circular(9),
            border:
                Border.all(color: folder != null ? SrColors.primary : color),
          ),
          child: Icon(Icons.drive_folder_upload_rounded,
              size: 17, color: folder != null ? Colors.white : color),
        );
        item(int value, IconData icon, String text) => PopupMenuItem<int>(
            value: value,
            child: Row(children: [
              Icon(icon, size: 17),
              const SizedBox(width: 8),
              Flexible(child: Text(text, overflow: TextOverflow.ellipsis)),
            ]));
        return PopupMenuButton<int>(
          tooltip: translate(
              folder == null ? 'Share a folder' : 'Shared folder'),
          position: PopupMenuPosition.under,
          enabled: enabled || folder != null,
          itemBuilder: (_) => folder == null
              ? [
                  item(0, Icons.folder_rounded, translate('Share a folder')),
                  item(1, Icons.lock_outline_rounded,
                      translate('Share a folder, read only')),
                ]
              : [
                  PopupMenuItem<int>(
                      enabled: false,
                      child: Text(folder,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontSize: 12.5))),
                  item(2, Icons.eject_rounded, translate('Stop sharing')),
                ],
          onSelected: (chosen) => chosen == 2
              ? widget.onWithdrawFolder()
              : widget.onOfferFolder(chosen == 1),
          child: face,
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final device = widget.device;
    // The provider says whether the machine is online only where SuperEdge reports it.
    final online = device.status == 'online';
    final known = device.status != null;
    final enabled = device.reachable && !widget.busy;
    return MouseRegion(
      onEnter: (_) => setState(() => _hover = true),
      onExit: (_) => setState(() => _hover = false),
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 120),
        padding: const EdgeInsets.fromLTRB(14, 12, 12, 10),
        decoration: _cardDecoration(context, hover: _hover),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Container(
                  width: 34,
                  height: 34,
                  decoration: BoxDecoration(
                    color: SrColors.light.withOpacity(0.14),
                    borderRadius: BorderRadius.circular(9),
                  ),
                  child: Icon(_platformIcon, size: 19, color: SrColors.primary),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(device.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                              fontSize: 14.5, fontWeight: FontWeight.w600)),
                      Text(
                        device.reachable
                            ? _groupId(device.remoteId)
                            : translate('Not announced yet'),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(fontSize: 12, color: _muted(context)),
                      ),
                    ],
                  ),
                ),
                if (known)
                  Tooltip(
                    message: translate(online ? 'Online' : 'Offline'),
                    child: Container(
                      width: 9,
                      height: 9,
                      decoration: BoxDecoration(
                        color: online ? SrColors.online : Colors.grey,
                        shape: BoxShape.circle,
                      ),
                    ),
                  ),
              ],
            ),
            const Spacer(),
            Row(
              children: [
                // An icon, not the word: a narrow card wrapped the word letter by letter.
                Expanded(
                  child: Tooltip(
                    message: translate('Desktop'),
                    child: FilledButton(
                      style: FilledButton.styleFrom(
                        backgroundColor: SrColors.primary,
                        foregroundColor: Colors.white,
                        padding: const EdgeInsets.symmetric(vertical: 8),
                        minimumSize: const Size(44, 36),
                        shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(9)),
                      ),
                      onPressed: enabled ? () => widget.onOpen() : null,
                      child: Semantics(
                        label: translate('Desktop'),
                        child: const Icon(Icons.desktop_windows_rounded,
                            size: 18),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                PopupMenuButton<TerminalShortcut?>(
                  enabled: enabled,
                  tooltip: translate('Terminal'),
                  position: PopupMenuPosition.under,
                  itemBuilder: (_) => [
                    PopupMenuItem<TerminalShortcut?>(
                        value: null,
                        child: Row(children: [
                          const Icon(Icons.terminal_rounded, size: 17),
                          const SizedBox(width: 8),
                          Text(translate('Terminal')),
                        ])),
                    ...TerminalShortcut.load()
                        .map((s) => PopupMenuItem<TerminalShortcut?>(
                            value: s,
                            child: Row(children: [
                              const Icon(Icons.bolt_rounded,
                                  size: 17, color: SrColors.orange),
                              const SizedBox(width: 8),
                              Text(s.name),
                            ]))),
                  ],
                  onSelected: (shortcut) =>
                      widget.onOpen(shortcut: shortcut, terminal: true),
                  child: Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
                    decoration: BoxDecoration(
                      borderRadius: BorderRadius.circular(9),
                      border: Border.all(
                          color: enabled
                              ? SrColors.primary
                              : Theme.of(context).disabledColor),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(Icons.terminal_rounded,
                            size: 17,
                            color: enabled
                                ? SrColors.primary
                                : Theme.of(context).disabledColor),
                        Icon(Icons.arrow_drop_down_rounded,
                            size: 18,
                            color: enabled
                                ? SrColors.primary
                                : Theme.of(context).disabledColor),
                      ],
                    ),
                  ),
                ),
                if (isDesktop) ...[
                  const SizedBox(width: 8),
                  _drive(context, enabled),
                  const SizedBox(width: 8),
                  _folder(context, enabled),
                ],
              ],
            ),
          ],
        ),
      ),
    );
  }
}

// --- This machine ---

class _DevicePage extends StatefulWidget {
  final Widget notices;
  const _DevicePage({required this.notices});

  @override
  State<_DevicePage> createState() => _DevicePageState();
}

class _DevicePageState extends State<_DevicePage> {
  Timer? _timer;
  String _code = '';
  bool _bound = false;

  @override
  void initState() {
    super.initState();
    _read();
    // The registration is the service's; it is read, as the one-time password is.
    _timer = Timer.periodic(const Duration(seconds: 3), (_) => _read());
  }

  void _read() {
    final code = SuperrouteAccount.pairingCode;
    final bound = SuperrouteAccount.bound;
    if (code != _code || bound != _bound) {
      setState(() {
        _code = code;
        _bound = bound;
      });
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  void _copy(String text) {
    Clipboard.setData(ClipboardData(text: text));
    showToast(translate('Copied'));
  }

  Widget _action(
      BuildContext context, IconData icon, String tip, VoidCallback onTap) {
    return Tooltip(
      message: tip,
      child: InkWell(
        borderRadius: BorderRadius.circular(8),
        onTap: onTap,
        child: SizedBox(
          width: 30,
          height: 30,
          child: Icon(icon, size: 16, color: _muted(context)),
        ),
      ),
    );
  }

  /// The machine's name and whether it can be reached.
  Widget _nameLine(BuildContext context) {
    String name = '';
    try {
      name = Platform.localHostname.replaceAll('.local', '');
    } catch (_) {}
    return Obx(() {
      final ready = stateGlobal.svcStatus.value == SvcStatus.ready;
      final connecting = stateGlobal.svcStatus.value == SvcStatus.connecting;
      final tone = ready
          ? SrColors.online
          : (connecting ? SrColors.orange : const Color(0xFFE5484D));
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Flexible(
            child: Text(name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style:
                    const TextStyle(fontSize: 14, fontWeight: FontWeight.w600)),
          ),
          const SizedBox(width: 12),
          Container(
            width: 7,
            height: 7,
            decoration: BoxDecoration(shape: BoxShape.circle, color: tone),
          ),
          const SizedBox(width: 6),
          Text(
              translate(
                  ready ? 'Ready' : (connecting ? 'Connecting...' : 'Offline')),
              style: TextStyle(fontSize: 13, color: _muted(context))),
        ],
      );
    });
  }

  /// What someone needs to reach this machine: the ID, and the password under it.
  Widget _identity(BuildContext context, String idShown, String id,
      String password, bool showPassword) {
    final dark = Theme.of(context).brightness == Brightness.dark;
    final line = dark ? const Color(0xFF34373F) : const Color(0xFFE4E8F0);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        _nameLine(context),
        const SizedBox(height: 26),
        Text('ID',
            style: TextStyle(
                fontSize: 11.5,
                letterSpacing: 2,
                fontWeight: FontWeight.w600,
                color: _muted(context))),
        const SizedBox(height: 6),
        Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            // As wide as the button on the right, so the figures stay in the middle.
            const SizedBox(width: 38),
            Flexible(
              child: FittedBox(
                fit: BoxFit.scaleDown,
                child: SelectableText(idShown,
                    maxLines: 1,
                    style: const TextStyle(
                        fontSize: 46,
                        height: 1.1,
                        fontWeight: FontWeight.w700,
                        letterSpacing: 1.5,
                        fontFeatures: [FontFeature.tabularFigures()])),
              ),
            ),
            const SizedBox(width: 8),
            _action(context, Icons.copy_rounded, translate('Copy'),
                () => _copy(id)),
          ],
        ),
        if (showPassword) ...[
          const SizedBox(height: 22),
          Container(width: 220, height: 1, color: line),
          const SizedBox(height: 18),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(translate('One-time Password'),
                  style: TextStyle(fontSize: 13, color: _muted(context))),
              const SizedBox(width: 14),
              SelectableText(password,
                  maxLines: 1,
                  style: const TextStyle(
                      fontSize: 20,
                      fontWeight: FontWeight.w600,
                      letterSpacing: 2.5)),
              const SizedBox(width: 10),
              _action(
                  context,
                  Icons.refresh_rounded,
                  translate('Refresh Password'),
                  () => bind.mainUpdateTemporaryPassword()),
              _action(context, Icons.copy_rounded, translate('Copy'),
                  () => _copy(password)),
            ],
          ),
        ],
      ],
    );
  }

  /// One line at the foot of the page: this machine's registration at Superroute.
  Widget _registration(BuildContext context, String pairing) {
    final tone = _bound ? SrColors.online : SrColors.orange;
    return Container(
      padding: const EdgeInsets.fromLTRB(16, 10, 10, 10),
      decoration: _cardDecoration(context),
      child: Row(
        children: [
          Icon(_bound ? Icons.verified_rounded : Icons.link_rounded,
              size: 17, color: tone),
          const SizedBox(width: 10),
          const Text('Superroute',
              style: TextStyle(fontSize: 13, fontWeight: FontWeight.w600)),
          const SizedBox(width: 12),
          Expanded(
            child: Text(
                translate(_bound
                    ? 'registered_machine_tip'
                    : (pairing.isNotEmpty
                        ? 'pairing_code_tip'
                        : 'Not registered')),
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                    fontSize: 12.5, height: 1.4, color: _muted(context))),
          ),
          if (!_bound && pairing.isNotEmpty) ...[
            const SizedBox(width: 12),
            SelectableText(pairing,
                maxLines: 1,
                style: const TextStyle(
                    fontSize: 16,
                    fontWeight: FontWeight.w700,
                    letterSpacing: 1.5,
                    fontFeatures: [FontFeature.tabularFigures()])),
            _action(context, Icons.copy_rounded, translate('Copy'),
                () => _copy(_code)),
          ] else
            const SizedBox(height: 30),
        ],
      ),
    );
  }

  /// Whether machines on this network find this one (docs/DESIGN.md 3.9). The same option
  /// as in the settings' Security card, behind the same check there: on an installed
  /// machine a change asks for the administrator's permission.
  Widget _discoverable(BuildContext context) {
    final on = option2bool(kOptionEnableLanDiscovery,
        bind.mainGetOptionSync(key: kOptionEnableLanDiscovery));
    final fixed = isOptionFixed(kOptionEnableLanDiscovery);
    Future<void> set(bool v) async {
      if (bind.mainIsInstalled() &&
          !await callMainCheckSuperUserPermission()) {
        return;
      }
      await bind.mainSetOption(
          key: kOptionEnableLanDiscovery,
          value: bool2option(kOptionEnableLanDiscovery, v));
      if (mounted) setState(() {});
    }

    return Container(
      padding: const EdgeInsets.fromLTRB(16, 6, 8, 6),
      decoration: _cardDecoration(context),
      child: Row(
        children: [
          Icon(Icons.wifi_tethering_rounded, size: 18, color: _muted(context)),
          const SizedBox(width: 12),
          Expanded(
            child: Text(translate('lan-discoverable-option'),
                style: const TextStyle(fontSize: 13)),
          ),
          Switch(value: on, onChanged: fixed ? null : set),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return ChangeNotifierProvider.value(
      value: gFFI.serverModel,
      child: Consumer<ServerModel>(builder: (context, model, _) {
        final id = model.serverId.text;
        final password = model.serverPasswd.text;
        final showPassword = model.approveMode != 'click' &&
            model.verificationMethod != kUsePermanentPassword;
        final pairing = _code.isEmpty
            ? ''
            : '${_code.substring(0, _code.length ~/ 2)}-${_code.substring(_code.length ~/ 2)}';
        final idGroups = id.replaceAll(' ', '');
        final idShown = [
          for (var k = 0; k < idGroups.length; k += 3)
            idGroups.substring(k, (k + 3).clamp(0, idGroups.length))
        ].join(' ');
        // The ID and the password in the middle of the page; the registration and what the
        // machine still needs at its foot. A short window scrolls.
        return CustomScrollView(
          slivers: [
            SliverFillRemaining(
              hasScrollBody: false,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _pageTitle(context, translate('This machine')),
                  Expanded(
                    child: Center(
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(28, 12, 28, 28),
                        child: _identity(
                            context, idShown, idGroups, password, showPassword),
                      ),
                    ),
                  ),
                  Center(
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 640),
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(28, 0, 28, 22),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            _registration(context, pairing),
                            const SizedBox(height: 10),
                            _discoverable(context),
                            if (_bound) const SrSharedFoldersCard(),
                            widget.notices,
                          ],
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ],
        );
      }),
    );
  }
}
