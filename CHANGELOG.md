# 0.6.11

## Shared folders

- **Share a folder of a computer**: "This machine" shows Shared folders on a Mac, Windows or Linux computer that is registered with an account taking shared folders. Choose a folder, name the share, and stop it there at any time.
- **Reading only**: the account's administrators decide who reads a shared folder. Nobody can change anything in it. Hidden and system files, links leading out of the folder and SuperRemote's own settings are never shown.
- **Read from the computer or from a copy**: as the account's administrators set it, files are read from the computer itself, or a copy is kept on the server and brought up to date after each change.

## Server

- **Share reader**: the server installs a third program that reads shared folders for the sign-in provider. It runs apart from the rendezvous and relay servers and does not affect connections.

# 0.6.0

## Updates

- **Updates itself**: SuperRemote installed from the Superroute download center installs new versions by itself on Mac, Windows and Linux. It looks for a new version a minute after it starts and then every six hours, downloads it in the background and installs it only while no session is open; when a session is open it tries again half an hour later. Copies from the App Store and Google Play are updated by their stores.
- **Only genuine versions**: a new version is installed only when the list of versions carries both of Superroute's signatures (Ed25519 and the post-quantum ML-DSA-65), the downloaded file matches the list, and the installer is signed by Superroute (Developer ID on Mac, Authenticode on Windows). An older version is never installed.
- **Can be turned off**: Settings → Security → "Install new versions automatically when no session is open", on by default. Turned off, the app still shows that a new version is available.
- **Android**: the app from the download center shows when a new version is available and opens its download.
- **Nothing sent**: looking for a new version reads one public file; nothing about the machine is sent.

# 0.5.6

## Private network

- **Reaches the services of a Windows computer**: Windows puts the private network in its Private networks, as a home network, so its firewall lets through what it allows on private networks, such as SSH. Before, Windows kept it among public networks and refused those connections.

# 0.5.5

## Private network

- **Starts again**: a private network between two computers connects again; in 0.5.0 to 0.5.2 the remote computer did not answer and the tunnel window kept waiting for it.

# 0.5.2

## Release

- **0.5.0 on every platform**: 0.5.0 as released on every platform, Linux included. Read 0.5.0 below for what changed.

## Private network

- **Linux**: a Linux computer asks for the administrator password when a private network starts, as Mac and Windows do.

# 0.5.1

## Release

- **0.5.0 on every platform**: 0.5.0 as released on every platform, the Android and iOS apps included. Read 0.5.0 below for what changed.

# 0.5.0

## Windows of a remote desktop

- **Drag a window out**: in a desktop session, drag a window of the remote machine by its title bar past the edge of the picture and it opens as a window of its own; drop it back on the desktop to put it back. Works with Mac and Windows machines. Where the picture reaches the edge of the screen, holding the window at that edge for half a second does the same.
- **No second sign-in**: a window dragged out or opened from the window list joins the desktop session it came from, without asking for the password or an acceptance again.

## Machines on the same network

- **On this network**: the machines page shows the machines found on the local network, searched again every half minute and with a refresh button. Each card has the full menu: files, terminal, camera, tunnel, drives, favourites and more.
- **Own switch**: each machine decides whether machines on its network may find it, in its settings and on This machine.

## Remote debugging

- **SSH in one step**: the tunnel window opens an SSH session to the remote machine through the encrypted connection, without a desktop session, and offers ready-made mappings for common debugging ports.
- **Reverse mappings**: a port of the remote machine can reach a service on this computer.
- **Private network**: two computers (Mac, Windows, Linux) can be joined in a private network of their own over the session, as if on one local network. On Windows the network driver is installed with the app.

## Privacy

- **No microphone on a controlled Mac**: a Mac that someone connects to sends the sound it plays instead of turning on its microphone.

## Fixes and improvements

- **Upstream improvements**: security, screen capture, keyboard and stability fixes from the upstream project, among them authentication of local connections on Linux and Windows, clipboard access only after a session is accepted, a camera view for Mac machines and resizable address book panels.
- **About**: the About page shows the right version numbers.

# 0.2.12

## Settings

- **Permanent password on macOS**: setting the permanent password no longer fails after the unlock PIN was set while the service is installed. Settings changed with administrator rights stay readable by the app, so options and trusted devices are saved again as well.

# 0.2.11

## Remote help

- **Full control from a staff app**: a staff app such as SuperAssist can open SuperRemote with a link to take full control of a help request. SuperRemote asks to sign in to the help provider first, and refuses a link of another provider.
- **A phone's shared screen in the browser**: the staff help page shows the screen a visitor shares from a phone, which is sent in H.264.

# 0.2.10

## Remote help

- **Full control without a second acceptance**: when the visitor asked for full control and opened SuperRemote with the one-time link, the staff member's connection starts at once. The connection window still names the staff member and shows End at all times.
- **Connect again**: a connection the staff member's browser loses can be opened again for two minutes after it closed.
- **The same link again**: opening the help link a second time on the same device no longer says the code is not valid.
- **Browser waits for acceptance**: the browser's controller in Superroute waits while the person at a device decides on a session, instead of ending it.

