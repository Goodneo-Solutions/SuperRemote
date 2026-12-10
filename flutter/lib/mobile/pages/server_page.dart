import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/desktop/pages/desktop_home_page.dart';
import 'package:flutter_hbb/mobile/widgets/dialog.dart';
import 'package:flutter_hbb/models/chat_model.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';

import '../../common.dart';
import '../../common/superroute.dart';
import '../../common/sr_style.dart';
import '../../common/widgets/dialog.dart';
import '../../consts.dart';
import '../../models/platform_model.dart';
import '../../models/server_model.dart';
import '../../utils/android_documents.dart';
import 'home_page.dart';

class ServerPage extends StatefulWidget implements PageShape {
  @override
  final title = translate("Share screen");

  @override
  final icon = const Icon(Icons.mobile_screen_share_rounded);

  @override
  final appBarActions = (!bind.isDisableSettings() &&
          bind.mainGetBuildinOption(key: kOptionHideSecuritySetting) != 'Y')
      ? [_DropDownAction()]
      : [];

  ServerPage({Key? key}) : super(key: key);

  @override
  State<StatefulWidget> createState() => _ServerPageState();
}

class _DropDownAction extends StatelessWidget {
  _DropDownAction();

  // should only have one action
  final actions = [
    PopupMenuButton<String>(
        tooltip: "",
        icon: const Icon(Icons.more_vert_rounded),
        itemBuilder: (context) {
          listTile(String text, bool checked) {
            return ListTile(
                title: Text(translate(text)),
                trailing: Icon(
                  Icons.check,
                  color: checked ? null : Colors.transparent,
                ));
          }

          final approveMode = gFFI.serverModel.approveMode;
          final verificationMethod = gFFI.serverModel.verificationMethod;
          final showPasswordOption = approveMode != 'click';
          final isApproveModeFixed = isOptionFixed(kOptionApproveMode);
          final isNumericOneTimePasswordFixed =
              isOptionFixed(kOptionAllowNumericOneTimePassword);
          final isAllowNumericOneTimePassword =
              gFFI.serverModel.allowNumericOneTimePassword;
          return [
            if (!isChangeIdDisabled())
              PopupMenuItem(
                enabled: gFFI.serverModel.connectStatus > 0,
                value: "changeID",
                child: Text(translate("Change ID")),
              ),
            if (!isChangeIdDisabled()) const PopupMenuDivider(),
            PopupMenuItem(
              value: 'AcceptSessionsViaPassword',
              child: listTile(
                  'Accept sessions via password', approveMode == 'password'),
              enabled: !isApproveModeFixed,
            ),
            PopupMenuItem(
              value: 'AcceptSessionsViaClick',
              child:
                  listTile('Accept sessions via click', approveMode == 'click'),
              enabled: !isApproveModeFixed,
            ),
            PopupMenuItem(
              value: "AcceptSessionsViaBoth",
              child: listTile("Accept sessions via both",
                  approveMode != 'password' && approveMode != 'click'),
              enabled: !isApproveModeFixed,
            ),
            if (showPasswordOption) const PopupMenuDivider(),
            if (showPasswordOption &&
                verificationMethod != kUseTemporaryPassword &&
                !isChangePermanentPasswordDisabled())
              PopupMenuItem(
                value: "setPermanentPassword",
                child: Text(translate("Set permanent password")),
              ),
            if (showPasswordOption &&
                verificationMethod != kUsePermanentPassword)
              PopupMenuItem(
                value: "setTemporaryPasswordLength",
                child: Text(translate("One-time password length")),
              ),
            if (showPasswordOption &&
                verificationMethod != kUsePermanentPassword)
              PopupMenuItem(
                value: "allowNumericOneTimePassword",
                child: listTile(translate("Numeric one-time password"),
                    isAllowNumericOneTimePassword),
                enabled: !isNumericOneTimePasswordFixed,
              ),
            if (showPasswordOption) const PopupMenuDivider(),
            if (showPasswordOption)
              PopupMenuItem(
                value: kUseTemporaryPassword,
                child: listTile('Use one-time password',
                    verificationMethod == kUseTemporaryPassword),
              ),
            if (showPasswordOption)
              PopupMenuItem(
                value: kUsePermanentPassword,
                child: listTile('Use permanent password',
                    verificationMethod == kUsePermanentPassword),
              ),
            if (showPasswordOption)
              PopupMenuItem(
                value: kUseBothPasswords,
                child: listTile(
                    'Use both passwords',
                    verificationMethod != kUseTemporaryPassword &&
                        verificationMethod != kUsePermanentPassword),
              ),
          ];
        },
        onSelected: (value) async {
          if (value == "changeID") {
            changeIdDialog();
          } else if (value == "setPermanentPassword") {
            setPasswordDialog();
          } else if (value == "setTemporaryPasswordLength") {
            setTemporaryPasswordLengthDialog(gFFI.dialogManager);
          } else if (value == "allowNumericOneTimePassword") {
            gFFI.serverModel.switchAllowNumericOneTimePassword();
            gFFI.serverModel.updatePasswordModel();
          } else if (value == kUsePermanentPassword ||
              value == kUseTemporaryPassword ||
              value == kUseBothPasswords) {
            callback() {
              bind.mainSetOption(key: kOptionVerificationMethod, value: value);
              gFFI.serverModel.updatePasswordModel();
            }

            if (value == kUsePermanentPassword &&
                (await bind.mainGetCommon(key: "permanent-password-set")) !=
                    "true") {
              if (isChangePermanentPasswordDisabled()) {
                callback();
                return;
              }
              setPasswordDialog(notEmptyCallback: callback);
            } else {
              callback();
            }
          } else if (value.startsWith("AcceptSessionsVia")) {
            value = value.substring("AcceptSessionsVia".length);
            if (value == "Password") {
              gFFI.serverModel.setApproveMode('password');
            } else if (value == "Click") {
              gFFI.serverModel.setApproveMode('click');
            } else {
              gFFI.serverModel.setApproveMode(defaultOptionApproveMode);
            }
          }
        })
  ];

