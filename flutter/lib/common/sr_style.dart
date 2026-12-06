// SuperRemote: the one look of every screen (docs/DESIGN.md §3.3). The desktop home
// (desktop/pages/sr_shell.dart) set it: a rail in the Super apps' blue gradient, white / dark
// cards with a thin border and a soft shadow, bold page titles, muted secondary text, orange for
// what needs attention. Every other screen takes its colours, cards, titles and small widgets
// from here rather than styling itself.

import 'package:flutter/material.dart';

class SrColors {
  static const Color light = Color(0xFF3B8CFE);
  static const Color primary = Color(0xFF1A55C6);
  static const Color deep = Color(0xFF0A2F8A);
  static const Color orange = Color(0xFFFD7E14);
  static const Color online = Color(0xFF22B573);
  static const Color danger = Color(0xFFE5484D);

  static const LinearGradient brand = LinearGradient(
    begin: Alignment.topCenter,
    end: Alignment.bottomCenter,
    colors: [light, primary, deep],
  );

  /// The same gradient laid across, for bars (app bars, window headers).
  static const LinearGradient brandAcross = LinearGradient(
    begin: Alignment.centerLeft,
    end: Alignment.centerRight,
    colors: [light, primary, deep],
  );
}

bool srDark(BuildContext context) =>
    Theme.of(context).brightness == Brightness.dark;

/// A card's face.
Color srCardColor(BuildContext context) =>
    srDark(context) ? const Color(0xFF26282E) : Colors.white;

/// A card's border and the thin lines between parts of a page.
Color srLineColor(BuildContext context) =>
    srDark(context) ? const Color(0xFF34373F) : const Color(0xFFE4E8F0);

/// The page behind the cards.
Color srPageColor(BuildContext context) =>
    Theme.of(context).scaffoldBackgroundColor;

/// Secondary text: hints, captions, values beside a label.
Color srMuted(BuildContext context) =>
    (Theme.of(context).textTheme.bodyMedium?.color ?? Colors.black)
        .withOpacity(0.55);

/// The light blue tint behind an icon or a selected row.
Color srTint(BuildContext context) =>
    SrColors.light.withOpacity(srDark(context) ? 0.20 : 0.12);

/// The colour of something selected or active, readable on both themes.
Color srAccent(BuildContext context) =>
    srDark(context) ? SrColors.light : SrColors.primary;

BoxDecoration srCardDecoration(BuildContext context,
    {bool hover = false, double radius = 14}) {
  return BoxDecoration(
    color: srCardColor(context),
    borderRadius: BorderRadius.circular(radius),
    border: Border.all(color: hover ? SrColors.light : srLineColor(context)),
    boxShadow: [
      BoxShadow(
        color: Colors.black.withOpacity(hover ? 0.10 : 0.04),
        blurRadius: hover ? 14 : 6,
        offset: const Offset(0, 2),
      ),
    ],
  );
}

const TextStyle srTitleStyle =
    TextStyle(fontSize: 22, fontWeight: FontWeight.w700);
const TextStyle srSectionStyle =
    TextStyle(fontSize: 15, fontWeight: FontWeight.w700);

/// A page's title, with its actions on the right, as on the home's pages.
class SrPageTitle extends StatelessWidget {
  final String title;
  final String? subtitle;
  final List<Widget>? actions;
  final EdgeInsetsGeometry padding;

  const SrPageTitle(this.title,
      {Key? key,
      this.subtitle,
      this.actions,
      this.padding = const EdgeInsets.fromLTRB(28, 22, 24, 14)})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: padding,
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: srTitleStyle),
                if (subtitle != null && subtitle!.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(top: 3),
                    child: Text(subtitle!,
                        style:
                            TextStyle(fontSize: 13, color: srMuted(context))),
                  ),
              ],
            ),
          ),
          ...?actions,
        ],
      ),
    );
  }
}

