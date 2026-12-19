//! `BB_PROFILE` for the ngspice engine (Phase A measurements; stderr only).
//!
//! Two halves: [`NgSolverProfile`] lives in the shared `State` and is
//! written by the solver thread's callbacks; [`NgKernelProfile`] lives in
//! the engine and is written on the kernel thread. Both are `None` when
//! profiling is off. Nothing here changes a step: the clamp's attribution
//! ([`State::clamp_terms`], [`cause_of`]) recomputes, as a pure function,
//! which term [`State::clamp`] used, and its result goes only into a
//! counter.

use std::time::{Duration, Instant};

use bbcore::profile::{Acc, Hist, Out};

use super::{grant_tolerance_s, next_lattice_s, point_fs, ulp, State, CORNER_MIN_S};

/// What set the step that produced an accepted point (bb's clamp, or
/// ngspice itself when the clamp left the step alone).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cause {
    /// The first point (no step was clamped before it).
    Initial,
    /// ngspice's step was TMAX and the clamp left it.
    NgTmax,
    /// ngspice's step was shorter than TMAX (truncation error or its own
    /// breakpoint) and the clamp left it.
    NgShort,
    /// Cut to the grant end.
    CutTarget,
    /// Cut to the next (solver) lattice point.
    CutLattice,
    /// Cut to an input ramp's corner.
    CutRamp,
    /// Cut to a bench table's corner.
    CutTable,
    /// Stretched onto the grant end (ADR-015 Amendment 4).
    SnapTarget,
    /// Stretched onto the lattice point.
    SnapLattice,
}

pub(crate) const CAUSES: [(Cause, &str); 9] = [
    (Cause::Initial, "initial"),
    (Cause::NgTmax, "ng_tmax"),
    (Cause::NgShort, "ng_short"),
    (Cause::CutTarget, "cut_target"),
    (Cause::CutLattice, "cut_lattice"),
    (Cause::CutRamp, "cut_ramp"),
    (Cause::CutTable, "cut_table"),
    (Cause::SnapTarget, "snap_target"),
    (Cause::SnapLattice, "snap_lattice"),
];

/// Where an accepted point lies.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Pos {
    /// At the grant end (where the solver parks).
    GrantEnd,
    /// On a lattice point `kL` (not a grant end).
    Lattice,
    /// On an input ramp's or a table's corner.
    Corner,
    /// Anywhere else.
    Free,
}

const POSITIONS: [(Pos, &str); 4] = [
    (Pos::GrantEnd, "grant_end"),
    (Pos::Lattice, "lattice"),
    (Pos::Corner, "corner"),
    (Pos::Free, "free"),
];

/// What limited the step ngspice handed to the clamp, against its own
/// uncapped proposal (the `loc == 1, redostep == 0` callback's `delta`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NgLim {
    /// The truncation-error proposal itself.
    Trunc,
    /// TMAX capped the proposal.
    Tmax,
    /// Shorter than the proposal and not TMAX: a breakpoint cut.
    Bkpt,
    /// A retry after a rejected step.
    Retry,
    /// No proposal was seen at this point.
    Unknown,
}

const NGLIMS: [(NgLim, &str); 5] = [
    (NgLim::Trunc, "trunc"),
    (NgLim::Tmax, "tmax"),
    (NgLim::Bkpt, "ngbkpt"),
    (NgLim::Retry, "retry"),
    (NgLim::Unknown, "unknown"),
];

fn idx<T: PartialEq + Copy>(table: &[(T, &str)], v: T) -> usize {
    table.iter().position(|(c, _)| *c == v).expect("in table")
}

/// The terms of [`State::clamp`] at `time`, read exactly as it reads them.
pub(crate) struct ClampTerms {
    pub(crate) target: f64,
    pub(crate) lattice: Option<f64>,
    pub(crate) ramp: Option<f64>,
    pub(crate) table: Option<f64>,
}

impl State {
    /// The clamp's terms at `time` (a pure read, profiling only).
    pub(crate) fn clamp_terms(&self, time: f64) -> ClampTerms {
        ClampTerms {
            target: self.target_s,
            lattice: next_lattice_s(time, self.solver_lattice_fs),
            ramp: self
                .corners
                .iter()
                .find(|&&c| c > time + CORNER_MIN_S)
                .copied(),
            table: self
                .tables
                .values()
                .filter_map(|t| t.next_corner(time))
                .reduce(f64::min),
        }
    }

