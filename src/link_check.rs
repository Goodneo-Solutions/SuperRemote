//! The link check (DESIGN.md 3.5): how good the connection of an open session is.
//!
//! The controller sends a short run of probes on the session's own connection - the path the
//! picture and the input travel, whatever it is: direct, sQRTC or the relay - and the device
//! sends each one back. From the answers come the delay, how much it varies, and how many
//! answers came late or not at all. The device adds what it knows of its own network (NAT
//! type, a public IPv6 address), so both ends can be compared.
//!
//! The connection is a reliable stream, so a lost packet is resent beneath us and shows as a
//! late answer, never as a missing one within the wait; the report says "late or missing" and
//! does not call it packet loss.

use base::message_proto::{LinkProbe, Message};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Probes of one run.
pub const PROBES: u32 = 20;
/// Between two probes.
pub const INTERVAL: Duration = Duration::from_millis(150);
/// How long the run waits for answers after its last probe.
pub const WAIT: Duration = Duration::from_millis(1500);
/// An answer slower than this counts as late.
pub const LATE_MS: f64 = 1000.0;

#[derive(Default)]
struct Run {
    /// Round trips in milliseconds, by probe number.
    rtt: HashMap<u32, f64>,
    nat_type: i32,
    ipv6: bool,
}

lazy_static::lazy_static! {
    static ref RUNS: Mutex<HashMap<u64, (Instant, Run)>> = Default::default();
}

/// What one run found. Serialised for the interface as it is.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Report {
    /// False when the device answered no probe at all: it does not know the check.
    pub supported: bool,
    pub sent: u32,
    pub answered: u32,
    /// Answers that came late, or not within the wait.
    pub late: u32,
    pub min_ms: f64,
    pub avg_ms: f64,
    pub max_ms: f64,
    /// Mean difference between one round trip and the next.
    pub jitter_ms: f64,
    pub peer_nat: i32,
    pub peer_ipv6: bool,
    pub my_nat: i32,
    pub my_ipv6: bool,
}

/// Starts a run and returns its number.
pub fn begin() -> u64 {
    let run = loop {
        let r: u64 = hbb_common::rand::random();
        if r != 0 {
            break r;
        }
    };
    let mut runs = RUNS.lock().unwrap();
    // A run whose session went away before it ended is not kept.
    runs.retain(|_, (started, _)| started.elapsed() < Duration::from_secs(60));
    runs.insert(run, (Instant::now(), Run::default()));
    run
}

fn now_us(started: Instant) -> i64 {
    started.elapsed().as_micros() as i64
}

/// The probe `seq` of `run`, stamped now.
pub fn probe(run: u64, seq: u32) -> Option<Message> {
    let started = RUNS.lock().unwrap().get(&run)?.0;
    let mut msg = Message::new();
    msg.set_link_probe(LinkProbe {
        run,
        seq,
        sent_us: now_us(started),
        ..Default::default()
    });
    Some(msg)
}

/// The device's answer to a probe.
pub fn answer(p: LinkProbe, nat_type: i32, ipv6: bool) -> Message {
    let mut msg = Message::new();
    msg.set_link_probe(LinkProbe {
        reply: true,
        nat_type,
        ipv6,
        ..p
    });
    msg
}

/// An answer arrived at the controller.
pub fn on_reply(p: &LinkProbe) {
    if !p.reply {
        return;
    }
    let mut runs = RUNS.lock().unwrap();
    let Some((started, run)) = runs.get_mut(&p.run) else {
        return;
    };
    let rtt = (now_us(*started) - p.sent_us) as f64 / 1000.0;
    if rtt < 0.0 || p.seq >= PROBES {
        return;
    }
    // The first answer to a probe counts; a peer cannot improve it by answering again.
    run.rtt.entry(p.seq).or_insert(rtt);
    run.nat_type = p.nat_type;
    run.ipv6 = p.ipv6;
}