/// A card with an optional header (icon + title + trailing), the content under it.
class SrCard extends StatelessWidget {
  final String? title;
  final IconData? icon;
  final Widget? trailing;
  final Widget child;
  final EdgeInsetsGeometry padding;
  final EdgeInsetsGeometry margin;
  final bool hover;

  const SrCard(
      {Key? key,
      this.title,
      this.icon,
      this.trailing,
      required this.child,
      this.padding = const EdgeInsets.fromLTRB(18, 16, 18, 16),
      this.margin = EdgeInsets.zero,
      this.hover = false})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: margin,
      padding: padding,
      decoration: srCardDecoration(context, hover: hover),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          if (title != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 10),
              child: Row(
                children: [
                  if (icon != null) ...[
                    SrIconBadge(icon!, size: 28),
                    const SizedBox(width: 10),
                  ],
                  Expanded(
                    child: Text(title!,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: srSectionStyle),
                  ),
                  if (trailing != null) trailing!,
                ],
              ),
            ),
          child,
        ],
      ),
    );
  }
}

/// An icon on the light blue tint, as on a machine's card.
class SrIconBadge extends StatelessWidget {
  final IconData icon;
  final double size;
  final Color? color;

  const SrIconBadge(this.icon, {Key? key, this.size = 34, this.color})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    final tone = color ?? srAccent(context);
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: color != null
            ? color!.withOpacity(srDark(context) ? 0.22 : 0.14)
            : srTint(context),
        borderRadius: BorderRadius.circular(size * 0.27),
      ),
      child: Icon(icon, size: size * 0.56, color: tone),
    );
  }
}

/// A small round dot for a state: online, ready, offline.
class SrStatusDot extends StatelessWidget {
  final Color color;
  final double size;
  const SrStatusDot(this.color, {Key? key, this.size = 8}) : super(key: key);

  @override
  Widget build(BuildContext context) => Container(
        width: size,
        height: size,
        decoration: BoxDecoration(color: color, shape: BoxShape.circle),
      );
}

/// A small square icon button without a frame, for actions beside a value.
class SrIconAction extends StatelessWidget {
  final IconData icon;
  final String tooltip;
  final VoidCallback? onTap;
  final double size;
  final Color? color;

  const SrIconAction(this.icon,
      {Key? key,
      required this.tooltip,
      required this.onTap,
      this.size = 30,
      this.color})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: tooltip,
      child: InkWell(
        borderRadius: BorderRadius.circular(8),
        onTap: onTap,
        child: SizedBox(
          width: size,
          height: size,
          child: Icon(icon,
              size: size * 0.55,
              color: onTap == null
                  ? Theme.of(context).disabledColor
                  : (color ?? srMuted(context))),
        ),
      ),
    );
  }
}

/// A choice among a few options, as one rounded bar; the chosen one in the brand blue.
class SrSegmented<T> extends StatelessWidget {
  final List<(T, String)> options;
  final T value;
  final ValueChanged<T> onChanged;
  final double fontSize;

  const SrSegmented(
      {Key? key,
      required this.options,
      required this.value,
      required this.onChanged,
      this.fontSize = 13})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(3),
      decoration: BoxDecoration(
        color:
            srDark(context) ? const Color(0xFF1C1E23) : const Color(0xFFEEF1F7),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (final o in options)
            InkWell(
              borderRadius: BorderRadius.circular(8),
              onTap: () => onChanged(o.$1),
              child: AnimatedContainer(
                duration: const Duration(milliseconds: 120),
                padding:
                    const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
                decoration: BoxDecoration(
                  color: o.$1 == value ? SrColors.primary : Colors.transparent,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Text(o.$2,
                    style: TextStyle(
                        fontSize: fontSize,
                        fontWeight:
                            o.$1 == value ? FontWeight.w600 : FontWeight.w500,
                        color: o.$1 == value ? Colors.white : null)),
              ),
            ),
        ],
      ),
    );
  }
}

/// Nothing to show: an icon and a line in the middle of the space.
class SrEmptyState extends StatelessWidget {
  final IconData icon;
  final String text;
  final Widget? action;

