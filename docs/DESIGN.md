# SuperRemote — design (draft)

Status: draft 2026-12-04. Decisions marked **settled** were taken by the product owner; the rest are proposals to be
settled before building. Numbering: SRM1…

SuperRemote is a remote-control tool for the machines and field devices that Superroute and its clients run: office
computers, smart lockers, kiosks, drop boxes, camera hosts, print nodes and driver tablets. It is a fork of RustDesk:
the remote-desktop core is RustDesk's, and SuperRemote adds what a fleet of business devices needs — accounts and
permissions from Superroute, audit, post-quantum security, device operations and camera monitoring.

## 1. Settled decisions (product owner, 2026-12-04)

- **SRM1 — Platforms.** Control from macOS, Windows, Linux, Android and iOS. Control macOS, Windows, Linux and
  Android. iOS is never a controlled device: iOS gives no app a way to inject input; at most it can share its screen
  for viewing (not in scope).
- **SRM2 — Rust, built on RustDesk, open source.** SuperRemote is a fork of RustDesk (Rust core, Flutter UI), released
  under AGPL-3.0 in a public repository of Goodneo-Solutions. RustDesk's copyright notices stay; SuperRemote uses its
  own name, icons and branding, never RustDesk's.
- **SRM3 — Not a copy.** SuperRemote differs from RustDesk where it matters for a device fleet (§3): it is part of
  Superroute's device operations, not a general remote-desktop tool.
- **SRM4 — Usable without signing in.** As RustDesk, a device can be reached by its ID and a password (a one-time
  code shown on the device, or a permanent password its owner sets), with no account anywhere (§4.1).
- **SRM4a — Several sign-in providers; Superroute is one of them.** Signing in is optional and adds what an account
  gives (a device list, permissions, audit, fleet and camera features). Superroute is one sign-in provider; others can
  be added (§4.2).
- **SRM5 — SuperCam monitoring.** SuperRemote shows SuperCam cameras and watches the computers SuperCam runs on (§6).
- **SRM16 — One way with RustDesk (settled 2026-12-04).** A SuperRemote controller can connect to a RustDesk device.
  A RustDesk controller can never connect to a SuperRemote device: RustDesk has no post-quantum key exchange, and a
  SuperRemote device accepts a session only after one (§5.1). This is not a setting.

- **SRM17 — A server joined to Superroute's clients (direction settled 2026-12-04; details in §7.1 are proposals).**
  SuperRemote's own rendezvous and relay server works closely with Superroute's client system: a device enrolled
  through Superroute belongs to a Superroute client, and the server lets a controller reach it only with that
  client's permission.

- **SRM18 — Ownership through SuperEdge (settled 2026-12-04).** Where SuperEdge runs on the same device, SuperRemote
  takes the device id from it, SuperEdge reports to Superroute whether SuperRemote is installed, and the SuperRemote
  device then belongs, without anyone signing in at it, to the client and the customer that own that device id
  (§7.2).

- **SRM19 — Signing in with a Superroute account, and whose machines a person reaches (settled 2026-12-04).**
  SuperRemote can be signed in to with a Superroute account. After signing in: a client and its employees reach the
  machines of their own client, and an employee can be given access machine by machine; a customer reaches the
  machines of that customer. Superroute decides and lists them; the app shows the list it is given (§4.2).

- **SRM20 — Using one app of a remote machine (settled 2026-12-04: both forms wanted).** Besides the whole
  desktop, a person can use a single app of a machine, Claude for example. Two forms (§3.1): a terminal session
  that starts a named command (Claude Code), and a single-app session that shows and controls one application's
  windows only (the Claude desktop app). **Amended 2026-12-06** (product owner: "算了也不做"): the single-app
  session is not built; only the terminal shortcut stays (§3.1).

- **SRM21 — A web client in Superroute (settled 2026-12-04).** Superroute's own pages offer a client in the
  browser: a signed-in person opens a machine from its page without installing anything (§3.2).
- **SRM22 — The iOS client on the App Store (settled 2026-12-04).** The iOS app (a controller only, SRM1) is
  published through Apple (§3.2).

- **SRM23 — sQRTC is the transport (settled 2026-12-04).** WebRTC and the post-quantum exchange are combined:
  WebRTC as it is, with SuperRemote's ML-KEM-768 exchange run over it and every message sealed with its keys
  inside DTLS. The combination is named sQRTC (first named SuperRTC; renamed by the product owner the same day)
  and is the transport of SuperRemote sessions (§5.2).
- **SRM24 — A device's files as a drive of the controller (product owner 2026-12-05: "先做远程磁盘映射到本地").**
  The app mounts a device's files on the controller as a disk of the system, with no driver installed (§3.4).
  Only this direction is built; the controller's disk shown on the device is a second step, and it shares a
  chosen folder, never a whole disk, with the controller's consent. A browser cannot mount a disk: the web
  client keeps to transferring files.