## Devices

- **Desktop button**: the Desktop button of a device card is an icon, so a narrow card no longer wraps it.

# 0.2.9

## Remote help

- **Help from a website**: a visitor on a website that offers remote help can be joined by the site's support staff, typing with each other and sending files over a post-quantum encrypted channel.
- **Screen and pointing**: when staff ask, the visitor may share their screen; staff can point and draw circles and arrows on it. The visitor's computer is never operated from a shared screen.
- **Full control**: the visitor may allow full control by opening SuperRemote with a one-time link. The app names the staff member, shows End at all times, and keeps nothing after the help session ends. Not on iPhone or iPad.
- **Help requests in the app**: staff signed in with a provider that offers remote help see its open requests and connect once the visitor allows full control.

## Voice

- **Voice in a session**: either side of a session may ask to talk by voice, in the app and in the browser. Voice starts only after the other side accepts, can be muted and ended at any time, and is never accepted automatically.

# 0.2.8

## Single windows

- **One window on a phone**: during a session on a phone, the device's open windows can be listed and one of them shown by itself in place of the whole desktop, fitted to the phone's screen. Back to the whole desktop at any time from the toolbar.
- **One window in the browser**: the browser's controller in Superroute lists the device's windows and opens each in a browser window of its own, with a session of its own.

# 0.2.7

## Languages

- **The app in 14 languages**: the texts added by SuperRemote (connect by ID, Superroute sign-in, My machines, Map drive, Link check, single windows, scroll mode and the RustDesk account) are now in German, Spanish, French, Italian, Dutch, Portuguese, Serbian, Hungarian, Polish, Slovak and Czech too. Before, they were shown in English in those languages.
- **Chinese texts reviewed**: wrong and awkward wording in simplified and traditional Chinese fixed, for example hole punching is now called 穿透, and the same thing is called by the same name everywhere.

## Account

- **RustDesk account named correctly**: the RustDesk account's entry, sign-in button and notes said "SuperRemote account" in 0.2.6. They now say RustDesk account.

# 0.2.6

## Account

- **Sign in to a RustDesk account**: RustDesk's public server lets only signed-in accounts connect to its devices, and the app had no place to sign in. Connect by ID shows the account and a sign-in button when the RustDesk network is chosen, and Settings has a RustDesk account entry. The sign-in uses Google, GitHub or Microsoft at RustDesk, and is used only for devices on RustDesk's network.
- **Account name only to RustDesk devices**: the RustDesk account's name and picture are shown to devices on RustDesk's network only.

# 0.2.5

## Account

- **RustDesk account on iPhone and iPad**: signing in to a RustDesk account opens the provider's page inside the app and closes it when the sign-in is done. Before, the app stopped waiting while the page was open in Safari, and the sign-in rarely finished.
- **More time to sign in**: a sign-in at the provider may take up to ten minutes instead of three.

# 0.2.2

## Android

- **Android app**: versions 0.2.0 and 0.2.1 could not be built for Android. This version is available for Android with everything those versions added.

# 0.2.1

## Single windows

- **Installed Windows devices**: a Windows device that runs as a service now offers its windows too. The windows are listed and captured in the signed-in person's session; with nobody signed in, none are offered.
- **A window that closes or changes size on a Windows device**: its session no longer keeps retrying the capture.

# 0.2.0

## Single windows

- **One window of a computer as a window of its own**: a desktop session lists the windows of a Windows or macOS device, and each can be opened by itself. The window shows that application only, also while another window covers it on the device, and takes the pointer and the keyboard for that window alone.
- **A button for the list**: the session bar has a Windows button beside the control menu, where the entry is too.
- **Open all**: the list opens every window it shows that is not minimized, each in its own window, at most twelve at once.
- **Scaled or at its own size**: a window is shown scaled to its local window by default. At its own size, resizing the local window resizes the window on the device.
- **Where**: the controller is the desktop app. Phones and the browser do not open single windows yet. The device needs Windows 10 1903 or macOS 12.3, or later.

## Connections

- **Link check**: a session's menu measures its own connection: the path, the delay and how much it varies, answers that came late, and the NAT type and public IPv6 of both ends, with one line on what allows a direct connection when the session is relayed. The device needs 0.2.0.

## Mobile

- **Scroll mode**: a third touch mode beside mouse mode and touch mode. One finger scrolls the content with a glide, a long press then a move drags, two fingers zoom and move the view, three fingers show the keyboard or the session bar.

## Browser

- **Pop-out and picture-in-picture**: the browser library can move a desktop session's view into a browser window of its own, or into a window that stays on top, and back, without reconnecting.

# 0.1.10

## Drives

