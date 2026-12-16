// SuperRemote: "On this network" - the machines that answered the last search of this network,
// on the machines page (docs/DESIGN.md 3.9). Searched when the page opens and every half
// minute while it is shown; nothing is shown while no machine answers.
import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/formatter/id_formatter.dart';
import 'package:flutter_hbb/common/lan_machines.dart';
import 'package:flutter_hbb/common/sr_style.dart';
import 'package:flutter_hbb/common/widgets/peer_card.dart';
import 'package:flutter_hbb/common/widgets/peers_view.dart';
import 'package:flutter_hbb/models/platform_model.dart';

class LanMachinesStrip extends StatefulWidget {
  /// The space left and right of the strip, the page's own.
  final double inset;

  const LanMachinesStrip({Key? key, this.inset = 28}) : super(key: key);

  @override
  State<LanMachinesStrip> createState() => _LanMachinesStripState();
}

class _LanMachinesStripState extends State<LanMachinesStrip> {
  static const _handler = 'lan_machines_strip';
  List<LanMachine> _machines = [];
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    if (isWeb) return;
    platformFFI.registerEventHandler(LoadEvent.lan, _handler, (evt) async {
      if (!mounted) return;
      final found = parseLanMachines(evt['peers']?.toString());
      setState(() => _machines = found);
    });
    _search();
    _timer = Timer.periodic(kLanSearchEvery, (_) => _search());
  }

  @override
  void dispose() {
    _timer?.cancel();
    if (!isWeb) platformFFI.unregisterEventHandler(LoadEvent.lan, _handler);
    super.dispose();
  }

  void _search() {
    try {
      bind.mainDiscover();
    } catch (e) {
      debugPrint('Failed to search this network: $e');
    }
  }

  void _menu(BuildContext context, LanMachine m, Offset at) =>
      showLanMachineMenu(context, at,
          id: m.id,
          hostname: m.hostname,
          username: m.username,
          platform: m.platform);

  Widget _card(BuildContext context, LanMachine m) {
    final id = formatID(m.id);
    final second = m.name == m.id
        ? m.username.trim()
        : [if (m.username.trim().isNotEmpty) m.username.trim(), id].join(' · ');
    return Padding(
      padding: const EdgeInsets.only(right: 12),
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          borderRadius: BorderRadius.circular(12),
          onTap: () => connect(context, m.id),
          // The rest of the ways in - files, terminal, camera, tunnel, ... - as on any machine.
          onSecondaryTapUp: (d) => _menu(context, m, d.globalPosition),
          onLongPress: () {
            final box = context.findRenderObject() as RenderBox?;
            if (box != null) _menu(context, m, box.localToGlobal(Offset.zero));
          },
          child: Container(
            width: 232,
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
            decoration: srCardDecoration(context),
            child: Row(
              children: [
                SizedBox(
                    width: 30,
                    height: 30,
                    child: getPlatformImage(m.platform, size: 30)),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(m.name == m.id ? id : m.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                              fontSize: 14, fontWeight: FontWeight.w700)),
                      if (second.isNotEmpty)
                        Text(second,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                                fontSize: 12, color: srMuted(context))),
                    ],
                  ),
                ),
                Tooltip(
                  message: translate('More'),
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onTapUp: (d) => _menu(context, m, d.globalPosition),
                    child: Padding(
                      padding: const EdgeInsets.all(4),
                      child: Icon(Icons.more_vert_rounded,
                          size: 18, color: srMuted(context)),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    if (_machines.isEmpty) return const SizedBox.shrink();
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: EdgeInsets.fromLTRB(widget.inset, 8, widget.inset - 8, 2),
          child: Row(
            children: [
              Icon(Icons.wifi_tethering_rounded,
                  size: 16, color: srAccent(context)),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                    '${translate('On this network')} (${_machines.length})',
                    style: const TextStyle(
                        fontSize: 13, fontWeight: FontWeight.w700)),
              ),
              SrIconAction(
                Icons.refresh_rounded,
                tooltip: translate('Refresh'),
                onTap: _search,
              ),
            ],
          ),
        ),
        SizedBox(
          height: 62,
          child: ListView(
            scrollDirection: Axis.horizontal,
            padding: EdgeInsets.fromLTRB(widget.inset, 2, widget.inset - 12, 4),
            children: [for (final m in _machines) _card(context, m)],
          ),
        ),
        const SizedBox(height: 6),
      ],
    );
  }
}