    /// Whether `time` is on an input ramp's or a table's corner.
    pub(crate) fn on_corner(&self, time: f64) -> bool {
        let near = |c: f64| (c - time).abs() <= grant_tolerance_s(c);
        if self.corners.iter().any(|&c| near(c)) {
            return true;
        }
        self.tables.values().any(|t| {
            let tol = grant_tolerance_s(time);
            let i = t.t_s.partition_point(|&x| x < time - tol);
            t.t_s.get(i).is_some_and(|&c| near(c))
        })
    }
}

/// Which term the clamp used to turn ngspice's step `d0` into `d1`.
pub(crate) fn cause_of(t: &ClampTerms, d0: f64, d1: f64, t_max_s: f64) -> Cause {
    if d1 == d0 {
        if d0 >= t_max_s * (1.0 - 1e-9) {
            Cause::NgTmax
        } else {
            Cause::NgShort
        }
    } else if d1 < d0 {
        // A cut to the smallest term (ties: target, lattice, ramp, table).
        let terms = [
            (Some(t.target), Cause::CutTarget),
            (t.lattice, Cause::CutLattice),
            (t.ramp, Cause::CutRamp),
            (t.table, Cause::CutTable),
        ];
        let mut best: Option<(f64, Cause)> = None;
        for (v, c) in terms {
            if let Some(v) = v {
                if best.is_none_or(|(b, _)| v < b) {
                    best = Some((v, c));
                }
            }
        }
        best.map_or(Cause::CutTarget, |(_, c)| c)
    } else if t.lattice.is_none_or(|l| t.target <= l) {
        Cause::SnapTarget
    } else {
        Cause::SnapLattice
    }
}

/// The step in flight: what the clamp did at its start.
#[derive(Clone, Copy, Debug)]
struct Pending {
    cause: Cause,
    ng: NgLim,
    from: f64,
    d1: f64,
    /// ngspice's uncapped proposal for this step, if seen.
    proposal: Option<f64>,
    after_reject: bool,
}

/// The solver thread's counters.
pub(crate) struct NgSolverProfile {
    pub(crate) t_max_s: f64,
    lattice_fs: u64,
    pending: Option<Pending>,
    /// The last proposal: `(time, newdelta)`.
    proposal: Option<(f64, f64)>,
    pts: [[u64; 4]; 9],
    solver_ns: [Acc; 9],
    moved: u64,
    after_reject: u64,
    pub(crate) optran_cb: u64,
    rej_nonconv: u64,
    rej_trunc: u64,
    rej_by_cause: [u64; 9],
    /// ngspice limiter x cause, accepted steps.
    lim: [[u64; 9]; 5],
    forced: u64,
    forced_by_cause: [u64; 9],
    no_proposal: u64,
    /// Headroom `proposal / h`: <= 1, (1, 1.5], (1.5, 2), 2, > 2.
    rho: [u64; 5],
    cell: Option<u64>,
    cell_n: u64,
    cell_quiet: bool,
    per_cell: Hist,
    stretch: u64,
    stretches: Hist,
    grant_n: u64,
    per_grant: Hist,
    pub(crate) busy: Acc,
    pub(crate) release_latency: Acc,
    pub(crate) return_latency: Acc,
    pub(crate) park_wait: Acc,
    pub(crate) bg_waits: u64,
    pub(crate) kernel_waits: u64,
    pub(crate) park_notifies: u64,
    pub(crate) grant_notifies: u64,
    pub(crate) posted_at: Option<Instant>,
    pub(crate) parked_at: Option<Instant>,
    pub(crate) woke_at: Option<Instant>,
    /// The end of the last `loc == 0` callback: the start of the step.
    pub(crate) step_t0: Option<Instant>,
    pub(crate) callback: Acc,
    pub(crate) read_vectors: Acc,
    pub(crate) until_step: Acc,
    pub(crate) set_bkpt: u64,
    pub(crate) vsrc_calls: u64,
    pub(crate) isrc_calls: u64,
    pub(crate) proposals: u64,
}