  @override
  Widget build(BuildContext context) {
    return actions[0];
  }
}

class _ServerPageState extends State<ServerPage> {
  Timer? _updateTimer;

  @override
  void initState() {
    super.initState();
    _updateTimer = periodic_immediate(const Duration(seconds: 3), () async {
      await gFFI.serverModel.fetchID();
    });
    gFFI.serverModel.checkAndroidPermission();
  }

  @override
  void dispose() {
    _updateTimer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    checkService();
    return ChangeNotifierProvider.value(
        value: gFFI.serverModel,
        child: Consumer<ServerModel>(
            builder: (context, serverModel, child) => SingleChildScrollView(
                  controller: gFFI.serverModel.controller,
                  child: Center(
                    child: Column(
                      mainAxisAlignment: MainAxisAlignment.start,
                      children: [
                        buildPresetPasswordWarningMobile(),
                        gFFI.serverModel.isStart
                            ? ServerInfo()
                            : ServiceNotRunningNotification(),
                        const ConnectionManager(),
                        const PermissionChecker(),
                        SizedBox.fromSize(size: const Size(0, 15.0)),
                      ],
                    ),
                  ),
                )));
  }
}

void checkService() async {
  gFFI.invokeMethod("check_service");
}

class ServiceNotRunningNotification extends StatelessWidget {
  ServiceNotRunningNotification({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final serverModel = Provider.of<ServerModel>(context);

    return PaddingCard(
        title: translate("Service is not running"),
        titleIcon:
            const Icon(Icons.warning_amber_rounded, color: SrColors.orange),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(translate("android_start_service_tip"),
                    style: TextStyle(
                        fontSize: 13, height: 1.4, color: srMuted(context)))
                .marginOnly(bottom: 12),
            FilledButton.icon(
                style: srPrimaryButtonStyle(),
                icon: const Icon(Icons.play_arrow_rounded),
                onPressed: () {
                  if (gFFI.userModel.userName.value.isEmpty &&
                      bind.mainGetLocalOption(key: "show-scam-warning") !=
                          "N") {
                    showScamWarning(context, serverModel);
                  } else {
                    serverModel.toggleService();
                  }
                },
                label: Text(translate("Start service")))
          ],
        ));
  }
}

class ScamWarningDialog extends StatefulWidget {
  final ServerModel serverModel;

  ScamWarningDialog({required this.serverModel});

  @override
  ScamWarningDialogState createState() => ScamWarningDialogState();
}

