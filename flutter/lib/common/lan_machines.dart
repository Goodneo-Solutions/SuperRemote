// SuperRemote: the machines found on this network (docs/DESIGN.md 3.9), the rules that need
// nothing of the app.
import 'dart:convert';

/// How often the network is searched while the machines page is shown.
const Duration kLanSearchEvery = Duration(seconds: 30);

/// One machine that answered a search of this network.
class LanMachine {
  final String id;
  final String hostname;
  final String username;
  final String platform;

  const LanMachine({
    required this.id,
    this.hostname = '',
    this.username = '',
    this.platform = '',
  });

  /// What the machine is called: its name on the network, else its ID.
  String get name {
    final h = hostname.trim();
    return (h.isEmpty || h == 'unknown') ? id : h;
  }
}

/// The machines of a `load_lan_peers` event (`peers` is a JSON array) that answered the last
/// search, in the order they came, each ID once. Machines found before that did not answer
/// this time are left out: they stay in the list of discovered machines.
List<LanMachine> parseLanMachines(String? peers) {
  if (peers == null || peers.isEmpty) return [];
  dynamic decoded;
  try {
    decoded = jsonDecode(peers);
  } catch (_) {
    return [];
  }
  if (decoded is! List) return [];
  final seen = <String>{};
  final machines = <LanMachine>[];
  for (final j in decoded) {
    if (j is! Map) continue;
    final id = (j['id'] ?? '').toString().trim();
    if (id.isEmpty || j['lan_online']?.toString() != 'true') continue;
    if (!seen.add(id)) continue;
    machines.add(LanMachine(
      id: id,
      hostname: (j['hostname'] ?? '').toString(),
      username: (j['username'] ?? '').toString(),
      platform: (j['platform'] ?? '').toString(),
    ));
  }
  return machines;
}