impl NgSolverProfile {
    pub(crate) fn new(t_max_s: f64, lattice_fs: u64) -> NgSolverProfile {
        NgSolverProfile {
            t_max_s,
            lattice_fs,
            pending: None,
            proposal: None,
            pts: [[0; 4]; 9],
            solver_ns: [Acc::default(); 9],
            moved: 0,
            after_reject: 0,
            optran_cb: 0,
            rej_nonconv: 0,
            rej_trunc: 0,
            rej_by_cause: [0; 9],
            lim: [[0; 9]; 5],
            forced: 0,
            forced_by_cause: [0; 9],
            no_proposal: 0,
            rho: [0; 5],
            cell: None,
            cell_n: 0,
            cell_quiet: false,
            per_cell: Hist::default(),
            stretch: 0,
            stretches: Hist::default(),
            grant_n: 0,
            per_grant: Hist::default(),
            busy: Acc::default(),
            release_latency: Acc::default(),
            return_latency: Acc::default(),
            park_wait: Acc::default(),
            bg_waits: 0,
            kernel_waits: 0,
            park_notifies: 0,
            grant_notifies: 0,
            posted_at: None,
            parked_at: None,
            woke_at: None,
            step_t0: None,
            callback: Acc::default(),
            read_vectors: Acc::default(),
            until_step: Acc::default(),
            set_bkpt: 0,
            vsrc_calls: 0,
            isrc_calls: 0,
            proposals: 0,
        }
    }

    /// `loc == 1, redostep == 0`: the point at `time` is accepted and
    /// `delta` is ngspice's uncapped proposal for the next step.
    pub(crate) fn on_proposal(&mut self, time: f64, delta: f64) {
        self.proposals += 1;
        self.proposal = Some((time, delta));
    }

    /// The clamp at `time` turned `d0` into `d1` (`terms` read before it).
    pub(crate) fn on_clamp(
        &mut self,
        time: f64,
        terms: &ClampTerms,
        d0: f64,
        d1: f64,
        after_reject: bool,
    ) {
        let cause = cause_of(terms, d0, d1, self.t_max_s);
        // A retry starts from the same accepted point as the rejected step,
        // so it keeps that step's proposal (the rejection callback's `time`
        // need not carry the accepted point's bits: seen once in E1, at a
        // grant end).
        let proposal = if after_reject {
            self.pending.and_then(|p| p.proposal)
        } else {
            self.proposal
                .filter(|(t, _)| t.to_bits() == time.to_bits())
                .map(|(_, d)| d)
        };
        let ng = if after_reject {
            NgLim::Retry
        } else {
            match proposal {
                None => NgLim::Unknown,
                Some(nd) if d0 == nd => NgLim::Trunc,
                Some(nd)
                    if d0 < nd
                        && (d0 - self.t_max_s).abs()
                            <= (self.t_max_s * 1e-9).max(4.0 * ulp(self.t_max_s)) =>
                {
                    NgLim::Tmax
                }
                Some(_) => NgLim::Bkpt,
            }
        };
        self.pending = Some(Pending {
            cause,
            ng,
            from: time,
            d1,
            proposal,
            after_reject,
        });
    }

    /// A step was rejected: `delta` as ngspice set it (before the clamp),
    /// `olddelta` the rejected step. Called before the retry's
    /// [`NgSolverProfile::on_clamp`], which replaces the pending step.
    pub(crate) fn on_reject(&mut self, delta: f64, olddelta: f64) {
        if delta == olddelta * 0.125 {
            self.rej_nonconv += 1;
        } else {
            self.rej_trunc += 1;
        }
        let c = self.pending.map_or(Cause::Initial, |p| p.cause);
        self.rej_by_cause[idx(&CAUSES, c)] += 1;
    }

