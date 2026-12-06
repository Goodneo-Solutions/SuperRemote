import 'dart:convert';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/sr_style.dart';
import 'package:flutter_hbb/desktop/widgets/install_directory_confirmation.dart';
import 'package:flutter_hbb/desktop/widgets/tabbar_widget.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/models/state_model.dart';
import 'package:get/get.dart';
import 'package:path/path.dart';
import 'package:url_launcher/url_launcher_string.dart';
import 'package:window_manager/window_manager.dart';

class InstallPage extends StatefulWidget {
  const InstallPage({Key? key}) : super(key: key);

  @override
  State<InstallPage> createState() => _InstallPageState();
}

class _InstallPageState extends State<InstallPage> {
  final tabController = DesktopTabController(tabType: DesktopTabType.main);

  _InstallPageState() {
    Get.put<DesktopTabController>(tabController);
    const label = "install";
    tabController.add(TabInfo(
        key: label,
        label: label,
        closable: false,
        page: _InstallPageBody(
          key: const ValueKey(label),
        )));
  }

  @override
  void dispose() {
    super.dispose();
    Get.delete<DesktopTabController>();
  }

  @override
  Widget build(BuildContext context) {
    return DragToResizeArea(
      resizeEdgeSize: stateGlobal.resizeEdgeSize.value,
      enableResizeEdges: windowManagerEnableResizeEdges,
      child: Container(
        child: Scaffold(
            backgroundColor: srPageColor(context),
            body: DesktopTab(controller: tabController)),
      ),
    );
  }
}

class _InstallPageBody extends StatefulWidget {
  const _InstallPageBody({Key? key}) : super(key: key);

  @override
  State<_InstallPageBody> createState() => _InstallPageBodyState();
}

