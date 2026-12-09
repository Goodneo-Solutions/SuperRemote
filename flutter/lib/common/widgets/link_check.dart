// SuperRemote: the link check of an open session (docs/DESIGN.md §3.5) — how the session
// reaches the device, the delay and how steady it is, and both ends' NAT type and IPv6. The
// core measures (src/link_check.rs); this is the dialog.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/link_report.dart';
import 'package:flutter_hbb/common/sr_style.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';

/// Checks waiting for their report, by session.
final Map<String, Completer<LinkReport>> _waiting = {};

/// The core's `link_check` event.
void onLinkCheckReport(SessionID sessionId, String? report) {
  _waiting.remove(sessionId.toString())?.complete(LinkReport.parse(report ?? ''));
}

Future<LinkReport> _run(SessionID sessionId) {
  final key = sessionId.toString();
  final running = _waiting[key];
  if (running != null) return running.future;
  final c = Completer<LinkReport>();
  _waiting[key] = c;
  bind.sessionLinkCheck(sessionId: sessionId);
  // The run takes about five seconds. A session that ended meanwhile sends no report.
  return c.future.timeout(const Duration(seconds: 15), onTimeout: () {
    _waiting.remove(key);
    return const LinkReport();
  });
}

String _nat(int t) => translate(t == kNatCone
    ? 'Cone NAT'
    : t == kNatSymmetric
        ? 'Symmetric NAT'
        : 'Not known');

String _ms(double v) => '${v.toStringAsFixed(v < 10 ? 1 : 0)} ms';

void showLinkCheckDialog(FFI ffi) {
  final sessionId = ffi.sessionId;
  LinkReport? report;
  var started = false;

  ffi.dialogManager.show((setState, close, context) {
    void run() {
      setState(() => report = null);
      _run(sessionId).then((r) {
        try {
          setState(() => report = r);
        } catch (_) {
          // The dialog was closed before the report came.
        }
      });
    }

    if (!started) {
      started = true;
      WidgetsBinding.instance.addPostFrameCallback((_) => run());
    }

    Widget row(String label, String value) => Padding(
          padding: const EdgeInsets.symmetric(vertical: 4),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(
                  flex: 5,
                  child: Text(translate(label),
                      style: TextStyle(fontSize: 13, color: srMuted(context)))),
              const SizedBox(width: 12),
              Expanded(
                  flex: 7,
                  child: Text(value,
                      style: const TextStyle(
                          fontSize: 13, fontWeight: FontWeight.w600))),
            ],
          ),
        );

    Widget section(String title) => Padding(
          padding: const EdgeInsets.only(top: 12, bottom: 2),
          child: Text(translate(title), style: srSectionStyle),
        );

    final direct = ffi.ffiModel.direct == true;
    final path = getConnectionText(ffi.ffiModel.secure == true, direct,
        ffi.ffiModel.cachedPeerData.streamType,
        postQuantum: ffi.ffiModel.cachedPeerData.postQuantum);

    List<Widget> body() {
      final r = report;
      if (r == null) {
        return [
          const SizedBox(height: 8),
          Row(children: [
            const SizedBox(
                width: 18,
                height: 18,
                child: CircularProgressIndicator(strokeWidth: 2)),
            const SizedBox(width: 12),
            Expanded(child: Text(translate('link-check-running'))),
          ]),
          const SizedBox(height: 8),
        ];
      }
      if (!r.supported) {
        return [
          row('Path', path),
          const SizedBox(height: 8),
          SrNotice(translate('link-check-unsupported')),
        ];
      }
      final rating = r.rating;
      final advice = r.advice(direct);
      return [
        SrNotice(
          translate(rating == LinkRating.good
              ? 'link-check-good'
              : rating == LinkRating.fair
                  ? 'link-check-fair'
                  : 'link-check-poor'),
          icon: rating == LinkRating.good
              ? Icons.check_circle_outline_rounded
              : Icons.info_outline_rounded,
          color: rating == LinkRating.good
              ? SrColors.online
              : rating == LinkRating.fair
                  ? SrColors.orange
                  : SrColors.danger,
        ),
        section('Connection'),
        row('Path', path),
        row('Delay',
            '${_ms(r.avgMs)}  (${_ms(r.minMs)} – ${_ms(r.maxMs)})'),
        row('Delay variation', _ms(r.jitterMs)),
        row('Late or missing answers', '${r.late} / ${r.sent}'),
        section('This device'),
        row('NAT type', _nat(r.myNat)),
        row('Public IPv6', translate(r.myIpv6 ? 'Found' : 'Not found')),
        section('Remote device'),
        row('NAT type', _nat(r.peerNat)),
        row('Public IPv6', translate(r.peerIpv6 ? 'Found' : 'Not found')),
        if (advice != null) ...[
          const SizedBox(height: 12),
          SrNotice(translate(advice), color: srAccent(context)),
        ],
      ];
    }

    return CustomAlertDialog(
      title: SrDialogTitle(Icons.network_check_rounded, translate('Link check')),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: body(),
      ),
      actions: [
        dialogButton('Check again', onPressed: report == null ? null : run),
        dialogButton('Close', onPressed: close, isOutline: true),
      ],
      onCancel: close,
    );
  });
}
