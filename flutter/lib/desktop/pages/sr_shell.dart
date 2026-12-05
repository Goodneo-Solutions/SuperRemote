// SuperRemote: the desktop home (docs/DESIGN.md §3.3). Machines first: the account's machines
// are what opens, a rail on the left changes between them, connecting by ID and this machine.
// What was RustDesk's home — the ID and password on the left, the ID field on the right — is
// one of the rail's pages here, not the window.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/superroute.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/models/server_model.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';

class SrColors {
  static const Color light = Color(0xFF3B8CFE);
  static const Color primary = Color(0xFF1A55C6);
  static const Color deep = Color(0xFF0A2F8A);
  static const Color orange = Color(0xFFFD7E14);
  static const Color online = Color(0xFF22B573);

  static const LinearGradient brand = LinearGradient(
    begin: Alignment.topCenter,
    end: Alignment.bottomCenter,
    colors: [light, primary, deep],
  );
}

enum SrSection { machines, connect, device }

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
              label: translate('This machine'),
              selected: section == SrSection.device,
              onTap: () => onSelect(SrSection.device),
            ),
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
                  size: 22,
                  color: selected ? SrColors.primary : Colors.white),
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

Widget _pageTitle(BuildContext context, String title, {List<Widget>? actions}) {
  return Padding(
    padding: const EdgeInsets.fromLTRB(28, 22, 24, 14),
    child: Row(
      children: [
        Text(title,
            style: const TextStyle(fontSize: 22, fontWeight: FontWeight.w700)),
        const Spacer(),
        ...?actions,
      ],
    ),
  );
}

BoxDecoration _cardDecoration(BuildContext context, {bool hover = false}) {
  final dark = Theme.of(context).brightness == Brightness.dark;
  return BoxDecoration(
    color: dark ? const Color(0xFF26282E) : Colors.white,
    borderRadius: BorderRadius.circular(14),
    border: Border.all(
        color: hover
            ? SrColors.light
            : (dark ? const Color(0xFF34373F) : const Color(0xFFE4E8F0))),
    boxShadow: [
      BoxShadow(
        color: Colors.black.withOpacity(hover ? 0.10 : 0.04),
        blurRadius: hover ? 14 : 6,
        offset: const Offset(0, 2),
      ),
    ],
  );
}

Color _muted(BuildContext context) =>
    (Theme.of(context).textTheme.bodyMedium?.color ?? Colors.black)
        .withOpacity(0.55);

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

  @override
  void initState() {
    super.initState();
    _account.restore();
    _email.text = _account.email.value;
    if (_account.signedIn.value) {
      _run(_account.loadDevices);
    }
  }

  @override
  void dispose() {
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
        final error = await _account.signIn(_email.text, _password.text);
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
              const SizedBox(height: 18),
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
      ),
    );
  }

  Widget _accountBar(BuildContext context) {
    return Container(
      padding: const EdgeInsets.fromLTRB(28, 8, 16, 10),
      decoration: BoxDecoration(
          border: Border(
              top: BorderSide(color: Theme.of(context).dividerColor))),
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

/// 555000111 → 555 000 111, as IDs are read out.
String _groupId(String id) {
  if (!RegExp(r'^\d+$').hasMatch(id)) return id;
  final out = StringBuffer();
  for (var i = 0; i < id.length; i++) {
    if (i > 0 && (id.length - i) % 3 == 0) out.write(' ');
    out.write(id[i]);
  }
  return out.toString();
}

typedef _OpenMachine = void Function(
    {TerminalShortcut? shortcut, bool terminal});

class _MachineCard extends StatefulWidget {
  final SuperrouteDevice device;
  final bool busy;
  final _OpenMachine onOpen;

  const _MachineCard(
      {required this.device, required this.busy, required this.onOpen});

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
                Expanded(
                  child: FilledButton(
                    style: FilledButton.styleFrom(
                      backgroundColor: SrColors.primary,
                      foregroundColor: Colors.white,
                      padding: const EdgeInsets.symmetric(vertical: 10),
                      shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(9)),
                    ),
                    onPressed: enabled ? () => widget.onOpen() : null,
                    child: Text(translate('Desktop')),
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

  Widget _field(BuildContext context, String label, String value,
      {List<Widget> actions = const [], double size = 24}) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(label, style: TextStyle(fontSize: 12.5, color: _muted(context))),
        const SizedBox(height: 4),
        Row(
          children: [
            Expanded(
              child: SelectableText(value,
                  maxLines: 1,
                  style: TextStyle(
                      fontSize: size,
                      fontWeight: FontWeight.w600,
                      letterSpacing: 1.2)),
            ),
            ...actions,
          ],
        ),
      ],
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
        return SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              _pageTitle(context, translate('This machine')),
              Padding(
                padding: const EdgeInsets.fromLTRB(28, 0, 28, 20),
                child: Wrap(
                  spacing: 14,
                  runSpacing: 14,
                  children: [
                    Container(
                      width: 330,
                      padding: const EdgeInsets.all(18),
                      decoration: _cardDecoration(context),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          _field(context, 'ID', id, actions: [
                            IconButton(
                              tooltip: translate('Copy'),
                              icon: const Icon(Icons.copy_rounded, size: 18),
                              onPressed: () => _copy(id.replaceAll(' ', '')),
                            ),
                          ]),
                          if (showPassword) ...[
                            const Divider(height: 26),
                            _field(context, translate('One-time Password'),
                                password,
                                size: 20,
                                actions: [
                                  IconButton(
                                    tooltip: translate('Refresh Password'),
                                    icon: const Icon(Icons.refresh_rounded,
                                        size: 18),
                                    onPressed: () =>
                                        bind.mainUpdateTemporaryPassword(),
                                  ),
                                  IconButton(
                                    tooltip: translate('Copy'),
                                    icon: const Icon(Icons.copy_rounded,
                                        size: 18),
                                    onPressed: () => _copy(password),
                                  ),
                                ]),
                          ],
                        ],
                      ),
                    ),
                    Container(
                      width: 330,
                      padding: const EdgeInsets.all(18),
                      decoration: _cardDecoration(context),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              Icon(
                                  _bound
                                      ? Icons.verified_rounded
                                      : Icons.link_rounded,
                                  size: 18,
                                  color: _bound
                                      ? SrColors.online
                                      : SrColors.orange),
                              const SizedBox(width: 6),
                              const Text('Superroute',
                                  style: TextStyle(
                                      fontSize: 14,
                                      fontWeight: FontWeight.w600)),
                            ],
                          ),
                          const SizedBox(height: 10),
                          if (_bound)
                            Text(translate('registered_machine_tip'),
                                style: TextStyle(
                                    fontSize: 13, color: _muted(context)))
                          else if (pairing.isNotEmpty) ...[
                            _field(context, translate('Pairing code'), pairing,
                                actions: [
                                  IconButton(
                                    tooltip: translate('Copy'),
                                    icon: const Icon(Icons.copy_rounded,
                                        size: 18),
                                    onPressed: () => _copy(_code),
                                  ),
                                ]),
                            const SizedBox(height: 8),
                            Text(translate('pairing_code_tip'),
                                style: TextStyle(
                                    fontSize: 13, color: _muted(context))),
                          ] else
                            Text(translate('Not registered'),
                                style: TextStyle(
                                    fontSize: 13, color: _muted(context))),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(8, 0, 28, 20),
                child: SizedBox(width: 360, child: widget.notices),
              ),
            ],
          ),
        );
      }),
    );
  }
}
