// SuperRemote: what the About pages say.

// The product's version is not kept here: it is the core's (`bind.mainGetVersion()`, one
// number with the installers and the tag). The RustDesk release the core is built on is
// `bind.mainGetRustdeskVersion()` - the version peers are told, which is not the product's.

/// The About line that names the RustDesk release, or null where it is not known.
String? basedOnRustDeskLine(String label, String rustDeskVersion) {
  final v = rustDeskVersion.trim();
  return v.isEmpty ? null : '$label $v';
}
const String kSuperRemoteWebsite = 'https://superroute.ca';
const String kSuperRemoteWebsiteLabel = 'superroute.ca';
const String kSuperRemotePrivacyUrl = 'https://superroute.ca/privacy';
const String kSuperRemoteCopyrightHolder = 'SuperRoute Inc.';
const String kSuperRemoteSourceUrl =
    'https://github.com/Goodneo-Solutions/SuperRemote';

/// RustDesk's own notice. The licence (AGPL-3.0) has it kept.
const String kRustDeskCopyrightHolder = 'Purslane Tech Pte. Ltd.';
