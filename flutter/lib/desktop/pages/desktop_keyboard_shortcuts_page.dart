// flutter/lib/desktop/pages/desktop_keyboard_shortcuts_page.dart
//
// Desktop shell for the Keyboard Shortcuts configuration page. Users land
// here from the General settings tab. The page exposes:
//   * A top-level enable/disable toggle (mirrors the General-tab toggle —
//     same JSON key, same semantics).
//   * A grouped, scrollable list of actions, each with a current binding and
//     edit / clear icons.
//   * An AppBar "Reset to defaults" action with a confirmation dialog.
//
// All edits write back to LocalConfig under [kShortcutLocalConfigKey] in the
// canonical {enabled, bindings:[{action,mods,key}]} shape that the Rust and
// Web matchers consume.
//
// The body — group definitions, JSON I/O, conflict-replace flow,
// recording-dialog round-trip — lives in
// `common/widgets/keyboard_shortcuts/page_body.dart` and is shared with the
// mobile shell at `mobile/pages/mobile_keyboard_shortcuts_page.dart`.

import 'package:flutter/material.dart';
import 'package:get/get.dart';

import '../../common.dart';
import '../../common/sr_style.dart';
import '../../common/widgets/keyboard_shortcuts/page_body.dart';

class DesktopKeyboardShortcutsPage extends StatefulWidget {
  const DesktopKeyboardShortcutsPage({Key? key}) : super(key: key);

  @override
  State<DesktopKeyboardShortcutsPage> createState() =>
      _DesktopKeyboardShortcutsPageState();
}

class _DesktopKeyboardShortcutsPageState
    extends State<DesktopKeyboardShortcutsPage> {
  final GlobalKey<KeyboardShortcutsPageBodyState> _bodyKey = GlobalKey();

  @override
  Widget build(BuildContext context) {
    // SuperRemote: the brand bar on top, the list in a card, as the settings have it.
    return Scaffold(
      backgroundColor: srPageColor(context),
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SrBrandBar(
            height: 56,
            padding: const EdgeInsets.symmetric(horizontal: 10),
            child: Row(
              children: [
                if (Navigator.canPop(context))
                  SrIconAction(Icons.arrow_back_rounded,
                      tooltip: translate('Back'),
                      color: Colors.white,
                      size: 36,
                      onTap: () => Navigator.maybePop(context)),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(translate('Keyboard shortcuts'),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                          color: Colors.white,
                          fontSize: 18,
                          fontWeight: FontWeight.w700)),
                ),
                OutlinedButton.icon(
                  style: OutlinedButton.styleFrom(
                    foregroundColor: Colors.white,
                    backgroundColor: Colors.white.withOpacity(0.12),
                    side: BorderSide(color: Colors.white.withOpacity(0.5)),
                    shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(9)),
                  ),
                  onPressed: () =>
                      _bodyKey.currentState?.resetToDefaultsWithConfirm(),
                  icon: const Icon(Icons.restore_rounded, size: 18),
                  label: Text(translate('Reset to defaults')),
                ).marginOnly(right: 6),
              ],
            ),
          ),
          Expanded(
            child: Align(
              alignment: Alignment.topCenter,
              child: Container(
                constraints: const BoxConstraints(maxWidth: 820),
                margin: const EdgeInsets.fromLTRB(28, 20, 28, 20),
                decoration: srCardDecoration(context),
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(14),
                  child: KeyboardShortcutsPageBody(
                    key: _bodyKey,
                    compact: true,
                    // Desktop's General settings tab already exposes the Enable +
                    // Pass-through checkboxes (it's the only entry point to this page),
                    // so we hide the duplicates here. Mobile shells keep the default
                    // (true) because their entry tile doesn't carry the toggles.
                    showMasterToggles: false,
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
