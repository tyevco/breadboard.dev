//! The kernel's expectations at an exchange (ADR-017 D8, Interfaces D), as
//! the inspector reads them: `bbcore`'s evaluator through the sampler the
//! probe's `on_window` is given (`NetSampler::assertions`, D6). No second
//! evaluator is built here (ADR-017, rejected alternatives), so a colour
//! can never disagree with the run's `assert` records.

pub use bbcore::assert::{ExpectState, Expectation};
use bbcore::probe::NetSampler;
use bbcore::{NetValues, Time};

/// Every assertion's state at `t`, from the evaluator the sampler gives
/// (ADR-017 D6); `None` when the run has no assertions.
pub fn read(sampler: &dyn NetSampler, t: Time, nets: &NetValues) -> Option<Vec<Expectation>> {
    sampler.assertions().map(|a| a.expectations(t, nets))
}

/// The probe's problem line when the run has assertions and [`read`] gives
/// none (a sampler without the evaluator: only the trait's fallback
/// `on_boundary` path, which the scheduler does not take).
pub const NOT_READABLE: &str = "the run's assertions were not readable by the inspector at this \
     exchange: no net or pin is coloured";
