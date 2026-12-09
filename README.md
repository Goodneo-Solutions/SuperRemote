# SuperRemote

Remote control for a business's computers and field devices — the whole screen, or one application's window as a
window of its own. Post-quantum encrypted end to end, usable without an account, open source (AGPL-3.0, a fork of
RustDesk).

- **Control from** macOS, Windows (x64, ARM64), Linux (x64, ARM64), Android and iPhone, or from a web page.
- **Control** macOS, Windows, Linux and Android.
- **Without an account** a device is opened with its ID and password. Signing in to a provider — Superroute is one —
  adds the account's machines, permissions per machine and per employee, session grants and session records.

## What it does

- **Single windows.** One window of a Windows or macOS device opens as a window of its own on the controller: that
  application only, also while another window covers it on the device, with the pointer and the keyboard going to
  it alone. A session lists the device's windows and can open them all; each is shown scaled to its local window,
  or at its own size, where resizing the local window resizes the one on the device.
- **Post-quantum throughout.** The peer key exchange adds ML-KEM-768 to X25519; servers and devices prove who they are
  with ML-DSA-65 beside Ed25519; the link between a client and SuperRemote's server is encrypted with the same hybrid
  exchange. The session tab shows whether a session is post-quantum. A RustDesk client cannot control a SuperRemote
  device; SuperRemote can control RustDesk devices (those sessions are marked as not post-quantum).
- **sQRTC.** WebRTC with SuperRemote's post-quantum layer inside it: devices connect peer-to-peer where the networks
  allow and through the encrypted relay where they do not. Public addresses are learned from SuperRemote's own STUN
  server; other STUN / TURN servers can be set.
- **Link check.** A session measures its own connection — the path, the delay and how much it varies, and both
  ends' NAT type and public IPv6 — and says what would allow a direct connection when it is relayed.
- **Its own server**, the default (`remote.srsr.ca`, IPv4 and IPv6). RustDesk's public server can be chosen per
  connection for RustDesk devices.
- **Machines first.** The account's machines as cards, a page for this machine, connecting by ID on a page of its
  own; one look on the desktop and on phones.
- **Terminal shortcuts.** A machine's terminal menu runs a named command on opening, for example `claude`.
- **Drives in every direction.** A device's files as a drive of the controlling computer, a folder of the controller
  as a drive of the device, and a computer's files in a phone's Files app — without a driver, for as long as the
  session lasts.
- **On phones.** Besides mouse mode and touch mode, a scroll mode: one finger scrolls with a glide, a long press
  drags, two fingers zoom and move the view.
- **In the browser.** Terminal and desktop sessions from a web page, with the same post-quantum exchange; a session
  can leave the page for a window of its own or one that stays on top; devices on RustDesk's network too.
- **Nothing sent to third parties.** No update check (new versions come from the stores and the Superroute download
  center), no RustDesk account or address book.

## Repository

- `src/`, `libs/` — the Rust core; `flutter/` — the app; `web/` — the browser library; `server/` — the rendezvous and
  relay server with its deploy script.
- `docs/DESIGN.md` — decisions (SRM…), how each part works, what is built; `CHANGELOG.md` — releases.

## License

AGPL-3.0, as the RustDesk code it is based on (RustDesk's notice is kept on the About page). Sign-in providers (such
as Superroute's servers) are separate programs that implement the documented provider protocol; they are not part of
this repository.

## Thanks

Single-window sessions, the link check, the scroll mode on phones and the browser's pop-out window follow ideas of
[OpenUU](https://github.com/onekb/OpenUU) (MIT). No code of it is used; its apps are native and built differently.