    /// The point at `time` was accepted, at `pos`; `cb0` is the callback's
    /// entry (Full mode).
    pub(crate) fn on_accept(&mut self, time: f64, pos: Pos, cb0: Option<Instant>) {
        let pending = self.pending.take();
        let cause = pending.map_or(Cause::Initial, |p| p.cause);
        let ci = idx(&CAUSES, cause);
        self.pts[ci][idx(&POSITIONS, pos)] += 1;
        let mut quiet = false;
        if let Some(p) = pending {
            if (p.from + p.d1 - time).abs() > grant_tolerance_s(time) {
                self.moved += 1;
            }
            if p.after_reject {
                self.after_reject += 1;
            }
            self.lim[idx(&NGLIMS, p.ng)][ci] += 1;
            let h = time - p.from;
            match p.proposal {
                Some(nd) if h > 0.0 => {
                    let rho = nd / h;
                    let k = if rho <= 1.0 {
                        0
                    } else if rho <= 1.5 {
                        1
                    } else if (rho - 2.0).abs() <= 1e-6 {
                        3
                    } else if rho < 2.0 {
                        2
                    } else {
                        4
                    };
                    self.rho[k] += 1;
                    let forced = h < nd
                        && (matches!(
                            cause,
                            Cause::CutTarget
                                | Cause::CutLattice
                                | Cause::SnapTarget
                                | Cause::SnapLattice
                        ) || p.ng == NgLim::Tmax);
                    if forced {
                        self.forced += 1;
                        self.forced_by_cause[ci] += 1;
                    }
                    quiet = forced && k == 3 && matches!(pos, Pos::GrantEnd | Pos::Lattice);
                }
                _ => self.no_proposal += 1,
            }
        }
        if let (Some(c0), Some(s0)) = (cb0, self.step_t0) {
            self.solver_ns[ci].add(c0.saturating_duration_since(s0));
        }
        // Points per lattice cell (the watchdog's cell rule) and the quiet
        // stretches.
        let cell = if self.lattice_fs == 0 {
            0
        } else {
            point_fs(time, self.lattice_fs).div_ceil(self.lattice_fs)
        };
        if self.cell != Some(cell) {
            if let Some(old) = self.cell {
                self.close_cell(cell.saturating_sub(old).saturating_sub(1));
            }
            self.cell = Some(cell);
            self.cell_n = 0;
        }
        self.cell_n += 1;
        self.cell_quiet = quiet;
        self.grant_n += 1;
    }

    /// Close the open cell, then `empty` cells without a point.
    fn close_cell(&mut self, empty: u64) {
        self.per_cell.add(self.cell_n);
        if self.cell_n == 1 && self.cell_quiet {
            self.stretch += 1;
        } else {
            self.end_stretch();
        }
        if empty > 0 {
            self.per_cell.add_n(0, empty);
            self.end_stretch();
        }
    }

    fn end_stretch(&mut self) {
        if self.stretch > 0 {
            self.stretches.add(self.stretch);
            self.stretch = 0;
        }
    }

    /// The solver parked: the grant's points.
    pub(crate) fn on_park(&mut self) {
        self.per_grant.add(self.grant_n);
        self.grant_n = 0;
    }

    /// Flush the open cell, stretch and grant.
    fn finish(&mut self) {
        if self.cell.is_some() {
            self.close_cell(0);
            self.cell = None;
        }
        self.end_stretch();
        if self.grant_n > 0 {
            self.on_park();
        }
    }

