# SuperRemote

Remote control for Superroute's machines and field devices: control from macOS, Windows, Linux, Android and iOS;
control macOS, Windows, Linux and Android. Built on a fork of RustDesk (AGPL-3.0). Works without an account (device ID
and password); signing in to a provider — Superroute is one — adds device lists, permissions, audit, device-fleet
operations and SuperCam monitoring. Post-quantum transport and device identities throughout.

Status: early development (docs/DESIGN.md §10). The fork of RustDesk 1.5.3 is in place with the post-quantum peer key
exchange: SuperRemote can control RustDesk devices, and a RustDesk client cannot control a SuperRemote device. The
app has its own name and identifiers, and the controller shows whether a session is post-quantum. Packaging and
SuperRemote's own server are not built yet.

License: AGPL-3.0, as the RustDesk code it is based on. Sign-in providers (such as Superroute's servers) are separate
programs that implement the documented provider protocol; they are not part of this repository.
