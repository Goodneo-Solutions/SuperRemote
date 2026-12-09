// SuperRemote: what a link check found (docs/DESIGN.md §3.5), and how it is rated. No widgets
// here, so the rules are tested on their own.

import 'dart:convert';

enum LinkRating { good, fair, poor }

/// The rendezvous NAT types.
const int kNatUnknown = 0;
const int kNatCone = 1;
const int kNatSymmetric = 2;

class LinkReport {
  final bool supported;
  final int sent;
  final int answered;
  final int late;
  final double minMs;
  final double avgMs;
  final double maxMs;
  final double jitterMs;
  final int peerNat;
  final bool peerIpv6;
  final int myNat;
  final bool myIpv6;

  const LinkReport({
    this.supported = false,
    this.sent = 0,
    this.answered = 0,
    this.late = 0,
    this.minMs = 0,
    this.avgMs = 0,
    this.maxMs = 0,
    this.jitterMs = 0,
    this.peerNat = kNatUnknown,
    this.peerIpv6 = false,
    this.myNat = kNatUnknown,
    this.myIpv6 = false,
  });

  /// The core's report. Anything unreadable is a report of a device that did not answer.
  static LinkReport parse(String json) {
    try {
      final m = jsonDecode(json) as Map<String, dynamic>;
      double d(String k) => (m[k] as num?)?.toDouble() ?? 0;
      int i(String k) => (m[k] as num?)?.toInt() ?? 0;
      return LinkReport(
        supported: m['supported'] == true,
        sent: i('sent'),
        answered: i('answered'),
        late: i('late'),
        minMs: d('min_ms'),
        avgMs: d('avg_ms'),
        maxMs: d('max_ms'),
        jitterMs: d('jitter_ms'),
        peerNat: i('peer_nat'),
        peerIpv6: m['peer_ipv6'] == true,
        myNat: i('my_nat'),
        myIpv6: m['my_ipv6'] == true,
      );
    } catch (_) {
      return const LinkReport();
    }
  }

  /// Good: a delay nobody notices. Poor: slow, unsteady, or more than a fifth of the answers
  /// late. Fair: the rest.
  LinkRating get rating {
    if (avgMs > 200 || jitterMs > 60 || late * 5 > sent) return LinkRating.poor;
    if (avgMs <= 60 && jitterMs <= 20 && late == 0) return LinkRating.good;
    return LinkRating.fair;
  }

  /// The text key of the advice for a session on this path, or null when there is none to
  /// give: a direct session needs none.
  String? advice(bool direct) {
    if (direct) return null;
    if (myNat == kNatSymmetric && peerNat == kNatSymmetric) {
      return 'link-advice-relay-symmetric';
    }
    return 'link-advice-relay';
  }
}