class ScamWarningDialogState extends State<ScamWarningDialog> {
  int _countdown = bind.isCustomClient() ? 0 : 12;
  bool show_warning = false;
  late Timer _timer;
  late ServerModel _serverModel;

  @override
  void initState() {
    super.initState();
    _serverModel = widget.serverModel;
    startCountdown();
  }

  void startCountdown() {
    const oneSecond = Duration(seconds: 1);
    _timer = Timer.periodic(oneSecond, (timer) {
      setState(() {
        _countdown--;
        if (_countdown <= 0) {
          timer.cancel();
        }
      });
    });
  }

  @override
  void dispose() {
    _timer.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final isButtonLocked = _countdown > 0;

    return AlertDialog(
      content: ClipRRect(
        borderRadius: BorderRadius.circular(20.0),
        child: SingleChildScrollView(
          child: Container(
            // SuperRemote: the warning on the brand gradient, its sign in orange.
            decoration: const BoxDecoration(gradient: SrColors.brand),
            padding: EdgeInsets.all(25.0),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Icon(
                      Icons.warning_amber_rounded,
                      color: SrColors.orange,
                    ),
                    SizedBox(width: 10),
                    Text(
                      translate("Warning"),
                      style: TextStyle(
                        color: Colors.white,
                        fontWeight: FontWeight.bold,
                        fontSize: 20.0,
                      ),
                    ),
                  ],
                ),
                SizedBox(height: 20),
                Center(
                  child: Image.asset(
                    'assets/scam.png',
                    width: 180,
                  ),
                ),
                SizedBox(height: 18),
                Text(
                  translate("scam_title"),
                  textAlign: TextAlign.center,
                  style: TextStyle(
                    color: Colors.white,
                    fontWeight: FontWeight.bold,
                    fontSize: 22.0,
                  ),
                ),
                SizedBox(height: 18),
                Text(
                  "${translate("scam_text1")}\n\n${translate("scam_text2")}\n",
                  style: TextStyle(
                    color: Colors.white,
                    fontWeight: FontWeight.bold,
                    fontSize: 16.0,
                  ),
                ),
                Row(
                  children: <Widget>[
                    Checkbox(
                      activeColor: SrColors.orange,
                      side: const BorderSide(color: Colors.white, width: 1.5),
                      value: show_warning,
                      onChanged: (value) {
                        setState(() {
                          show_warning = value!;
                        });
                      },
                    ),
                    Text(
                      translate("Don't show again"),
                      style: TextStyle(
                        color: Colors.white,
                        fontWeight: FontWeight.bold,
                        fontSize: 15.0,
                      ),
                    ),
                  ],
                ),
                Row(
                  mainAxisAlignment: MainAxisAlignment.end,
                  children: [
                    Container(
                      constraints: BoxConstraints(maxWidth: 150),
                      child: ElevatedButton(
                        onPressed: isButtonLocked
                            ? null
                            : () {
                                Navigator.of(context).pop();
                                _serverModel.toggleService();
                                if (show_warning) {
                                  bind.mainSetLocalOption(
                                      key: "show-scam-warning", value: "N");
                                }
                              },
                        style: ElevatedButton.styleFrom(
                          backgroundColor: SrColors.orange,
                          foregroundColor: Colors.white,
                          disabledBackgroundColor: Colors.white24,
                          disabledForegroundColor: Colors.white70,
                        ),
                        child: Text(
                          isButtonLocked
                              ? "${translate("I Agree")} (${_countdown}s)"
                              : translate("I Agree"),
                          style: TextStyle(
                            fontWeight: FontWeight.bold,
                            fontSize: 13.0,
                          ),
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    ),
                    SizedBox(width: 15),
                    Container(
                      constraints: BoxConstraints(maxWidth: 150),
                      child: ElevatedButton(
                        onPressed: () {
                          Navigator.of(context).pop();
                        },
                        style: ElevatedButton.styleFrom(
                          backgroundColor: Colors.white,
                          foregroundColor: SrColors.primary,
                        ),
                        child: Text(
                          translate("Decline"),
                          style: TextStyle(
                            fontWeight: FontWeight.bold,
                            fontSize: 13.0,
                          ),
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
      contentPadding: EdgeInsets.all(0.0),
    );
  }
}

class ServerInfo extends StatelessWidget {
  final model = gFFI.serverModel;
  final emptyController = TextEditingController(text: "-");

  ServerInfo({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final serverModel = Provider.of<ServerModel>(context);

    void copyToClipboard(String value) {
      Clipboard.setData(ClipboardData(text: value));
      showToast(translate('Copied'));
    }

    // SuperRemote: as "This machine" on the desktop — the state on top, the ID in large
    // grouped figures, the one-time password under it.
    Widget ConnectionStateNotification() {
      final Color tone;
      final String text;
      if (serverModel.connectStatus == -1) {
        tone = SrColors.danger;
        text = translate('not_ready_status');
      } else if (serverModel.connectStatus == 0) {
        tone = SrColors.orange;
        text = translate('connecting_status');
      } else {
        tone = SrColors.online;
        text = translate('Ready');
      }
      return Row(children: [
        if (serverModel.connectStatus == 0)
          SizedBox(
              width: 12,
              height: 12,
              child: CircularProgressIndicator(strokeWidth: 2, color: tone))
        else
          SrStatusDot(tone, size: 9),
        const SizedBox(width: 8),
        Expanded(
            child: Text(text,
                style: TextStyle(fontSize: 13, color: srMuted(context))))
      ]);
    }

    Widget label(String text) => Text(text.toUpperCase(),
        style: TextStyle(
            fontSize: 11.5,
            letterSpacing: 1.5,
            fontWeight: FontWeight.w600,
            color: srMuted(context)));

    final showOneTime = serverModel.approveMode != 'click' &&
        serverModel.verificationMethod != kUsePermanentPassword;
    final id = model.serverId.value.text;
    return PaddingCard(
        title: translate('Your Device'),
        titleIcon: const Icon(Icons.smartphone_rounded),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            ConnectionStateNotification(),
            const SizedBox(height: 16),
            label(translate('ID')),
            Row(children: [
              Expanded(
                child: FittedBox(
                  fit: BoxFit.scaleDown,
                  alignment: Alignment.centerLeft,
                  child: SelectableText(
                    srGroupId(id.replaceAll(' ', '')),
                    maxLines: 1,
                    style: const TextStyle(
                        fontSize: 32,
                        fontWeight: FontWeight.w700,
                        letterSpacing: 1.2),
                  ),
                ),
              ),
              SrIconAction(Icons.copy_rounded,
                  tooltip: translate('Copy'),
                  size: 38,
                  onTap: () => copyToClipboard(id.trim())),
            ]),
            Divider(height: 24, color: srLineColor(context)),
            label(translate('One-time Password')),
            Row(children: [
              Expanded(
                child: SelectableText(
                  !showOneTime ? '-' : model.serverPasswd.value.text,
                  maxLines: 1,
                  style: const TextStyle(
                      fontSize: 22,
                      fontWeight: FontWeight.w600,
                      letterSpacing: 2.5),
                ),
              ),
              if (showOneTime) ...[
                SrIconAction(Icons.refresh_rounded,
                    tooltip: translate('Refresh Password'),
                    size: 38,
                    onTap: () => bind.mainUpdateTemporaryPassword()),
                SrIconAction(Icons.copy_rounded,
                    tooltip: translate('Copy'),
                    size: 38,
                    onTap: () =>
                        copyToClipboard(model.serverPasswd.value.text.trim())),
              ],
            ]),
            Divider(height: 24, color: srLineColor(context)),
            label('Superroute'),
            const _SuperrouteRegistration(),
          ],
        ));
  }
}

/// SuperRemote: this device's registration with Superroute, as on the desktop's home — the
/// pairing code an account enters to register it, or that it is registered. The registration is
/// the service's; it is read every few seconds, as the one-time password is.
class _SuperrouteRegistration extends StatefulWidget {
  const _SuperrouteRegistration();

  @override
  State<_SuperrouteRegistration> createState() =>
      _SuperrouteRegistrationState();
}

class _SuperrouteRegistrationState extends State<_SuperrouteRegistration> {
  Timer? _timer;
  String _code = '';
  bool _bound = false;

  @override
  void initState() {
    super.initState();
    _read();
    _timer = Timer.periodic(const Duration(seconds: 3), (_) => _read());
  }

  void _read() {
    final code = SuperrouteAccount.pairingCode;
    final bound = SuperrouteAccount.bound;
    if (code != _code || bound != _bound) {
      setState(() {
        _code = code;
        _bound = bound;
      });
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (_bound) {
      return Padding(
          padding: const EdgeInsets.only(top: 4),
          child: Text(translate('This device is registered'),
              style: const TextStyle(fontSize: 15)));
    }
    if (_code.isEmpty) {
      return Padding(
          padding: const EdgeInsets.only(top: 4),
          child: Text(translate('Not registered'),
              style: TextStyle(fontSize: 15, color: srMuted(context))));
    }
    final shown =
        '${_code.substring(0, _code.length ~/ 2)}-${_code.substring(_code.length ~/ 2)}';
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Row(children: [
        Expanded(
          child: SelectableText(shown,
              maxLines: 1,
              style: const TextStyle(
                  fontSize: 22,
                  fontWeight: FontWeight.w600,
                  letterSpacing: 2.5)),
        ),
        SrIconAction(Icons.copy_rounded, tooltip: translate('Copy'), size: 38,
            onTap: () {
          Clipboard.setData(ClipboardData(text: _code));
          showToast(translate('Copied'));
        }),
      ]),
      Text(translate('pairing_code_tip'),
          style: TextStyle(fontSize: 12.5, color: srMuted(context))),
    ]);
  }
}

class PermissionChecker extends StatefulWidget {
  const PermissionChecker({Key? key}) : super(key: key);

  @override
  State<PermissionChecker> createState() => _PermissionCheckerState();
}

class _PermissionCheckerState extends State<PermissionChecker> {
  static const _folderOptionIndent = 16.0;

  Future<void> _selectFolder() async {
    try {
      final workspace = await gFFI.dialogManager.show<bool>(
          (_, close, __) => CustomAlertDialog(
                title: Text(translate('Change Path')),
                content: Column(mainAxisSize: MainAxisSize.min, children: [
                  ListTile(
                    title: Text(translate('RustDesk storage')),
                    onTap: () => close(true),
                  ),
                  ListTile(
                    title: Text('${translate('Other folders')}…'),
                    onTap: () => close(false),
                  ),
                ]),
              ),
          backDismiss: true,
          clickMaskDismiss: true);
      if (workspace == null) return;
      if (workspace) {
        showToast(await AndroidDocuments.workspace(share: true));
        await bind.setLocalFlutterOption(
            k: 'android-file-transfer-folder-setup', v: 'Y');
        return;
      }
      final selected = await AndroidDocuments.selectFolder(share: true);
      if (selected != null) {
        await bind.setLocalFlutterOption(
            k: 'android-file-transfer-folder-setup', v: 'Y');
        showToast(AndroidDocuments.displayPath(selected['path'] as String));
      }
    } catch (error) {
      showToast(error.toString());
    }
  }

  @override
  Widget build(BuildContext context) {
    final serverModel = Provider.of<ServerModel>(context);
    final hasAudioPermission = androidVersion >= 30;
    final hideStopService = isAndroid &&
        bind.mainGetBuildinOption(key: kOptionHideStopService) == 'Y';
    final allowPermChangeInAcceptWindow = option2bool(
        kOptionEnablePermChangeInAcceptWindow,
        bind.mainGetBuildinOption(
          key: kOptionEnablePermChangeInAcceptWindow,
        ));
    final permissionChangeLocked = isAndroid &&
        serverModel.clients.any((c) => !c.disconnected) &&
        !allowPermChangeInAcceptWindow;
    return PaddingCard(
        title: translate("Permissions"),
        titleIcon: const Icon(Icons.verified_user_outlined),
        child:
            Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          serverModel.mediaOk && !hideStopService
              ? FilledButton.icon(
                      style: srPrimaryButtonStyle().copyWith(
                          backgroundColor:
                              const MaterialStatePropertyAll(SrColors.danger)),
                      icon: const Icon(Icons.stop_rounded),
                      onPressed: serverModel.toggleService,
                      label: Text(translate("Stop service")))
                  .marginOnly(bottom: 8)
              : SizedBox.shrink(),
          if (!hideStopService || !serverModel.mediaOk)
            PermissionRow(
                translate("Screen Capture"),
                serverModel.mediaOk,
                !serverModel.mediaOk &&
                        gFFI.userModel.userName.value.isEmpty &&
                        bind.mainGetLocalOption(key: "show-scam-warning") != "N"
                    ? () => showScamWarning(context, serverModel)
                    : serverModel.toggleService),
          PermissionRow(
            translate("Input Control"),
            serverModel.inputOk,
            serverModel.toggleInput,
          ),
          PermissionRow(
            translate("Transfer file"),
            serverModel.fileOk,
            serverModel.toggleFile,
            enabled: !permissionChangeLocked,
          ),
          if (isAndroid &&
              !bind.isDisableSettings() &&
              !bind.isOutgoingOnly() &&
              bind.mainGetBuildinOption(key: kOptionHideSecuritySetting) != 'Y')
            ListTile(
              dense: true,
              contentPadding:
                  const EdgeInsetsDirectional.only(start: _folderOptionIndent),
              title: Text(translate('Change Path')),
              trailing:
                  Icon(Icons.chevron_right_rounded, color: srMuted(context)),
              enabled: !permissionChangeLocked,
              onTap: _selectFolder,
            ),
          hasAudioPermission
              ? PermissionRow(translate("Audio Capture"), serverModel.audioOk,
                  serverModel.toggleAudio,
                  enabled: !permissionChangeLocked)
              : Row(children: [
                  Icon(Icons.info_outline_rounded,
                          size: 18, color: srMuted(context))
                      .marginOnly(right: 10),
                  Expanded(
                      child: Text(
                    translate("android_version_audio_tip"),
                    style: TextStyle(fontSize: 13, color: srMuted(context)),
                  ))
                ]).marginSymmetric(vertical: 8),
          PermissionRow(
            translate("Enable clipboard"),
            serverModel.clipboardOk,
            serverModel.toggleClipboard,
            enabled: !permissionChangeLocked,
          ),
        ]));
  }
}

class PermissionRow extends StatelessWidget {
  const PermissionRow(this.name, this.isOk, this.onPressed,
      {Key? key, this.enabled = true})
      : super(key: key);

  final String name;
  final bool isOk;
  final VoidCallback onPressed;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    return SwitchListTile(
        visualDensity: VisualDensity.compact,
        contentPadding: EdgeInsets.all(0),
        activeColor: Colors.white,
        activeTrackColor: SrColors.primary,
        title: Text(name, style: const TextStyle(fontSize: 15)),
        value: isOk,
        onChanged: enabled
            ? (bool value) {
                onPressed();
              }
            : null);
  }
}

class ConnectionManager extends StatelessWidget {
  const ConnectionManager({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final serverModel = Provider.of<ServerModel>(context);
    return Column(
        children: serverModel.clients
            .map((client) => PaddingCard(
                title: translate(
                    client.isFileTransfer ? "Transfer file" : "Share screen"),
                titleIcon: client.isFileTransfer
                    ? Icon(Icons.folder_outlined)
                    : Icon(Icons.mobile_screen_share_rounded),
                child: Column(children: [
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: [
                      Expanded(child: ClientInfo(client)),
                      Expanded(
                          flex: -1,
                          child: client.isFileTransfer || !client.authorized
                              ? const SizedBox.shrink()
                              : IconButton(
                                  onPressed: () {
                                    gFFI.chatModel.changeCurrentKey(
                                        MessageKey(client.peerId, client.id));
                                    final bar = navigationBarKey.currentWidget;
                                    if (bar != null) {
                                      bar as BottomNavigationBar;
                                      bar.onTap!(1);
                                    }
                                  },
                                  icon: unreadTopRightBuilder(
                                      client.unreadChatMessageCount)))
                    ],
                  ),
                  client.authorized
                      ? const SizedBox.shrink()
                      : Text(
                          translate("android_new_connection_tip"),
                          style: Theme.of(context).textTheme.bodyMedium,
                        ).marginOnly(bottom: 5),
                  client.authorized
                      ? _buildDisconnectButton(serverModel, client)
                      : _buildNewConnectionHint(serverModel, client),
                  if (client.incomingVoiceCall && !client.inVoiceCall)
                    ..._buildNewVoiceCallHint(context, serverModel, client),
                  // SuperRemote (SRM34): with the session's sound permission off, this device is
                  // not heard.
                  if (!client.audio &&
                      (client.inVoiceCall ||
                          client.incomingVoiceCall ||
                          client.outgoingVoiceCall))
                    Text(translate('voice-no-audio-tip'),
                            style: const TextStyle(
                                color: SrColors.orange, fontSize: 12))
                        .marginOnly(top: 5),
                ])))
            .toList());
  }

  Widget _buildDisconnectButton(ServerModel serverModel, Client client) {
    final disconnectButton = FilledButton.icon(
      style: srPrimaryButtonStyle().copyWith(
          backgroundColor: const MaterialStatePropertyAll(SrColors.danger)),
      icon: const Icon(Icons.close_rounded),
      onPressed: () {
        bind.cmCloseConnection(connId: client.id);
        gFFI.invokeMethod("cancel_notification", client.id);
      },
      // SuperRemote (SRM35): a help session ends here, and with it the help.
      label: Text(translate(client.help.isNotEmpty ? "End" : "Disconnect")),
    );
    final buttons = <Widget>[disconnectButton];
    if (client.inVoiceCall) {
      // SuperRemote (SRM34): Mute / End voice.
      buttons.insertAll(0, [
        IconButton(
          tooltip: translate(client.voiceMuted ? 'Unmute' : 'Mute'),
          icon: Icon(
              client.voiceMuted ? Icons.mic_off_rounded : Icons.mic_rounded),
          onPressed: () =>
              serverModel.muteVoiceCall(client, !client.voiceMuted),
        ),
        FilledButton.icon(
          style: srPrimaryButtonStyle().copyWith(
              backgroundColor: const MaterialStatePropertyAll(SrColors.danger)),
          icon: const Icon(Icons.phone_rounded),
          label: Text(translate("End voice")),
          onPressed: () {
            bind.cmCloseVoiceCall(id: client.id);
            gFFI.invokeMethod("cancel_notification", client.id);
          },
        ),
      ]);
    } else if (!client.incomingVoiceCall && !client.isFileTransfer) {
      // SuperRemote (SRM34): the person here may ask for voice; it starts only when the person
      // at the controller accepts.
      buttons.insert(
        0,
        client.outgoingVoiceCall
            ? TextButton.icon(
                icon: const Icon(Icons.phone_in_talk_rounded),
                label: Text(translate('voice-waiting-tip')),
                onPressed: () => bind.cmCloseVoiceCall(id: client.id),
              )
            : TextButton.icon(
                icon: const Icon(Icons.call_rounded),
                label: Text(translate('Ask for voice')),
                onPressed: () => serverModel.requestVoiceCall(client),
              ),
      );
    }

    if (buttons.length == 1) {
      return Container(
        alignment: Alignment.centerRight,
        child: disconnectButton,
      );
    } else {
      return Row(
        children: buttons,
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
      );
    }
  }

  Widget _buildNewConnectionHint(ServerModel serverModel, Client client) {
    return Row(mainAxisAlignment: MainAxisAlignment.end, children: [
      TextButton(
          child: Text(translate("Dismiss")),
          onPressed: () {
            serverModel.sendLoginResponse(client, false);
          }).marginOnly(right: 15),
      // SuperRemote (SRM35): a help connection is always accepted by hand here.
      if (serverModel.approveMode != 'password' || client.help.isNotEmpty)
        FilledButton.icon(
            style: srPrimaryButtonStyle(),
            icon: const Icon(Icons.check_rounded),
            label: Text(translate("Accept")),
            onPressed: () {
              serverModel.sendLoginResponse(client, true);
            }),
    ]);
  }

  List<Widget> _buildNewVoiceCallHint(
      BuildContext context, ServerModel serverModel, Client client) {
    return [
      Text(
        translate("android_new_voice_call_tip"),
        style: Theme.of(context).textTheme.bodyMedium,
      ).marginOnly(bottom: 5),
      Row(mainAxisAlignment: MainAxisAlignment.end, children: [
        TextButton(
            child: Text(translate("Decline")),
            onPressed: () {
              serverModel.handleVoiceCall(client, false);
            }).marginOnly(right: 15),
        // SuperRemote (SRM34): voice is answered by hand whatever the approve mode is.
        FilledButton.icon(
              style: srPrimaryButtonStyle(),
              icon: const Icon(Icons.check_rounded),
              label: Text(translate("Accept")),
              onPressed: () {
                serverModel.handleVoiceCall(client, true);
              }),
      ])
    ];
  }
}

class PaddingCard extends StatelessWidget {
  const PaddingCard({Key? key, required this.child, this.title, this.titleIcon})
      : super(key: key);

  final String? title;
  final Icon? titleIcon;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    // SuperRemote: an sr card — the icon on its tint, a bold title, the content under it.
    final children = [child];
    if (title != null) {
      children.insert(
          0,
          Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: Row(
                children: [
                  if (titleIcon != null) ...[
                    SrIconBadge(titleIcon!.icon ?? Icons.circle,
                        size: 32, color: titleIcon!.color),
                    const SizedBox(width: 10),
                  ],
                  Expanded(
                    child: Text(title!, style: srSectionStyle),
                  )
                ],
              )));
    }
    return Container(
      width: double.maxFinite,
      margin: const EdgeInsets.fromLTRB(14.0, 12.0, 14.0, 0),
      padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
      decoration: srCardDecoration(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: children,
      ),
    );
  }
}

class ClientInfo extends StatelessWidget {
  final Client client;
  ClientInfo(this.client);

