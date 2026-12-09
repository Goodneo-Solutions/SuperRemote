import 'package:flutter_hbb/common/rustdesk_account_state.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('RustDeskAccountState.fromLocal', () {
    test('no token is signed out, whatever user_info holds', () {
      expect(RustDeskAccountState.fromLocal('', '{"name":"alice"}'),
          RustDeskAccountState.signedOut);
      expect(RustDeskAccountState.fromLocal('  ', ''),
          RustDeskAccountState.signedOut);
    });

    test('the display name first, else the user name', () {
      final s = RustDeskAccountState.fromLocal(
          'tok', '{"name":"alice","display_name":"Alice B","status":1}');
      expect(s.signedIn, isTrue);
      expect(s.name, 'Alice B');
      expect(
          RustDeskAccountState.fromLocal(
                  'tok', '{"name":"alice","display_name":" "}')
              .name,
          'alice');
      expect(
          RustDeskAccountState.fromLocal(
                  'tok', '{"name":"alice","display_name":null}')
              .name,
          'alice');
    });

    test('a token without a readable name is still signed in', () {
      for (final info in ['', 'not json', '[]', '{}', '{"name":null}']) {
        final s = RustDeskAccountState.fromLocal('tok', info);
        expect(s.signedIn, isTrue, reason: info);
        expect(s.name, '', reason: info);
      }
    });
  });
}