    pub(crate) fn print(&mut self, o: &mut Out) {
        self.finish();
        let total: u64 = self.pts.iter().flatten().sum();
        o.u("points.total", total);
        for (ci, (_, cn)) in CAUSES.iter().enumerate() {
            o.u(&format!("points.{cn}"), self.pts[ci].iter().sum::<u64>());
            for (pi, (_, pn)) in POSITIONS.iter().enumerate() {
                o.u(&format!("points.{cn}.{pn}"), self.pts[ci][pi]);
            }
        }
        for (pi, (_, pn)) in POSITIONS.iter().enumerate() {
            o.u(
                &format!("points.at.{pn}"),
                self.pts.iter().map(|r| r[pi]).sum::<u64>(),
            );
        }
        o.u("points.moved", self.moved);
        o.u("points.after_reject", self.after_reject);
        o.u("optran_callbacks", self.optran_cb);
        if self.solver_ns.iter().any(|a| a.n > 0) {
            for (ci, (_, cn)) in CAUSES.iter().enumerate() {
                o.acc(&format!("solver.{cn}"), &self.solver_ns[ci]);
            }
            o.u(
                "solver.all.ns",
                self.solver_ns.iter().map(|a| a.ns).sum::<u128>(),
            );
        }
        o.u("rejected.nonconv", self.rej_nonconv);
        o.u("rejected.trunc", self.rej_trunc);
        for (ci, (_, cn)) in CAUSES.iter().enumerate() {
            o.u(&format!("rejected.by.{cn}"), self.rej_by_cause[ci]);
        }
        // Design (3): ngspice's limiter x bb's clamp, the forced share, the
        // headroom and the quiet stretches.
        o.u("steps.proposals", self.proposals);
        o.u("steps.no_proposal", self.no_proposal);
        for (li, (_, ln)) in NGLIMS.iter().enumerate() {
            o.u(&format!("steps.ng.{ln}"), self.lim[li].iter().sum::<u64>());
            for (ci, (_, cn)) in CAUSES.iter().enumerate() {
                if self.lim[li][ci] > 0 {
                    o.u(&format!("steps.ng.{ln}.{cn}"), self.lim[li][ci]);
                }
            }
        }
        o.u("forced.n", self.forced);
        o.u(
            "forced.share_ppm",
            if total == 0 {
                0
            } else {
                u128::from(self.forced) * 1_000_000 / u128::from(total)
            },
        );
        for (ci, (_, cn)) in CAUSES.iter().enumerate() {
            if self.forced_by_cause[ci] > 0 {
                o.u(&format!("forced.{cn}"), self.forced_by_cause[ci]);
            }
        }
        for (k, n) in ["le1", "1_1p5", "1p5_2", "2", "gt2"].iter().zip(self.rho) {
            o.u(&format!("rho.{k}"), n);
        }
        o.hist("per_cell", &self.per_cell);
        o.hist("quiet.stretches", &self.stretches);
        for k in [5u64, 10, 100] {
            o.u(
                &format!("quiet.removable_r{k}"),
                removable(&self.stretches, k),
            );
        }
        o.hist("per_grant", &self.per_grant);
        o.acc("solver.busy", &self.busy);
        o.acc("handoff.release_latency", &self.release_latency);
        o.acc("handoff.return_latency", &self.return_latency);
        o.acc("handoff.park_wait", &self.park_wait);
        o.u("handoff.notifies.grant", self.grant_notifies);
        o.u("handoff.notifies.park", self.park_notifies);
        o.u("handoff.waits.bg", self.bg_waits);
        o.u("handoff.waits.kernel", self.kernel_waits);
        o.acc("callback", &self.callback);
        o.acc("read_vectors", &self.read_vectors);
        o.acc("until_step", &self.until_step);
        o.u("set_bkpt", self.set_bkpt);
        o.u("vsrc_calls", self.vsrc_calls);
        o.u("isrc_calls", self.isrc_calls);
    }
}

/// The quiet-stretch estimate `R_k` of the points a TMAX of `kL` removes:
/// `sum over stretches of n - P_k(n)`, `P_k(n) = min(n, m + ceil(max(0, n
/// - (2^m - 1)) / k))`, `m = ceil(log2 k)` (ngspice doubles its step from
/// `L` to `kL`).
pub(crate) fn removable(stretches: &Hist, k: u64) -> u64 {
    let m = u64::from(k.next_power_of_two().trailing_zeros());
    let ramp = (1u64 << m) - 1;
    stretches
        .iter()
        .map(|(n, c)| {
            let p = n.min(m + n.saturating_sub(ramp).div_ceil(k));
            (n - p) * c
        })
        .sum()
}

/// The kernel thread's counters.
#[derive(Default)]
pub(crate) struct NgKernelProfile {
    pub(crate) startup: Acc,
    pub(crate) grant: Acc,
    pub(crate) wait: Acc,
    pub(crate) take_boundary: Acc,
    pub(crate) threshold: Acc,
    pub(crate) adc_window: Acc,
    pub(crate) apply_inputs: Acc,
    pub(crate) apply_trace: Acc,
    pub(crate) ramps: u64,
    pub(crate) edges: u64,
    pub(crate) values: u64,
    pub(crate) until_grants: u64,
    pub(crate) adc_interpolated: u64,
}

impl NgKernelProfile {
    pub(crate) fn print(&self, o: &mut Out) {
        o.acc("kernel.startup", &self.startup);
        o.acc("kernel.grant", &self.grant);
        o.acc("kernel.wait", &self.wait);
        o.acc("kernel.take_boundary", &self.take_boundary);
        o.acc("kernel.threshold", &self.threshold);
        o.acc("kernel.adc_window", &self.adc_window);
        o.acc("kernel.apply_inputs", &self.apply_inputs);
        o.acc("kernel.apply_trace", &self.apply_trace);
        o.u("kernel.ramps", self.ramps);
        o.u("kernel.edges", self.edges);
        o.u("kernel.values", self.values);
        o.u("kernel.until_grants", self.until_grants);
        o.u("kernel.adc_interpolated", self.adc_interpolated);
    }
}

