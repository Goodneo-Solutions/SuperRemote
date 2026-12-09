// SuperRemote: where "connect by ID" looks for a device (docs/DESIGN.md §4.1). On SuperRemote's
// own server, or on RustDesk's public server for a RustDesk device: a SuperRemote controller may
// connect to RustDesk devices (SRM16), and they are not registered with us.

import 'package:flutter/material.dart';
import 'package:get/get.dart';

import '../common.dart';
import 'rustdesk_account.dart';
import 'sr_style.dart';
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

/// The two networks to choose from, with what the choice means: one segmented bar as every
/// choice of a few options is drawn (sr_style.dart), the RustDesk case as a notice under it.
class NetworkChoice extends StatelessWidget {
  const NetworkChoice({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    ConnectNetwork.load();
    return Obx(() => Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            SrSegmented<String>(
              options: const [
                (kNetworkSuperRemote, 'SuperRemote'),
                (kNetworkRustDesk, 'RustDesk'),
              ],
              value: ConnectNetwork.value.value,
              onChanged: (network) => ConnectNetwork.set(network),
            ),
            if (ConnectNetwork.value.value == kNetworkRustDesk)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: SrNotice(translate('rustdesk_network_tip'),
                    icon: Icons.lock_open_rounded),
              ),
            // RustDesk's public server takes only a signed-in RustDesk account.
            if (ConnectNetwork.value.value == kNetworkRustDesk &&
                RustDeskAccount.supported)
              const Padding(
                padding: EdgeInsets.only(top: 8),
                child: RustDeskAccountLine(),
              ),
          ],
        ));
  }
}
