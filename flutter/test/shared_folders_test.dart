import 'package:flutter/material.dart';
import 'package:flutter_hbb/generated_bridge.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/desktop/pages/sr_shared_folders.dart';
import 'package:flutter_test/flutter_test.dart';

class _Binding extends Fake implements RustdeskImpl {
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;
}

Widget _card(String answer) => MaterialApp(
    home: Scaffold(
        body: Center(
            child: SizedBox(
                width: 584,
                child: SrSharedFoldersCard(ask: (_) async => answer)))));

void main() {
  setUpAll(() => platformFFI.setBindingForTesting(_Binding()));

  testWidgets('the card lists the shares and offers one more', (tester) async {
    await tester.pumpWidget(_card(
        '{"offered":true,"shares":[{"code":"rfs_a","name":"Plans","path":"/p"}]}'));
    await tester.pump();
    expect(find.text('Plans'), findsOneWidget);
    expect(find.text('/p'), findsOneWidget);
    expect(find.text('Share a folder'), findsOneWidget);
    expect(find.text('Stop sharing'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('a share can be stopped when no more are taken', (tester) async {
    await tester.pumpWidget(_card(
        '{"offered":false,"shares":[{"code":"rfs_a","name":"Plans","path":"/p"}]}'));
    await tester.pump();
    expect(find.text('Share a folder'), findsNothing);
    expect(find.text('Stop sharing'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('nothing is shown where none are taken', (tester) async {
    await tester.pumpWidget(_card('{"offered":false,"shares":[]}'));
    await tester.pump();
    expect(find.text('Shared folders'), findsNothing);
    await tester.pumpWidget(const SizedBox());
  });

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