/// Ends a run and reports it.
pub fn end(run: u64, sent: u32, my_nat: i32, my_ipv6: bool) -> Report {
    let run = RUNS
        .lock()
        .unwrap()
        .remove(&run)
        .map(|x| x.1)
        .unwrap_or_default();
    let mut seqs: Vec<u32> = run.rtt.keys().copied().collect();
    seqs.sort_unstable();
    let rtts: Vec<f64> = seqs.iter().map(|s| run.rtt[s]).collect();
    report(&rtts, sent, run.nat_type, run.ipv6, my_nat, my_ipv6)
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// The figures of a run from its round trips, in the order the probes were sent.
pub fn report(
    rtts: &[f64],
    sent: u32,
    peer_nat: i32,
    peer_ipv6: bool,
    my_nat: i32,
    my_ipv6: bool,
) -> Report {
    let answered = rtts.len() as u32;
    let mut r = Report {
        supported: answered > 0,
        sent,
        answered,
        late: sent.saturating_sub(answered) + rtts.iter().filter(|x| **x > LATE_MS).count() as u32,
        peer_nat,
        peer_ipv6,
        my_nat,
        my_ipv6,
        ..Default::default()
    };
    if answered == 0 {
        // Nothing was measured, so nothing is called late either.
        r.late = 0;
        return r;
    }
    r.min_ms = round1(rtts.iter().copied().fold(f64::INFINITY, f64::min));
    r.max_ms = round1(rtts.iter().copied().fold(0.0, f64::max));
    r.avg_ms = round1(rtts.iter().sum::<f64>() / rtts.len() as f64);
    if rtts.len() > 1 {
        let d: f64 = rtts.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
        r.jitter_ms = round1(d / (rtts.len() - 1) as f64);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_of_a_steady_link() {
        let r = report(&[10.0, 12.0, 10.0, 12.0], 4, 1, true, 2, false);
        assert!(r.supported);
        assert_eq!((r.sent, r.answered, r.late), (4, 4, 0));
        assert_eq!((r.min_ms, r.avg_ms, r.max_ms, r.jitter_ms), (10.0, 11.0, 12.0, 2.0));
        assert_eq!((r.peer_nat, r.peer_ipv6, r.my_nat, r.my_ipv6), (1, true, 2, false));
    }

    #[test]
    fn late_and_missing_answers_are_counted_together() {
        let r = report(&[20.0, 1500.0, 20.0], 5, 0, false, 0, false);
        assert_eq!(r.late, 3); // two never came, one came after a second
        assert_eq!(r.max_ms, 1500.0);
    }

    #[test]
    fn a_device_that_never_answers_is_not_supported() {
        let r = report(&[], 20, 0, false, 1, true);
        assert!(!r.supported);
        assert_eq!((r.answered, r.late), (0, 0));
        assert_eq!(r.avg_ms, 0.0);
    }

    #[test]
    fn a_run_collects_its_own_answers_only() {
        let run = begin();
        let msg = probe(run, 0).unwrap();
        let p = msg.link_probe().clone();
        assert!(!p.reply);
        // An unanswered probe (no reply flag) and another run's answer change nothing.
        on_reply(&p);
        let other = LinkProbe { run: run.wrapping_add(1), reply: true, ..p.clone() };
        on_reply(&other);
        let back = answer(p, 2, true);
        on_reply(back.link_probe());
        on_reply(back.link_probe());
        // A probe number outside the run is dropped.
        let mut far = back.link_probe().clone();
        far.seq = PROBES;
        on_reply(&far);
        let r = end(run, 2, 1, false);
        assert_eq!((r.sent, r.answered, r.late), (2, 1, 1));
        assert_eq!((r.peer_nat, r.peer_ipv6), (2, true));
        assert!(RUNS.lock().unwrap().get(&run).is_none());
        assert!(probe(run, 1).is_none());
    }
}
