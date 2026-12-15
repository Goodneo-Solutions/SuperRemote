// SuperRemote: the machines found on this network (docs/DESIGN.md 3.9).
import 'package:flutter_hbb/common/lan_machines.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('only machines that answered the last search are shown', () {
    expect(parseLanMachines(null), isEmpty);
    expect(parseLanMachines(''), isEmpty);
    expect(parseLanMachines('not json'), isEmpty);
    expect(parseLanMachines('{"id":"1"}'), isEmpty);

    final found = parseLanMachines('['
        '{"id":"123456789","hostname":"studio","username":"ana","platform":"Mac OS","lan_online":"true"},'
        '{"id":"222222222","hostname":"old","lan_online":"false"},'
        // A device that says nothing of the last search (an older core) is not shown.
        '{"id":"333333333","hostname":"silent"},'
        '{"id":"123456789","hostname":"studio again","lan_online":"true"},'
        '{"id":"","lan_online":"true"},'
        '"text",'
        '{"id":"444444444","hostname":"unknown","lan_online":"true"}'
        ']');
    expect(found.map((m) => m.id), ['123456789', '444444444']);
    expect(found.first.name, 'studio');
    expect(found.first.username, 'ana');
    expect(found.first.platform, 'Mac OS');
    // A machine without a name of its own is called by its ID.
    expect(found.last.name, '444444444');
  });
}
