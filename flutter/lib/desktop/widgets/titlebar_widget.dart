import 'package:flutter/material.dart';
import 'package:flutter_hbb/common/sr_style.dart';

// SuperRemote: the brand's blues (sr_style.dart) in place of RustDesk's.
const sidebarColor = SrColors.primary;
const backgroundStartColor = SrColors.light;
const backgroundEndColor = SrColors.primary;

class DesktopTitleBar extends StatelessWidget {
  final Widget? child;

  const DesktopTitleBar({Key? key, this.child}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    return Container(
      decoration: const BoxDecoration(
        gradient: LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            colors: [backgroundStartColor, backgroundEndColor],
            stops: [0.0, 1.0]),
      ),
      child: Row(
        children: [
          Expanded(
            child: child ?? Offstage(),
          )
        ],
      ),
    );
  }
}