  @override
  Widget build(BuildContext context) {
    return Padding(
        padding: const EdgeInsets.symmetric(vertical: 8),
        child: Column(children: [
          Row(
            children: [
              Expanded(
                  flex: -1,
                  child: Padding(
                      padding: const EdgeInsets.only(right: 12),
                      child: _buildAvatar(context))),
              Expanded(
                  child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                    Text(client.name,
                        style: const TextStyle(
                            fontSize: 16, fontWeight: FontWeight.w600)),
                    const SizedBox(height: 2),
                    Text(
                        client.help.isNotEmpty
                            ? '${translate('Help session')} · ${client.help}'
                            : srGroupId(client.peerId),
                        style:
                            TextStyle(fontSize: 12.5, color: srMuted(context)))
                  ]))
            ],
          ),
        ]));
  }

  Widget _buildAvatar(BuildContext context) {
    final fallback = CircleAvatar(
      backgroundColor: SrColors.primary,
      foregroundColor: Colors.white,
      child: Text(client.name.isNotEmpty ? client.name[0] : '?',
          style: const TextStyle(fontWeight: FontWeight.w700)),
    );
    return buildAvatarWidget(
          avatar: client.avatar,
          size: 40,
          fallback: fallback,
        ) ??
        fallback;
  }
}

