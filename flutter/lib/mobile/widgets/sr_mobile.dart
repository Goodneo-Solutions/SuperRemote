// SuperRemote: the pieces of the phone pages' look (docs/DESIGN.md §3.3), on top of
// common/sr_style.dart — the brand app bar, the bottom navigation, sections of cards with rows,
// the floating bars of a session.

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/sr_style.dart';
import 'package:settings_ui/settings_ui.dart';

/// The app bar's face: the brand gradient across, in both themes.
Widget srAppBarBackground() =>
    Container(decoration: const BoxDecoration(gradient: SrColors.brandAcross));

/// An app bar in the brand look: white title and icons on the gradient.
PreferredSizeWidget srAppBar(
    {Widget? title,
    List<Widget>? actions,
    Widget? leading,
    bool centerTitle = true,
    PreferredSizeWidget? bottom}) {
  return AppBar(
    title: title,
    centerTitle: centerTitle,
    leading: leading,
    actions: actions,
    bottom: bottom,
    elevation: 0,
    backgroundColor: SrColors.primary,
    foregroundColor: Colors.white,
    iconTheme: const IconThemeData(color: Colors.white),
    actionsIconTheme: const IconThemeData(color: Colors.white),
    titleTextStyle: const TextStyle(
        color: Colors.white, fontSize: 18, fontWeight: FontWeight.w700),
    flexibleSpace: srAppBarBackground(),
  );
}

/// A titled group on a phone page: a small heading over a card.
class SrMobileSection extends StatelessWidget {
  final String? title;
  final List<Widget> children;
  final EdgeInsetsGeometry margin;

  const SrMobileSection(
      {Key? key,
      this.title,
      required this.children,
      this.margin = const EdgeInsets.fromLTRB(14, 6, 14, 10)})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    final rows = <Widget>[];
    for (var i = 0; i < children.length; i++) {
      if (i > 0) {
        rows.add(Divider(
            height: 1, indent: 16, endIndent: 0, color: srLineColor(context)));
      }
      rows.add(children[i]);
    }
    return Padding(
      padding: margin,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (title != null && title!.isNotEmpty)
            Padding(
              padding: const EdgeInsets.fromLTRB(4, 4, 4, 8),
              child: Text(title!.toUpperCase(),
                  style: TextStyle(
                      fontSize: 12,
                      letterSpacing: 0.8,
                      fontWeight: FontWeight.w700,
                      color: srMuted(context))),
            ),
          Container(
            decoration: srCardDecoration(context),
            clipBehavior: Clip.antiAlias,
            child: Material(
              type: MaterialType.transparency,
              child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: rows),
            ),
          ),
        ],
      ),
    );
  }
}

/// A floating bar of a session (keyboard, mouse, menus): a dark rounded pill.
BoxDecoration srFloatingBarDecoration({double radius = 16}) => BoxDecoration(
      color: const Color(0xEE14161C),
      borderRadius: BorderRadius.circular(radius),
      border: Border.all(color: Colors.white.withOpacity(0.08)),
      boxShadow: [
        BoxShadow(
            color: Colors.black.withOpacity(0.25),
            blurRadius: 12,
            offset: const Offset(0, 3)),
      ],
    );

/// A session's bottom bar: the row of actions in a floating dark bar, white icons.
Widget srSessionBar(Widget row) => Padding(
      padding: const EdgeInsets.fromLTRB(10, 4, 10, 8),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 4),
        decoration: srFloatingBarDecoration(),
        child: IconTheme.merge(
            data: const IconThemeData(color: Colors.white), child: row),
      ),
    );

// --- Settings ---
//
// The settings pages keep settings_ui's tiles (every option, callback and value as it was);
// only how a section and a tile are drawn is SuperRemote's: sections as cards under a small
// heading, tiles as rows with the brand switch.

/// A settings list on the page colour, sections as cards.
class SrSettingsList extends StatelessWidget {
  final List<AbstractSettingsSection> sections;
  final bool shrinkWrap;
  final ScrollPhysics? physics;

  const SrSettingsList(
      {Key? key, required this.sections, this.shrinkWrap = false, this.physics})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    final page = srPageColor(context);
    final theme = SettingsThemeData(
      settingsListBackground: page,
      settingsSectionBackground: srCardColor(context),
      titleTextColor: srMuted(context),
      leadingIconsColor: srAccent(context),
      tileDescriptionTextColor: srMuted(context),
      dividerColor: srLineColor(context),
    );
    return SettingsList(
      platform: DevicePlatform.android,
      shrinkWrap: shrinkWrap,
      physics: physics,
      lightTheme: theme,
      darkTheme: theme,
      contentPadding: const EdgeInsets.only(top: 8, bottom: 20),
      sections: sections,
    );
  }
}

