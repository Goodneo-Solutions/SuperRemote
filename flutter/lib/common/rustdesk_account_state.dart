// SuperRemote: what the app shows of the RustDesk account it is signed in to. The account is used
// only for RustDesk's public network (`<id>@rustdesk`); the rest of the upstream account (address
// book, groups, notes) stays off. Pure, so it can be tested without the core.

import 'dart:convert';

class RustDeskAccountState {
  /// A token is stored: the core sends it with a session on RustDesk's network.
  final bool signedIn;

  /// The account's display name, else its user name; empty if the server gave neither.
  final String name;

  const RustDeskAccountState({required this.signedIn, required this.name});

  static const RustDeskAccountState signedOut =
      RustDeskAccountState(signedIn: false, name: '');

  /// From the local options `access_token` and `user_info` as the sign-in stores them. Signed
  /// in is the token alone: the name may be missing or unreadable, the token is what counts.
  factory RustDeskAccountState.fromLocal(String accessToken, String userInfo) {
    if (accessToken.trim().isEmpty) return signedOut;
    return RustDeskAccountState(signedIn: true, name: nameOf(userInfo));
  }

  static String nameOf(String userInfo) {
    if (userInfo.trim().isEmpty) return '';
    try {
      final info = jsonDecode(userInfo);
      if (info is! Map) return '';
      final display = (info['display_name'] ?? '').toString().trim();
      if (display.isNotEmpty) return display;
      return (info['name'] ?? '').toString().trim();
    } catch (_) {
      return '';
    }
  }

  @override
  bool operator ==(Object other) =>
      other is RustDeskAccountState &&
      other.signedIn == signedIn &&
      other.name == name;

  @override
  int get hashCode => Object.hash(signedIn, name);
}