- **Share a folder with a device**: a folder of this computer or phone can be offered to the device being reached, which shows it as a drive of its own, read and write or read only. The folder is taken back from the same menu, and goes away when the session ends.
- **Phones and tablets**: the files of a computer are reached from an Android phone in the system's Files app, under SuperRemote, and read and written there without being copied to the phone. An Android device's shared folder can be mapped as a drive on a computer.
- **Without an account**: Map drive and Share a folder are in the menu of every device under "Recent and saved devices", and use the password remembered for the device.

## Fixes

- **Mapped drive left idle**: a mapped drive no longer disconnects after half a minute without use.
- **Windows closing during a session**: the Windows application no longer closes by itself a few seconds after a remote session opens. The Windows downloads of 0.1.10 were replaced on 2026-12-08 with builds that carry this fix.

# 0.1.9

## Account

- **Stay signed in**: the Superroute sign-in has a "Stay signed in" box, ticked by default. Unticked, the sign-in ends when the app is closed and nothing of it is kept on the machine.

## Mobile

- **Pairing code on This device**: a phone or tablet shows its Superroute pairing code, or that it is registered, as the desktop does, so it can be registered with an account.

# 0.1.8

## Interface

- **New look on every screen**: the desktop and mobile apps share one design — the account's machines as cards, connecting by ID on a page of its own, settings in sections with cards, and session windows, file transfer, terminal, port forwarding, chat and the connection window in the same colours.
- **Clearer empty lists**: a list without machines says so in one plain line.

## Connections

- **sQRTC peer-to-peer**: the WebRTC switch is named for what it does, with a note, and its ICE servers (STUN / TURN) can be set beneath it.
- **SuperRemote's own STUN server**: public addresses are learned from SuperRemote's server (IPv4 and IPv6) instead of public STUN servers of other companies.

## Privacy

- **No update check**: the app no longer asks an outside service for new versions and never updates itself to a RustDesk build. New versions come from the app stores and the Superroute download center.

## Fixes

- **Session toolbar on computers with several displays**: the toolbar of a session with a computer that has two or more displays was drawn as a grey bar; it shows its buttons again.
- **Connection window**: the permission tiles and the Accept / Cancel buttons fit in the window.
- **Port forwarding**: the page no longer turns grey when it opens.

# 0.1.7

## Security

- **Server identity built in**: the app knows the post-quantum identity key of the SuperRemote server and takes that server only with its ML-DSA-65 signature.

## Server

- **No update check**: the server no longer contacts an outside version service. It made that request once a day and logged an error at each start.

## iOS

- **Privacy manifests**: the photo picker and device information components are updated to versions that include their privacy manifests, as the App Store requires.

# 0.1.6

## Security

- **Post-quantum identities**: servers and devices now prove who they are with ML-DSA-65 beside Ed25519. An app or a page that holds the pin of its server's key takes that server only with its ML-DSA-65 signature, and a device whose key the server holds must sign with it.
- **Relay tickets**: a device that belongs to nobody is relayed only for a controller that shows a ticket of the server's sign-in provider. The ticket lets that one controller through and nobody else.

## Browser

- **Devices on RustDesk's network**: the browser library reaches devices on RustDesk's public network, with the RustDesk account sign-in made in the page. Such sessions use RustDesk's key exchange and are reported as not post-quantum.
- **Connect with ID and password**: the browser library opens a device with its ID and password. A wrong password is asked for again on the same connection.
- **Verified sessions**: a session reports when both the server and the device proved their post-quantum identity keys.
- **Clear refusal**: a browser that may not be relayed to a device is told so at once.

## Server

- **Devices that allow their password**: a device whose owner allows access with ID and password is found and relayed without a session grant.
- **Password switch**: a device registers again as soon as its owner turns access with ID and password on or off.

# 0.1.5

First release of the SuperRemote app.

## Apps

- **Platforms**: Android, iPhone, macOS, Windows (x64 and ARM64) and Linux (x64 and ARM64, `.deb`).
- **Own name everywhere**: the Linux package, the Windows executable, the Android service notification and the settings pages carry SuperRemote's name, site and privacy page. The credit to the upstream project is on the About page.
- **No upstream account or address book**: machines come from the Superroute sign-in; connecting by ID works without signing in.
- **Version**: `--version` prints the product version.

## Remote control

- **A device's files as a drive**: the files of a controlled device can be opened as a drive on the controlling computer.
- **Desktop in the browser**: several displays at once, each on its own canvas; Control and Command change places between a Mac and another system; pointer moves follow the window's frames.
- **Screen capture errors**: when the screen cannot be captured, the app says why and whether screen recording is permitted.

## Security

- **Post-quantum key exchange**: TLS prefers a post-quantum hybrid key exchange.

# 0.1.2

## Remote control

- **Terminal and desktop in the browser**: a device can be controlled from a web page, with a grant from the provider for each session.

# 0.1.1

## Security

- **Server WebSocket ports**: closed to everything outside the host.

# 0.1.0

## Remote control

- **Two public servers**: SuperRemote's own, the default, and RustDesk's for RustDesk devices, chosen on the Connect by ID page.
