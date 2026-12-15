import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/remote_debug.dart';
import 'package:flutter_hbb/common/sr_style.dart';
import 'package:flutter_hbb/desktop/widgets/tabbar_widget.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:get/get.dart';

const double _kColumn1Width = 30;
const double _kColumn4Width = 100;
const double _kRowHeight = 60;
const double _kTextLeftMargin = 20;

class _PortForward {
  int localPort;
  String remoteHost;
  int remotePort;

  _PortForward.fromJson(List<dynamic> json)
      : localPort = json[0] as int,
        remoteHost = json[1] as String,
        remotePort = json[2] as int;
}

/// SuperRemote (docs/DESIGN.md 3.10): a mapping that runs the other way - a port of the
/// device reaches a host and port from this machine.
class _ReverseForward {
  int devicePort;
  String localHost;
  int localPort;

  _ReverseForward.fromJson(List<dynamic> json)
      : devicePort = json[0] as int,
        localHost = json[1] as String,
        localPort = json[2] as int;
}

class PortForwardPage extends StatefulWidget {
  PortForwardPage({
    Key? key,
    required this.id,
    required this.password,
    this.loginMethod = '',
    required this.tabController,
    required this.isRDP,
    required this.isSharedPassword,
    this.forceRelay,
    this.connToken,
  }) : super(key: key);
  final String id;
  final String? password;
  final String loginMethod;
  final DesktopTabController tabController;
  final bool isRDP;
  final bool? forceRelay;
  final bool? isSharedPassword;
  final String? connToken;
  final SimpleWrapper<State<PortForwardPage>?> _lastState = SimpleWrapper(null);

  FFI get ffi => (_lastState.value! as _PortForwardPageState)._ffi;

  @override
  State<PortForwardPage> createState() {
    final state = _PortForwardPageState();
    _lastState.value = state;
    return state;
  }
}

