// SuperRemote: where "connect by ID" looks for a device (docs/DESIGN.md §4.1). On SuperRemote's
// own server, or on RustDesk's public server for a RustDesk device: a SuperRemote controller may
// connect to RustDesk devices (SRM16), and they are not registered with us.

import 'package:flutter/material.dart';
import 'package:get/get.dart';

import '../common.dart';
import '../models/platform_model.dart';

const String _kLocalConnectNetwork = 'connect-network';
const String kNetworkSuperRemote = '';
const String kNetworkRustDesk = 'rustdesk';

class ConnectNetwork {
  static final RxString value = kNetworkSuperRemote.obs;
  static bool _loaded = false;

  static void load() {
    if (_loaded) return;
    _loaded = true;
    final saved = bind.mainGetLocalOption(key: _kLocalConnectNetwork);
    value.value = saved == kNetworkRustDesk ? kNetworkRustDesk : kNetworkSuperRemote;
  }

  static Future<void> set(String network) async {
    value.value = network;
    await bind.mainSetLocalOption(key: _kLocalConnectNetwork, value: network);
  }

  /// The ID as the core takes it: `<id>@rustdesk` looks on RustDesk's public server. An ID that
  /// already names a server is left as it is.
  static String withNetwork(String id) {
    final trimmed = id.trim();
    if (value.value != kNetworkRustDesk ||
        trimmed.isEmpty ||
        trimmed.contains('@')) {
      return id;
    }
    return '$trimmed@$kNetworkRustDesk';
  }
}

/// The two networks to choose from, with what the choice means.
class NetworkChoice extends StatelessWidget {
  const NetworkChoice({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    ConnectNetwork.load();
    Widget option(String network, String label) {
      final selected = ConnectNetwork.value.value == network;
      return InkWell(
        borderRadius: BorderRadius.circular(8),
        onTap: () => ConnectNetwork.set(network),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
          decoration: BoxDecoration(
            color: selected ? MyTheme.accent : Colors.transparent,
            borderRadius: BorderRadius.circular(8),
            border: Border.all(
                color: selected ? MyTheme.accent : Theme.of(context).dividerColor),
          ),
          child: Text(label,
              style: TextStyle(
                  fontSize: 13,
                  fontWeight: selected ? FontWeight.w600 : FontWeight.w400,
                  color: selected ? Colors.white : null)),
        ),
      );
    }

    return Obx(() => Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                option(kNetworkSuperRemote, 'SuperRemote'),
                const SizedBox(width: 8),
                option(kNetworkRustDesk, 'RustDesk'),
              ],
            ),
            if (ConnectNetwork.value.value == kNetworkRustDesk)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text(translate('rustdesk_network_tip'),
                    style: const TextStyle(
                        fontSize: 12, color: MyTheme.attention)),
              ),
          ],
        ));
  }
}
