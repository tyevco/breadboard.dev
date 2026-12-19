//! The inspector's kernel view (ADR-017 D6): a probe that publishes the
//! kernel's net values and the run's expectations at every exchange.
//!
//! It never adds a boundary (`next_sample_time` is `None`), it runs after
//! the exchange's records are written, and it never returns an error or
//! panics: every lock recovers a poisoned mutex, no index is unchecked, and
//! an internal problem becomes a line of [`KernelView::problems`] that the
//! snapshot serves. The lock is held for the copies only.

use std::io;
use std::sync::{Arc, Mutex};

use bbcore::probe::NetSampler;
use bbcore::{NetValues, PinSignal, Probe, Time};

use super::expect::{self, Expectation};

/// At most this many problem lines are kept (each problem is recorded
/// once; the cap bounds a cell that could otherwise grow every exchange).
const MAX_PROBLEMS: usize = 32;

#[derive(Clone, Debug, Default)]
pub struct KernelView {
    /// Exchanges published (a long-poll and consistency key, D10; it is
    /// deterministic, so it is in the snapshot body too).
    pub gen: u64,
    pub prev: Time,
    /// `t_a`.
    pub now: Time,
    /// By `InspectMap::kernel_nets`.
    pub values: Vec<Option<PinSignal>>,
    pub expect: Vec<Expectation>,
    pub ended: bool,
    /// Internal problems the probe met (D6); it never returns an error.
    pub problems: Vec<String>,
}

/// The probe passed to `Scheduler::run`, last. A copy of the cell's handle
/// and the sorted list of kernel nets it copies.
pub struct InspectProbe {
    cell: Arc<Mutex<KernelView>>,
    nets: Vec<String>,
    /// The run has assertions (so `expect::read` giving none is a problem
    /// to show, not an empty list to hide).
    have_asserts: bool,
    /// Problems found so far, each once.
    problems: Vec<String>,
    /// Kernel nets already reported missing (by index).
    missing: Vec<bool>,
}

impl InspectProbe {
    pub(super) fn new(cell: Arc<Mutex<KernelView>>, nets: Vec<String>, have_asserts: bool) -> Self {
        let n = nets.len();
        {
            let mut g = cell.lock().unwrap_or_else(|e| e.into_inner());
            if g.values.len() != n {
                g.values = vec![None; n];
            }
        }
        InspectProbe {
            cell,
            nets,
            have_asserts,
            problems: Vec::new(),
            missing: vec![false; n],
        }
    }

    fn problem(&mut self, p: String) {
        if self.problems.len() < MAX_PROBLEMS && !self.problems.contains(&p) {
            self.problems.push(p);
        }
    }

    /// One publication: the exchange's time, the values of the probe's
    /// kernel nets copied in place, the expectations.
    fn publish(&mut self, prev: Time, now: Time, nets: &NetValues, e: Option<Vec<Expectation>>) {
        // Problems first, outside the lock.
        for (i, n) in self.nets.iter().enumerate() {
            if !nets.contains_key(n) && !self.missing.get(i).copied().unwrap_or(true) {
                if let Some(m) = self.missing.get_mut(i) {
                    *m = true;
                }
                let p = format!("kernel net {n} has no value at {now} (shown without one)");
                if self.problems.len() < MAX_PROBLEMS && !self.problems.contains(&p) {
                    self.problems.push(p);
                }
            }
        }
        if self.have_asserts && e.is_none() {
            self.problem(expect::NOT_READABLE.to_string());
        }
        let mut g = self.cell.lock().unwrap_or_else(|e| e.into_inner());
        g.gen = g.gen.wrapping_add(1);
        g.prev = prev;
        g.now = now;
        if g.values.len() != self.nets.len() {
            g.values = vec![None; self.nets.len()];
        }
        for (slot, n) in g.values.iter_mut().zip(&self.nets) {
            *slot = nets.get(n).copied();
        }
        match e {
            Some(e) => g.expect = e,
            None => g.expect.clear(),
        }
        if g.problems.len() != self.problems.len() {
            g.problems.clone_from(&self.problems);
        }
    }
}

impl Probe for InspectProbe {
    fn next_sample_time(&self, _now: Time) -> Option<Time> {
        None
    }

    /// The scheduler calls `on_window`; this is the trait's fallback,
    /// without expectations.
    fn on_boundary(&mut self, prev: Time, now: Time, nets: &NetValues) -> io::Result<()> {
        self.publish(prev, now, nets, None);
        Ok(())
    }

    fn on_window(
        &mut self,
        prev: Time,
        now: Time,
        nets: &NetValues,
        sampler: &dyn NetSampler,
    ) -> io::Result<()> {
        let e = expect::read(sampler, now, nets);
        self.publish(prev, now, nets, e);
        Ok(())
    }

    /// The run has ended (normally or not): the view says so. Never fails.
    fn finish(&mut self) -> io::Result<()> {
        let mut g = self.cell.lock().unwrap_or_else(|e| e.into_inner());
        g.ended = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bbcore::Level;

    struct NoSampler;
    impl NetSampler for NoSampler {
        fn sample(&self, _net: &str, _t: Time) -> Option<PinSignal> {
            None
        }
    }

    /// ADR-017 D6: one publication per exchange, the values in the probe's
    /// order, `None` for a missing net (recorded once as a problem), the
    /// assertions' absence shown, and never an error or a boundary.
    #[test]
    fn publishes_every_exchange_and_never_fails() {
        let cell = Arc::new(Mutex::new(KernelView::default()));
        let nets = vec!["#inspect:vled".to_string(), "U10.P0.06".to_string()];
        let mut p = InspectProbe::new(cell.clone(), nets, true);
        assert_eq!(p.next_sample_time(Time::ZERO), None);
        let mut v = NetValues::new();
        v.insert("#inspect:vled".into(), PinSignal::analog(2.5));
        p.on_window(Time::ZERO, Time::ZERO, &v, &NoSampler).unwrap();
        {
            let g = cell.lock().unwrap();
            assert_eq!(g.gen, 1);
            assert_eq!(g.values, vec![Some(PinSignal::analog(2.5)), None]);
            assert_eq!(g.problems.len(), 2, "{:?}", g.problems);
            assert!(g.problems[0].contains("U10.P0.06"));
            assert_eq!(g.problems[1], expect::NOT_READABLE);
        }
        v.insert(
            "U10.P0.06".into(),
            PinSignal::digital(Level::High, Time::from_us(5)),
        );
        p.on_window(Time::ZERO, Time::from_us(10), &v, &NoSampler)
            .unwrap();
        p.on_window(
            Time::from_us(10),
            Time::from_us(20),
            &NetValues::new(),
            &NoSampler,
        )
        .unwrap();
        p.finish().unwrap();
        let g = cell.lock().unwrap();
        assert_eq!(
            (g.gen, g.prev, g.now),
            (3, Time::from_us(10), Time::from_us(20))
        );
        assert_eq!(g.values, vec![None, None]);
        assert!(g.ended);
        // Each problem once: the second net went missing again, not newly.
        assert_eq!(g.problems.len(), 3, "{:?}", g.problems);
    }
}
