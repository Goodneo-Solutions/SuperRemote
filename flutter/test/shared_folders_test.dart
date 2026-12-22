import 'package:flutter_hbb/desktop/pages/sr_shared_folders.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('the answer of the service is read', () {
    final known = SrSharedFolders.parse(
        '{"offered":true,"shares":[{"code":"rfs_a","name":"Plans","path":"/p"}]}');
    expect(known.offered, isTrue);
    expect(known.error, isNull);
    expect(known.shares.single.name, 'Plans');
  });

  test('no answer is an error and offers nothing', () {
    for (final answer in ['', 'x', '[]']) {
      final known = SrSharedFolders.parse(answer);
      expect(known.offered, isFalse);
      expect(known.error, isNotNull);
    }
    expect(SrSharedFolders.parse('{}').shares, isEmpty);
  });

  test('a share is first named after its folder', () {
    expect(sharedFolderName('/Users/ana/Plans/'), 'Plans');
    expect(sharedFolderName(r'C:\Users\ana\Plans'), 'Plans');
    expect(sharedFolderName('/'), '');
  });
}
