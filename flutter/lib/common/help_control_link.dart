// SuperRemote: the `superremote://help-control/<request>?host=<provider host>` link a staff app
// (SuperAssist) opens for full control of a help request. Kept apart from the app so it is tested alone.

/// The request of a `superremote://help-control/<request>?host=<provider host>` link and its host,
/// or null when the link is not one.
({String request, String host})? parseHelpControlLink(String link) {
  final Uri uri;
  try {
    uri = Uri.parse(link);
  } catch (_) {
    return null;
  }
  if (uri.authority != 'help-control') return null;
  final segments = uri.pathSegments.where((s) => s.isNotEmpty).toList();
  if (segments.length != 1 || !RegExp(r'^rh_[a-z0-9]{24}$').hasMatch(segments.first)) {
    return null;
  }
  final host = (uri.queryParameters['host'] ?? '').trim().toLowerCase();
  if (host.isEmpty) return null;
  return (request: segments.first, host: host);
}

/// Whether [host] (a link's `host`, possibly with a port) names the provider at [api].
bool helpControlHostMatches(String host, String api) {
  final Uri base;
  try {
    base = Uri.parse(api);
  } catch (_) {
    return false;
  }
  final own = base.hasPort ? '${base.host}:${base.port}' : base.host;
  final want = host.toLowerCase();
  return want == base.host.toLowerCase() || want == own.toLowerCase();
}