class _InstallPageBodyState extends State<_InstallPageBody>
    with WindowListener {
  static const _printerStatusTimeout = Duration(seconds: 5);

  late final TextEditingController controller;
  final RxBool startmenu = true.obs;
  final RxBool desktopicon = true.obs;
  final RxBool printer = false.obs;
  final RxBool showProgress = false.obs;
  final RxBool btnEnabled = true.obs;
  final RxBool cancelEnabled = true.obs;

  static const _buttonPadding =
      EdgeInsets.symmetric(vertical: 15, horizontal: 16);

  _InstallPageBodyState() {
    controller = TextEditingController(text: bind.installInstallPath());
    final installOptions = jsonDecode(bind.installInstallOptions());
    startmenu.value = installOptions['STARTMENUSHORTCUTS'] != '0';
    desktopicon.value = installOptions['DESKTOPSHORTCUTS'] != '0';
    printer.value = installOptions['PRINTER'] == '1';
  }

  Future<void> _loadPrinterStatus() async {
    btnEnabled.value = false;
    showProgress.value = true;
    try {
      final status = await bind
          .mainGetCommon(key: 'is-printer-installed')
          .timeout(_printerStatusTimeout);
      printer.value = status == 'true';
      if (status != 'true' && status != 'false') {
        debugPrint('Failed to check printer installation status: $status');
      }
    } catch (e) {
      printer.value = false;
      debugPrint('Failed to check printer installation status: $e');
    } finally {
      showProgress.value = false;
      btnEnabled.value = true;
    }
  }

  @override
  void initState() {
    windowManager.addListener(this);
    super.initState();
    if (printer.value) {
      _loadPrinterStatus();
    }
  }

  @override
  void dispose() {
    windowManager.removeListener(this);
    super.dispose();
  }

  @override
  void onWindowClose() {
    gFFI.close();
    super.onWindowClose();
    windowManager.setPreventClose(false);
    windowManager.close();
  }

  InkWell Option(RxBool option, {String label = ''}) {
    return InkWell(
      // todo mouseCursor: "SystemMouseCursors.forbidden" or no cursor on btnEnabled == false
      borderRadius: BorderRadius.circular(8),
      onTap: () => btnEnabled.value ? option.value = !option.value : null,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Row(
          children: [
            Obx(
              () => Checkbox(
                visualDensity: VisualDensity(horizontal: -4, vertical: -4),
                activeColor: SrColors.primary,
                value: option.value,
                onChanged: (v) =>
                    btnEnabled.value ? option.value = !option.value : null,
              ).marginOnly(right: 8),
            ),
            Expanded(
              child: Text(translate(label), style: TextStyle(fontSize: 13.5)),
            ),
          ],
        ),
      ),
    );
  }

  Widget _label(BuildContext context, String text) => Text(text,
      style: TextStyle(
          fontSize: 12.5,
          fontWeight: FontWeight.w600,
          color: srMuted(context)));

  // SuperRemote: the installer as one card in the middle of the window, in the home's look:
  // the app's icon and the title, the path, the choices, the agreement as a notice, the
  // buttons at the foot.
  @override
  Widget build(BuildContext context) {
    final double em = 13;
    return Scaffold(
        backgroundColor: srPageColor(context),
        body: Center(
          child: SingleChildScrollView(
            padding: EdgeInsets.all(2 * em),
            child: Container(
              constraints: const BoxConstraints(maxWidth: 640),
              padding: const EdgeInsets.fromLTRB(28, 24, 28, 24),
              decoration: srCardDecoration(context),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: [
                  Row(
                    children: [
                      ClipRRect(
                        borderRadius: BorderRadius.circular(12),
                        child: loadIcon(48),
                      ),
                      const SizedBox(width: 14),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(translate('Installation'),
                                style: srTitleStyle),
                            Text(appName,
                                style: TextStyle(
                                    fontSize: 13, color: srMuted(context))),
                          ],
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 22),
                  _label(context, translate('Installation Path')),
                  const SizedBox(height: 6),
                  Row(
                    children: [
                      Expanded(
                        child: TextField(
                          controller: controller,
                          readOnly: true,
                          decoration: InputDecoration(
                            prefixIcon: Icon(Icons.folder_rounded,
                                size: 18, color: srMuted(context)),
                            contentPadding: EdgeInsets.all(0.75 * em),
                          ),
                        ).workaroundFreezeLinuxMint(),
                      ),
                      const SizedBox(width: 10),
                      Obx(
                        () => OutlinedButton.icon(
                          icon: Icon(Icons.drive_folder_upload_rounded,
                              size: 16),
                          onPressed:
                              btnEnabled.value ? selectInstallPath : null,
                          style: srOutlineButtonStyle(context,
                              padding: _buttonPadding),
                          label: Text(translate('Change Path')),
                        ),
                      ),
                    ],
                  ),
                  ValueListenableBuilder<TextEditingValue>(
                    valueListenable: controller,
                    builder: (context, value, child) =>
                        InstallDirectoryWarning(directoryPath: value.text),
                  ).marginOnly(top: 6),
                  const SizedBox(height: 16),
                  Option(startmenu, label: 'Create start menu shortcuts'),
                  Option(desktopicon, label: 'Create desktop icon'),
                  Option(printer, label: 'Install {$appName} Printer'),
                  const SizedBox(height: 16),
                  Container(
                      padding: EdgeInsets.all(14),
                      decoration: BoxDecoration(
                        color: srTint(context),
                        borderRadius: BorderRadius.circular(12),
                      ),
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Icon(Icons.info_outline_rounded,
                                  size: 20, color: srAccent(context))
                              .marginOnly(right: 12),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(translate('agreement_tip'),
                                        style: TextStyle(
                                            fontSize: 13, height: 1.4))
                                    .marginOnly(bottom: 8),
                                InkWell(
                                  hoverColor: Colors.transparent,
                                  onTap: () => launchUrlString(
                                      'https://rustdesk.com/privacy.html'),
                                  child: Tooltip(
                                    message:
                                        'https://rustdesk.com/privacy.html',
                                    child: Row(children: [
                                      Icon(Icons.launch_rounded,
                                              size: 15,
                                              color: srAccent(context))
                                          .marginOnly(right: 5),
                                      Text(
                                        translate('End-user license agreement'),
                                        style: TextStyle(
                                            fontSize: 13,
                                            fontWeight: FontWeight.w600,
                                            color: srAccent(context)),
                                      )
                                    ]),
                                  ),
                                ),
                              ],
                            ),
                          )
                        ],
                      )),
                  const SizedBox(height: 22),
                  Row(
                    children: [
                      Expanded(
                        // NOT use Offstage to wrap LinearProgressIndicator
                        child: Obx(() => showProgress.value
                            ? LinearProgressIndicator(
                                    color: SrColors.light,
                                    borderRadius: BorderRadius.circular(2))
                                .marginOnly(right: 10)
                            : Offstage()),
                      ),
                      Obx(
                        () => OutlinedButton.icon(
                          icon: Icon(Icons.close_rounded, size: 16),
                          label: Text(translate('Cancel')),
                          onPressed: cancelEnabled.value
                              ? () => windowManager.close()
                              : null,
                          style: srOutlineButtonStyle(context,
                              padding: _buttonPadding),
                        ).marginOnly(right: 10),
                      ),
                      Obx(
                        () => FilledButton.icon(
                          icon: Icon(Icons.done_rounded, size: 16),
                          label: Text(translate('Accept and Install')),
                          onPressed: btnEnabled.value ? install : null,
                          style: srPrimaryButtonStyle(padding: _buttonPadding),
                        ),
                      ),
                      Offstage(
                        offstage: bind.installShowRunWithoutInstall(),
                        child: Obx(
                          () => OutlinedButton.icon(
                            icon: Icon(Icons.screen_share_outlined, size: 16),
                            label: Text(translate('Run without install')),
                            onPressed: btnEnabled.value
                                ? () => bind.installRunWithoutInstall()
                                : null,
                            style: srOutlineButtonStyle(context,
                                padding: _buttonPadding),
                          ).marginOnly(left: 10),
                        ),
                      ),
                    ],
                  )
                ],
              ),
            ),
          ),
        ));
  }

  Future<void> install() async {
    if (!btnEnabled.value) return;
    final installPath = controller.text;
    do_install() {
      btnEnabled.value = false;
      cancelEnabled.value = false;
      showProgress.value = true;
      String args = '';
      if (startmenu.value) args += ' startmenu';
      if (desktopicon.value) args += ' desktopicon';
      if (printer.value) args += ' printer';
      bind.installInstallMe(options: args, path: installPath);
    }

    btnEnabled.value = false;
    try {
      final confirmed =
          await confirmInstallDirectory(this.context, targetPath: installPath);
      if (!mounted || !confirmed) return;
      do_install();
    } finally {
      if (mounted && !showProgress.value) btnEnabled.value = true;
    }
  }

  void selectInstallPath() async {
    String? install_path = await FilePicker.platform
        .getDirectoryPath(initialDirectory: controller.text);
    if (install_path != null) {
      controller.text = join(install_path, await bind.mainGetAppName());
    }
  }
}