class _PortForwardPageState extends State<PortForwardPage>
    with AutomaticKeepAliveClientMixin {
  final TextEditingController localPortController = TextEditingController();
  final TextEditingController remoteHostController = TextEditingController();
  final TextEditingController remotePortController = TextEditingController();
  RxList<_PortForward> pfs = RxList.empty(growable: true);
  late FFI _ffi;

  // SuperRemote: mappings that run the other way (docs/DESIGN.md 3.10).
  final TextEditingController devicePortController = TextEditingController();
  final TextEditingController localHostController = TextEditingController();
  final TextEditingController reverseLocalPortController =
      TextEditingController();
  RxList<_ReverseForward> reverses = RxList.empty(growable: true);

  // SuperRemote: SSH into the device and the ports debuggers use (docs/DESIGN.md 3.10).
  final TextEditingController sshUserController = TextEditingController();
  final RxString sshNote = ''.obs;
  static const _kSshUserOption = 'ssh-user';

  @override
  void initState() {
    super.initState();
    _ffi = FFI(null);
    _ffi.start(widget.id,
        isPortForward: true,
        password: widget.password,
        loginMethod: widget.loginMethod,
        isSharedPassword: widget.isSharedPassword,
        forceRelay: widget.forceRelay,
        connToken: widget.connToken,
        isRdp: widget.isRDP);
    Get.put<FFI>(_ffi, tag: 'pf_${widget.id}');
    if (!widget.isRDP) sshUserController.text = _rememberedSshUser();
    debugPrint("Port forward page init success with id ${widget.id}");
    // Call onSelected in post frame callback, since we cannot guarantee that the callback will not call setState.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      widget.tabController.onSelected?.call(widget.id);
    });
  }

  @override
  void dispose() {
    _ffi.close();
    _ffi.dialogManager.dismissAll();
    Get.delete<FFI>(tag: 'pf_${widget.id}');
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    return Scaffold(
      backgroundColor: srPageColor(context),
      body: FutureBuilder(future: () async {
        if (!widget.isRDP) {
          refreshTunnelConfig();
        }
      }(), builder: (context, snapshot) {
        if (snapshot.connectionState == ConnectionState.done) {
          // SuperRemote: a titled page, the rules as a table on a card (docs/DESIGN.md §3.3).
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SrPageTitle(widget.isRDP ? 'RDP' : translate('TCP tunneling')),
              Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 24),
                  child: buildPrompt(context)),
              if (!widget.isRDP)
                Padding(
                    padding: const EdgeInsets.fromLTRB(24, 0, 24, 12),
                    child: buildDebug(context)),
              if (!widget.isRDP && !isWeb)
                Padding(
                    padding: const EdgeInsets.fromLTRB(24, 0, 24, 12),
                    child: buildPrivateNetwork(context)),
              Flexible(
                child: Container(
                  margin: const EdgeInsets.fromLTRB(24, 0, 24, 20),
                  decoration: srCardDecoration(context),
                  clipBehavior: Clip.antiAlias,
                  child:
                      widget.isRDP ? buildRdp(context) : buildTunnel(context),
                ),
              ),
            ],
          );
        }
        return const Offstage();
      }),
    );
  }

  buildPrompt(BuildContext context) {
    return Obx(() => Offstage(
          offstage: pfs.isEmpty && !widget.isRDP,
          child: SrNotice(
            '${translate('Listening ...')}  ${translate('not_close_tcp_tip')}',
            icon: Icons.wifi_tethering_rounded,
            color: SrColors.online,
          ).marginOnly(bottom: 12),
        ));
  }

  /// The user last used for SSH into this device, else the one the device reported.
  String _rememberedSshUser() {
    try {
      final kept =
          bind.mainGetPeerOptionSync(id: widget.id, key: _kSshUserOption);
      if (isSshUser(kept)) return kept;
      final config = jsonDecode(bind.mainGetPeerSync(id: widget.id));
      final reported = (config['info']?['username'] ?? '').toString();
      if (isSshUser(reported)) return reported;
    } catch (_) {
      // No settings of this device yet.
    }
    return '';
  }

  List<dynamic> _rules() {
    try {
      final config = jsonDecode(bind.mainGetPeerSync(id: widget.id));
      return (config['port_forwards'] as List?) ?? [];
    } catch (_) {
      return [];
    }
  }

  /// The local port mapped to the device's own [remotePort]: the mapping there is, else a
  /// new one from a port the system says is free.
  Future<int?> _mapDevicePort(int remotePort) async {
    final mapped = mappedLocalPort(_rules(), remotePort);
    if (mapped != null) return mapped;
    int localPort;
    try {
      final probe = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
      localPort = probe.port;
      await probe.close();
    } catch (e) {
      debugPrint('No free local port: $e');
      return null;
    }
    await bind.sessionAddPortForward(
        sessionId: _ffi.sessionId,
        localPort: localPort,
        remoteHost: 'localhost',
        remotePort: remotePort);
    refreshTunnelConfig();
    return localPort;
  }

  /// The SSH command for this device, its port mapped first; null with a note when the user
  /// name cannot be used or no port is free.
  Future<String?> _sshCommand() async {
    final user = sshUserController.text.trim();
    if (!isSshUser(user)) {
      sshNote.value = translate('ssh-user-tip');
      return null;
    }
    final localPort = await _mapDevicePort(kSshPort);
    if (localPort == null) {
      sshNote.value = translate('Failed');
      return null;
    }
    await bind.mainSetPeerOption(
        id: widget.id, key: _kSshUserOption, value: user);
    sshNote.value = '';
    return sshCommand(user: user, localPort: localPort, id: widget.id);
  }

  Future<void> _openSsh() async {
    final command = await _sshCommand();
    if (command == null) return;
    for (final launch in terminalLaunches(Platform.operatingSystem, command)) {
      try {
        await Process.start(launch.program, launch.arguments,
            mode: ProcessStartMode.detached);
        return;
      } catch (e) {
        debugPrint('Failed to start ${launch.program}: $e');
      }
    }
    // No terminal could be started: the command is there to copy.
    sshNote.value = command;
  }

  Future<void> _copySsh() async {
    final command = await _sshCommand();
    if (command == null) return;
    await Clipboard.setData(ClipboardData(text: command));
    showToast(translate('Copied'));
  }

  // SuperRemote (docs/DESIGN.md 3.11): one address each on a private link, made and ended
  // here. Never made by itself: this machine's administrator is asked each time.
  Widget buildPrivateNetwork(BuildContext context) {
    return Container(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
      decoration: srCardDecoration(context),
      child: Obx(() {
        final net = PrivateNetworkState.parse(_ffi.privateNetwork.value);
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              children: [
                Icon(Icons.lan_outlined, size: 18, color: srAccent(context)),
                const SizedBox(width: 10),
                Text(translate('Private network'),
                    style: const TextStyle(
                        fontSize: 14, fontWeight: FontWeight.w700)),
                const SizedBox(width: 16),
                FilledButton.icon(
                  style: srPrimaryButtonStyle(
                      padding: const EdgeInsets.symmetric(
                          horizontal: 16, vertical: 12)),
                  icon: Icon(
                      net.isOn ? Icons.link_off_rounded : Icons.link_rounded,
                      size: 18),
                  onPressed: () => bind.sessionSetPrivateNetwork(
                      sessionId: _ffi.sessionId, on: !net.isOn),
                  label:
                      Text(translate(net.isOn ? 'Disconnect' : 'Connect')),
                ),
                if (net.isBusy) ...[
                  const SizedBox(width: 12),
                  const SizedBox(
                      width: 14,
                      height: 14,
                      child: CircularProgressIndicator(strokeWidth: 2)),
                  const SizedBox(width: 8),
                  Flexible(
                    child: Text(
                        translate(net.state == 'asking'
                            ? 'private-network-asking-tip'
                            : net.state == 'waiting'
                                ? 'private-network-waiting-tip'
                                : 'Connecting...'),
                        style:
                            TextStyle(fontSize: 12, color: srMuted(context))),
                  ),
                ],
              ],
            ),
            if (net.isUp)
              Padding(
                padding: const EdgeInsets.only(top: 10),
                child: Wrap(
                  spacing: 24,
                  runSpacing: 6,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    _networkAddress(
                        context, translate('This machine'), net.local),
                    _networkAddress(
                        context, translate('Remote machine'), net.remote),
                    if (isSshUser(sshUserController.text))
                      _networkAddress(
                          context,
                          'SSH',
                          privateNetworkSshCommand(
                              sshUserController.text, net.remote)),
                  ],
                ),
              ),
            if (net.state == 'error' && net.error.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: SelectableText(net.error,
                    style:
                        const TextStyle(fontSize: 12, color: SrColors.orange)),
              ),
            const SizedBox(height: 8),
            Text(translate('private-network-tip'),
                style: TextStyle(fontSize: 12, color: srMuted(context))),
          ],
        );
      }),
    );
  }

  Widget _networkAddress(BuildContext context, String label, String value) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Text('$label  ',
            style: TextStyle(fontSize: 12, color: srMuted(context))),
        SelectableText(value,
            style: const TextStyle(
                fontSize: 13,
                fontWeight: FontWeight.w600,
                fontFeatures: [FontFeature.tabularFigures()])),
        SrIconAction(
          Icons.copy_rounded,
          tooltip: translate('Copy'),
          size: 28,
          onTap: () => Clipboard.setData(ClipboardData(text: value)),
        ),
      ],
    );
  }

  Widget buildDebug(BuildContext context) {
    return Container(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
      decoration: srCardDecoration(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          Row(
            children: [
              Icon(Icons.terminal_rounded, size: 18, color: srAccent(context)),
              const SizedBox(width: 10),
              const Text('SSH',
                  style: TextStyle(fontSize: 14, fontWeight: FontWeight.w700)),
              const SizedBox(width: 16),
              SizedBox(
                width: 200,
                child: TextField(
                  controller: sshUserController,
                  decoration: InputDecoration(
                    isDense: true,
                    hintText: translate('Username'),
                  ),
                  onSubmitted: (_) => _openSsh(),
                ).workaroundFreezeLinuxMint(),
              ),
              const SizedBox(width: 12),
              FilledButton.icon(
                style: srPrimaryButtonStyle(
                    padding: const EdgeInsets.symmetric(
                        horizontal: 16, vertical: 12)),
                icon: const Icon(Icons.play_arrow_rounded, size: 18),
                onPressed: _openSsh,
                label: Text(translate('Open SSH')),
              ),
              const SizedBox(width: 4),
              SrIconAction(
                Icons.copy_rounded,
                tooltip: translate('Copy'),
                size: 34,
                onTap: _copySsh,
              ),
            ],
          ),
          Obx(() => sshNote.value.isEmpty
              ? const SizedBox.shrink()
              : Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: SelectableText(sshNote.value,
                      style: const TextStyle(
                          fontSize: 12, color: SrColors.orange)),
                )),
          const SizedBox(height: 10),
          Text(translate('debug-ports-tip'),
              style: TextStyle(fontSize: 12, color: srMuted(context))),
          const SizedBox(height: 6),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              for (final preset in kDebugPortPresets)
                ActionChip(
                  label: Text('${preset.name} · ${preset.port}',
                      style: const TextStyle(fontSize: 12)),
                  onPressed: () async {
                    if (await _mapDevicePort(preset.port) == null) {
                      sshNote.value = translate('Failed');
                    }
                  },
                ),
            ],
          ),
        ],
      ),
    );
  }

  buildTunnel(BuildContext context) {
    text(String label) => Expanded(
        child: Text(translate(label), style: _headStyle(context))
            .marginOnly(left: _kTextLeftMargin));

    return Theme(
      data: Theme.of(context).copyWith(
        colorScheme: Theme.of(context).colorScheme,
      ),
      child: Obx(() => ListView.builder(
          controller: ScrollController(),
          itemCount: pfs.length + 2 + reverses.length + 3,
          itemBuilder: ((context, index) {
            // SuperRemote: below the mappings, the ones that run the other way.
            final r = index - (pfs.length + 2);
            if (r == 0) return buildReverseTitle(context);
            if (r == 1) return buildReverseHead(context);
            if (r == 2) return buildReverseAddRow(context);
            if (r > 2) return buildReverseDataRow(context, reverses[r - 3]);
            if (index == 0) {
              return Container(
                height: 36,
                decoration: _headDecoration(context),
                child: Row(children: [
                  text('Local Port'),
                  const SizedBox(width: _kColumn1Width),
                  text('Remote Host'),
                  text('Remote Port'),
                  SizedBox(
                      width: _kColumn4Width,
                      child: Text(translate('Action'),
                          style: _headStyle(context)))
                ]),
              );
            } else if (index == 1) {
              return buildTunnelAddRow(context);
            } else {
              return buildTunnelDataRow(context, pfs[index - 2], index - 2);
            }
          }))),
    );
  }

  buildTunnelAddRow(BuildContext context) {
    var portInputFormatter = [
      FilteringTextInputFormatter.allow(RegExp(
          r'^([0-9]|[1-9]\d|[1-9]\d{2}|[1-9]\d{3}|[1-5]\d{4}|6[0-4]\d{3}|65[0-4]\d{2}|655[0-2]\d|6553[0-5])$'))
    ];

    return Container(
      height: _kRowHeight,
      decoration: BoxDecoration(
          color: srTint(context).withOpacity(0.5),
          border: Border(bottom: BorderSide(color: srLineColor(context)))),
      child: Row(children: [
        buildTunnelInputCell(context,
            controller: localPortController,
            inputFormatters: portInputFormatter),
        SizedBox(
            width: _kColumn1Width,
            child: Icon(Icons.arrow_forward_rounded,
                color: srAccent(context))),
        buildTunnelInputCell(context,
            controller: remoteHostController, hint: 'localhost'),
        buildTunnelInputCell(context,
            controller: remotePortController,
            inputFormatters: portInputFormatter),
        FilledButton.icon(
          style: srPrimaryButtonStyle(
              padding:
                  const EdgeInsets.symmetric(horizontal: 16, vertical: 12)),
          icon: const Icon(Icons.add_rounded, size: 18),
          onPressed: () async {
            int? localPort = int.tryParse(localPortController.text);
            int? remotePort = int.tryParse(remotePortController.text);
            if (localPort != null &&
                remotePort != null &&
                (remoteHostController.text.isEmpty ||
                    remoteHostController.text.trim().isNotEmpty)) {
              await bind.sessionAddPortForward(
                  sessionId: _ffi.sessionId,
                  localPort: localPort,
                  remoteHost: remoteHostController.text.trim().isEmpty
                      ? 'localhost'
                      : remoteHostController.text.trim(),
                  remotePort: remotePort);
              localPortController.clear();
              remoteHostController.clear();
              remotePortController.clear();
              refreshTunnelConfig();
            }
          },
          label: Text(
            translate('Add'),
          ),
        ).marginSymmetric(horizontal: 12),
      ]),
    );
  }

  buildTunnelInputCell(BuildContext context,
      {required TextEditingController controller,
      List<TextInputFormatter>? inputFormatters,
      String? hint}) {
    return Expanded(
      child: Padding(
          padding: const EdgeInsets.all(10.0),
          child: TextField(
              controller: controller,
              inputFormatters: inputFormatters,
              decoration: InputDecoration(
                hintText: hint,
              )).workaroundFreezeLinuxMint()),
    );
  }

  Widget buildTunnelDataRow(BuildContext context, _PortForward pf, int index) {
    text(String label) => Expanded(
        child: Text(label,
                style: const TextStyle(
                    fontSize: 15,
                    fontWeight: FontWeight.w600,
                    fontFeatures: [FontFeature.tabularFigures()]))
            .marginOnly(left: _kTextLeftMargin));

    return Container(
      height: _kRowHeight,
      decoration: BoxDecoration(
          border: Border(bottom: BorderSide(color: srLineColor(context)))),
      child: Row(children: [
        text(pf.localPort.toString()),
        const SizedBox(width: _kColumn1Width),
        text(pf.remoteHost),
        text(pf.remotePort.toString()),
        SizedBox(
          width: _kColumn4Width,
          child: Align(
            alignment: Alignment.centerLeft,
            child: SrIconAction(
              Icons.delete_outline_rounded,
              tooltip: translate('Delete'),
              color: SrColors.danger,
              size: 34,
              onTap: () async {
                await bind.sessionRemovePortForward(
                    sessionId: _ffi.sessionId, localPort: pf.localPort);
                refreshTunnelConfig();
              },
            ),
          ),
        ),
      ]),
    );
  }

  Widget buildReverseTitle(BuildContext context) {
    return Container(
      padding: const EdgeInsets.fromLTRB(_kTextLeftMargin, 22, 20, 10),
      decoration: _headDecoration(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(children: [
            Icon(Icons.swap_horiz_rounded, size: 18, color: srAccent(context)),
            const SizedBox(width: 8),
            Text(translate('reverse-forward-title'),
                style:
                    const TextStyle(fontSize: 14, fontWeight: FontWeight.w700)),
          ]),
          const SizedBox(height: 6),
          Text(translate('reverse-forward-tip'),
              style: TextStyle(fontSize: 12, color: srMuted(context))),
        ],
      ),
    );
  }

  Widget buildReverseHead(BuildContext context) {
    text(String label) => Expanded(
        child: Text(translate(label), style: _headStyle(context))
            .marginOnly(left: _kTextLeftMargin));
    return Container(
      height: 36,
      decoration: _headDecoration(context),
      child: Row(children: [
        text('Device Port'),
        const SizedBox(width: _kColumn1Width),
        text('Local Host'),
        text('Local Port'),
        SizedBox(
            width: _kColumn4Width,
            child: Text(translate('Action'), style: _headStyle(context)))
      ]),
    );
  }

  Widget buildReverseAddRow(BuildContext context) {
    final digits = [FilteringTextInputFormatter.digitsOnly];
    return Container(
      height: _kRowHeight,
      decoration: BoxDecoration(
          color: srTint(context).withOpacity(0.5),
          border: Border(bottom: BorderSide(color: srLineColor(context)))),
      child: Row(children: [
        buildTunnelInputCell(context,
            controller: devicePortController,
            inputFormatters: digits,
            hint: '1024 - 65535'),
        SizedBox(
            width: _kColumn1Width,
            child:
                Icon(Icons.arrow_forward_rounded, color: srAccent(context))),
        buildTunnelInputCell(context,
            controller: localHostController, hint: 'localhost'),
        buildTunnelInputCell(context,
            controller: reverseLocalPortController, inputFormatters: digits),
        FilledButton.icon(
          style: srPrimaryButtonStyle(
              padding:
                  const EdgeInsets.symmetric(horizontal: 16, vertical: 12)),
          icon: const Icon(Icons.add_rounded, size: 18),
          onPressed: () async {
            final rule = reverseRule(
                devicePort: devicePortController.text,
                localHost: localHostController.text,
                localPort: reverseLocalPortController.text);
            if (rule == null) return;
            await bind.sessionAddReverseForward(
                sessionId: _ffi.sessionId,
                devicePort: rule.devicePort,
                localHost: rule.localHost,
                localPort: rule.localPort);
            devicePortController.clear();
            localHostController.clear();
            reverseLocalPortController.clear();
            refreshTunnelConfig();
          },
          label: Text(translate('Add')),
        ).marginSymmetric(horizontal: 12),
      ]),
    );
  }

  Widget buildReverseDataRow(BuildContext context, _ReverseForward rule) {
    text(String label) => Expanded(
        child: Text(label,
                style: const TextStyle(
                    fontSize: 15,
                    fontWeight: FontWeight.w600,
                    fontFeatures: [FontFeature.tabularFigures()]))
            .marginOnly(left: _kTextLeftMargin));
    return Container(
      height: _kRowHeight,
      decoration: BoxDecoration(
          border: Border(bottom: BorderSide(color: srLineColor(context)))),
      child: Row(children: [
        text(rule.devicePort.toString()),
        const SizedBox(width: _kColumn1Width),
        text(rule.localHost),
        text(rule.localPort.toString()),
        SizedBox(
          width: _kColumn4Width,
          child: Align(
            alignment: Alignment.centerLeft,
            child: SrIconAction(
              Icons.delete_outline_rounded,
              tooltip: translate('Delete'),
              color: SrColors.danger,
              size: 34,
              onTap: () async {
                await bind.sessionRemoveReverseForward(
                    sessionId: _ffi.sessionId, devicePort: rule.devicePort);
                refreshTunnelConfig();
              },
            ),
          ),
        ),
      ]),
    );
  }

  void _refreshReverses() {
    try {
      final kept = jsonDecode(
          bind.sessionGetReverseForwards(sessionId: _ffi.sessionId)) as List;
      reverses.value = [
        for (final e in kept) _ReverseForward.fromJson(e as List<dynamic>)
      ];
    } catch (e) {
      debugPrint('Failed to read the reverse mappings: $e');
    }
  }

  void refreshTunnelConfig() async {
    _refreshReverses();
    String peer = bind.mainGetPeerSync(id: widget.id);
    Map<String, dynamic> config = jsonDecode(peer);
    List<dynamic> infos = config['port_forwards'] as List;
    List<_PortForward> result = List.empty(growable: true);
    for (var e in infos) {
      result.add(_PortForward.fromJson(e));
    }
    pfs.value = result;
  }

  buildRdp(BuildContext context) {
    text1(String label) => Expanded(
        child: Text(translate(label), style: _headStyle(context))
            .marginOnly(left: _kTextLeftMargin));
    text2(String label) => Expanded(
            child: Text(
          label,
          style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
        ).marginOnly(left: _kTextLeftMargin));
    return Theme(
      data: Theme.of(context)
          .copyWith(colorScheme: Theme.of(context).colorScheme),
      child: ListView.builder(
          controller: ScrollController(),
          itemCount: 2,
          itemBuilder: ((context, index) {
            if (index == 0) {
              return Container(
                height: 36,
                decoration: _headDecoration(context),
                child: Row(children: [
                  text1('Local Port'),
                  const SizedBox(width: _kColumn1Width),
                  text1('Remote Host'),
                  text1('Remote Port'),
                ]),
              );
            } else {
              return Container(
                height: _kRowHeight,
                child: Row(children: [
                  Expanded(
                    child: Align(
                      alignment: Alignment.centerLeft,
                      child: SizedBox(
                        width: 120,
                        child: FilledButton(
                          style: srPrimaryButtonStyle(),
                          onPressed: () =>
                              bind.sessionNewRdp(sessionId: _ffi.sessionId),
                          child: Text(
                            translate('New RDP'),
                          ),
                        ).marginSymmetric(vertical: 10),
                      ).marginOnly(left: 20),
                    ),
                  ),
                  SizedBox(
                      width: _kColumn1Width,
                      child: Icon(Icons.arrow_forward_rounded,
                          color: srAccent(context))),
                  text2('localhost'),
                  text2('RDP'),
                ]),
              );
            }
          })),
    );
  }

  @override
  bool get wantKeepAlive => true;
}

TextStyle _headStyle(BuildContext context) => TextStyle(
    fontSize: 12, fontWeight: FontWeight.w600, color: srMuted(context));

BoxDecoration _headDecoration(BuildContext context) => BoxDecoration(
    border: Border(bottom: BorderSide(color: srLineColor(context))));
