# SuperRemote

Remote control for Superroute's machines and field devices: control from macOS, Windows, Linux, Android and iOS;
control macOS, Windows, Linux and Android. Built on a fork of RustDesk (AGPL-3.0). Works without an account (device ID
and password); signing in to a provider — Superroute is one — adds device lists, permissions, audit, device-fleet
operations and SuperCam monitoring. Post-quantum transport and device identities throughout.

Status: design draft (docs/DESIGN.md). Nothing is built yet.

License: AGPL-3.0, as the RustDesk code it is based on. Sign-in providers (such as Superroute's servers) are separate
programs that implement the documented provider protocol; they are not part of this repository.
