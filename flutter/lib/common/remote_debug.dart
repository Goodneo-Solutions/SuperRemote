// SuperRemote: remote debugging over the tunnel (docs/DESIGN.md 3.10) - SSH into the device
// through a mapped port, and the ports debuggers use - the rules that need nothing of the app.

/// A port people forward to debug: what listens there, and the device's port.
import 'dart:convert';

class DebugPortPreset {
  final String name;
  final int port;
  const DebugPortPreset(this.name, this.port);
}

/// The device's SSH port.
const int kSshPort = 22;

/// Offered on the tunnel page; each is mapped from a free local port.
const List<DebugPortPreset> kDebugPortPresets = [
  DebugPortPreset('SSH', kSshPort),
  DebugPortPreset('RDP', 3389),
  DebugPortPreset('VNC', 5900),
  DebugPortPreset('HTTP', 80),
  DebugPortPreset('HTTP 8080', 8080),
  DebugPortPreset('Chrome DevTools', 9222),
  DebugPortPreset('Node.js', 9229),
  DebugPortPreset('Python debugpy', 5678),
  DebugPortPreset('Java JDWP', 5005),
  DebugPortPreset('Go Delve', 2345),
  DebugPortPreset('gdbserver', 1234),
  DebugPortPreset('PostgreSQL', 5432),
  DebugPortPreset('MySQL', 3306),
  DebugPortPreset('Redis', 6379),
];

/// Whether a user name can be put into an SSH command as it is: letters, digits and the few
/// signs account names have - nothing a shell or a terminal script reads as its own.
bool isSshUser(String user) =>
    user.isNotEmpty &&
    user.length <= 64 &&
    RegExp(r'^[A-Za-z0-9_][A-Za-z0-9._@-]*$').hasMatch(user);

/// The name the device's host key is kept under: the device, not `127.0.0.1` and a port that
/// another device may be mapped to tomorrow.
String sshHostAlias(String id) =>
    'superremote-${id.replaceAll(RegExp(r'[^A-Za-z0-9]'), '')}';

/// The arguments of `ssh` that reach the device through the local port of its mapping.
List<String> sshArguments(
        {required String user, required int localPort, required String id}) =>
    [
      '-p',
      '$localPort',
      '-o',
      'HostKeyAlias=${sshHostAlias(id)}',
      '-o',
      'CheckHostIP=no',
      '$user@127.0.0.1',
    ];

/// The same as a command to copy.
String sshCommand(
        {required String user, required int localPort, required String id}) =>
    (['ssh'] + sshArguments(user: user, localPort: localPort, id: id))
        .join(' ');

/// A program and its arguments.
class Launch {
  final String program;
  final List<String> arguments;
  const Launch(this.program, this.arguments);
}

/// How a terminal window that runs [command] is opened on [os] (`macos`, `windows`, `linux`):
/// the ways to try, in order. [command] is made of [sshCommand]'s safe words only.
List<Launch> terminalLaunches(String os, String command) {
  switch (os) {
    case 'macos':
      return [
        Launch('osascript', [
          '-e',
          'tell application "Terminal" to activate',
          '-e',
          'tell application "Terminal" to do script "$command"',
        ]),
      ];
    case 'windows':
      return [
        Launch('cmd', ['/c', 'start', 'SSH', 'cmd', '/k', command]),
      ];
    case 'linux':
      return [
        Launch('x-terminal-emulator', ['-e', 'sh', '-c', command]),
        Launch('gnome-terminal', ['--', 'sh', '-c', command]),
        Launch('konsole', ['-e', 'sh', '-c', command]),
        Launch('xfce4-terminal', ['-e', command]),
        Launch('xterm', ['-e', 'sh', '-c', command]),
      ];
  }
  return [];
}

/// The local port of the mapping to the device's own [remotePort], if there is one.
/// [rules] are `[local port, remote host, remote port]`, as the peer's settings keep them.
int? mappedLocalPort(List<dynamic> rules, int remotePort) {
  for (final r in rules) {
    if (r is! List || r.length < 3) continue;
    final host = r[1].toString().trim().toLowerCase();
    if ((host == 'localhost' || host == '127.0.0.1' || host.isEmpty) &&
        r[2] == remotePort &&
        r[0] is int) {
      return r[0] as int;
    }
  }
  return null;
}

/// A mapping that runs the other way, as typed: a port of the device, and the host and port
/// it reaches from this machine.
class ReverseRule {
  final int devicePort;
  final String localHost;
  final int localPort;
  const ReverseRule(this.devicePort, this.localHost, this.localPort);
}

/// The lowest port a device listens on for a controller: its own services keep the ones below.
const int kReverseMinDevicePort = 1024;

/// What was typed as a rule, or null when it cannot run. The same rule as the device's
/// (`port_forward_reverse::valid_port`) and the controller's (`reverse_forward_valid`).
ReverseRule? reverseRule(
    {required String devicePort,
    required String localHost,
    required String localPort}) {
  final device = int.tryParse(devicePort.trim());
  final local = int.tryParse(localPort.trim());
  final host = localHost.trim().isEmpty ? 'localhost' : localHost.trim();
  if (device == null || device < kReverseMinDevicePort || device > 65535) {
    return null;
  }
  if (local == null || local < 1 || local > 65535) return null;
  if (host.length > 255 || RegExp(r'\s').hasMatch(host)) return null;
  return ReverseRule(device, host, local);
}

/// How far the private network of a tunnel window is (docs/DESIGN.md 3.11): what the
/// `private_network` event carries.
class PrivateNetworkState {
  /// `off`, `connecting`, `waiting`, `asking`, `up` or `error`.
  final String state;

  /// This machine's address and the device's, once the link is up.
  final String local;
  final String remote;

  /// This machine's interface, once the link is up.
  final String interface;

  /// Why there is no link, in the person's language.
  final String error;

  const PrivateNetworkState(this.state,
      {this.local = '', this.remote = '', this.interface = '', this.error = ''});

  static const off = PrivateNetworkState('off');

  static const _states = {'off', 'connecting', 'waiting', 'asking', 'up', 'error'};

  /// Anything that is not a state of the link reads as no link.
  factory PrivateNetworkState.parse(String? json) {
    if (json == null || json.isEmpty) return off;
    try {
      final m = jsonDecode(json);
      if (m is! Map) return off;
      final state = m['state'];
      if (state is! String || !_states.contains(state)) return off;
      String text(String k) => m[k] is String ? m[k] as String : '';
      if (state == 'up' && (text('local').isEmpty || text('remote').isEmpty)) {
        return off;
      }
      return PrivateNetworkState(state,
          local: text('local'),
          remote: text('remote'),
          interface: text('interface'),
          error: text('error'));
    } catch (_) {
      return off;
    }
  }

  bool get isUp => state == 'up';

  /// Being made: the button ends it rather than starting a second one.
  bool get isBusy =>
      state == 'connecting' || state == 'waiting' || state == 'asking';
  bool get isOn => isUp || isBusy;
}

/// SSH to the device at its address on the private network: no local port, no host alias
/// needed - the address is the device's alone while the link is up.
String privateNetworkSshCommand(String user, String remote) =>
    'ssh ${user.trim()}@$remote';
