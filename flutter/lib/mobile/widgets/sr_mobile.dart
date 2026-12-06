// SuperRemote: the pieces of the phone pages' look (docs/DESIGN.md §3.3), on top of
// common/sr_style.dart — the brand app bar, the bottom navigation, sections of cards with rows,
// the floating bars of a session.

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/sr_style.dart';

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