/// A settings section drawn as an sr card; takes what settings_ui's SettingsSection takes.
class SrSettingsSection extends AbstractSettingsSection {
  final Widget? title;
  final List<AbstractSettingsTile> tiles;
  final EdgeInsetsDirectional? margin;

  const SrSettingsSection(
      {Key? key, this.title, required this.tiles, this.margin})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    final rows = <Widget>[];
    for (var i = 0; i < tiles.length; i++) {
      if (i > 0) {
        rows.add(Divider(
            height: 1, indent: 16, endIndent: 0, color: srLineColor(context)));
      }
      final t = tiles[i];
      rows.add(t is SettingsTile ? SrSettingsTile(t) : t);
    }
    return Padding(
      padding: margin ?? const EdgeInsets.fromLTRB(14, 8, 14, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (title != null)
            Padding(
              padding: const EdgeInsets.fromLTRB(6, 8, 6, 8),
              child: DefaultTextStyle.merge(
                style: TextStyle(
                    fontSize: 13,
                    letterSpacing: 0.3,
                    fontWeight: FontWeight.w700,
                    color: srMuted(context)),
                child: title!,
              ),
            ),
          Container(
            decoration: srCardDecoration(context),
            clipBehavior: Clip.antiAlias,
            child: Material(
              type: MaterialType.transparency,
              child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: rows),
            ),
          ),
        ],
      ),
    );
  }
}

/// One settings_ui tile drawn as a row of an sr card, with the same callbacks: a switch tile
/// toggles on a tap of the row, the others call their onPressed.
class SrSettingsTile extends StatelessWidget {
  final SettingsTile tile;
  const SrSettingsTile(this.tile, {Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final t = tile;
    final isSwitch = t.tileType == SettingsTileType.switchTile;
    final cantTap = isSwitch ? t.onToggle == null : t.onPressed == null;
    final sub = t.value ?? t.description;
    Widget? trailing = t.trailing;
    if (trailing == null && isSwitch) {
      trailing = Switch.adaptive(
        value: t.initialValue ?? false,
        onChanged: t.onToggle,
        activeColor: t.activeSwitchColor ?? Colors.white,
        activeTrackColor: t.activeSwitchColor ?? SrColors.primary,
      );
    } else if (trailing == null &&
        t.tileType == SettingsTileType.navigationTile) {
      trailing = Icon(Icons.chevron_right_rounded, color: srMuted(context));
    }
    return IgnorePointer(
      ignoring: !t.enabled,
      child: Opacity(
        opacity: t.enabled ? 1 : 0.45,
        child: InkWell(
          onTap: cantTap
              ? null
              : () {
                  if (isSwitch) {
                    t.onToggle?.call(!(t.initialValue ?? false));
                  } else {
                    t.onPressed?.call(context);
                  }
                },
          child: ConstrainedBox(
            constraints: const BoxConstraints(minHeight: 54),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(16, 10, 10, 10),
              child: Row(
                children: [
                  if (t.leading != null) ...[
                    Container(
                      width: 32,
                      height: 32,
                      decoration: BoxDecoration(
                        color: srTint(context),
                        borderRadius: BorderRadius.circular(9),
                      ),
                      child: IconTheme.merge(
                        data: IconThemeData(
                            color: srAccent(context), size: 18),
                        child: Center(child: t.leading!),
                      ),
                    ),
                    const SizedBox(width: 12),
                  ],
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        DefaultTextStyle.merge(
                          style: TextStyle(
                              fontSize: 15,
                              fontWeight: FontWeight.w500,
                              color: Theme.of(context)
                                  .textTheme
                                  .bodyMedium
                                  ?.color),
                          child: t.title,
                        ),
                        if (sub != null)
                          Padding(
                            padding: const EdgeInsets.only(top: 3),
                            child: DefaultTextStyle.merge(
                              style: TextStyle(
                                  fontSize: 12.5,
                                  height: 1.35,
                                  color: srMuted(context)),
                              child: sub,
                            ),
                          ),
                      ],
                    ),
                  ),
                  if (trailing != null)
                    Padding(
                      padding: const EdgeInsets.only(left: 8),
                      child: trailing,
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
