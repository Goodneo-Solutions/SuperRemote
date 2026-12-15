# Third-party components distributed with SuperRemote

SuperRemote is licensed under AGPL-3.0 (see `LICENCE`). Its source dependencies are listed in
`Cargo.lock`, `flutter/pubspec.lock` and the SBOM published with each release. This file lists
components that are distributed with the installers as separate, unmodified files under terms
of their own.

## Wintun (Windows installers only)

- File: `wintun.dll`, with its licence as `wintun-LICENSE.txt` in the same folder.
- Version 0.14.1, from <https://www.wintun.net/>. Copyright WireGuard LLC.
- Licence: WireGuard LLC's "Prebuilt Binaries License". The library is distributed unmodified,
  alongside SuperRemote, which uses it only through the API of `wintun.h`. Its source code is
  published by its authors at <https://git.zx2c4.com/wintun/> under GPL-2.0.
- Use: the virtual network interface of a private network between two computers. It is loaded
  only when a person makes such a network; every other function works without it.
- SuperRemote is not endorsed by WireGuard LLC, the WireGuard project or the Wintun project.