  const SrEmptyState(
      {Key? key, required this.icon, required this.text, this.action})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    // Scrolls rather than being cut off where the space is short.
    return Center(
      child: SingleChildScrollView(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(icon, size: 40, color: srMuted(context)),
              const SizedBox(height: 10),
              Text(text,
                  textAlign: TextAlign.center,
                  style: TextStyle(color: srMuted(context))),
              if (action != null) ...[
                const SizedBox(height: 14),
                action!,
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// A line of text that needs attention, in orange, with its icon.
class SrNotice extends StatelessWidget {
  final String text;
  final IconData icon;
  final Color color;
  final Widget? action;

  const SrNotice(this.text,
      {Key? key,
      this.icon = Icons.info_outline_rounded,
      this.color = SrColors.orange,
      this.action})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.fromLTRB(12, 10, 12, 10),
      decoration: BoxDecoration(
        color: color.withOpacity(srDark(context) ? 0.16 : 0.09),
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: color.withOpacity(0.35)),
      ),
      child: Row(
        children: [
          Icon(icon, size: 18, color: color),
          const SizedBox(width: 10),
          Expanded(
              child: Text(text,
                  style: const TextStyle(fontSize: 13, height: 1.35))),
          if (action != null) ...[const SizedBox(width: 8), action!],
        ],
      ),
    );
  }
}

/// The brand blue button of a page or a card.
ButtonStyle srPrimaryButtonStyle({EdgeInsetsGeometry? padding}) =>
    FilledButton.styleFrom(
      backgroundColor: SrColors.primary,
      foregroundColor: Colors.white,
      disabledBackgroundColor: SrColors.primary.withOpacity(0.35),
      disabledForegroundColor: Colors.white70,
      padding:
          padding ?? const EdgeInsets.symmetric(horizontal: 18, vertical: 12),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(9)),
    );

/// The framed second button beside a primary one.
ButtonStyle srOutlineButtonStyle(BuildContext context,
        {EdgeInsetsGeometry? padding}) =>
    OutlinedButton.styleFrom(
      foregroundColor: srAccent(context),
      backgroundColor: Colors.transparent,
      side: BorderSide(color: srLineColor(context)),
      padding:
          padding ?? const EdgeInsets.symmetric(horizontal: 18, vertical: 12),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(9)),
    );

/// The bar at the top of a window or a mobile page: the brand gradient, white text.
class SrBrandBar extends StatelessWidget {
  final Widget child;
  final double? height;
  final EdgeInsetsGeometry padding;

  const SrBrandBar(
      {Key? key,
      required this.child,
      this.height,
      this.padding = EdgeInsets.zero})
      : super(key: key);

  @override
  Widget build(BuildContext context) => Container(
        height: height,
        padding: padding,
        decoration: const BoxDecoration(gradient: SrColors.brandAcross),
        child: DefaultTextStyle.merge(
          style: const TextStyle(color: Colors.white),
          child: IconTheme.merge(
              data: const IconThemeData(color: Colors.white), child: child),
        ),
      );
}

/// 555000111 → 555 000 111, as IDs are read out.
String srGroupId(String id) {
  if (!RegExp(r'^\d+$').hasMatch(id)) return id;
  final out = StringBuffer();
  for (var i = 0; i < id.length; i++) {
    if (i > 0 && (id.length - i) % 3 == 0) out.write(' ');
    out.write(id[i]);
  }
  return out.toString();
}

/// A dialog's title with its icon on the tint, as every dialog with an icon shows it.
class SrDialogTitle extends StatelessWidget {
  final IconData icon;
  final String text;
  final Color? color;

  const SrDialogTitle(this.icon, this.text, {Key? key, this.color})
      : super(key: key);

  @override
  Widget build(BuildContext context) => Row(
        children: [
          SrIconBadge(icon, size: 36, color: color),
          const SizedBox(width: 12),
          Expanded(
            child: Text(text,
                style: const TextStyle(
                    fontSize: 18, fontWeight: FontWeight.w700, height: 1.3)),
          ),
        ],
      );
}
