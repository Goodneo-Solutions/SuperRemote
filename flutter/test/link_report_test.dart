import 'package:flutter_hbb/common/link_report.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('reads the core report', () {
    final r = LinkReport.parse(
        '{"supported":true,"sent":20,"answered":19,"late":1,"min_ms":8.1,'
        '"avg_ms":12.5,"max_ms":40.0,"jitter_ms":3.2,"peer_nat":2,'
        '"peer_ipv6":true,"my_nat":1,"my_ipv6":false}');
    expect(r.supported, true);
    expect([r.sent, r.answered, r.late], [20, 19, 1]);
    expect([r.minMs, r.avgMs, r.maxMs, r.jitterMs], [8.1, 12.5, 40.0, 3.2]);
    expect([r.peerNat, r.myNat], [kNatSymmetric, kNatCone]);
    expect([r.peerIpv6, r.myIpv6], [true, false]);
  });

  test('an unreadable report is a device that did not answer', () {
    expect(LinkReport.parse('').supported, false);
    expect(LinkReport.parse('[]').supported, false);
  });

  test('rating', () {
    LinkReport r(double avg, double jitter, int late) => LinkReport(
        supported: true, sent: 20, answered: 20, late: late, avgMs: avg, jitterMs: jitter);
    expect(r(30, 5, 0).rating, LinkRating.good);
    expect(r(60, 20, 0).rating, LinkRating.good);
    expect(r(30, 5, 1).rating, LinkRating.fair);
    expect(r(120, 5, 0).rating, LinkRating.fair);
    expect(r(30, 30, 0).rating, LinkRating.fair);
    expect(r(30, 5, 4).rating, LinkRating.fair);
    expect(r(30, 5, 5).rating, LinkRating.poor);
    expect(r(201, 5, 0).rating, LinkRating.poor);
    expect(r(30, 61, 0).rating, LinkRating.poor);
  });

  test('advice only for a relayed session', () {
    const both = LinkReport(myNat: kNatSymmetric, peerNat: kNatSymmetric);
    const one = LinkReport(myNat: kNatCone, peerNat: kNatSymmetric);
    expect(both.advice(true), null);
    expect(both.advice(false), 'link-advice-relay-symmetric');
    expect(one.advice(false), 'link-advice-relay');
  });
}
