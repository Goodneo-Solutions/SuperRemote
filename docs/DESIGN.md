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

- **Transport.** Every connection (to the rendezvous and relay servers and between peers) uses TLS 1.3 / QUIC with the
  hybrid key exchange X25519MLKEM768 (rustls), falling back to X25519 only where a platform cannot do ML-KEM.
  RustDesk's own NaCl handshake is replaced, not kept beside it: SuperRemote talks only to its own servers.
- **Identities.** Devices and providers' session grants are signed with ML-DSA-65. A signed-in controller is
  identified by its provider session; without signing in, by the device password over the post-quantum channel.
- **End to end.** Peer traffic is encrypted end to end; the relay forwards encrypted bytes only.
- **No silent access.** A session on an attended device needs the person at the device to accept it; on a
  customer-facing screen the maintenance overlay says the device is being serviced. Repeated wrong passwords lock
  password access on that device for a while.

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

## 10. Open questions

- Phase 1 order: field devices (lockers, kiosks) first, or office computers first?
- Hosting of the rendezvous and relay servers: Superroute's existing relay hosts, or new ones per region.
- Store distribution: Google Play's rules on accessibility services and Apple's review of a remote-control app;
  whether field devices get the agent outside the stores (device owner).