/// `t` minus `since`, if both are known.
pub(crate) fn between(t: Instant, since: Option<Instant>) -> Option<Duration> {
    since.map(|s| t.saturating_duration_since(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(target: f64, lattice: Option<f64>, ramp: Option<f64>) -> ClampTerms {
        ClampTerms {
            target,
            lattice,
            ramp,
            table: None,
        }
    }

    /// The attribution reads what the clamp did: unchanged, cut, stretched.
    #[test]
    fn cause_of_reads_the_clamp() {
        let l = 10e-6;
        // A TMAX step the clamp leaves.
        assert_eq!(
            cause_of(&terms(1.0, Some(2e-5), None), l, l, l),
            Cause::NgTmax
        );
        // A truncation-limited step.
        assert_eq!(
            cause_of(&terms(1.0, Some(2e-5), None), 1e-6, 1e-6, l),
            Cause::NgShort
        );
        // Cut to the lattice point (the grant ends later).
        assert_eq!(
            cause_of(&terms(1e-3, Some(2e-5), None), l, 5e-6, l),
            Cause::CutLattice
        );
        // Grant end on the lattice point: the target wins the tie.
        assert_eq!(
            cause_of(&terms(2e-5, Some(2e-5), None), l, 5e-6, l),
            Cause::CutTarget
        );
        // A ramp corner before the lattice point.
        assert_eq!(
            cause_of(&terms(1e-3, Some(2e-5), Some(1.5e-5)), l, 5e-6, l),
            Cause::CutRamp
        );
        // A table corner.
        let mut t = terms(1e-3, Some(2e-5), Some(1.8e-5));
        t.table = Some(1.2e-5);
        assert_eq!(cause_of(&t, l, 2e-6, l), Cause::CutTable);
        // Stretched onto the lattice point, or onto a grant end before it.
        assert_eq!(
            cause_of(&terms(1e-3, Some(2e-5), None), l, l + 1e-16, l),
            Cause::SnapLattice
        );
        assert_eq!(
            cause_of(&terms(2e-5, Some(3e-5), None), l, l + 1e-16, l),
            Cause::SnapTarget
        );
    }

    #[test]
    fn removable_points_of_quiet_stretches() {
        let mut h = Hist::default();
        // n = 3 at k = 5: m = 3, ramp 7, P = min(3, 3) = 3: nothing.
        h.add(3);
        assert_eq!(removable(&h, 5), 0);
        // n = 100 at k = 10: m = 4, ramp 15, P = 4 + ceil(85 / 10) = 13.
        let mut h = Hist::default();
        h.add_n(100, 2);
        assert_eq!(removable(&h, 10), 2 * (100 - 13));
        // k = 100: m = 7, ramp 127, P = min(100, 7) = 7.
        assert_eq!(removable(&h, 100), 2 * 93);
    }

    /// Points per cell count empty cells, and a quiet stretch is a run of
    /// cells with one forced point on their end lattice point.
    #[test]
    fn cells_and_quiet_stretches() {
        let l_fs = 10_000_000_000u64; // 10 us
        let l = 10e-6;
        let mut p = NgSolverProfile::new(l, l_fs);
        let t = |k: u64| k as f64 * l;
        p.on_accept(0.0, Pos::GrantEnd, None);
        for k in 1..=4u64 {
            // ngspice proposes 2L, the clamp cuts to the lattice point.
            p.on_proposal(t(k - 1), 2.0 * l);
            p.on_clamp(t(k - 1), &terms(1.0, Some(t(k)), None), l, l, false);
            p.on_accept(t(k), Pos::Lattice, None);
        }
        // A busy cell (two points), then a jump over two empty cells.
        p.on_proposal(t(4), 2.0 * l);
        p.on_clamp(t(4), &terms(1.0, Some(t(5)), None), 0.5 * l, 0.5 * l, false);
        p.on_accept(t(4) + 0.5 * l, Pos::Free, None);
        p.on_accept(t(5), Pos::Lattice, None);
        p.on_accept(t(8), Pos::Lattice, None);
        p.finish();
        assert_eq!(p.per_cell.dist(), "0:2,1:6,2:1");
        assert_eq!(p.stretches.dist(), "4:1");
        assert_eq!(p.forced, 4);
        assert_eq!(p.rho[3], 4);
        assert_eq!(
            p.lim[idx(&NGLIMS, NgLim::Tmax)][idx(&CAUSES, Cause::NgTmax)],
            4
        );
    }
}