void androidChannelInit() {
  gFFI.setMethodCallHandler((method, arguments) {
    debugPrint("flutter got android msg,$method,$arguments");
    try {
      switch (method) {
        case "start_capture":
          {
            gFFI.dialogManager.dismissAll();
            gFFI.serverModel.updateClientState();
            break;
          }
        case "on_state_changed":
          {
            var name = arguments["name"] as String;
            var value = arguments["value"] as String == "true";
            debugPrint("from jvm:on_state_changed,$name:$value");
            gFFI.serverModel.changeStatue(name, value);
            break;
          }
        case "on_android_permission_result":
          {
            var type = arguments["type"] as String;
            var result = arguments["result"] as bool;
            AndroidPermissionManager.complete(type, result);
            break;
          }
        case "on_media_projection_canceled":
          {
            gFFI.serverModel.stopService();
            break;
          }
        case "msgbox":
          {
            var type = arguments["type"] as String;
            var title = arguments["title"] as String;
            var text = arguments["text"] as String;
            var link = (arguments["link"] ?? '') as String;
            msgBox(gFFI.sessionId, type, title, text, link, gFFI.dialogManager);
            break;
          }
        case "stop_service":
          {
            print(
                "stop_service by kotlin, isStart:${gFFI.serverModel.isStart}");
            if (gFFI.serverModel.isStart) {
              gFFI.serverModel.stopService();
            }
            break;
          }
      }
    } catch (e) {
      debugPrintStack(label: "MethodCallHandler err:$e");
    }
    return "";
  });
}

void showScamWarning(BuildContext context, ServerModel serverModel) {
  showDialog(
    context: context,
    builder: (BuildContext context) {
      return ScamWarningDialog(serverModel: serverModel);
    },
  );
}
