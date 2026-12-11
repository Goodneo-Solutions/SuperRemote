import 'package:flutter_hbb/common/help_control_link.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  const id = 'rh_abcdefghijklmnopqrstuvwx';

  test('a help-control link names its request and host', () {
    final p = parseHelpControlLink('superremote://help-control/$id?host=API.superroute.ca');
    expect(p, isNotNull);
    expect(p!.request, id);
    expect(p.host, 'api.superroute.ca');
  });

  test('anything else is not a help-control link', () {
    expect(parseHelpControlLink('superremote://help/$id?host=api.superroute.ca'), isNull);
    expect(parseHelpControlLink('superremote://help-control/$id'), isNull);
    expect(parseHelpControlLink('superremote://help-control/rh_short?host=a.b'), isNull);
    expect(parseHelpControlLink('superremote://help-control/$id/more?host=a.b'), isNull);
  });

  test('the host must be the signed-in provider', () {
    expect(helpControlHostMatches('api.superroute.ca', 'https://api.superroute.ca'), isTrue);
    expect(helpControlHostMatches('api.superroute.ca', 'https://api.superroute.ca/'), isTrue);
    expect(helpControlHostMatches('localhost:8000', 'http://localhost:8000'), isTrue);
    expect(helpControlHostMatches('evil.example', 'https://api.superroute.ca'), isFalse);
  });
}