- **SRM25 — No software update check (product owner 2026-12-06: "去掉").** The app never asks anyone whether a
  newer version exists: RustDesk's check posted the OS, its version, the architecture and a machine fingerprint
  to api.rustdesk.com and pointed at RustDesk's own builds, and its Windows automatic update installed them. Both
  are gone and their two settings are not shown. New versions come from the stores and the Superroute download
  center. (Amended by SRM42, 2026-12-16: the download center's builds update themselves from it.)
- **SRM26 — STUN on SuperRemote's own host (product owner 2026-12-06: "STUN也换成我们自己的").** sQRTC learns a
  device's public address from `stun:remote.srsr.ca:3479` only (§5.2), so no third party learns which addresses
  run SuperRemote. STUN itself is not post-quantum and need not be: an answer carries nothing secret, and a forged
  one cannot impersonate a peer (§5.2). The host is reached over IPv4 and IPv6 (`remote.srsr.ca` A
  66.70.176.224, AAAA 2607:5300:203:19e0::1, added 2026-12-06).
- **SRM27 — One switch for sQRTC (product owner 2026-12-06: "同意").** The setting RustDesk calls "Enable WebRTC" is
  named "sQRTC peer-to-peer": in SuperRemote WebRTC is only ever sQRTC (never used with RustDesk devices, and
  controllers without the post-quantum layer are refused), so a second, plain WebRTC switch would do nothing. Under
  it, other STUN / TURN servers can be named (option `ice-servers`).
- **Not built (product owner 2026-12-06).** Operations run on many machines at once ("先不做这个功能") and the
  single-app session ("算了也不做").
- **SRM28 — Drives in every direction (product owner 2026-12-07: "两个方向都想要，pc和mac也要补被控端挂载控制端硬盘").**
  Three additions to SRM24, each a drive that lives as long as its session (§3.4a): a folder of the controller
  mounted on a macOS, Windows or Linux device (the folder is chosen by the person at the controller, never a
  whole disk without that choice — SRM24's rule); an Android device's shared folder mounted on a desktop
  controller; and a device's files reached from an Android controller in the system's Files app, since Android
  mounts no disk for an app.
- **SRM29 — Touch gestures on phones (product owner 2026-12-08: "手机控制端加单指惯性滚动、长按后拖拽、双指缩放后平移、三指呼出键盘等手势").**
  A phone or tablet that controls a computer gets a third touch choice, the scroll mode, beside RustDesk's mouse
  mode and touch mode, which stay as they are (§3.3a). The method follows OpenUU's mobile interaction (MIT);
  nothing of its code is used, its apps are native. Not taken: fitting the remote window to the phone's
  proportions, the app library, anything on the controlled side, any change of the protocol.
- **SRM30 — Pop-out window and picture-in-picture in the browser (product owner 2026-12-08: "网页端弹出窗口与
  画中画").** A desktop session of the browser's controller can leave the page for a browser window of its own, or
  for a window that stays on top of the others, and come back, without the session ending (§3.2d). The idea is
  after OpenUU's web client (MIT); the code is this repository's own. Installing as an app (PWA) is the
  embedding page's matter, not the library's.
- **SRM34 — Voice in a session (product owner 2026-12-09: "使用 SuperRemote 远程操作时，也可以支持语音对话（默认不打开，
  打开需要对方手工同意）").** Every session may have voice. It is off at the start. Either side may ask, and it
  starts only when the other person accepts by hand (§3.7).
- **SRM35 — Help sessions (product owner 2026-12-09).** A provider may open help sessions for visitors of its
  clients' websites. With no install, typing, voice and screen sharing from the browser: staff point and never
  operate. With full control, the regular SuperRemote app joins the same session ("访客直接下载 SuperRemote 如果选
  完全控制"), with no quick-support program. Everything goes over SuperRemote's post-quantum channel, never WebRTC
  media (§3.8).
- **SRM36 — A window dragged out of the desktop, and dropped back (product owner 2026-12-15: "如果拖住某个应用
  往桌面外面拖，能拖出来一个独立应用的远程窗口，如果拖进去，则窗口合并").** In a desktop session of the desktop app a window
  dragged past the edge of the picture opens as a window session of its own (§3.6) under the pointer, and a
  window session dropped on its device's desktop picture is closed, the remote window put where it was
  dropped. The device decides which window the pointer holds. macOS and Windows devices; see §3.6b.
- **SRM40 — A window session is part of the desktop session it came from (product owner 2026-12-15: "我认为是同一个
  线程开多窗口，不应该需要再次验证密码或授权").** A window session opened from a desktop session logs in with a ticket the
  device gave that session and asks for no password, acceptance or second factor while that session is in; see §3.6c.
- **SRM37 — Machines on the same network (product owner 2026-12-15: "同局域网发现功能，当然每台机器可以单独关闭这个功能",
  "按你的建议").** RustDesk's search of the local network is kept and made SuperRemote's own: a port of its own,
  the machines that answer shown on the machines page and searched for by themselves, and each machine's
  switch said the positive way and also on "This machine" (§3.9).
- **SRM38 — Remote debugging over the tunnel (product owner 2026-12-15: "远控机和被控机互相ssh访问或者组成局域网，
  这样可以远程调试", "1和2肯定做，3的话只做MAC,LINUX和windows，不做手机端", "双向ssh可以单独使用，不需要打开远程桌面").**
  The tunnel window, which needs no desktop session, gets SSH into the device in one step and the ports
  debuggers use (§3.10), and mappings that run the other way - a port of the device reaching a service of
  the controlling machine, which only the controller's own person can set. A private network between the
  two machines is SRM39, on macOS, Linux and Windows only.
- **SRM39 — A private network between the two machines (product owner 2026-12-15: "3的话只做MAC,LINUX和windows，
  不做手机端").** A tunnel window can give the two machines one IPv4 address each on a private point-to-point
  link; programs of either machine reach the other at its address, on any port and in either direction, while
  the window stays open. Computers only (macOS, Linux, Windows) — a phone neither offers nor asks for it. Each
  machine's interface is owned by a privileged helper of the same program; the controller's administrator is
  asked each time, the device must be installed. Design and build: 3.11.
- **SRM41 — Shared folders read through a sign-in provider (product owner 2026-12-16: "客户可以登录或者绑定后，可以
  把自己的一个目录共享，同一个client有权限的客户可以通过api获得这个目录的数据"; Superroute SRP30–SRP39).** On a device
  bound to a provider, its owner shares folders chosen on the device; the provider decides who reads them and how
  (live from the device, or a copy the device keeps on the provider), and the owner sees neither. Computers only
  (macOS, Windows, Linux) in the first version. Read only; hidden and system files never shared. Design: §3.12.

- **SRM42 — Automatic update from the Superroute download center (product owner 2026-12-16: "要增加自动升级功能";
  computers and the download center's Android APK, "电脑 + Android APK"; installed when the machine is idle,
  "空闲时自动安装"; a signed list and a checked package, "清单签名 + 安装包校验"; on by default, turned off on the
  machine, "默认开，机器上可关").** Amends SRM25: the app asks again whether a newer version exists, but only the
  Superroute download center, by a plain request of one fixed file that says nothing about the machine, and it
  installs only a build the list names and two signatures made on the release Mac vouch for. RustDesk's check,
  its key and its builds stay gone. Store builds (App Store, Google Play) never check: the stores update them.
  Design: 3.13.

## 2. What RustDesk gives us (the base)

- Rendezvous (device ID, NAT traversal) and relay servers, self-hostable.
- Screen capture and input injection on Windows, macOS, Linux (X11; Wayland through the desktop portal) and Android
  (MediaProjection + an accessibility service for input).
- Video codecs (VP8 / VP9 / AV1 software, H.264 / H.265 hardware where available), clipboard, file transfer, audio,
  multi-monitor, a Flutter UI on every platform with the Rust core through bindings.
- An unattended service mode on Windows and macOS (service + per-session helper), and attended sessions with consent.

We keep this core and change the parts listed below. The fork follows upstream fixes where they do not conflict with
our changes (a monthly merge of upstream releases, reviewed).

## 3. What SuperRemote adds (proposals)

| # | Change | Why |
|---|---|---|
| SRM6 | Sign-in providers beside RustDesk's ID + password access: a provider (Superroute first) lists devices, decides who may control which device and keeps the audit (§4) | For a business fleet, access is a business rule decided and recorded by the business system |
| SRM7 | Post-quantum security (§5) | Hybrid ML-KEM key exchange and ML-DSA-65 identities, in line with Superroute's post-quantum move |
| SRM8 | Device fleet view: devices listed by client, site and kind, with status (online, health, open issues) beside the remote view, and device actions (open a door, restart a lock board, push settings) through Superroute | A field device is more than its screen |
| SRM9 | SuperCam monitoring (§6) | Screens, cameras and camera hosts in one place |
| SRM10 | Field-device modes: Android device-owner enrolment (unattended, no consent dialog, starts at boot), portrait 1080×1920 kiosk screens, a "maintenance" overlay shown on a customer-facing screen while staff control it, view-only sessions | Lockers and kiosks stand in public places |
| SRM11 | Batch operations: run a diagnostic, push a file, update an app, take a screenshot on many devices at once | Hundreds of devices are not handled one by one |
| SRM12 | Session audit and optional recording, kept by Superroute; recordings of customer-facing screens can blur faces and screens | Compliance and support evidence |
| SRM13 | Shared sessions: one operator, others watching (a supervisor, the device maker) | Support escalations |
| SRM14 | Assisted support (later): an assistant reads the screen and the device logs and proposes steps; any action it takes is confirmed by the person first | Faster first-line support |
| SRM15 | White label: a client may offer SuperRemote under its own brand for its own devices and customers | As Superroute's other white-label apps |

### 3.1 One app of a remote machine (SRM20; the single-app session withdrawn 2026-12-06, not built)

- **Terminal shortcut.** RustDesk already has terminal sessions. A machine's entry in the device list gets shortcuts,
  each a name and a command (for example "Claude Code" → `claude`): opening one starts a terminal session and runs
  the command. No screen is sent. Built with the sign-in and session grants.
- **Single-app session.** New: only the chosen application's windows are captured (per window or per application:
  Windows and macOS first, then Linux X11; on Wayland the person at the machine picks the window; not on Android
  unattended), input is injected only while one of its windows has the focus and the pointer stays inside them, and
  the device lists the apps it offers and starts the chosen one if it is not running. Built after session grants.
- **Rights.** A session grant names what it is for: the desktop, a terminal shortcut, or one app. An employee can
  then be given one app of a machine and nothing else of it. The device enforces it: a grant for an app opens no
  desktop session.

### 3.3 The interface (settled 2026-12-04: not RustDesk's, redesigned; machines first with a rail)

- **Desktop home.** A rail on the left in the Super apps' blue gradient (machines, connecting by ID, this
  machine, settings at the bottom); the window opens on "My machines": the account's machines as cards with their
  state, a Desktop button and a terminal menu (the terminal and its shortcuts), a search, and registering a
  machine by its pairing code; signed out, the page is the sign-in. "This machine" holds the ID, the one-time
  password, the registration with the provider (the pairing code or that it is registered) and what the machine
  still needs (permissions). Connecting by ID is a page of its own, for machines without an account and RustDesk
  devices. An install that only receives sessions keeps the one-pane window.
- **Colours.** #3B8CFE → #1A55C6 → #0A2F8A, orange #FD7E14 for what needs attention, light and dark.
- **One look, in one place** (redesigned 2026-12-06, branch `ui-redesign`). Every screen takes its colours, cards,
  titles and small widgets from `flutter/lib/common/sr_style.dart` (the home's look; the mobile pieces built on it in
  `flutter/lib/mobile/widgets/sr_mobile.dart`):
  - connecting by ID: a titled page, one card with the network (SuperRemote | RustDesk as a segmented choice, the
    RustDesk notice in orange), the ID and Connect; the peer lists as a segmented bar with machine-style cards;
  - the settings: the sections in a brand-gradient column, each page titled, cards with switches on the right; About
    with the app's icon and version and RustDesk's notice and licence kept; the WebRTC switch is named sQRTC
    peer-to-peer, with the ICE servers (`ice-servers`) under it while it is on;
  - the session windows: tabs as rounded pills, the session menu as a rail in the home's gradient, menus as
    rounded rows; file transfer as two card panes and a transfer list; the terminal in a dark panel; port
    forwarding as a titled page with the rules on a card; the connection manager on the controlled side as cards
    with permission chips;
  - the dialogs: one style — a bold title (with its icon on the tint where it has one), filled and framed buttons
    on the desktop and on phones, the brand colours for information, warning, error and success;
  - the mobile interface: a brand app bar and bottom bar, machines and connecting by ID as on the desktop, the
    settings as cards, the share-screen page as the desktop's This machine, the session bars floating and dark;
  - the installer as a card with the app's icon. No RustDesk logo is drawn anywhere.
  Not seen on a screen yet: the session rail and its menus (they need a connected session), every mobile page
  except the home (mobile was only run as the macOS build in a narrow window).

### 3.3a Touch gestures on phones (SRM29, built 2026-12-08 on branch `mobile-touch`)

- **The choice.** The session bar's gesture panel on Android and iOS offers three modes: Mouse mode, Touch mode
  (both RustDesk's, unchanged) and Scroll mode. The scroll mode is the touch mode with other gestures: the local
  option `touch-mode` stays `Y` and `touch-scroll-mode` is `Y` beside it, so the choice is kept for every
  session as the touch mode's is. Not offered when the device is an Android device, where RustDesk fixes the
  touch mode. The panel lists the mode's gestures.
- **The gestures.**

  | Gesture | What it does |
  |---|---|
  | Tap, double tap | Left click, double click (the second tap clicks the spot of the first) |
  | One finger moving | Scrolls the remote content under the finger, 1:1, and glides on after the finger lifts; a touch during the glide stops it and is not a click |
  | Long press (0.3 s, the phone vibrates), then move | Left button held and dragged |
  | Long press and release, two-finger tap | Right click |
  | Two fingers, pinch and move | The local view zoomed between 1.0× (the picture fitted to the screen) and 5.0×, and panned; one finger still scrolls |
  | Three-finger tap | Shows or hides the soft keyboard |
  | Three-finger swipe up / down | Shows / hides the session's bar |

- **How.** `flutter/lib/common/widgets/scroll_touch.dart` holds the logic without the session: the gestures from
  raw pointer events (`ScrollTouchMachine`), the glide (`ScrollInertia`: the speed of the last 105 ms, one axis
  when the swipe is 2.6 times stronger on it, started from 175 px/s, capped at 4200 px/s, 5 % lost each 1/60 s,
  ended below 26 px/s) and the zoom limits (`zoomPanWithin`). `ScrollTouchRegion` in `remote_input.dart` carries
  them out: `RawTouchGestureDetectorRegion` builds it in place of its gesture recognisers while the mode is on, so
  the two other modes run the code they ran before. The virtual mouse is not drawn in the scroll mode.
- **No protocol change.** A scroll is sent as the trackpad scrolling a desktop controller already sends
  (`InputModel.scrollByPixels`, mouse type `trackpad`), the remote pointer first moved to where the finger went
  down: pixels on macOS, wheel units on Windows (120 a notch, about a pixel each), wheel steps on Linux (0.06 a
  pixel, as RustDesk's trackpad). Clicks and drags are the touch mode's mouse events. The zoom is the
  controller's own drawing (`CanvasModel.zoomPanFitted`).
- **Checked:** `flutter/test/scroll_touch_test.dart` (the glide, the zoom limits, every gesture of the table).
  **Not run:** on a phone or tablet, against any device — the feel of the scroll on Windows and Linux
  applications, the vibration, three fingers beside the system's own three-finger gestures (screenshot gestures
  of some Android makers, iOS's editing gestures).

### 3.4 A mapped drive (SRM24, built 2026-12-05)

- **A session without a window.** A drive is a file transfer session: whoever may not transfer files may not
  map a drive, a grant for the desktop covers it as it covers files, and a device that only sends files
  (`one-way-file-transfer`) gives a drive that is only read.
- **The messages.** `DriveRequest` / `DriveResponse` inside the file messages: stat, list, read and write at an
  offset, create, make and remove a folder, remove, rename, copy, set the length, free space. Each names its
  file by path and stands alone — nothing stays open on the device between two requests. A path is absolute
  with `/` between names; on Windows `/` lists the drives. A path with `..` is refused. A read answers at most
  256 KiB. A device says it can in `platform_additions.drive`; one that does not is refused with a notice.
- **On the controller** (`src/drive.rs`). The files are served to the system's own WebDAV client from
  `127.0.0.1` on a port of its own, under a path with 128 random bits that only the mount is told; a request
  for another path or by another host name is answered 404. The system mounts it: `mount_webdav` on macOS
  (under `~/SuperRemote/<device>`), `net use` to a free letter on Windows, `gio mount` on Linux. Answers about
  files are kept for two seconds, and dropped by any change made through the drive.
- **Its life.** The drive ends when its session ends, when it is disconnected on the machine's card, and when
  the app's process ends: a mounted drive whose server is gone hangs whoever looks at it.
- **Not yet:** a device reached by password rather than a grant; a part of the device instead of all of it;
  Windows and Linux were not run (macOS was, both ends); on a Windows device the files are those the service's
  account sees.

### 3.4a Drives in every direction (SRM28)

**A folder of the controller, mounted on the device (built 2026-12-07 on branch `drive-both-ways`).**

- **The offer.** On a file transfer session without a window, as a mapped drive's, the controller sends
  `DriveOffer` (a name, read only or not). The device mounts it as SRM24's controller does — its own loopback
  WebDAV server under a secret path, mounted by the system — and answers `DriveOffered` with the place or the
  reason there is none. A device says it can in `platform_additions.drive_offer`.
- **The files.** The device asks with `FileResponse.drive_ask` (a `DriveRequest`) and the controller answers
  with `FileAction.drive_told`, from the same code a device answers a mapped drive with (`server/drive.rs`),
  with the offered folder as the root: `/` is the folder, a name that is `.` or `..` is refused, and so is a
  place that a link leads out of the folder. Offered read only, every change is refused by the controller.
- **Who may.** Whoever may transfer files to the device. A device that only sends files
  (`one-way-file-transfer`) mounts none: a mounted folder would be read there.
- **Its life.** One folder a session. The drive ends when the folder is taken back on the machine's card, when
  the session ends, and when either app ends.
- **Windows.** The service is another account than the person at the machine, whose drive letters that person
  does not see. There the service starts the app as that person (`--drive-mount`), which mounts and tells the
  service where through the loopback server; `--drive-unmount` takes it away.
- **A device reached by its password.** A drive's session (either direction) logs in with the password the
  controller remembers for the device, where no grant waits; with neither, it waits for the person at the
  device. The peer cards of "connect by ID" have the two actions too (Map drive, Share a folder), so a drive
  needs no account.
- **Kept alive.** The device measures the delay from the first moment of a session and asks again only once
  it was answered. A drive's session now answers during its login too: before, an idle drive ended after half
  a minute (SRM24's drives as well, where the system's own polling of a mounted disk hid it).

**Android (built 2026-12-07 on branch `drive-both-ways`).** Android gives an app no disk to mount and no
path into the device's files, so both ends differ from a computer's:

- **An Android device's drive is its shared folder** — the one of "Transfer file" in its permissions: the
  app's own storage, read and written by path, or a folder the person chose in the system's file picker,
  reached as documents (`server/drive/documents.rs`; the document side gained opening a file to write in
  place, making a file, and moving one between folders). A file being read or written stays open between two
  requests for the same file. A document folder does not say how much room it has.
- **On an Android controller a device is a place in the system's Files app**
  (`RemoteDocumentsProvider`, authority `<application id>.remote.documents`). Nothing is copied to the phone:
  a file is opened through the system's proxy file descriptor and read and written on the device part by
  part (Android 8 or newer). The session and the files are the mapped drive's own (`drive::files_app`); the
  provider asks the core through three native entry points. A place is gone when its session ends.
- **A folder offered to an Android device** is such a place too, for as long as the session.
- **An Android controller offers** the folder it shares for file transfer.
- **Not built:** iOS (a controller only: a device in its Files app needs a File Provider extension).

**Run (2026-12-07, this Mac, a second SuperRemote under a name of its own, an Android 16 emulator, a local
server; the phone's sessions through the relay):**

- macOS ↔ macOS, both directions: read, a 700 000 byte file written and compared, move, remove; offered read
  only, a write refused; the drive gone when the folder is taken back.
- The emulator as the device, mounted on the Mac: its shared folder as the app's own storage, and as a
  document folder (Documents) — written, read back and compared, renamed, moved between folders, copied,
  removed.
- A folder of the Mac offered to the emulator: a place in its Files app, listed, a file opened and read, a
  folder made from the phone, idle for a minute.
- The emulator as the controller: the Mac's files as a place in its Files app, from the peer card of a device
  reached by ID with its remembered password; its shared folder offered to the Mac, mounted there, written and
  read back.

**Not run:** Windows and Linux, either end; a real phone; the two buttons on a machine's card with an account
(the sessions behind them are the ones run above). **Known:** a controller that is killed leaves its mount
behind (it is taken away only when the app ends in order); on a Mac, the system writes its `._` companion
files into a drive.

### 3.2 The web client and the iOS client (SRM21, SRM22; proposals for the build)

- **Web client.** A browser speaks only WebSocket and WebRTC. With sQRTC (§5.2) a browser reaches a device
  directly over WebRTC, the post-quantum layer included; the SuperRemote server (§7.1) is still needed, with
  WebSocket endpoints, for finding the device and as the relay when no direct path forms. The exchange, the layer
  and the grant check are this repository's Rust (`pq_kx`, `grant`) built for WebAssembly, under RustDesk's Flutter
  web interface.
  The page is Superroute's: the person is already signed in there, the page asks for the grant and starts the
  session. Built after the server. Not for RustDesk devices at first: reaching those needs a RustDesk server with
  WebSocket.
- **iOS.** A controller: the same Flutter app, identifier `ca.superroute.superremote`, with signing in, the device
  list and sessions by grant. To settle before submitting: this code is AGPL-3.0 and its copyright is RustDesk's
  authors', not ours; the App Store's terms and (A)GPL software by other authors are a known friction (the
  licence forbids added restrictions, the store adds some). RustDesk publishes its own app there as the copyright
  holder, which we are not. Options: ask RustDesk's authors for an exception or a licence for the iOS build, or
  accept the risk as other forks do. Not legal advice; it needs a decision.

### 3.2a RustDesk's network from the browser (built 2026-12-05 on branch `ml-dsa-identity`)

Product owner, 2026-12-05: RustDesk's public server takes a controller only with a signed-in RustDesk account,
and the browser's controller is to reach RustDesk devices too, with that sign-in made in the page.

- **The sign-in.** RustDesk's account service answers pages of any origin. `rustdeskSignIn` in
  `web/superremote.js` asks it for a sign-in address (Google, GitHub or Microsoft, as the service lists them),
  the page opens it, and the function waits for the account's token. Nothing of it passes through SuperRemote's
  server or the provider: the page keeps the token and a session hands it to RustDesk's servers.
- **The session.** `{ network: 'rustdesk' }` on a terminal or desktop session. RustDesk's rendezvous server and
  relays take a browser's WebSocket under TLS and make no key exchange on it, so the controller speaks first
  (`rendezvous_open`, `relay_open` in `web/core`); the request for the device carries the account's token and no
  grant; the relay is the one the server names (`wss://<host>/ws/relay`). The device has RustDesk's exchange
  only, so the session is **not post-quantum** — `connected` says so and the page must show it — and it admits by
  its password, hashed with its challenge, or by the person at it; a wrong or missing password is asked for
  again on the same connection (`onPassword`, `session.password`).
- **What stays as it was.** On SuperRemote's network the browser still controls only devices with the
  post-quantum exchange, by grant.

Run against RustDesk's public servers from the page's own script: the service's sign-in ways listed, a sign-in
started up to the address to open, and an ID that does not exist answered in the server's words. Not run: a
sign-in finished by a person, a session with a real RustDesk device (the token accepted, the relay reached, the
password taken), two-factor codes on the device (the session ends with the device's words), and no page of
Superroute's offers any of it yet.

### 3.2b A device opened with its ID and password from the browser (built 2026-12-05 on branch `ml-dsa-identity`)

Product owner, 2026-12-05: the browser opens devices with ID and password on both networks ("我希望浏览器也可以用
id和密码连接superremote和rustdesk"), and took the two changes of the server's rules proposed for it. A browser
reaches a device through the relay only, and until now the hosted server relayed only with a grant.

- **A device whose owner lets the password in.** The provider's binding may say so (`pw: true`). For such a
  device the server finds and relays as a server without a provider does: no grant is asked for. The owner's
  switch is the provider's (off until the owner turns it on); a binding that says nothing keeps the grant rule.
- **A device that belongs to nobody.** It is still found by anyone and connects directly. The relay carries a
  session to it for a controller that shows the provider's **relay ticket** for that ID (`srt1.…`, signed as a
  grant is under the line "superremote-relay-ticket-v1", valid a few minutes): the provider gives one to
  someone signed in with it. The ticket opens nothing on the device, which admits by its password or the person
  at it; it keeps the relay from carrying the sessions of people nobody knows. The device's relay answer is
  passed on for 30 seconds after a ticket was shown.
- **The browser.** `{ byPassword: true, ticket, password }` on a session (`WebController.byPassword`): the
  exchanges with the servers and the device are the post-quantum ones, as with a grant; the password is sent
  hashed with the device's challenge and asked for again when wrong; with none, the person at the device is
  asked. A session that holds a grant never turns to a password.

Tested in the server's and the browser core's own tests. Not run: a server deployed with these rules, and a
session with a real device.

### 3.2b-1 What a run on one machine showed (2026-12-05)

A server and relay of this branch, a device of this branch (`--server`, its own home folder) and the browser's
build in Chrome, all on one Mac, with a provider key made by Superroute's own signer:

- Ran: a terminal and a desktop by the device's password with a relay ticket; a wrong password asked for again
  on the same connection; the pinned server and the device both proved with ML-DSA-65 (`pq_authenticated`), a
  wrong pin refused; a bound device with the owner's password switch on opened without a ticket, and with the
  switch off answered as an ID that does not exist.
- Changed because of it:
  - **A ticket's window is the controller's.** The 30 seconds in which the device's relay answer is passed on
    were the device's: any controller got through in them without a ticket. They are now kept for the address
    the ticket was shown from (`Peer::ticket_shown`, `Peer::ticketed_until`).
  - **A browser without a ticket is told.** It waited for a relay that was never named; the server now answers
    it at once that the device is not relayed without a ticket.
  - **The password switch reaches the server at the next poll.** A device registered again only when it became
    bound or stopped being; with the switch turned off the server went on relaying on the old binding until
    the next registration (the device itself refused, as it always does). It now registers again when the
    switch changes.
- A relay and the NAT test port treat a connection from the loopback address as their console: a device on the
  server's own machine must name the server by another address.
- Not run: RustDesk's network with a signed-in account, another machine or network between the ends, the
  Superroute pages themselves (they need the saved-devices tables and a TLS front).

### 3.2c The browser checks the ML-DSA-65 identities (SRM7; built 2026-12-05 on branch `ml-dsa-identity`)

The browser's controller made the post-quantum exchanges and knew both ends by their Ed25519 signatures
alone. It now checks what the application checks (§5.4):

- **The server.** A page that holds the pin of the server's ML-DSA-65 key (`serverPqPin` on a session,
  `WebController.pinServer`; the pin is what the server writes to `id_mldsa65.pin`) takes an offer of the
  rendezvous server or the relay only with that key and its signature of the signed parameters. Without a pin
  the server is known by its Ed25519 key, as before.
- **The device.** When the server's word for the device carries an ML-DSA-65 key, the device's identity message
  must carry that key's signature, pin or no pin: a device with a registered key always signs.
- **What the page is told.** `connected` says `pq_authenticated: true` when the pinned server signed and the
  device proved its key — the chain pin → server → device's key → device's signature. In every other case it is
  false and the session is what it was.
- RustDesk's network has no such keys: a pin is refused there and nothing is checked.

Tested against the application's own signer and pin (`web/core/tests/interop.rs`). Not run: against a deployed
server, whose pin a page must be given first.

### 3.5 The link check (SRM31, built 2026-12-08)

Product owner 2026-12-08: "参考openuu改进superremote", link diagnostics chosen from the list. The idea is OpenUU's
link diagnostics (MIT, https://github.com/onekb/OpenUU); the code is ours.

- **What it answers.** For an open session: how the session reaches the device (direct, sQRTC or the relay, as the
  session already knows), the delay, how much the delay varies, how many answers came late or not at all, and
  both ends' NAT type and whether each found a public IPv6 address. A rating in one plain sentence (good, usable,
  slow or unsteady), and for a relayed session one sentence on what would allow a direct connection.
- **How it measures.** The controller sends 20 probes, 150 ms apart, on the session's own connection — the path the
  picture and the input travel — and the device returns each (`LinkProbe`, `Message` field 100; `src/link_check.rs`).
  The session is not interrupted and no second connection is opened. The device answers only a controller that is
  in, and adds its NAT type and IPv6. The run waits 1.5 s after the last probe.
- **What it does not claim.** The connection is a reliable stream: a lost packet is resent beneath the probe and
  shows as a late answer. The report says "late or missing answers" (late = over one second) and never "packet
  loss". Bandwidth is not measured.
- **Rating.** Poor: average delay over 200 ms, variation over 60 ms, or more than a fifth of the answers late.
  Good: average at most 60 ms, variation at most 20 ms, none late. Usable: the rest
  (`flutter/lib/common/link_report.dart`).
- **Older and RustDesk devices** do not know the probe and never answer; the dialog then shows the path and says
  that the device needs SuperRemote 0.2.0 or later.
- **Where.** "Link check" in the session's menu, on desktop and mobile, for sessions with a picture.
- **Not built.** A check of a device without an open session (it would need a login of its own), kept reports per
  device, a bandwidth test, and router advice beyond the one sentence.
### 3.2d Pop-out window and picture-in-picture in the browser (SRM30; built 2026-12-08 on branch `web-popout`)

Product owner, 2026-12-08: a session of the web client can be popped out into a system window of its own, or
kept on top with picture-in-picture, and the client can be installed as a PWA. The idea is after OpenUU's web
client (MIT), which draws a popped-out window on a canvas of that window; nothing of its code is used.

- **How a view is drawn.** The core hands the page the device's encoded pictures (VP9, AV1, VP8); the browser's
  `VideoDecoder` decodes them and each frame is drawn on a canvas with a 2D context. The pointer, wheel and
  keyboard listeners are on that canvas, pasting on the canvas's document. The decoder belongs to the view, not
  to the canvas.
- **The move.** `popOut` opens an empty browser window (`window.open`), `pictureInPicture` asks the browser for
  its window that stays on top (`documentPictureInPicture.requestWindow`, Chrome and Edge 116 and later). A new
  canvas is made in that window, the picture is copied to it, the view draws there from the next frame on and
  the listeners are put on the new canvas and its document. The sockets, the core and the decoder are not
  touched: no reconnection and no key picture is asked for. The page's canvas stays in the page with the last
  picture; the page shows over it what it likes. Keys that were down are let go on the device at each move.
- **In the window.** The whole picture, as large as the window takes it, in the middle; the place of the pointer
  on the device is counted from the canvas's own rectangle, so it stays right at any size. A pop-out window
  opens at the display's own size, one to one, made smaller in proportion where the screen is smaller; the
  window on top at two fifths of the screen at most. Everything is set through the elements' own styles: the
  window's page is an empty one under the opening page's content policy, and no style sheet is needed. Pointer
  moves go by that window's frames and the wait for a paste by its clock (the session's page may be a tab behind
  another); what the device copies is written to the clipboard by the window in front.
- **Coming back.** `popIn`, or the person closes the window: the picture is copied back and the view is on the
  page's canvas again. `closing: 'end'` makes the closing of the window the end of the session instead; the
  default is to come back, the safer of the two. A view also comes back when its display is no longer shown
  (`showDisplay`, `showDisplays`), when the session ends, and when the page itself leaves. One window on top
  exists for a tab (the browser's rule): a view that goes there sends back the one that was there.
- **What the page is given** (`DesktopSession` in `web/superremote.js`):
  - `DesktopSession.canPopOut`, `DesktopSession.canPictureInPicture` — what this browser has. Where the second
    is false there is nothing in its place: the page hides its button, and the method refuses.
  - `session.popOut(options)`, `session.pictureInPicture(options)` — called from the person's click; they
    answer a promise of `{ place, canvas, home, window, display, reason }`. Options: `canvas` (the page's canvas
    of the view, when several displays are shown), `width`, `height`, `left`, `top`, `title`, `background`,
    `closing` (`'return'` or `'end'`). A refusal is an `Error` with `code`: `unsupported`, `blocked` (the
    browser opened no window), `ended`, `no_view`.
  - `session.popIn({ canvas })` — brings one view back, or all; answers whether any came back.
  - `session.placeOf(canvas)` — `'page'`, `'window'` or `'pip'`.
  - `onView({ place, canvas, home, window, display, reason })` among the session's options — told at each
    move: `place` is where the view is now, `canvas` the one drawn on, `home` the page's, `window` the view's
    window, `reason` one of `asked`, `closed` (by the person), `replaced` (its display is no longer shown),
    `ended`. The page may put its own controls into `window.document` when a view arrives there.
  - The library shows no text of its own; the messages of the refusals are for a log, the codes for the page.
- **A terminal.** The library draws no terminal: it hands the page the bytes and the page owns the element that
  shows them. Moving that element to another window is the page's own matter, and nothing was added for it.
- **Installing as an app.** The library has no page of its own, so it ships no manifest and no service worker;
  both belong to the page that embeds it. What such a page needs: a manifest with `name`, `short_name`,
  `start_url` and `scope` of the pages that hold sessions, `display: "standalone"` (a window without the
  browser's bars, where a pop-out reads as a system window), icons of 192 and 512 pixels, and `theme_color` /
  `background_color`. Chrome and Edge install a page with a manifest and no service worker. Pop-out and the
  window on top work the same in a tab and in an installed app.

Tested in Chrome, without a screen and once with one, by `node web/tests/view_window_test.mjs`: a session on a
stand-in for the core with the browser's own VP8 pictures, the view moved to a window, to the window on top,
between the two and back; the next picture after each move is not a key picture and is drawn, the decoder is
the same one, the pointer's place, the wheel, a key and a paste reach the core from the window, and each way of
coming back. Not run: a session with a real device, the session's page as a tab behind another for minutes,
Edge, Safari and Firefox (they have no window on top; Firefox may load a new window's empty page once more,
which the library looks for and furnishes again — written, not seen), a touch screen, and no page of
Superroute's offers the buttons yet.
### 3.6 Single-window sessions (SRM32, released 0.2.0)

Product owner 2026-12-08, on OpenUU (MIT, https://github.com/onekb/OpenUU): single-window remote chosen from the
list, with an app list. This takes back the withdrawal of the single-app session of 2026-12-06 (§3.1). The idea is
OpenUU's; the code is ours and follows this fork's own structure.

- **What it is.** A session that carries one window of the device: its own picture (never a cut-out of the screen,
  so nothing lying over it is in the picture), shown by the controller in a window of its own at the remote
  window's size. Input goes to that window only. macOS and Windows devices first; a device that cannot capture
  single windows offers none.
- **The windows of a machine** come from one small crate, `libs/sr_window` (list, capture one window, focus,
  resize; ScreenCaptureKit on macOS 12.3+, Windows.Graphics.Capture on Windows 10 1903+). It depends on nothing
  of SuperRemote, so each platform is checked on its own.
- **On the device** a window is a third video source beside the monitor and the camera (`VideoSource::Window`):
  the same encoder, quality control and frame pacing. A captured window takes a slot (service `window<slot>`,
  slots from 1000 so they never meet a display's index); the slot is given back when its last viewer leaves. The
  controller is told a display at 0,0 of the picture's pixel size; when the window is resized the capture restarts
  at the new size and the controller is told as for a changed display.
- **Input.** The controller sends pointer positions in the picture's pixels; the device turns them into desktop
  positions from where the window is at that moment (so a moved window keeps working) and refuses positions
  outside it. A press or a key first brings the window to the front, since a covered window takes no input.
- **The session kind.** For now a window session is an ordinary desktop login that names the window
  (`LoginRequest.window_id`; a device that cannot show it refuses with "The window is not available"), and the
  device says it can do so in `PeerInfo.platform_additions` (`sr_window_sessions`). It has the desktop session's
  rights; what differs is its picture, where its input goes, and that the device sends it nothing of the desktop
  (no pointer position, no focused display). The controller offers a window session pointer, keys, clipboard,
  quality options and the window's own actions (`Message.window_action`: resize, bring to front), and nothing of
  the desktop session (no display switch, no resolution, no privacy mode, no lock at the end, no file transfer,
  no terminal). A login kind and a scope of its own on the device, as the camera session has, come when a grant
  names it ("one app of this machine and nothing else", §3.1 Rights) — not in this round.
- **On the controller** a window session is a connection of its own to the device, beside the desktop session
  and the sessions of other windows: the sessions are kept by device, kind of connection and window, while the
  device's ID stays the one used to connect, for its settings and for its remembered password. It gets in as any
  new session to that device does: with what the desktop session logged in with when that can be passed on (its
  password), else with a grant of its own from the provider for a device of the signed-in account (a grant opens
  one session), else with the remembered password, a password asked for, or accepted at the device. The local
  window has the remote window's size on its own screen (the picture's pixels over the device's scale) where
  the screen allows; resizing it asks the remote window, after a pause of 250 ms, for the size that fills it,
  and a size the remote window takes by itself is followed without asking back.
- **Choosing the window.** A desktop session's menu lists the device's windows (application, title); choosing one
  opens it as a session of its own. A window session started without a window lists them first. Starting an
  application that is not running, per-application sound, a Dock or task bar entry per remote application, and
  fitting a window to a phone are not in this round.
- **Scaled or own size** (product owner 2026-12-09: "窗口独立远程为何不能选Scale模式", "所有的窗口默认应该都是自适应").
  A window session's display menu has the two choices, kept on the controller for all window sessions (local
  option `window-session-scaled`, `N` = own size): scaled to the local window (the default), where the remote
  window keeps its size — the local window opens at the picture's size and afterwards keeps the size the person
  gives it; or at the window's own size, where resizing the local window resizes the remote one.
- **Open all** (product owner 2026-12-09: "我是否能一次性打开所有窗口"). The list's Open all opens every window it
  shows that is not minimized, each in a window of its own, at most 12 at once (each is a connection), and stops
  at the first one the device refuses.
- **Order of work.** (1) `sr_window` on macOS and Windows; (2) the video source and the session kind on the
  device; (3) the controller: the list, the session window, resize; (4) a run between two machines.
- **Installed on Windows: a helper as the person at the machine** (branch `window-helper`). Installed as a
  service, the device's process is SYSTEM in the person's session, and the system gives SYSTEM no window
  capture. `window_service` then chooses its backend once: `sr_window` in its own process where that captures,
  else (Windows, running as SYSTEM) a helper — this executable started in the session as the signed-in person
  with `--window-helper <pipe> <token>` (`src/server/window_helper/`). Nothing above `window_service` knows
  which one works; macOS and Linux are unchanged.
  - *Commands* (supported, list, one window's place, focus, resize, start and stop a capture) go over a named
    pipe the SYSTEM process makes for that one start: a name with its process id and a random number, owned by
    SYSTEM, only SYSTEM may make instances, others may only read and write. The helper refuses a pipe that is
    not SYSTEM's; the SYSTEM process takes only a process of its own session running the same executable that
    gives the one-time token of that start, and after it nobody else.
  - *Frames* come back in shared memory, one region for each capture, made by the helper for the window's size
    and opened by the SYSTEM process: a header (sequence number, width, height, stride, state: capturing / gone
    / resized / failed) and the BGRA rows. The sequence is odd while a frame is written; the reader copies the
    rows and keeps them only if the sequence was even and unchanged, and believes no size beyond the region's
    length. A window that takes another size ends its capture; the video service starts the next one, with a
    region of the new size.
  - *Life.* One helper for a device process, started at the first need, used again; it leaves when the pipe
    closes (the device's process ended, or ended it) or after two minutes without a capture or a request. A
    helper that died or did not answer in time fails the waiting calls and the running captures, the video
    service starts those again, and the next call starts a new helper (not more often than every 5 s after a
    failed start). With nobody signed in there is no helper and no window session. The helper belongs to the
    person it was started for: when the session's account changes it is ended and another is started.
  - *Input* is injected by the SYSTEM process as before; only the window's place comes from the helper, at most
    ten times a second for a window (a window that is gone is remembered as gone for the same 100 ms).

### 3.6a Single windows on phones and in the browser (SRM33, built 2026-12-09 on branch `window-phone-web`)

Product owner, 2026-12-09: "单个窗口扩展到手机和浏览器". The device side is that of §3.6 and does not change: a
device of 0.2.0 or later shows its windows to a phone or a browser as it does to the desktop app, and the same
window sessions are refused by the same devices.

- **On a phone** (Android, iPhone, iPad). A desktop session's menu has **Remote windows**, the list of §3.6
  without Open all. The phone shows one session at a time, so choosing a window replaces the desktop session on
  the screen with a session of that window: the desktop session is closed first, then the window session opens
  with the same way in a desktop app's window session uses (the closed session's password where it can be passed
  on, else a grant of the signed-in account, else as any new session). The window's name is shown when its
  picture comes. A window session's menu has **Remote windows** again (the window shown is ticked; another one
  replaces it), **Whole desktop** (the desktop session again, the same way), and, with the keyboard and mouse,
  **Fit window to phone screen** and **Restore window size**.
- **Fitting to the phone.** The window is asked for the picture size that fills the phone's screen at the
  device's own scale (`WindowAction`): on the device it becomes a window of the phone's shape and size, so its
  text is shown on the phone as large as it is on the device. The size the picture had before is kept on the
  phone until the session ends and given back by Restore window size. Nothing is fitted by itself: the person at
  the device may be using the window.
- **A phone's window session** is always shown scaled to the screen; pinching and the canvas behave as in a
  desktop session. It has no view style, resolution, virtual display or privacy mode to choose, as on the desktop.
- **In the browser** (the web client of `web/`). The core takes the window before the session starts
  (`WebController.setWindow`, a window's id as text: a u64 does not fit a JavaScript number) and puts it in the
  login; `requestWindows` asks for the list and the answer is action 17 (JSON); `windowAction` sends a window
  session's resize or focus. 'connected' says `window_sessions` when the device's additions carry
  `sr_window_sessions`. In `superremote.js`: `DesktopSession` takes `windowId`, and has `listWindows()` (a promise
  that rejects after five seconds without an answer, as a device that cannot list gives none),
  `windowAction({ width, height, focus })` and `isWindowSession`.
- **The page that shows it** is the provider's (Superroute's desktop page): a window opens in a browser window
  of its own with a session of its own, so it can be placed anywhere, and a pop-out window or one kept on top
  works for it as for a display. Not in this round: Open all in the browser, fitting a window to a browser
  window, and starting an application that is not running.

### 3.6b A window dragged out of the desktop, and dropped back (SRM36, released 0.5.0)

Product owner, 2026-12-15: "如果拖住某个应用往桌面外面拖，能拖出来一个独立应用的远程窗口，如果拖进去，则窗口合并".
A second way into the window sessions of §3.6, beside the list: the pointer. Nothing of a window session
changes; a device says it can do this in `PeerInfo.platform_additions` (`sr_window_drag`), and a device
that does not is never asked.

- **Out.** In a desktop session of the desktop app, a window dragged by its title bar past the edge of the
  picture - the pointer 48 logical pixels outside it, the left button held - becomes a session of its own:
  the app's new window appears under the pointer, held where the remote window was held, and follows the
  pointer until the button is let go. On the device the window goes back to where it was pressed. It stays
  on the device's desktop: a window session shows a window, it does not take it off the screen.
- **Against the edge of the screen** (product owner 2026-12-15: a Windows controller in full screen, or
  with its window against the top or bottom of its only display, could not drag out up or down). Where
  the pointer cannot get 48 pixels outside the picture - it is at an edge of the session window's view,
  which is then the edge of the screen, and on or within 8 pixels of the picture's edge - holding the
  window there for half a second takes it the same way.
- **Held by its title bar** (2026-12-15: a window as large as the screen, dragged up out of a Windows
  controller's picture, did not move on a Mac and was not taken). A window pressed in the band along its
  top - 96 pixels of its picture - is taken when the pointer leaves, moved or not; pressed lower, it is
  taken only if it followed the pointer, as before.
- **Which window.** The device knows, the controller does not. A press of the left button in a desktop
  session is looked at beside the input, never before it: the window in front under the pointer and its
  place (`window_service::press_at`). When the controller says the pointer left the picture
  (`WindowDrag.take`, once for a press), the pressed window has been following the pointer if it is
  somewhere else at the size it had - a window resized by its edge changes its size, and a selection or a
  file that is dragged leaves its window where it is. Then the device moves the pointer back to where it
  was pressed (the window comes with it, so no edge of the screen snaps or tiles it), lets the button go,
  puts the window there if the pointer did not bring it all the way, and answers with the window, its
  scale and where the pointer held it (`WindowDrag.taken`). Otherwise it answers with no window and nothing
  happens. Only a session that is in and has the keyboard and mouse is answered.
- **The new session** gets in as one opened from the list does (§3.6). The session it came from keeps its
  window under the pointer (`window_session_move_to`, one move on its way at a time); the moves and the
  letting go of that drag are not sent to the device, which let the button go itself.
- **Back.** Two ways, one rule - the window is dropped on the picture of a desktop session of its device:
  the button of the drag that took it out is let go with the pointer inside the picture again; or the
  app's window of the window session is moved by its bar and rests (350 ms) with the middle of its bar on
  that picture. The desktop session then asks the device to put the remote window where it was dropped and
  bring it to the front (`WindowDrag.place`: its top left corner as a position of the session; its top
  edge and 120 pixels of its width are kept on the display), and the window session is closed.
  `sr_window::move_to` moves a window (Accessibility on macOS, `SetWindowPos` on Windows; through the
  helper where the device runs as SYSTEM).
- **Choice.** On by default; the list of windows has the switch (local option `window-drag-out`, `N` =
  off), kept on the controller for every device.
- **Not in this round.** Phones and the browser (the list stays their way in); a device on Linux; taking
  the window off the device's screen while it is shown on its own; a drag that started in one window of
  the app and ends on another display's window.
- **Run between two machines** on 2026-12-15: a Mac controlling a Windows machine and a Windows machine
  controlling a Mac, both ways, windows dragged out and their sessions let in by the ticket (§3.6c).

### 3.6c A window session is part of the desktop session it came from (SRM40, released 0.5.0)

Product owner 2026-12-15: "我认为是同一个线程开多窗口，不应该需要再次验证密码或授权". A window session
opened from a desktop session - dragged out (§3.6b) or chosen from the window list (§3.6) - asks for no
password, no acceptance at the device and no second factor of its own.

- The device gives each authorized desktop session a ticket: 32 random bytes, one per connection and
  controller, sent only over that encrypted session, in `WindowDrag.ticket` (with a window that was
  taken) and in `WindowList.ticket`.
- The controller keeps it in the session and passes it on in the connection token to the window
  session, which sends it as `LoginRequest.window_ticket` with its `window_id`.
- The device lets such a login in while the connection the ticket belongs to is authorized and the
  login names the same controller ID; nothing else is checked and nothing is asked. When that
  connection ends the ticket is forgotten, and a window session still open goes on as it is; one that
  connects again after that logs in as any new session.
- A ticket admits only a window session (`window_id` not 0) of the desktop kind, never a file
  transfer, terminal, tunnel or a desktop session.
- Older controllers send no ticket and log in as before; older devices send none.

### 3.7 Voice in a session (SRM34, settled 2026-12-09; the browser's side built 2026-12-10 on branch `help-voice-design`, the app's on branch `help-app`)

Product owner, 2026-12-09: "使用 SuperRemote 远程操作时，也可以支持语音对话（默认不打开，打开需要对方手工同意）".

- **Settled:** voice is available in every session. It is off when a session starts. Either side may ask for it,
  and it starts only when the person on the other side accepts by hand. Either side can end it at any time.
- **Proposal for the build:**
  - RustDesk's voice call (`VoiceCallRequest` / `VoiceCallResponse`, Opus over the session's own connection) is
    kept as the transport, so voice is as post-quantum as the session (SRM16).
  - Today only the controlling side asks and the device's connection window answers. SuperRemote adds the other
    direction: the person at the device may ask from the connection window, and the controller shows the request
    with **Accept** / **Decline**.
  - Nothing is ever accepted by itself: no setting, and no exception for unattended devices. A device with nobody
    at it simply never accepts.
  - While voice is on, both sides show it and a **Mute** / **End voice** control.
  - The browser (`web/`): the core carries the same messages. The page records and plays audio with the browser's
    own capture and WebCodecs Opus, never WebRTC media, so voice stays inside the encrypted session.
    `DesktopSession` gains `requestVoice()`, `endVoice()`, `mute(on)` and the events `voice-request`,
    `voice-on` and `voice-off`.
  - A provider is told nothing of the voice itself, only that the session had voice (start and end times) for
    its session records. Voice is never recorded.
- **As built in the app (2026-12-10, branch `help-app`):**
  - The device asks: the connection window (desktop and Android) has **Ask for voice** for a desktop session that
    is in; it sends `VoiceCallRequest { is_connect: true }` with its own time (`Connection::request_voice_call`),
    shows that it waits, and the same button cancels (`is_connect: false`). The controller shows it as a dialog
    and in the toolbar's voice button with **Accept** / **Decline** (`chatModel.answerVoiceCall`), and answers
    `VoiceCallResponse` with the device's time. The device takes only the answer to its own request
    (`handle_voice_call_answer`); on Accept both sides start as for the controller's own request. A controller in
    the iPhone / iPad app has no voice and declines. A RustDesk controller ignores the request (RustDesk left it
    as a TODO), so the device keeps waiting until the person there cancels.
  - Nothing is accepted by itself anywhere: no option, and the device's voice answer on Android is now shown
    whatever the approve mode is (it was hidden with "password only").
  - Voice on shows on both sides with **Mute** / **End voice**. Mute is the side's own: the microphone frames
    become silence (`audio_service::set_voice_muted`, only while a voice call holds the microphone; it resets when
    the call ends). The device's Mute goes to its connection over the IPC (`Data::MuteVoiceCall`).
  - Not built: the provider's record of voice times. The SuperRemote server never sees voice (it is inside the
    session's encryption) and the device sends the provider no session report, so there is no report to extend
    additively; a provider learns of voice only if a later round adds a device report.
  - A device whose session "audio" permission is off sends no sound: while voice is on or asked for, its
    connection window says that the other side does not hear this device (`voice-no-audio-tip`).
- **The browser's side as built (2026-12-10, branch `help-voice-design`; the app's side is the app's own round):**
  - Core (`web/core/src/lib.rs`, desktop sessions only): `request_voice(now_ms)` sends `VoiceCallRequest{
    req_timestamp, is_connect: true}`; the device's `VoiceCallResponse` counts only with that time stamp. A
    `VoiceCallRequest{is_connect: true}` of the device becomes `Action::VoiceRequest`, answered with
    `answer_voice(accept, now_ms)` (`VoiceCallResponse{accepted, req_timestamp: the device's}`); both asking at
    once counts as both accepting. `end_voice()` sends `VoiceCallRequest{is_connect: false}`; the device's own
    ends voice too. The login keeps `disable_audio: Yes`; voice on sends `OptionMessage{disable_audio: No}` (the
    device then subscribes its sound service, which takes the microphone during a call) and voice off `Yes` again.
    The device's `AudioFormat` and `AudioFrame` are passed on only while voice is on, and the page's
    `audio_format` / `audio_frame` are sent only then. Page kinds 30 request, 31 on, 32 off (`declined` /
    `ended`), 33 format (rate, channels u32 LE), 34 one Opus packet.
  - JS: `DesktopSession.requestVoice(mic?)`, `acceptVoice(mic)`, `declineVoice()`, `startVoice(mic)`,
    `mute(on)`, `endVoice()`, `session.voice` (`off` / `asking` / `asked` / `on`), events `voice-request`,
    `voice-on`, `voice-off` (`{reason}`) through `onState` without changing `state`,
    `DesktopSession.voiceSupported`. The page sends `AudioFormat{48000, 1}` and 20 ms Opus packets (WebCodecs
    `AudioEncoder`; the microphone through `MediaStreamTrackProcessor`, or a 48 kHz `AudioContext` where it is
    missing or the rate is not Opus's); the device's packets are decoded in the format it told and played with
    WebAudio behind a 60 ms jitter buffer (more than 400 ms behind, packets are dropped until it catches up).
  - Tests: `cargo test` (`voice_in_a_desktop_session_as_the_application_runs_it`, `a_terminal_has_no_voice`);
    `node web/tests/help_media_test.mjs` (case 9) and `node web/tests/help_media_chrome_test.mjs` (Chrome's own
    Opus encoder and decoder).
  - **For the app (not built here):** (1) the controlled side answers the browser's request as today (the
    connection window's accept sends `VoiceCallResponse` with the request's time stamp) — this already works with
    the browser; (2) the other direction: the connection window asks (`VoiceCallRequest{is_connect: true,
    req_timestamp}` to the controller) and the device's `Connection` must act on the controller's
    `VoiceCallResponse` (today a TODO in `src/server/connection.rs`): on accept, switch the sound input to the
    microphone and subscribe the sound service as `handle_voice_call` does, on decline tell the window;
    (3) the device sends its sound only while the controller's `disable_audio` is off and the device's own
    "audio" permission is on — a device with sound switched off in its permissions is heard by nobody, and the
    connection window should say so; (4) the device plays the browser's `AudioFormat{48000, 1}` + Opus packets
    as any controller's (checked against `client.rs` `handle_format` / `handle_frame`, no change needed).
    Items (2) and (3) are built on branch `help-app` (above).

### 3.9 Machines on the same network (SRM37, released 0.5.0)

RustDesk has this already: a UDP broadcast asks, installed machines answer with their ID, name, user and
platform, and the answers are the "Discovered" list under connecting by ID; a machine's setting refuses to
answer. Three things are changed.

- **A port of its own**: UDP 21129 (`lan::DISCOVERY_PORT`), not RustDesk's 21119. With both apps on one
  machine each has its listener - on RustDesk's port only the first to start could be found - and a search
  finds SuperRemote machines only, not RustDesk devices that this network's server cannot reach. The message
  is RustDesk's, unchanged. SuperRemote before 0.5.0 listens on the old port: it is found again once it is
  updated, and it does not find updated machines.
- **On the machines page.** "On this network" above the account's machines, signed in or not, on the desktop
  and on phones: the machines that answered the last search (`lan_online` in the list the interface reads),
  searched for when the page opens and every 30 seconds while it is shown, with a refresh button; nothing is
  shown while none answers. A machine is opened as connecting by its ID does - with its password, or accepted
  at the machine. Its card has the whole menu a machine of the "Discovered" list has (product owner
  2026-12-15: "lan discover的机器，只能链接，缺乏完整的按钮选项") - files, terminal, camera, tunnel, drives,
  favourites, ... - from its "More" button, a right click or a long press. The "Discovered" list stays as it is, with the machines that did not answer this time.
- **Each machine's switch**, the option it always was (`enable-lan-discovery`, on unless turned off), said
  the positive way - "Let machines on this network find this machine" - in the settings' Security card, in
  a phone's settings, and on "This machine". On an installed machine a change on "This machine" asks for the
  administrator's permission, as unlocking the Security card does. A machine that is turned off still
  searches and finds others.
- **As before**: only an installed machine (and an Android device) answers; a machine run without installing
  is not found.
- **Not run between two machines yet.**

### 3.10 Remote debugging over the tunnel (SRM38, released 0.5.0)

The tunnel is RustDesk's TCP tunnelling: a connection of its own kind with a window of its own, opened from
a machine's menu, with no desktop session. Each mapping listens on a local port of the controlling machine
and reaches a host and port from the device. Three things are added to its window.

- **SSH in one step.** A user name and *Open SSH*: the device's port 22 is mapped to a free local port
  (the mapping there already is, if any), and the system's terminal opens with
  `ssh -p <port> -o HostKeyAlias=superremote-<id> -o CheckHostIP=no <user>@127.0.0.1` - Terminal on macOS,
  a `cmd` window on Windows, the first terminal found on Linux. The host key is kept under the device's ID,
  not under `127.0.0.1` and a port another device may be mapped to later. The user name is remembered per
  device (peer option `ssh-user`), first offered as the one the device reported; only letters, digits and
  `. _ - @` go into the command (`isSshUser`). The copy button gives the same command when no terminal can
  be started. SuperRemote carries the connection only: the device needs its own SSH server, and the login is
  SSH's.
- **Ports debuggers use.** Chips for SSH, RDP, VNC, HTTP, Chrome DevTools, Node.js, debugpy, JDWP, Delve,
  gdbserver, PostgreSQL, MySQL and Redis map that port of the device to a free local port
  (`kDebugPortPresets`); the table shows which.
- **Mappings that run the other way** ("Device port to this machine"). The device listens on its own
  `127.0.0.1:<device port>`; every connection made there by a program on the device is connected, on the
  controlling machine, to the host and port of the rule - `ssh -R`, so the device reaches the controller's
  SSH server, a build server or a debugger that listens there.
  - *Who decides.* The rule is made by the person at the controlling machine, in the tunnel window. The
    login names the device's port only (`PortForward.reverse`, with `host` empty); where a channel ends is
    never on the wire, and whatever the device writes into a channel's `open` is ignored
    (`PortForwardMux::to_fixed_target`). A device cannot open a way into the controller that its person did
    not make, and cannot change where one leads.
  - *On the device.* Loopback only, ports 1024-65535 (`port_forward_reverse::valid_port`), under the same
    permission and approval as any tunnel; the connection manager shows `listen 127.0.0.1:<port>`. The port
    is taken when the login is accepted - one in use is the login's error - and is free again when the
    tunnel ends. Desktop devices only; a phone answers that it cannot.
  - *How.* The multiplexed tunnel with its ends swapped: the device opens the channels
    (`TunnelHandle::over`, its frames on the connection's own queue) and the controller connects them
    (`port_forward::serve_reverse`). Flow control, the frame cap and the channel limit are the tunnel's,
    unchanged. The tunnel is made when the rule is added or the window opens, not on the first connection,
    and made again after 3 seconds when it had held for 10 or more and was lost.
  - *Kept* with the device's settings on the controller (peer option `reverse-port-forwards`, a JSON list
    of `[device port, local host, local port]`), and started with the window like the other mappings.
  - *Older devices.* A device without it answers as an ordinary tunnel (`Features.port_forward_reverse`
    false): the rule reports that the device's SuperRemote does not support it, and nothing listens.
- **Run between two machines** on 2026-12-15 (Mac 0.5.2 controlling Windows): *Open SSH* opened Terminal with
  the command, the SSH host key through the tunnel was the device's own; a reverse rule 9000 → localhost:3000
  made the device listen on 127.0.0.1:9000 and a request there reached the Mac's service; deleting the rule
  closed the port. Each reverse rule's tunnel is a login of its own and is accepted like any other.

### 3.11 A private network between the two machines (SRM39, released 0.5.0; working from 0.5.5, Windows Private category 0.5.6)

SRM38 moves one port at a time. SRM39 gives the two machines a link: an address each, and every port of the
other machine behind it - SSH either way, a debugger attaching to a process, a database, a development server,
without a rule per port. It is a tunnel-type connection of its own, opened from the tunnel window; no remote
desktop is needed.

- **The link.** Each machine gets a virtual point-to-point interface (utun on macOS, a TUN device on Linux,
  Wintun on Windows; crate `tun-rs`) with one address of a /30 of `10.213.0.0/16`: the controller the first
  host, the device the second, MTU 1280. Only the /30 is routed to the interface - a machine's other traffic,
  its default route and its name resolution are untouched, and neither machine becomes a gateway to the other's
  networks.
- **Which /30.** `sr_vnet::choices(device ID)`: eight ranges derived from the device's ID (FNV-1a), so the same
  pair gets the same addresses every time. The controller names the IPv4 networks it is on (`hello`), the
  device takes the first choice that neither machine's networks cover (`sr_vnet::first_free`), and the
  controller checks the answer against its own networks again (`vnet::link_of`). No free choice: no link
  (`private-network-no-range-tip`).
- **Wire** (`message.proto`): login `PortForward.network = 5` (no host, no port, not with `reverse`);
  `Features.private_network = 5` in the device's answer; message `VirtualNetwork` (union 104) with `hello`
  (controller → device: its networks), `ready` (device → controller: the two addresses, once the device's
  interface is up; controller → device once its own is), `error` (why there is no link) and `packet` (one IP
  packet as the interface gave it, at most 2048 bytes). The connection is the tunnel's: same permission
  (`enable-tunnel`), same access checks, same encryption, relay or direct as any other.
- **The privileged helper** (`libs/sr_vnet`, `src/vnet.rs`). Making an interface needs root or an
  administrator; the process that carries the session has neither. The interface therefore belongs to a helper
  - the same program started with `--vnet-helper <file | ->` - that connects to a loopback port the session's
  process listens on, sends the 32-byte token of its configuration first, makes the interface and then only
  moves packets (a two-byte length, then the packet). It ends, and the interface with it, when that connection
  does. The helper is asked by a process with fewer rights than it has, so:
  - it makes nothing but a link of the fixed range (`Link::from_addresses`: first and second host of a /30 of
    `10.213.0.0/16`) - never an address of a machine's real networks, never a route beyond the /30;
  - it only reads its configuration (at most 4096 bytes, an error that says nothing of what was read) and never
    removes or changes the file it is pointed at;
  - the loopback port takes the one connection that sends the token (compared whole); any other program of the
    machine is turned away and the wait goes on;
  - on Windows `wintun.dll` is loaded only from the program's own folder.
- **Who starts the helper.**
  - *Controller*: the system's own question for an administrator - `platform::elevate` (macOS authorization
    dialog, polkit on Linux, UAC on Windows) - each time a link is made, at most 120 s to answer. A lost link
    is not made again by itself: the question is only ever the answer to a person's own action.
  - *Device*: nobody is there to answer, so the device must be installed. On Windows the server process is
    SYSTEM and starts the helper as its child. On macOS and Linux the user's server process asks the installed
    root service over the protected `_service` channel (`ipc::Data::VnetHelper`, the configuration as text):
    the service takes it only from the process the configuration sync is taken from
    (`unix_credentials::verify_sync_client`: root, or the user's main server), checks that it is a link of the
    range and starts the helper with the configuration on its standard input. A device that is not installed
    answers `private-network-install-tip`.
- **Packets.** Interface → helper → session → `VirtualNetwork.packet` → the other session → helper →
  interface. Nothing is read from a packet but its length. Both queues towards an interface and from the
  controller's interface hold 512 packets and drop when full, as a network does.
- **Interface** (`port_forward_page.dart`, card *Private network*, not on the web): Connect / Disconnect, the
  state while the link is made (connecting, waiting for the remote machine, waiting for the administrator),
  then this machine's address, the remote machine's and - with the SSH card's user name - `ssh user@address`,
  each with a copy button; an error in the person's language. The state arrives as `private_network` events
  (`PrivateNetworkState.parse`); FFI `session_set_private_network`.
- **Limits, stated.**
  - Phones: not offered, not asked for (the module is not compiled for Android and iOS; a login with `network`
    is refused there).
  - IPv4 only; one link per tunnel window; the link ends with the window.
  - The firewall of each machine still decides what the other may reach: Windows treats a new interface as a
    public network, so a service that listens only for private networks must be allowed there by its
    administrator.
  - The device's queue towards the connection is the connection's own and has no bound of its own.
  - Windows needs `wintun.dll` beside the program. The Windows builds put it there
    (`res/fetch-wintun.ps1`, run by the build workflow after the signing step; a local Windows build runs
    the same script): WireGuard LLC's prebuilt library, version 0.14.1, fetched from wintun.net and checked
    against its published SHA-256 and its signer, copied unmodified with its licence as
    `wintun-LICENSE.txt`. Its "Prebuilt Binaries License" allows distribution only alongside software that
    uses it through `wintun.h`'s API, unmodified - so it is never committed to this repository, never signed
    again, and loaded only when a person makes a private network (product owner 2026-12-15, after the
    licence was read: distributed with the installers on these terms). Listed in
    `docs/THIRD-PARTY-NOTICES.md`.
- **Tested**: addresses, range check, token, framing, the helper's refusals (`cargo test -p sr_vnet`, 13
  tests); the messages and the choice of the link (`vnet::tests`); a real interface on Linux in a container
  with `NET_ADMIN` (`libs/sr_vnet/tests/linux_link.rs`: address and MTU as the system shows them, a datagram
  out through the helper, a packet in to a socket, the interface gone with the connection, a link outside the
  range never made); the state parsing of the interface (`flutter/test/remote_debug_test.dart`).
  **Not run between two machines yet**, and not on a real macOS or Windows interface.

- **0.5.5**: the private network's packets ride on the tunnel session, and the session scope taken from
  RustDesk 1.5.5 let only port forward channels through, so in 0.5.0–0.5.2 the device dropped them
  ("out-of-scope message") and the controller waited for ever. `is_port_forward_scoped_message` admits
  `VirtualNetwork` too; `handle_virtual_network` still ignores it unless the login asked for one.
- **0.5.6**: Windows puts a new interface in the Public category, where its firewall refuses what it
  allows only on private networks (OpenSSH's rule among them). The helper puts the link's interface
  in the Private category (`sr_vnet::helper::device::mark_private`, `Set-NetConnectionProfile`, retried
  for half a minute while Windows names the network); both owners accepted the link. A failure leaves it
  Public and is logged. Tested 2026-12-15: Mac to Windows SSH over the link answers once Private.

### 3.12 Shared folders (SRM41, settled 2026-12-16; built 2026-12-22 on branch `shared-folders`, not released)

What the provider settled (Superroute `docs/SUPERREMOTE-PROVIDER-DESIGN.md` SRP30–SRP39): the owner of a bound
device shares a folder; the provider's client administrators choose readers and the mode, `live` or `sync`; a
share has a code that names it and never opens it; every byte reaches a reader through the provider; computers only.
SuperRemote's part:

- **Sharing, on the device.** "This machine" has **Shared folders** (`sr_shared_folders.dart`), offered only while the
  device is bound to a provider that says it takes them (the provider's answer below). The person picks a folder in
  the system's picker and names the share; the app shows one fixed notice — the folder's content may be kept on the
  server so that people the client authorises can read it — and nothing of the mode or the readers. The app tells the
  provider (`POST /api/v1/remote-devices/device/shares` with `X-Device-Token`: name, a local id; never the path) and
  keeps the path itself, in its own settings, by the local id. Stopping a share on the device tells the provider;
  a share the provider says is stopped (by the owner on the web or by an administrator) is forgotten on the device.
  **Windows:** the service reads the folder as SYSTEM, so a share works while nobody is signed in; when the folder
  is shared, the app (running as the person) checks that the person may list and read it, and refuses otherwise
  (product owner 2026-12-16: checked once, at sharing).
- **One rule for what a share holds** (`src/shares.rs`, used by both modes): under the share's root only; a name
  that is `.` or `..` refused; a link (symlink, junction, alias) leading out of the root refused; hidden and system
  files skipped as if absent — names beginning with `.`, `Thumbs.db`, `desktop.ini`, and on Windows the hidden or
  system attribute, on macOS Finder's hidden flag (a person's Library); SuperRemote's own settings folder, which
  holds the device's keys, whatever folder was picked; read only, every change refused. The same rule answers a live read and builds the sync listing.
- **The provider's instructions.** The device asks `GET /api/v1/remote-devices/device/shares` (its token) at start
  and every 5 minutes. The answer lists each share's code, local id, status and `sync: true|false` —
  how the device must serve it; the app never shows it.
- **live — the provider's reader.** Superroute asks the **share reader** (`superremote-share-reader`,
  `server/src/share_reader.rs`) over HTTPS with `SUPERREMOTE_SERVER_TOKEN` and a grant of purpose `share_read` with
  the claims `share` = the code and `root` = the local id, at most 120 s and for one use. The reader reaches the
  device as any controller does — rendezvous server, relay, a post-quantum session with server and device pinned —
  logs in with the grant, sends `DriveRequest` stat / list / read and answers with the result: a listing as JSON, a
  file's bytes as a stream (reads of 256 KiB, eight under way, a byte range passed on). It needs no identity of its
  own at the provider: the grant is what lets it in. The device (`provider::admit_share`, `Connection::open_share`)
  resolves the share itself and applies the rule above; such a connection never becomes a session: no window, no
  service, no lit display, and anything but a question about the folder ends it. An older device refuses the grant.
  The share reader sees the files it passes on: it is the provider's reader, run by the provider, as Superroute
  itself is in this mode.
- **The share reader is a part of the server, and a program of its own** (product owner 2026-12-22): built, installed,
  upgraded and started with `hbbs` and `hbbr` by `server/deploy/install.sh`, with their settings and key files and
  nothing further to set. Apart from them, so that it never touches a connection: less processor and disk time,
  at most 512 MB, the first to go when memory runs out, 32 reads at once (one more is told to come again). It listens on
  21120, closed to the outside; the TLS front passes `https://<SUPERREMOTE_HOST>/v1/shares/` to it, and that host
  is Superroute's `SUPERREMOTE_SHARE_READER_URL`. `SUPERREMOTE_SHARE_READER_PORT=0` turns it off.
- **sync — a copy kept on the provider** (`src/shares/sync.rs`). The device keeps the provider's copy of each `sync`
  share: some seconds after a change in the folder (FSEvents / ReadDirectoryChangesW / inotify, at most every 30 s)
  and every hour it sends a full listing (path, size, modified, SHA-256) to `PUT /api/v1/remote-devices/device/shares/{code}/listing`; the answer names the
  hashes the provider still needs, uploaded one by one to `PUT …/shares/{code}/blobs/{sha256}` (the file's bytes;
  the provider checks the hash). Limits come in the answer (a file at most 2 GB, a share at most 10 GB, a client's
  quota): a file over them is listed and not uploaded. Hashes are kept per path with size and modified time, so an
  unchanged file is not read again. A folder that cannot be read whole, or holds more than 200,000 files, sends no
  listing: the provider would take what is missing as deleted. Uploads resume by `Content-Range`; at most one share uploads at a time, at a
  rate that leaves the machine usable (8 MB/s).
- **Not built in the first version:** Android and iOS (a phone does not offer Shared folders), writing to a share,
  several roots in one share, the browser.

### 3.13 Automatic update (SRM42, settled 2026-12-16; built on branch `auto-update`, not released)

Builds from the Superroute download center keep themselves current from it. RustDesk's updater (`src/updater.rs`,
`src/update_metadata.rs`: a signed list, a download checked by its hash, install when no session is open) is the
base; what changes is whose list, whose keys, which platforms and when.

**The list.** `https://admin.superroute.ca/downloads/superremote/update.json` and beside it `update.json.sig`
(`update_metadata::UPDATE_LIST_URL`). The list keeps upstream's shape (`schema_version` 1, `app` = `superremote`,
`package_id` = `superremote`, `version`, `release_id` = the version, `published_at`, `signature_key_id`,
`artifacts[]` of `platform`, `arch`, `format`, `url`, `file_name`, `size`, `sha256`) with one artifact per build of
the download center: macOS (`macos`/`aarch64`/`dmg`, `SuperRemote.dmg`), Windows x64 and ARM64 (`exe`), Linux x64
and ARM64 (`deb`), Android (`android`/`aarch64`/`apk`, `superremote.apk`). Every artifact lies directly under
`https://admin.superroute.ca/downloads/superremote/` (`UPDATE_ARTIFACT_PREFIX`; no other host, no sub-folder, no
query). The request is a plain GET of that address: no query, no machine fingerprint, no version, no account. It
goes to the address compiled in, never to one a server or a setting names.

**Two signatures, both required.** `update.json.sig` (`schema_version` 2, `key_id`, `signatures[]`) carries an
Ed25519 signature and an ML-DSA-65 signature of the list's bytes, each over the domain `superremote-update-v1\n`
followed by the bytes (`hbb_common::update_sign`). Both keys come from one release seed (32 bytes; the ML-DSA-65 key
derived from it as in `hbb_common::pq_sign`), key id `2026-12-superremote-update`; the app holds both public keys
compiled in (`res/update-keys/`, `TRUSTED_UPDATE_KEYS`) and installs nothing unless both verify; RustDesk's key is
gone. The seed was made once on the release Mac and lives only in its signing-keys store; it never reaches a server
or the repository: the Superroute download center only serves the two files it is given. A new key is added to the
app one release before the list is signed by it.

**What is checked before anything runs.**
- The list: both signatures, the signature key id the list names equal to the verifying key's, `app` and
  `package_id` this app's, a stable `version` (`x.y.z`) higher than the running one (never a downgrade, never the
  same version again; a higher version is all the replay protection needed, so no `release_id` is remembered).
- The artifact for this machine's platform and architecture: exactly one, its `url` under the download center's
  address, the downloaded size and SHA-256 equal to the list's.
- The platform's own signature of the package, as a second lock (`updater/platform_signature.rs`): macOS — the DMG
  (signed, notarized and stapled by the release) passes `codesign --verify --strict` and its team is Superroute's
  Developer ID team `PB7CG5AT97`, and in the root path the app inside it as well; Windows — the copy that will run
  has a `Valid` Authenticode signature whose subject's CN is `Superroute Inc.`; Android — the APK signed by the same
  certificate as the running app (Android itself refuses another). The Linux `.deb` has no platform signature; the
  two list signatures and the hash are its locks.
A failed check deletes the download and logs why; the running version stays.

**When.** At start (after one minute) and every 6 hours with up to 30 minutes of random spread. The install waits
until no session is open in either direction (upstream's `has_no_active_conns`; the root services of macOS and
Linux ask the user's `--server` over IPC); it is never started in a session's middle. Then:
- Windows: the `--server` (SYSTEM) runs the checked installer and starts the new version (upstream's path, pointed
  at our `exe`; no `.msi`, no custom-client staging).
- macOS: the root service replaces the app from the checked DMG and restarts it (upstream's `check_update_as_root`).
- Linux: the root service copies the `.deb` into its own `/var/cache/superremote-update` (0700), checks its SHA-256
  and package name there, and installs it with `apt-get install -y` as a transient systemd unit (`systemd-run
  --no-block`), because the package's `prerm` stops `superremote.service` and with it every child of the service;
  the unit starts the service again afterwards whether the install worked or not (`ExecStopPost`). Only an
  installation that came from our `.deb` (`dpkg-query` says `superremote` is installed) on systemd updates; any
  other only shows that a newer version exists.
- Android (download-center APK only; an app installed by Google Play, `com.android.vending`, never checks): the app
  shows that a newer version exists; *Update now* opens the checked APK's address, and Android's own install prompt
  takes it from there. Android lets no app install another silently; the person confirms there. The app does not
  download the APK itself: that needs `REQUEST_INSTALL_PACKAGES`, which the shared manifest would also carry into
  the Google Play build.
An install that fails is tried again at most once a day for the same version; after the third failure of one
version it only shows that a newer version exists (counted while the service runs).

**The switch.** Settings → Security → *Install new versions automatically when no session is open*
(`enable-auto-update`, a service setting: on unless set to `N`), shown on installed computers. On an installed
machine the Security settings open only after *Unlock Security Settings* (the administrator, or the unlock PIN), as
other service settings do. Off means: the list is still checked and a newer version is shown with an *Update now*
button, nothing is downloaded or installed by itself. RustDesk's `allow-auto-update` is no longer read. Android has
no switch: nothing installs there by itself. The Superroute side neither reads nor sets it (product owner: the
machine decides).

**Release process.** With the builds already in the download center's folder, `scripts/sign-update.sh <version>
<folder> <seed-file>` writes `update.json` from them, signs it with the release seed (`update_signer sign`, both
algorithms) and checks the result against the app's own keys (`update_signer verify res/update-keys …`). The two
files go to the download center with the builds, last, so a list never names a file that is not there yet.
`latest.json` / `latest-desktop.json` stay as they are for the download page.

**Not in this round.** Delta updates; staged rollout; a client administrator's setting in Superroute; updating builds
from the App Store or Google Play; Linux packages other than `.deb`.

### 3.8 Help sessions (SRM35, settled 2026-12-09; the help channel built 2026-12-09, its screen, voice and pointing 2026-12-10, on branch `help-voice-design`)

Product owner, 2026-12-09: a client puts a help button on its website. A visitor who clicks it gets help from the
client's staff, by typing and voice, and with remote support either from the browser or, for full control, with
SuperRemote, which the visitor downloads ("访客直接下载 SuperRemote 如果选完全控制"). The provider's side (the
button, who may answer, the ticket) is the provider's design; for Superroute, its
`docs/SUPERREMOTE-HELP-DESIGN.md`. What SuperRemote itself does:

- **Settled:** two levels. With no install, the visitor shares a screen from the browser; staff see it and point on
  it, and do not operate it. With full control, the regular SuperRemote app joins the same help session; there is
  no separate quick-support program. Typing, voice and screen sharing all travel over SuperRemote's post-quantum
  channel, also in the browser, and never over WebRTC media. Several staff may be in one help session at once
  (product owner, 2026-12-09: "允许多个客服同时进入，可以上传文件"). Files may be sent in the help chat: in the
  browser they are the provider's (Superroute keeps them with the ticket). During full control the app's own
  file transfer works as in any session.
- **Proposals for the build:**
  - **A help pair, one per staff member (replaces the earlier "relay room" proposal).** A help pair is one staff
    member and the visitor. The provider gives both ends the same pair `{uuid, secret, relay}` over HTTPS: `uuid`
    is 32 random hex characters, `secret` 32 random bytes in base64url, `relay` the relay's WebSocket address. The
    secret reaches only the two ends, never the relay. Several staff in one request are several pairs, each its
    own channel with its own keys; the visitor's page holds one channel per staff member. The relay needs no
    change: it pairs two legs that bring the same `uuid` in `RequestRelay`, after its own key exchange
    (`rendezvous_kx`, with `licence_key` the server's key), keeps a waiting leg 30 s, and passes the rest on as it
    is. The relay sees ciphertext only, as for every session (§5).
  - **The help channel (built on branch `help-voice-design`, `web/core/src/help.rs`, `HelpChannel` in
    `web/superremote.js`).** Each end opens a relay leg as the browser's controller does (the relay's exchange,
    checked against the server's key and, with a pin, its ML-DSA-65 key; then the pairing request under the
    relay's keys). Inside the joined pipe:
    - The staff member (initiator) sends `0x01 ‖ X25519 public key ‖ ML-KEM-768 encapsulation key`; the relay
      holds it until the visitor's leg comes. The visitor (responder) answers `0x02 ‖ X25519 public key ‖ ML-KEM
      ciphertext`.
    - Keys: HKDF-SHA256 with ikm = X25519 secret ‖ ML-KEM secret, salt = the pair secret, info =
      `superremote-help-v1` ‖ SHA-256(`superremote-help-v1` ‖ len(uuid) ‖ uuid ‖ hello ‖ answer), 64 bytes: the
      first 32 the staff → visitor key, the last 32 the other way. An all-zero X25519 secret is refused.
    - Each side's first sealed frame is its key confirmation, a fixed label per direction. A frame that does not
      open or a wrong label closes the channel (`auth_failed`): a wrong pair secret ends there, as does anything
      the relay changed in the two exchange messages.
    - Frames: ChaCha20-Poly1305 under the direction's key, the nonce the frame's number in that direction (0 is
      the confirmation). A frame dropped, repeated, reordered or reflected does not open, and closes the channel
      (`tampered`). An empty frame is a heartbeat every 10 s: the relay drops a pair silent for 30 s and never
      passes an empty frame on.
    - Payload: the page's JSON, at most 64 KiB a frame: `{t:"chat", id, text, at}`, `{t:"typing"}`, `{t:"file",
      id, name, size}` (a notice; the file is the provider's, RH26), `{t:"bye"}`. The core does not read it; the
      page refuses a frame that is not an object with a string `t` (`protocol`).
    - Secret while X25519 or ML-KEM-768 holds; only the two holders of the pair secret complete it. The relay's
      key exchange keeps the pair's `uuid` from anyone watching the connection to the relay.
    - JS: `HelpChannel.open({ relay, uuid, secret, role: 'staff' | 'visitor', serverKey, serverPqPin, onMessage,
      onState }) → { send(obj), close(), reopen(pair?), state, reason }`. States `connecting` → `secure` →
      `closed` with `{ reason }`: `closed`, `bye`, `peer_left`, `no_peer` (the other leg never came; the relay
      dropped the waiting leg after 30 s, or the page's own `waitMs`, default 35 s), `unreachable`,
      `relay_failed`, `auth_failed`, `tampered`, `protocol`, `invalid`. `reopen()` starts again with the same
      pair or the provider's new one.
    - Tests: `cargo test` in `web/core` (both roles, a wrong secret, a changed exchange message, a changed frame,
      frame order and replay, a reflected frame, the relay's exchange as hbbr runs it); `node
      web/tests/help_channel_test.mjs` runs two channels through a real `hbbr` with a provider set (staff first
      and visitor first, a heartbeat over 35 s of quiet, a wrong secret, a forged relay, `no_peer` after the
      relay's 30 s and `reopen()`).
  - **Screen, voice and pointing on the help channel (phase 2, built 2026-12-10 on branch `help-voice-design`,
    `web/superremote.js`; the core is unchanged: it seals any 1 to 64 KiB):**
    - Frames: a frame's plaintext is the page's JSON (it begins with `{`) or a media frame, which begins with
      its kind. Video (1): `kind u8 · flags u8 (1 key) · codec u8 (1 VP9, 3 VP8) · 0 · picture number u32 BE ·
      piece u16 BE · pieces u16 BE · time ms u32 BE · width u16 BE · height u16 BE · bytes`; a picture over
      one frame goes in pieces (at most 256), in order, each frame at most 64 KiB in all. Voice (2): `kind u8 · 0
      · packet number u32 BE · time ms u32 BE · one Opus packet` (20 ms, 48 kHz, mono). Any other first byte
      closes the channel (`protocol`). Once secure each end sends `{t:"caps", v:1, media:1, screen, voice,
      name}`; media frames go only to an end that sent it, so a phase-1 page never gets one.
    - Screen: the visitor's `startScreen(stream, {maxFps})` (default 10, at most 30) → Promise<boolean>; the
      page calls `getDisplayMedia` itself. WebCodecs `VideoEncoder`, VP9 (`vp09.00.10.08`) else VP8, real-time,
      the picture's own size, key frame first, every 5 s, after a size change, after pictures skipped for a
      full socket (over 1.5 MB waiting) and on `{t:"key-request"}`; pictures through
      `MediaStreamTrackProcessor`, or a video element at the frame rate. The browser's "Stop sharing" stops it.
      `stopScreen()` → `{t:"screen-off"}`; `declineScreen()` → `{t:"screen-declined"}` (the visitor says no to
      a request). Staff: `attachScreen(canvas)` (decodes with `VideoDecoder` as a desktop session does, asks
      for a key frame on attach, after a lost piece and on a decoder error, at most once a second),
      `requestScreen()` → `{t:"screen-request"}`. Events `screen-on` (staff: `{width, height}` with the first
      picture; visitor: `{sharing: true}`) and `screen-off` (`{reason}`), `handle.screen`.
    - Voice: `requestVoice(mic?)` → `{t:"voice-request"}`; `acceptVoice(mic)` → `{t:"voice-accepted"}`,
      `declineVoice()` → `{t:"voice-declined"}`; `startVoice(mic)` after the accept (at once with the mic given
      to `requestVoice`); `mute(on)` → `{t:"voice-mute", on}`; `endVoice()` → `{t:"voice-end"}`. An accept
      nobody asked for is dropped, and sound is played only after this side asked and was accepted or accepted
      itself; both asking at once counts as both accepting. `handle.voice` `off` / `asking` / `asked` /
      `accepted` / `on`; events `voice-on`, `voice-off` (`ended`, `peer_ended`, `declined`, `closed`).
      Opus and playback as in §3.7.
    - Pointing: staff `point(x, y)` (0–1, at most 30 a second, the last position always sent), `mark({kind:
      'circle'|'arrow', x, y, ttl_ms})` (0.5 to 10 s, 3 s by default), `takePointer()` → `{t:"control", by}`.
      The visitor gets `{t:"point", x, y, by}` / `{t:"mark", id, kind, x, y, ttl_ms, by}`. One pointer per
      visitor page (`HelpChannel.group()`, one per page by default): the first to point holds it, the visitor's
      page drops points and marks of the others and tells them `{t:"control", by}` (by null when the holder
      leaves); a staff member told someone else points cannot point until `takePointer()`. A visitor's page
      passes no input-like message (`input`, `mouse`, `key`, `click`, `wheel`, …), and staff take no point,
      mark or screen request from a visitor.
    - `HelpChannel.supports()` → `{screen, view, voice}`: screen needs `VideoEncoder` and `getDisplayMedia`
      (phones have none), view `VideoDecoder`, voice WebCodecs Opus, `AudioContext` and `getUserMedia`. The
      events go through `onState` and leave `handle.state` (the channel's) as it is; closing or reopening ends
      screen and voice. `requestVoice` / `acceptVoice` belong in the person's click (the sound context starts
      there). Echo: the page asks `getUserMedia({audio: {echoCancellation: true}})`; whether a browser cancels
      WebAudio playback differs, so headphones are the safe advice.
    - Tests: `node web/tests/help_media_test.mjs` (fake WebCodecs: frame format, pieces and their order, the
      64 KiB limit, key frames, the frame rate, backlog, consent rules, the pointer's rate and holder, refused
      input, caps); `node web/tests/help_channel_test.mjs` case 7 (a 200 000-byte picture, a point and voice
      through the real core and relay); `node web/tests/help_media_chrome_test.mjs` (Chrome's own VP9 and Opus,
      a canvas as the screen, oscillators as microphones); `cargo test`
      (`binary_media_frames_pass_as_they_are_up_to_the_limit`).
  - **Several staff, one shared side:** one staff member points or controls at a time; the others watch until they
    take over. In the browser each staff member's pair carries their own view of the shared screen (built, above).
  - **The browser as the shared side.** The web core gets a sharer role. The visitor's page captures the chosen
    screen (`getDisplayMedia`), encodes it with WebCodecs (VP9, else VP8) and sends it as video frames of the
    session protocol, together with chat messages and voice (SRM34). The staff side decodes it as it decodes a
    device's screen.
  - **Pointing in a help session:** the staff side sends pointer positions and short marks as a message of their
    own, which the sharer draws over its page or its preview. Input events are never sent to a sharer: a browser
    cannot be controlled, and the sharer refuses them.
  - **Full control: `superremote://help/<request>?code=<join code>`.** The app exchanges the one-time join code
    with the provider for a help grant. It then opens an attended session as the controlled side. The connection
    window shows the provider's name for the staff member and **End**. It is not bound to any owner and accepts no
    other connection through the help grant. Nothing of it stays after the session: no saved password and no
    unattended access. A device that is already bound (SRM18) stays bound to its own owner and is never moved.
  - Controlled platforms are those of SRM1 (macOS, Windows, Linux, Android). On an iPhone or iPad the app can join
    for typing, voice and screen viewing only.
- **Full control as built in the app (2026-12-10, branch `help-app`):**
  - **The link.** `superremote://help/<request>?code=<code>&host=<host>` is read by `help::parse_link`
    (`src/help.rs`): the request and the code are letters, digits, `_` and `-` (code 4–128), the host is a name with
    an optional port and nothing else (no user, path or scheme); the provider is always `https://<host>`. Desktop
    (macOS, Windows, Linux) and Android take it through the app's URI scheme; the app asks the person first
    (**Allow** / **Cancel**, naming the host). On an iPhone or iPad, and in the browser's Flutter build, the app
    says that the device cannot be controlled and that the help goes on in the browser: the native app does not
    join the help channel for typing or voice in this round.
  - **The claim.** On Allow the app asks `GET https://<host>/api/v1/remote-devices/grant-key` (the provider's
    ML-DSA-65 key for grants) and `POST https://<host>/api/v1/remote-help/control/claim {request, code, device_id,
    public_key}` (`device_id` = this device's SuperRemote ID, `public_key` its Ed25519 key in base64, as in
    the registration poll). The answer may be `{grant, staff, host}` at the top or under `data`. The app hands
    `{request, host (the link's), grant_key, grant, staff}` to the process that answers connections (the service's
    IPC on the desktop, `Data::HelpStart`; in-process on Android), which checks the grant itself: signed with that
    key, purpose `help`, this device's ID and key, and the link's request (`grant::admit_help`).
  - **The help session** lives in that process's memory only (`help::Session`): nothing is written, the device's
    registration and binding (SRM18) are not touched, no password is saved and no unattended access is set. It
    waits 10 minutes for a connection, ends with its last connection, or with **End help** before anyone came.
  - **Admission** (`help::decide`, ahead of the device's own rules in `provider::admit_login`): a login with a
    `help` grant signed with the session's key, for this device, its key and the session's request, once per
    grant, for the desktop only (a terminal, file transfer, camera or tunnel login with a help grant is refused).
    It is attended: the connection window asks the person to accept, whatever the approve mode, and names the
    staff member (the grant's `name`) with "Help session · <host>"; its button reads **End**. A help grant of the
    same key for another request is refused; any other grant or login goes to the device's own rules unchanged.
    A file transfer window opened from the session is a login of its own and needs its own grant.
  - **The server** (`server/src/provider.rs`): a device that belongs to nobody is relayed to with a help grant for
    its ID and key, as with a relay ticket (`help_granted`), and the session is reported to the provider with the
    help grant's id. A bound device in a help session is reached and relayed with the help grant as with any grant.
  - **Grant form the app expects from the provider (additive to the grant of §10).** `srg1`, claims as for any
    grant plus `request` = the help request's public id; `purpose` = `help`; `remote_id` / `device_key` = the
    claiming device's ID and key; `device_id` may be 0 (the visitor's device is not one of the provider's devices);
    `sub` / `name` = the staff member (in the claim's own grant: whoever the provider names); lifetime at most 600
    seconds, as every grant.
- **The staff's help list as built in the app (2026-12-10, branch `help-app`):**
  - Signed in with a provider, the app asks `GET /api/v1/remote-help/requests`; only when it answers does the
    desktop rail show **Remote help** and the phone's Superroute dialog a **Help requests** entry. Each request
    reads `request` (or `public_id` / `id`), `visitor_name`, `status`, and `control_ready` (or `claimed`) for the
    visitor's device having claimed. The list is read again every 10 seconds while shown.
  - **Connect** (once claimed) calls `POST …/{request}/join`, then `POST …/{request}/control` for the help grant
    and opens an ordinary desktop session to the grant's `remote_id` (from the answer, else read from the grant)
    with the grant as any session grant. **Message to the visitor** sends `POST …/{request}/messages {id, text}`.
  - Not built: the conversation in the app. The help channel (`web/core/src/help.rs`) is a wasm crate on the
    browser's WebSocket and the join answer's pairs are not used natively; the staff read the conversation and
    the visitor's messages on the provider's page. Reusing the module natively needs a native WebSocket relay leg
    in the app (the help channel's Rust has no browser dependency in its key schedule and frame sealing).
  - **Chat** between browsers goes over the help channel above. In a full-control session in the app it uses
    RustDesk's chat message over the session. The provider keeps the text (for Superroute, as ticket comments, sent
    by each page over HTTPS).

## 4. Access: without an account, or through a sign-in provider

### 4.1 Without signing in (SRM4)

- Every agent shows its device ID. A controller connects with the ID and a password: a one-time code shown on the
  device (changes after each session or on a timer), or a permanent password the device's owner sets for unattended
  use. The person at an attended device accepts or refuses each session.
- No account, no server-side permissions, no audit outside the two devices: the same as RustDesk. A device may turn
  password access off (managed devices usually do, §4.2).
- The connection is still post-quantum (§5): the password only proves the controller to the device; it is never the
  key that protects the session.

### 4.2 Through a sign-in provider (SRM4a)

- **Providers.** A provider is a service SuperRemote signs in to with OAuth / OpenID Connect (authorization code with
  PKCE, as a public client) and then asks for device lists and session grants through the documented provider protocol
  (§8). Superroute is the first provider. A self-hosted SuperRemote server can be a provider of its own for people
  without a business system, and any service implementing the protocol can be one. A person may be signed in to
  several providers at once; each device belongs to at most one provider.
- **Sign-in.** In the browser or the system's web view, with the provider's own two-factor rules. With Superroute, a
  person who has accounts at several clients chooses the account as on Superroute's other apps.
- **Who may connect to a managed device.** A device enrolled with a provider is managed by it. Before a session the
  controller asks that provider for a session grant naming the device; the provider decides by its own rules (for
  Superroute: staff roles, warehouse / site scope, venue-partner grants, contractors refused unless granted) and answers
  a short-lived grant signed with the provider's ML-DSA-65 key. The device accepts the grant only for itself and only
  from its provider. Whether password access (§4.1) stays on for a managed device is the provider's setting.
- **Devices.** Each device has its own ML-DSA-65 key pair, created on the device. Enrolment registers the public key with
  the provider (by a signed-in person, or automatically for devices the provider already manages); the provider lists
  the device under its owner (for Superroute: the client and the site).
- **Attended and unattended.** A managed device is either attended (the person at it accepts each session) or
  unattended (allowed by its owner for named roles, e.g. lockers at night); unattended access may need an approval per
  session.
- **Audit.** The provider records each session it granted: who, which device, when, how long, what was done (file
  transfers, device actions, batch operations), and the recording if one was made.
- **What needs a provider.** Fleet view, device actions, batch operations, audit, recording, shared sessions and
  SuperCam monitoring (§3, §6) come from the provider. Without signing in, SuperRemote is a plain remote desktop.

## 5. Security

- **Transport to SuperRemote's servers.** Connections to SuperRemote's rendezvous and relay servers use TLS 1.3 / QUIC
  with the hybrid key exchange X25519MLKEM768 (rustls), falling back to X25519 only where a platform cannot do
  ML-KEM. (Proposal, not built.)
- **Peer sessions (SRM16).** See §5.1: RustDesk's handshake with ML-KEM-768 added. Kept, not replaced, so that a
  SuperRemote controller still reaches RustDesk devices.
- **Identities.** Devices and providers' session grants are signed with ML-DSA-65. A signed-in controller is
  identified by its provider session; without signing in, by the device password over the post-quantum channel.
- **End to end.** Peer traffic is encrypted end to end; the relay forwards encrypted bytes only.
- **No silent access.** A session on an attended device needs the person at the device to accept it; on a
  customer-facing screen the maintenance overlay says the device is being serviced. Repeated wrong passwords lock
  password access on that device for a while.

### 5.1 The peer key exchange and RustDesk (SRM16)

RustDesk's session handshake: the device sends its identity message (`IdPk`: its ID, a fresh X25519 key, the newest
exchange version it speaks) signed with its Ed25519 key; the controller answers (`PublicKey`) with its own X25519 key
and a random session key sealed to the device's; both key the stream with it.

SuperRemote adds ML-KEM-768 beside it, in the same two messages, under field numbers RustDesk does not use (100):

- The device puts a fresh ML-KEM-768 encapsulation key (`IdPk.pq_kem_pk`) into the signed identity message.
- A SuperRemote controller answers with the ciphertext (`PublicKey.pq_ciphertext`).
- Both sides hash the X25519-sealed key, the ML-KEM shared secret, the encapsulation key and the ciphertext into the
  session key, which then goes through RustDesk's own derivation (one key per direction, bound to the transcript).
  The session stays secret while either X25519 or ML-KEM holds.

What follows for RustDesk:

| Controller | Device | Result |
|---|---|---|
| SuperRemote | SuperRemote | Post-quantum exchange |
| SuperRemote | RustDesk | RustDesk ignores the unknown field and signs no ML-KEM key; the controller runs RustDesk's exchange. Allowed |
| RustDesk | SuperRemote | RustDesk sends no ciphertext; the device refuses the connection |

A SuperRemote device also refuses, for the same reason, a connection that skips the key exchange (RustDesk's
unencrypted fallbacks, direct access by IP address without a key). WebRTC is judged as any transport: with the
exchange it is sQRTC (§5.2), without it (a RustDesk controller) it is refused. Until SuperRemote devices have their own way to prove an identity without a rendezvous
server (SRM7), direct access by IP address to a SuperRemote device does not work.

Not covered yet: the identity that signs the exchange is RustDesk's Ed25519
key, so the session's *secrecy* is post-quantum and its *authentication* is not until ML-DSA-65 device identities
(SRM7); the connection to a rendezvous server is RustDesk's until SuperRemote's servers exist. A session to a
RustDesk device is not post-quantum at all, and the controller's interface says so (the "PQ" mark, §10).

Code: `libs/hbb_common/src/pq_kx.rs` (the exchange and the refusal rule), `src/server.rs` `identity_handshake_as`
(device), `src/client.rs` `secure_connection` (controller); tests in `pq_kx` and `client::kx_tests`.

### 5.2 sQRTC (SRM23)

WebRTC's own key exchange is DTLS. Post-quantum DTLS needs DTLS 1.3 with a hybrid group, which the WebRTC library
used here does not have and browsers are only beginning to offer; and it would be the browser's or the library's
exchange, not one this project controls. sQRTC does not wait for it:

- The WebRTC connection is made as RustDesk makes it (ICE, DTLS, one ordered and reliable data channel), with the
  DTLS certificate bound to the device's signed identity.
- The two handshake messages of §5.1 run over that channel, ML-KEM-768 included.
- From the next message on, every message is sealed with the session key's two direction keys (the derivation of
  §5.1) before it is fragmented, and opened after it is reassembled: a layer inside DTLS. A message that does not
  open ends the stream.
- The session is then secret while X25519, ML-KEM or DTLS holds, and a recording of the DTLS traffic is not opened
  by breaking DTLS's exchange alone.

sQRTC is on by default on every server (RustDesk turns WebRTC off on private servers) and is one of the
transports a connection races, with the TCP, UDP and relay paths, which carry the same post-quantum exchange. The
interface names the transport "sQRTC". With a RustDesk device there is no layer: that session is WebRTC and is
shown as not post-quantum.

Code: `libs/hbb_common/src/webrtc.rs` (`set_post_quantum_key`, the layer in `send_bytes_inner` / `next`),
`Stream::set_post_quantum_key`; tests on a real WebRTC loopback in `webrtc::tests` and `client::kx_tests`.

**STUN (SRM26).** ICE asks a STUN server for the address a device's packets leave its network with. The default
is SuperRemote's own server only, `stun:remote.srsr.ca:3479`, answered by `hbbs` itself (`server/src/stun.rs`:
Binding requests only, XOR-MAPPED-ADDRESS, no state, IPv4 and IPv6 on one socket; `SUPERREMOTE_STUN_PORT`, default
3479 because the host's LiveKit holds 3478; `0` turns it off). Nothing in it is encrypted, on purpose: the answer
is the source address every router on the path already sees; a forged answer can only make a direct path fail
(the session then takes the relay), because ICE's checks are keyed by credentials exchanged over the post-quantum
signalling and the session by sQRTC's own exchange; and the WebRTC library has no STUN over DTLS. The server must
answer before a client with this default is released, or every such client goes through the relay. Other STUN or
TURN servers: option `ice-servers` (a TURN-only list still gets the default STUN first).

### 5.3 The client and the server (built 2026-12-04)

RustDesk's open-source rendezvous server has no key exchange with its clients (the commercial one has): what a
client says to it — its ID, the device it asks for, a grant — travels in the clear, and a grant is enough to open
a session. SuperRemote's server makes the exchange, with ML-KEM-768 in it as between peers:

- On every TCP connection the server speaks first: an X25519 key and an ML-KEM-768 encapsulation key, both signed
  with the server's key, which the client knows. Nothing else is said or heard before the client's answer.
- The client checks the signature, answers with a sealed key and a ciphertext, and both hash the two secrets into
  the stream's keys. A client that answers without the post-quantum part is refused.
- A client talking to a SuperRemote server (the default servers, or the option `server-key-exchange`) sends
  nothing before the exchange, on any of its connections to it: the request for a device, the relay request, the
  device's local address, hole-punch and relay answers. With a RustDesk server, named by a person to reach
  RustDesk devices, the client behaves as RustDesk's.

Everything a client says to a SuperRemote server is under that exchange (product owner, 2026-12-04: "能不能都加密"):

- **A device's registration and presence.** Not over UDP: the server takes no registration there when a provider
  is set. A device registers its key on a TCP connection after the exchange and stays on it; the server keeps it
  open with an empty frame, counts the device as present while it answers, and tells it down that connection when
  a controller asks for it or a relay is wanted. RustDesk's UDP hole punch goes with this: a direct path is
  sQRTC's (ICE) or a TCP punch, and the relay otherwise.
- **The NAT test and the online query** on the second port: the same exchange first.
- **The relay's pairing request.** The relay makes the exchange and is told the pairing number under its keys.
  That is the one message under them: after it the stream carries the session, sealed between the two ends, and
  the client drops the relay's keys.

Not under it: the WebSocket listeners, which have no exchange of their own and are meant to sit behind a TLS
front, never to be exposed without one; and the relay's console, which is what a connection from the relay's own
machine is taken for (so a relay is never tried from its own host by a loopback address).

Code: `libs/hbb_common/src/rendezvous_kx.rs` (the server's side), `key_exchange` / `server_always_exchanges` in
`src/common.rs` (the client's), `handle_listener_inner` and the second listener in
`server/src/rendezvous_server.rs`, `make_pair_` in `server/src/relay_server.rs`. Run for real on one Mac: a device
registered on its encrypted connection, and sessions opened directly and through the relay.

### 5.4 ML-DSA-65 identities (SRM7, built 2026-12-05 on branch `ml-dsa-identity`)

The exchanges of §5.1 and §5.3 keep a session secret; what says whose keys were exchanged was Ed25519 alone.
Each of those signatures now has an ML-DSA-65 one beside it:

- **The key.** Not a second key to keep: its seed is a keyed hash of the seed of the Ed25519 key a device or
  server already has. Working the Ed25519 private scalar out of the public key does not give that seed, so the
  derived key is unknown to whoever can forge Ed25519; and no file, setting or registration is added.
- **The server.** Its offer on every connection carries its ML-DSA-65 key and that key's signature of the signed
  parameters (`KeyExchange.pq_sign_pk`, `pq_signature`). A client that knows the server's pin — a hash of the key:
  built in for the default server (`RS_PQ_PIN`), the option `server-pq-pin` for a server a person names — takes
  the exchange only with both. The server writes its pin beside its key as `id_mldsa65.pin`. Without a pin the
  server is known by its Ed25519 key, as before.
- **The device.** It registers its ML-DSA-65 key with its Ed25519 one (`RegisterPk.pq_sign_pk`, on the encrypted
  connection only), and the server puts it into its word for the device's key (`IdPk.pq_sign_pk`). The device
  signs its identity message of every connection with it (`SignedId.pq_signature`). A controller that reads a
  key in the server's word takes the device only with that signature, and never goes on without a key exchange
  with such a device.
- **Older peers.** All of it rides in fields RustDesk and SuperRemote 0.1.5 ignore. A device that registered no
  key (0.1.5, RustDesk) is known by its Ed25519 key; a 0.1.5 controller ignores the signature; a server from
  before this hands out no key. Nothing is refused for being older.

What makes the chain hold against a forger of Ed25519: the pin (so the server's word comes over a connection
keyed with a key the pinned identity signed), then the key in that word, then the device's signature. Without a
pin the device's signature is still checked, under a server known classically.

Not built: the browser's controller checks neither signature yet (`web/core`); the provider does not know a
device's ML-DSA-65 key (grants and bindings name the Ed25519 one); `RS_PQ_PIN` names the default server's key
since that server runs 0.1.6 (the server first, then the pin into the app — an app built with a pin refuses the
older server; apps from 0.1.7 carry it); the interface does not say whether a session's identities were post-quantum; direct access by IP
address stays off.

Code: `libs/hbb_common/src/pq_sign.rs`, `rendezvous_kx::check_offer_identity`, `server_pq_pin` /
`check_device_pq_identity` in `src/common.rs`, `register_pk` and `get_pk` in `server/src/rendezvous_server.rs`;
tests in `pq_sign`, `rendezvous_kx`, `client::kx_tests` and `common::tests`.

## 6. SuperCam monitoring

- **Cameras.** Live view, playback and a camera wall of SuperCam cameras in the SuperRemote app, through Superroute's
  video APIs and access rules: SuperRemote is one more viewer, it does not reimplement the video system. Beside a
  device's remote view, the cameras that watch that device are offered.
- **Camera hosts.** The computers that run SuperCam are SuperRemote devices too: online state, disk space, recording
  health and SuperCam's own status are shown in the fleet view, a problem raises an alert, and staff can take the host
  over remotely to fix it.

## 7. Architecture

```
controller app (Flutter UI + Rust core)  ── sign-in / grants (optional) ──▶  sign-in providers: Superroute, self-hosted, others
        │                                                                     ▲
        └── rendezvous / relay (self-hosted, PQ TLS) ── peer session ──▶  agent on the device (Rust core + platform layer)
```

- Rust workspace: the forked RustDesk core (with its ID + password access), a `provider` crate (OAuth sign-in, the
  provider protocol: device lists, grants, enrolment, audit events, fleet and camera calls) with Superroute as the
  first provider, a `pq` crate (ML-DSA-65 identities, transport configuration).
- Apps: one Flutter app for controlling (all five platforms) and the agent for each controlled platform.
- Servers: the forked rendezvous and relay servers, self-hosted; accounts and permissions come only from providers,
  never from these servers.

### 7.1 The SuperRemote server and Superroute's clients (SRM17, proposal)

One server program (rendezvous and relay, forked from RustDesk's server, AGPL-3.0, in the public repository). It
knows nothing of accounts by itself; it is told which provider to trust (the provider's address and ML-DSA-65
public key, in its configuration) and enforces what that provider signs. With Superroute as the provider:

- **Enrolment.** A device joins with an enrolment token Superroute signed: the client, the device (for a device
  Superroute already manages, its existing device record) and the device's public key. The server keeps
  device → client. A device ID is given by the server and never changes owner without a new enrolment.
- **Reaching a managed device.** A controller's request for a managed device carries the session grant of §4.2. The
  server checks the signature, the device, the expiry and that the grant is from the device's own provider, with the
  provider's public key and without a call to Superroute per session. Without a valid grant the server neither
  answers where the device is nor relays to it. The device checks the same grant again itself (§4.2): the server is
  a second lock, not the only one.
- **Devices without an account (SRM4).** Served as RustDesk serves them: ID and password. Whether Superroute's hosted
  server takes such devices, or only a self-hosted one does, is an open question (§11).
- **Audit and usage.** The server reports each session's start, end, path (direct or relayed) and relayed volume to
  the provider, per client. It never sees session contents (end to end, §5).
- **RustDesk devices.** Not registered on this server. To reach a RustDesk device the controller uses the RustDesk
  server chosen in its settings, apart from the SuperRemote server.
- **In Superroute.** Device registry, grants, audit pages and the "connect" button on device pages are Superroute's
  (its own design document, not in this repository). Only public keys and public addresses are configured here.

### 7.2 SuperEdge as the controlled side (proposal)

SuperEdge is the agent Superroute's field devices already run (Android; Windows, macOS, Linux and Raspberry Pi). It
is not open source, so it does not contain SuperRemote's core: code linked with the core is AGPL-3.0. They stay two
programs:

- **Ownership (SRM18, settled).** SuperEdge serves the device id on loopback (`127.0.0.1:8765`, every platform).
  SuperRemote reads it (`GET /device-id`) and tells SuperEdge its own SuperRemote ID and public key
  (`POST /superremote` with `{"v":1,"id","public_key","version"}`, every 5 minutes). SuperEdge reports to Superroute,
  in its telemetry, whether SuperRemote is installed and what it announced; Superroute lists the SuperRemote device
  under the client and the customer that own the SuperEdge device. What proves the link is SuperEdge's report over
  its own authenticated channel: any local program can read a device id, so what SuperRemote read by itself proves
  nothing. SuperEdge refuses an announcement that carries an `Origin` header, so a web page cannot make one; another
  program on the same device still can, which gives it nothing beyond that device.
- SuperEdge installs and updates the SuperRemote agent as it updates itself (proposal).
- A session is started over SuperEdge's existing command channel: Superroute tells the device a granted session is
  coming, and the SuperRemote agent, otherwise idle, registers and accepts that one session. A locker is then not
  reachable for remote control except while a granted session is being set up.
- The screen and input are the SuperRemote agent's. On Android this needs the screen-capture consent and an
  accessibility service; on devices where SuperEdge is device owner both are granted without a person at the
  device (SRM10).

## 8. Open source boundary

- Public (AGPL-3.0): the apps, the agents, the rendezvous and relay servers, the provider protocol (documented, so
  anyone can implement a provider) and a reference self-hosted provider.
- Not in this repository: Superroute's servers (accounts, permissions, device registry, audit, video). They are a
  separate program that implements the provider protocol and that the apps talk to over the network.

## 9. Phases (proposal)

1. Controllers on all five platforms; controlled Windows, macOS and Android; ID + password access without signing in;
   the provider protocol with Superroute as provider (sign-in, grants, audit); post-quantum transport and device keys;
   device page "connect" in Superroute; SuperCam cameras and camera hosts.
2. Linux (X11 and Wayland), field-device modes (device owner, maintenance overlay, view-only), batch operations,
   recording.
3. Shared sessions, white label, assisted support, the reference self-hosted provider.

## 10. Built so far

- 2026-12-04 — RustDesk 1.5.3 imported with its history (`upstream-1.5.3`), `hbb_common` vendored with its history
  under `libs/hbb_common` (no submodule). Peer key exchange with ML-KEM-768 and the one-way rule with RustDesk
  (SRM16, §5.1). App icons (`res/branding/generate.py` writes every icon the apps read).
- 2026-12-04 — The app's own name and identifiers: SuperRemote, `ca.superroute.superremote` (macOS and iOS bundle,
  Android application id, Linux application id), organisation `ca.superroute` for the settings directory and the
  macOS service labels, URI scheme `superremote://`. Settings, logs, IPC channels and services are apart from a
  RustDesk on the same computer. Kept as RustDesk's on purpose, to keep upstream merges small: the Rust crate and
  library names (`rustdesk`, `librustdesk`), the Android code namespace, RustDesk's updater (off: SuperRemote is a
  "custom client" in RustDesk's sense, so it never updates itself to a RustDesk release). Not done: Linux packages
  (deb, rpm, the service and desktop files in `res/`), the Windows installer, `build.py`, the CI workflows, links
  to rustdesk.com in the interface.
- 2026-12-04 — The controller shows whether a session is post-quantum: a "PQ" mark on the session tab (blue; orange
  and struck through for a session to a RustDesk device) and a line in the connection text on desktop and mobile.
  The stream records it (`Stream::is_post_quantum`), the interface event `connection_ready` carries `post_quantum`.
- 2026-12-04 — The link to SuperEdge (SRM18): `src/superedge.rs` reads the device id, keeps it in the option
  `superedge-device-id` and announces the SuperRemote ID and public key, for as long as the device service runs.
  SuperEdge's side (the loopback path and the telemetry field) is in SuperEdge's repositories.
- 2026-12-04 — Session grants, the device's side: `libs/hbb_common/src/grant.rs` checks a provider's grant (form
  `srg1.<payload>.<signature>`, ML-DSA-65 over `"superremote-grant-v1\n"` + payload): the signature, the device
  and its key, the purpose (`desktop` or `terminal`), the times, and that a grant opens one session. Tested
  against a grant made by Superroute's own signer (`testdata/superroute_grant.json`, a test key).
- 2026-12-04 — Grants in a connection, and the device's registration (`src/provider.rs`). The login request
  carries a grant (`LoginRequest.provider_grant`, field 100). The device: a valid grant opens the session for that
  account without a password; a grant that does not fit is refused and never falls back to the password; a bound
  device takes a password only where its owner allows it; an unbound device is as RustDesk's. Every device runs
  the registration poll (uid minted once, a proof that it holds its key, the pairing code while unclaimed) and
  keeps what it is told — bound, password access, the provider's grant key — in `SuperRemote_provider.toml`
  beside the settings, not among the options a person at the machine can set. Provider API: option
  `provider-api`, by default Superroute's. Not built: the controller asking the provider for a grant (it needs
  the sign-in), the interface (sign-in, device list, the pairing code on screen), a grant for a reconnecting
  session, and any test of this on two real machines.
- 2026-12-04 — sQRTC (SRM23, §5.2): the post-quantum layer inside WebRTC, the exchange run over WebRTC on both
  sides, on by default, named in the interface. A RustDesk controller over WebRTC is refused as over any transport.
- 2026-12-04 — The provider in the interface (`flutter/lib/common/superroute.dart`). On the desktop home page a
  Superroute block shows this machine's pairing code, or that it is registered; on mobile a Superroute button on
  the connection page. Its dialog: signing in with a Superroute account (`POST /api/v1/user/login`, token in
  ML-DSA-65), the account's machines, registering the machine that shows a pairing code, and opening a session —
  the desktop, a terminal, or a terminal shortcut (a name and a command; "Claude Code" → `claude` by default,
  kept in the local option `provider-terminal-shortcuts`). Opening asks the provider for a grant
  (`…/remote-devices/{id}/grants`) and leaves it where the login request takes it once
  (`provider-grant-<id>`). Checked by the Dart analyzer only: the app was not built or run, no screen of this was
  seen, and nothing was tried against a running Superroute. No screen to edit shortcuts or to change a machine's
  settings yet; a session that reconnects does not ask for a new grant.
- 2026-12-04 — The desktop home redesigned (§3.3, `flutter/lib/desktop/pages/sr_shell.dart`). The app was built
  for macOS arm64 for the first time (Flutter 3.44.9 with the 3.44 source patches, the bridge generated, release
  core) and run: it starts, mints its uid, proves its key and is given a pairing code by a local stand-in for the
  provider. Nobody but the product owner has seen the new home on screen; the session by grant between two
  machines is not run yet (it needs a rendezvous server).
- 2026-12-04 — Run for real on one Mac: the built app as the device, registered on a local rendezvous server
  (RustDesk's open-source one, built unchanged), a local stand-in for the provider that signs grants with
  Superroute's own signer, and the core's client connecting to it (`client::live_login`, run by hand). Seen: the
  two processes agree on the post-quantum key; an unbound device waits for the person at it, as RustDesk; after a
  signed-in account claimed its pairing code the device is bound within one poll and keeps that in
  `SuperRemote_provider.toml`; then a login without a grant is refused ("reached only by signed-in accounts its
  owner allows"), a terminal grant is admitted, the same grant a second time is refused, and a desktop grant for a
  terminal is refused. Not seen: the same through the interface's buttons, a desktop session (it needs the screen
  permission of macOS), sQRTC winning the race (TCP did, both ends being one machine), two machines, a network
  between them, and Superroute itself in place of the stand-in.
- 2026-12-04 — The About pages: SuperRemote 0.1.0 (the product's version; the core keeps the RustDesk version it
  speaks to peers with), superroute.ca, the privacy policy at superroute.ca/privacy, © SuperRoute Inc., "Based on
  RustDesk" with RustDesk's own copyright notice and the licence kept, and a link to this source
  (`flutter/lib/common/about_info.dart`). The app's bundle version is 0.1.0.
- 2026-12-04 — The server's base: RustDesk's open-source rendezvous and relay server vendored with its history
  under `server/` and built against this repository's `libs/hbb_common`. Unchanged in what it does so far.
- 2026-12-04 — The SuperRemote server (§7.1), first part: `server/src/provider.rs`. Told one provider's key
  (`SUPERREMOTE_PROVIDER_KEY`), it takes the binding a device shows when it registers (`srb1`, checked for that ID
  and key, kept in memory until it expires), tells nobody where a bound device is without a grant for it (the
  answer is the one for an ID that does not exist), relays to a bound device only with a grant, and names no
  relay for — and passes no relay answer of — a device that belongs to nobody. Without the key it is RustDesk's
  server. The device shows its binding (`RegisterPk.provider_binding`), the controller its grant
  (`PunchHoleRequest.provider_grant`, `RequestRelay.provider_grant`). Run for real on one Mac with the built app:
  asked without a grant the server answered "ID does not exist", asked with one the session opened. Not built: the
  server reporting sessions to the provider, WebSocket and sQRTC paths through it checked, the relay rule tried
  between two networks, any deployment.
- 2026-12-04 — Deploying the server: `server/deploy/install.sh <tag> <user@host> [ssh port]` builds both binaries
  on this machine for glibc 2.17 (OpenSSL built in; libsodium archived with zig's `ar`), installs them as the
  systemd services `superremote-hbbs` and `superremote-hbbr` (state in `/var/lib/superremote`, settings in
  `/etc/superremote/superremote.env`, `-k _` so that only clients naming the server by its key are served) and
  prints the server's public key. The Linux binaries were run in a Debian 11 container; the script's remote half
  (users, units, systemd) has not been run on any host.
- 2026-12-04 — Two public servers to choose from (product owner: "我们应该可以选择 rustdesk 和我们自己的公用服务器"). The
  app's own server is the default (`remote.srsr.ca`; its key is put in `RS_PUB_KEY` once it is deployed — empty
  until then, and a build with an empty key reaches nothing through it). RustDesk's public server and its key are
  kept by name, and "connect by ID" has the choice SuperRemote | RustDesk: with RustDesk the device is looked for
  as `<id>@rustdesk` on RustDesk's server, as RustDesk's own client would, without the key exchange and the grant
  that SuperRemote's server has. The choice is the connection's: this machine stays registered on its own server.
- 2026-12-04 — The server is deployed (tag `0.1.0`, `remote.srsr.ca`, TCP 21115–21117) and its public key is in
  `RS_PUB_KEY`. Asked from outside with a clean profile: an unknown ID is answered "ID does not exist" under the
  key exchange, and a client naming the server by another key is refused at the exchange.
- 2026-12-05 — ML-DSA-65 identities of servers and devices (SRM7, §5.4), on branch `ml-dsa-identity`: checked by
  the tests named there; not run between two machines, not deployed, the default server's pin not set.
- Next: the same checks in the browser's controller; the session window, settings and dialogs laid out anew.
- 2026-12-06 — No software update check (SRM25), branch `drop-update-check`: `check_software_update` /
  `do_check_software_update` make no request, the Windows automatic update is not started, the settings "Check for
  software update on startup" and "Auto update" are not shown (desktop and mobile). Compiled; app not run.
- 2026-12-06 — STUN on the server (SRM26), branch `own-stun`: `server/src/stun.rs` with the RFC 5769 samples and a
  real socket in its tests; the client's `DEFAULT_ICE_SERVERS` is `stun:remote.srsr.ca:3479`; `webrtc::tests` pass.
  Not deployed: the server goes first (UDP 3479 checked from outside over IPv4 and IPv6), then the client, both in
  0.1.8 with the redesigned interface. `remote.srsr.ca` checked over IPv6 the same day: TCP 21115–21117 open,
  21118 / 21119 closed, `wss://remote.srsr.ca/ws/id` upgrades, as over IPv4.
- 2026-12-08 — Touch gestures on phones (SRM29, §3.3a), branch `mobile-touch`: the scroll mode beside the mouse
  and touch modes in the mobile session's gesture panel. Dart only; `flutter test test/scroll_touch_test.dart`
  passes. Not run on a phone.
- 2026-12-08 — Pop-out window and picture-in-picture in the browser (SRM30, §3.2d), branch `web-popout`:
  `popOut`, `pictureInPicture`, `popIn`, `placeOf`, `onView` and the two capability flags on `DesktopSession`
  in `web/superremote.js`; the core is unchanged and was not rebuilt. `node web/tests/view_window_test.mjs`
  passes in Chrome. Not run with a real device; no page of Superroute's uses it yet.

- 2026-12-09 — The help channel (SRM35, §3.8), branch `help-voice-design`: a help pair per staff member,
  `web/core/src/help.rs` (X25519 + ML-KEM-768, HKDF-SHA256 keyed by the pair secret, key confirmation,
  ChaCha20-Poly1305 frames with counter nonces) and `HelpChannel` in `web/superremote.js`. New core dependencies
  `curve25519-dalek` (already in the tree under `crypto_box`), `hkdf`, `chacha20poly1305`. `cargo test` in
  `web/core` passes; `node web/tests/help_channel_test.mjs` passes against a local `hbbr`. No page uses it yet;
  the relay is unchanged. Not built: the visitor's screen sharing, pointing and voice (phase 2), full control
  through the app (phase 3).

- 2026-12-10 — Voice in a session (SRM34, §3.7) and full control for help sessions with the staff's help list
  (SRM35, §3.8), branch `help-app`: `src/help.rs`, `grant::admit_help` and the `request` claim
  (`libs/hbb_common`), the help-grant relay rule in `server/src/provider.rs`, the device's voice request and Mute
  in the connection, the controller's Accept / Decline and Mute, the help link, the claim, the help session in the
  service, the staff's list and Connect; strings in the 14 languages. `cargo test` passes for `grant` in
  `libs/hbb_common`, for `provider` in `server/` and for `help::` and `provider::` in the app; `cargo check
  --features flutter` and `flutter analyze` (no errors) pass. The app was not built or run: no screen of this was
  seen, no voice was heard, and no help session was tried against a provider; Superroute's side of phase 3 is
  not built yet.
- 2026-12-22 — Shared folders (SRM41, §3.12) built on branch `shared-folders`: the device's side, the share reader as
  third program of the server, the card on "This machine". Tried on one Mac against a stand-in provider, with `hbbs`,
  `hbbr` and the reader: listing, whole and partial reads (40 MB intact), a used, expired or foreign grant, hidden
  files and links leading out, twelve reads at once, a reader that leaves midway, a copy with parts and a change,
  stopping, a device that is away. Not tried: Windows, Linux, the real provider.

Building the core on macOS needs the codec libraries from vcpkg (`VCPKG_ROOT`): `libyuv`, `aom`, `libvpx`, `opus`.

## 11. Open questions

- Several people watching one machine (asked 2026-12-06): capture and encoding already happen once per display
  and the encoded frame is shared by every viewer's connection (`video_service.rs`, `send_video_frame`); what grows
  with the viewers is the device's upload (one copy each) and the picture's quality, which follows the slowest
  viewer. A relay that takes one upload and copies it to each viewer would save the upload; to keep the relay
  blind it needs a group key (the frame sealed once, the key given to each viewer under that viewer's session
  key, renewed when a viewer leaves), for watch-only viewers. Proposal only, not decided: worth it when a
  device's upload is small or many watch at once.

- Does Superroute's hosted server take devices without an account (SRM4), or only enrolled devices, leaving
  account-less use to self-hosted servers?
- Phase 1 order: field devices (lockers, kiosks) first, or office computers first?
- Hosting of the rendezvous and relay servers: Superroute's existing relay hosts, or new ones per region.
- Store distribution: Google Play's rules on accessibility services and Apple's review of a remote-control app;
  whether field devices get the agent outside the stores (device owner).

## Mac builds capture the system's sound, never the microphone

A Mac device sends its sound through ScreenCaptureKit (cargo feature `screencapturekit`, as RustDesk's own
Apple-silicon builds), under the screen recording permission it already has. Built without it, a Mac
device with no input chosen in its settings sent its default input - the microphone - to every desktop
session, which turned the microphone on (found 2026-12-15 in the 0.5.0 test builds; the released 0.2.12
and earlier Mac builds were built the same way). Every Mac build is built with `flutter,screencapturekit`.
On macOS before 13, where ScreenCaptureKit has no sound, RustDesk's fallback to the default input remains.
