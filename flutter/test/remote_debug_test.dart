// SuperRemote: remote debugging over the tunnel (docs/DESIGN.md 3.10).
import 'package:flutter_hbb/common/remote_debug.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('only a plain user name goes into the command', () {
    for (final ok in ['ana', 'root', 'a.b-c_d', 'user@corp', 'A1']) {
      expect(isSshUser(ok), isTrue, reason: ok);
    }
    for (final bad in [
      '',
      'a b',
      'a;b',
      'a"b',
      r'a$b',
      'a`b',
      "a'b",
      '-oProxyCommand=x',
      r'corp\ana',
      'a|b',
      'x' * 65,
    ]) {
      expect(isSshUser(bad), isFalse, reason: bad);
    }
  });

  test('the command reaches the device through its local port', () {
    expect(sshHostAlias('123 456 789'), 'superremote-123456789');
    expect(
        sshCommand(user: 'ana', localPort: 50022, id: '123456789'),
        'ssh -p 50022 -o HostKeyAlias=superremote-123456789 -o CheckHostIP=no '
        'ana@127.0.0.1');
  });

  test('a terminal is opened the way each system has', () {
    const command = 'ssh -p 1 a@127.0.0.1';
    final mac = terminalLaunches('macos', command);
    expect(mac.single.program, 'osascript');
    expect(mac.single.arguments.last,
        'tell application "Terminal" to do script "$command"');
    final win = terminalLaunches('windows', command);
    expect(win.single.program, 'cmd');
    expect(win.single.arguments.last, command);
    final linux = terminalLaunches('linux', command);
    expect(linux.first.program, 'x-terminal-emulator');
    expect(linux.length, greaterThan(1));
    expect(terminalLaunches('android', command), isEmpty);
  });

  test('a mapping that is there is used again', () {
    final rules = [
      [8022, 'db.internal', 22],
      [50022, 'localhost', 22],
      [50080, '127.0.0.1', 80],
      'junk',
      [1, 2],
    ];
    expect(mappedLocalPort(rules, 22), 50022);
    expect(mappedLocalPort(rules, 80), 50080);
    expect(mappedLocalPort(rules, 3389), isNull);
    expect(mappedLocalPort([], 22), isNull);
  });

  test('the presets name each port once', () {
    final ports = kDebugPortPresets.map((p) => p.port).toSet();
    expect(ports.length, kDebugPortPresets.length);
    expect(kDebugPortPresets.first.port, kSshPort);
  });

  test('a reverse rule needs a device port its own services leave free', () {
    final rule =
        reverseRule(devicePort: ' 8080 ', localHost: '', localPort: '3000');
    expect(rule!.devicePort, 8080);
    expect(rule.localHost, 'localhost');
    expect(rule.localPort, 3000);
    expect(
        reverseRule(devicePort: '9000', localHost: '10.0.0.5', localPort: '22')!
            .localHost,
        '10.0.0.5');
    for (final bad in [
      ['22', '', '22'],
      ['1023', '', '80'],
      ['65536', '', '80'],
      ['8080', '', '0'],
      ['8080', '', '65536'],
      ['8080', 'a b', '80'],
      ['', '', '80'],
      ['8080', '', ''],
    ]) {
      expect(
          reverseRule(
              devicePort: bad[0], localHost: bad[1], localPort: bad[2]),
          isNull,
          reason: bad.join(','));
    }
  });

  group('private network', () {
    test('an up link carries both addresses', () {
      final net = PrivateNetworkState.parse(
          '{"state":"up","local":"10.213.3.9","remote":"10.213.3.10","interface":"utun5"}');
      expect(net.isUp, isTrue);
      expect(net.isOn, isTrue);
      expect(net.isBusy, isFalse);
      expect(net.local, '10.213.3.9');
      expect(net.remote, '10.213.3.10');
      expect(privateNetworkSshCommand(' dev ', net.remote), 'ssh dev@10.213.3.10');
    });

    test('a link being made can be ended', () {
      for (final state in ['connecting', 'waiting', 'asking']) {
        final net = PrivateNetworkState.parse('{"state":"$state"}');
        expect(net.isBusy, isTrue, reason: state);
        expect(net.isOn, isTrue, reason: state);
        expect(net.isUp, isFalse, reason: state);
      }
    });

    test('an error is shown and the link is off', () {
      final net = PrivateNetworkState.parse('{"state":"error","error":"closed"}');
      expect(net.isOn, isFalse);
      expect(net.error, 'closed');
    });

    test('what is not a state of the link reads as no link', () {
      for (final json in [null, '', 'x', '[]', '{}', '{"state":7}', '{"state":"up"}', '{"state":"root"}']) {
        final net = PrivateNetworkState.parse(json);
        expect(net.state, 'off', reason: '$json');
        expect(net.isOn, isFalse, reason: '$json');
      }
    });
  });
}
